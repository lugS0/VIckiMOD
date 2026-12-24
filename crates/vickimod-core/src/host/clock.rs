//! Exclusive ownership of the three clock detours. VIcki reserves before
//! mapping the title. A legacy loader never reserves, so Core proceeds as usual.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::memory::{find_mapped_title_image, vicki_title_image};

// Wire values shared with VIcki's weather installer.
const RESERVE: u32 = 1;
const COMMIT: u32 = 2;
const CANCEL: u32 = 3;
const AFTER_SAVE: u32 = 4;
const BEFORE_LOAD: u32 = 5;
const AFTER_LOAD: u32 = 6;
const AFTER_OVERTIME: u32 = 7;
// Outbound diagnostics only, never accepted by vickimod_core_clock_v1.
const INSTALLED: u32 = 8;
const INSTALL_FAILED: u32 = 9;
type Trace = extern "system" fn(u32);

const FREE: u8 = 0;
const RESERVED: u8 = 1;
const CORE: u8 = 2;
const VICKI: u8 = 3;
const PRIMARY: u8 = 4;
const FALLBACK: u8 = 5;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Core,
    Vicki,
}

pub(super) struct Clock {
    state: AtomicU8,
    image: fn() -> Option<(usize, usize)>,
    trace: OnceLock<Trace>,
}

pub(super) static CLOCK: Clock = Clock {
    state: AtomicU8::new(FREE),
    image: vicki_title_image,
    trace: OnceLock::new(),
};

impl Clock {
    fn register_trace(&self, trace: Option<Trace>) -> bool {
        trace.is_some_and(|callback| self.trace.set(callback).is_ok())
    }

    fn observe(&self, event: u32) {
        if let Some(callback) = self.trace.get()
            && self.state.load(Ordering::Acquire) == CORE
        {
            callback(event);
        }
    }

    pub(super) fn report_install(&self, installed: Option<bool>) {
        if let Some(ok) = installed {
            self.observe(if ok { INSTALLED } else { INSTALL_FAILED });
        }
    }

    pub(super) fn save(&self, original: impl FnOnce() -> i64) -> i64 {
        let result = original();
        self.observe(AFTER_SAVE);
        result
    }

    pub(super) fn load(&self, original: impl FnOnce() -> u64) -> u64 {
        self.observe(BEFORE_LOAD);
        let result = original();
        self.observe(AFTER_LOAD);
        result
    }

    fn transition(&self, from: u8, to: u8) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn title_image(&self) -> Option<(usize, usize)> {
        match self.state.load(Ordering::Acquire) {
            FREE | CORE => find_mapped_title_image(),
            VICKI => (self.image)(),
            _ => None,
        }
    }

    // Discovery and clock validation can race a reservation. Never wait with
    // the host lock held or patch based on an obsolete scan result.
    pub(super) fn claim(&self, base: usize, size: usize) -> Option<Owner> {
        match self
            .state
            .compare_exchange(FREE, CORE, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) | Err(CORE) => Some(Owner::Core),
            Err(VICKI) if (self.image)() == Some((base, size)) => Some(Owner::Vicki),
            _ => None,
        }
    }

    pub(super) fn activate(&self, cheats_hooked: bool) {
        self.transition(VICKI, if cheats_hooked { PRIMARY } else { FALLBACK });
    }

    fn receive(&self, op: u32, base: usize, notify: impl FnOnce(u32)) -> bool {
        if op == COMMIT {
            return (self.image)().is_some_and(|(mapped, _)| mapped == base)
                && self.transition(RESERVED, VICKI);
        }
        if base != 0 {
            return false;
        }
        match op {
            RESERVE => self.transition(FREE, RESERVED),
            CANCEL => self.transition(RESERVED, CORE),
            AFTER_SAVE..=AFTER_OVERTIME => {
                let mode = self.state.load(Ordering::Acquire);
                if mode == FALLBACK || (mode == PRIMARY && op != AFTER_OVERTIME) {
                    notify(op);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

/// VIcki registers a process-lifetime diagnostic sink before mapping the title.
/// The callback can run on the watcher and title threads. Only event codes cross
/// this boundary. The host already observes its own weather wrappers directly.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_clock_trace_v1(callback: Option<Trace>) -> u32 {
    CLOCK.register_trace(callback) as u32
}

/// Private handshake with the VIcki weather installer, separate from ABI v7.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_clock_v1(op: u32, base: usize) -> u32 {
    CLOCK.receive(op, base, |event| match event {
        AFTER_SAVE => super::post_save(),
        BEFORE_LOAD => super::pre_load(),
        AFTER_LOAD => super::post_load(),
        AFTER_OVERTIME => super::post_overtime(),
        _ => unreachable!(),
    }) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    const BASE: usize = 0x1000_0000;
    const SIZE: usize = 0x0B06_D000;

    fn fixture() -> Clock {
        Clock {
            state: AtomicU8::new(FREE),
            image: || Some((BASE, SIZE)),
            trace: OnceLock::new(),
        }
    }

    fn unexpected(op: u32) {
        panic!("unexpected clock event {op}");
    }

    #[test]
    fn trace_follows_only_core_owned_calls_and_preserves_results() {
        thread_local! {
            static EVENTS: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        extern "system" fn record(op: u32) {
            EVENTS.with_borrow_mut(|events| events.push(op));
        }
        let core = fixture();
        assert!(!core.register_trace(None));
        assert!(core.register_trace(Some(record)));
        assert!(!core.register_trace(Some(record)));
        assert_eq!(core.claim(BASE, SIZE), Some(Owner::Core));
        core.report_install(None);
        assert!(EVENTS.take().is_empty());
        core.report_install(Some(true));
        let loaded = core.load(|| {
            record(100);
            u64::MAX
        });
        let saved = core.save(|| {
            record(101);
            -42
        });
        assert_eq!((loaded, saved), (u64::MAX, -42));
        assert_eq!(EVENTS.take(), [8, 5, 100, 6, 101, 4]);

        let failed = fixture();
        assert!(failed.register_trace(Some(record)));
        assert!(failed.receive(RESERVE, 0, unexpected));
        assert!(failed.receive(CANCEL, 0, unexpected));
        failed.report_install(Some(false));
        assert_eq!(EVENTS.take(), [9]);

        let owned_by_host = fixture();
        assert!(owned_by_host.register_trace(Some(record)));
        assert!(owned_by_host.receive(RESERVE, 0, unexpected));
        assert!(owned_by_host.receive(COMMIT, BASE, unexpected));
        owned_by_host.activate(true);
        owned_by_host.report_install(None);
        for op in [BEFORE_LOAD, AFTER_LOAD, AFTER_SAVE] {
            assert!(owned_by_host.receive(op, 0, |_| {}));
        }
        assert!(EVENTS.take().is_empty());
    }

    #[test]
    fn rejected_commit_stays_reserved_until_rollback() {
        let clock = fixture();
        assert!(!clock.receive(2, BASE, unexpected));
        assert!(!clock.receive(1, BASE, unexpected));
        assert!(clock.receive(1, 0, unexpected));
        assert!(!clock.receive(1, 0, unexpected));
        assert!(!clock.receive(2, BASE + 1, unexpected));
        assert!(clock.title_image().is_none());
        assert_eq!(clock.claim(BASE, SIZE), None);
        assert!(clock.receive(3, 0, unexpected));
        assert_eq!(clock.claim(BASE, SIZE), Some(Owner::Core));
        assert!(!clock.receive(2, BASE, unexpected));
        assert!(!clock.receive(1, 0, unexpected));
        assert!(!clock.receive(4, 0, unexpected));
    }

    #[test]
    fn watcher_and_reservation_have_one_winner() {
        let clock = fixture();
        let start = Barrier::new(2);
        std::thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                start.wait();
                clock.claim(BASE, SIZE)
            });
            start.wait();
            let reserved = clock.receive(1, 0, unexpected);
            let result = watcher.join().unwrap();
            assert_eq!(result, (!reserved).then_some(Owner::Core));
        });
    }

    #[test]
    fn only_attached_bridge_receives_notifications_and_only_fallback_ticks() {
        for cheats_hooked in [true, false] {
            let clock = fixture();
            assert!(clock.receive(1, 0, unexpected));
            assert!(clock.receive(2, BASE, unexpected));
            assert!(!clock.receive(3, 0, unexpected));
            assert_eq!(clock.title_image(), Some((BASE, SIZE)));
            assert_eq!(clock.claim(BASE + 1, SIZE), None);
            assert_eq!(clock.claim(BASE, SIZE), Some(Owner::Vicki));
            // Disabled hooks never activate, even after image discovery.
            for op in 4..=7 {
                assert!(!clock.receive(op, 0, unexpected));
            }
            clock.activate(cheats_hooked);
            clock.activate(!cheats_hooked);
            assert!(!clock.receive(8, 0, unexpected));
            assert!(!clock.receive(5, BASE, unexpected));
            let mut calls = Vec::new();
            for op in 4..=7 {
                assert_eq!(
                    clock.receive(op, 0, |n| calls.push(n)),
                    !cheats_hooked || op != 7
                );
            }
            assert_eq!(
                calls,
                if cheats_hooked {
                    vec![4, 5, 6]
                } else {
                    vec![4, 5, 6, 7]
                }
            );
        }
    }

    #[test]
    fn legacy_overtime_preserves_argument_and_return() {
        use super::super::{ORIG_TICK_OVERTIME, hook_tick_overtime};
        extern "system" fn original(allow_complete: u8) -> u8 {
            allow_complete ^ 0x80
        }
        ORIG_TICK_OVERTIME.store(original as *const () as usize, Ordering::Release);
        let result = hook_tick_overtime(1);
        ORIG_TICK_OVERTIME.store(0, Ordering::Release);
        assert_eq!(result, 0x81);
    }
}
