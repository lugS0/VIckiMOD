//! Exclusive ownership of the three clock detours. VODKA reserves before
//! mapping the title. A legacy loader never reserves, so Core proceeds as usual.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::memory::{find_mapped_title_image, vodka_title_image};

// Wire values shared with Six VODKA's weather installer.
const RESERVE: u32 = 1;
const COMMIT: u32 = 2;
const CANCEL: u32 = 3;
const AFTER_SAVE: u32 = 4;
const BEFORE_LOAD: u32 = 5;
const AFTER_LOAD: u32 = 6;
const AFTER_OVERTIME: u32 = 7;

const FREE: u8 = 0;
const RESERVED: u8 = 1;
const CORE: u8 = 2;
const VODKA: u8 = 3;
const PRIMARY: u8 = 4;
const FALLBACK: u8 = 5;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Core,
    Vodka,
}

pub(super) struct Clock {
    state: AtomicU8,
    image: fn() -> Option<(usize, usize)>,
}

pub(super) static CLOCK: Clock = Clock {
    state: AtomicU8::new(FREE),
    image: vodka_title_image,
};

impl Clock {
    fn transition(&self, from: u8, to: u8) -> bool {
        self.state
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(super) fn title_image(&self) -> Option<(usize, usize)> {
        match self.state.load(Ordering::Acquire) {
            FREE | CORE => find_mapped_title_image(),
            VODKA => (self.image)(),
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
            Err(VODKA) if (self.image)() == Some((base, size)) => Some(Owner::Vodka),
            _ => None,
        }
    }

    pub(super) fn activate(&self, cheats_hooked: bool) {
        self.transition(VODKA, if cheats_hooked { PRIMARY } else { FALLBACK });
    }

    fn receive(&self, op: u32, base: usize, notify: impl FnOnce(u32)) -> bool {
        if op == COMMIT {
            return (self.image)().is_some_and(|(mapped, _)| mapped == base)
                && self.transition(RESERVED, VODKA);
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

/// Private handshake with the VODKA weather installer, separate from ABI v7.
#[unsafe(no_mangle)]
pub extern "system" fn six_core_clock_v1(op: u32, base: usize) -> u32 {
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
        }
    }

    fn unexpected(op: u32) {
        panic!("unexpected clock event {op}");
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
            assert_eq!(clock.claim(BASE, SIZE), Some(Owner::Vodka));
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
