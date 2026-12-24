//! Dispatch bounded work at interpreter entry under an actual game script.
//! Owners are opaque identities. Never dereference a saved thread or container.
//! Each client keeps its own work queue and offers one job at a time.
use crate::memory::{DetourManager, DetourSpec, peek_bytes};
use crate::natives::call_native;
use parking_lot::Mutex;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

const INTERPRETER: usize = 0x03DE_2550;
const ENTRY: &[u8] = &[
    0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xd8,
    0x04, 0, 0,
];
const CURRENT_CONTAINER: usize = 0x00A5_4D90;

const THREAD_ID: usize = 0x0446_8FF0;
const SCRIPT_NAME: usize = 0x0445_E0B0;
const HANDLERS: [(u64, usize); 2] = [
    (0x9410_969F_AAAD_A3CB, THREAD_ID),
    (0xA3D9_B69F_43D3_6D80, SCRIPT_NAME),
];
const CHECKS: &[(usize, &[u8])] = &[
    (INTERPRETER, ENTRY),
    (
        CURRENT_CONTAINER,
        &[
            0x56, 0x48, 0x83, 0xec, 0x30, 0x48, 0x8d, 0x74, 0x24, 0x2c, 0x48, 0x89, 0xf1, 0xe8,
            0xde, 0xd0, 0x50, 0x04, 0x8b, 0x0e, 0xe8, 0x87, 0xd1, 0x50, 0x04, 0x48, 0x85, 0xc0,
            0x74, 0x0d, 0x48, 0x8b, 0x80, 0x78, 0x03, 0, 0,
        ],
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    thread: usize,
    container: usize,
    pub(crate) id: u32,
    pub(crate) script: u32,
}

/// Only constructed on the matching script tick. A callback may retain the
/// owner identity, but the context itself must stay on this thread.
pub(crate) struct Context {
    pub(crate) owner: Owner,
    pub(crate) base: usize,
    _scope: std::marker::PhantomData<*mut ()>,
}

#[derive(Clone, Copy)]
struct Job {
    target: Option<Owner>,
    key: usize,
    run: fn(&Context, usize),
}

const STABLE_TICKS: u64 = 120;
const TIMEOUT: u64 = 120;
const ANY: usize = 1;
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static BASE: AtomicUsize = AtomicUsize::new(0);
static FILTER: AtomicUsize = AtomicUsize::new(0);
static MANAGER: Mutex<Manager> = Mutex::new(Manager::new());

struct Manager {
    now: u64,
    // A script must run on two occasions separated by the stability window.
    candidate: Option<(Owner, u64)>,
    pending: Option<(Job, u64)>,
    running: bool,
}

impl Manager {
    const fn new() -> Self {
        Self {
            now: 0,
            candidate: None,
            pending: None,
            running: false,
        }
    }

    fn advance(&mut self, tick: u64) {
        self.now = tick;
        if let Some((job, deadline)) = self.pending
            && tick >= deadline
        {
            self.pending = None;
            if job.target.is_none() {
                self.candidate = None;
            }
        }
    }

    fn offer(&mut self, job: Job) -> bool {
        if self.pending.is_some() || self.running {
            return false;
        }
        self.pending = Some((job, self.now + TIMEOUT));
        true
    }

    fn filter(&self) -> usize {
        let Some((job, _)) = self.pending else {
            return 0;
        };
        if let Some(owner) = job.target {
            return owner.thread;
        }
        match self.candidate {
            None => ANY,
            Some((_, ready)) if self.now < ready => 0,
            Some((owner, _)) => owner.thread,
        }
    }

    fn claim(&mut self, current: Owner) -> Option<Job> {
        let (job, _) = self.pending?;
        if let Some(required) = job.target {
            if current != required {
                return None;
            }
        } else if let Some((expected, ready)) = self.candidate {
            if self.now < ready || current != expected {
                return None;
            }
        } else {
            let ready = self.now + STABLE_TICKS;
            self.candidate = Some((current, ready));
            self.pending = Some((job, ready + TIMEOUT));
            return None;
        }
        self.pending = None;
        self.running = true;
        Some(job)
    }

    fn sync_filter(&self) {
        FILTER.store(self.filter(), Ordering::Release);
    }
}

pub(crate) fn advance(tick: u64) {
    let mut m = MANAGER.lock();
    m.advance(tick);
    m.sync_filter();
}

pub(crate) fn offer(target: Option<Owner>, key: usize, run: fn(&Context, usize)) -> bool {
    let mut m = MANAGER.lock();
    let accepted = m.offer(Job { target, key, run });
    m.sync_filter();
    accepted
}

pub(crate) fn pause() {
    let mut m = MANAGER.lock();
    m.pending = None;
    m.candidate = None;
    m.sync_filter();
}

// Keep the idle interpreter path to an atomic load and comparison. A client
// callback runs with no scheduler or host lock held, including on reentry.
unsafe extern "system" fn script_tick(thread: *mut c_void) {
    let original = ORIGINAL.load(Ordering::Acquire);
    if original == 0 {
        return;
    }
    let filter = FILTER.load(Ordering::Acquire);
    if filter != 0
        && !thread.is_null()
        && (filter == ANY || filter == thread as usize)
        && unsafe { *thread.cast::<u8>().add(0x10) } == 1
        && let Some(mut m) = MANAGER.try_lock()
        && m.filter() == filter
    {
        let base = BASE.load(Ordering::Acquire);
        let current: unsafe extern "system" fn() -> usize =
            unsafe { std::mem::transmute(base + CURRENT_CONTAINER) };
        let container = unsafe { current() };
        if container != 0 {
            let id = unsafe { call_native(base + THREAD_ID, &[])[0] as u32 };
            let script = unsafe { call_native(base + SCRIPT_NAME, &[])[0] as u32 };
            let owner = Owner {
                thread: thread as usize,
                container,
                id,
                script,
            };
            if !matches!(id, 0 | u32::MAX) && !matches!(script, 0 | u32::MAX) {
                let job = m.claim(owner);
                m.sync_filter();
                drop(m);
                if let Some(job) = job {
                    let ctx = Context {
                        owner,
                        base,
                        _scope: std::marker::PhantomData,
                    };
                    let _ = std::panic::catch_unwind(|| (job.run)(&ctx, job.key));
                    MANAGER.lock().running = false;
                }
            }
        }
    }
    let run: unsafe extern "system" fn(*mut c_void) = unsafe { std::mem::transmute(original) };
    unsafe { run(thread) };
}

pub(crate) fn install(detours: &mut DetourManager, base: usize, size: usize) -> Result<(), String> {
    if size != 0x0B06_D000
        || base.checked_add(size).is_none()
        || HANDLERS
            .iter()
            .any(|&(hash, rva)| crate::game_thread::native_rva(hash) != Some(rva as u32))
        || CHECKS
            .iter()
            .any(|&(rva, bytes)| peek_bytes(base + rva, bytes.len()).as_deref() != Some(bytes))
    {
        return Err("unsupported script interpreter or native layout".into());
    }
    BASE.store(base, Ordering::Release);
    detours.install_all_atomic(&[DetourSpec {
        name: "script_context_tick",
        target: base + INTERPRETER,
        entry: ENTRY,
        rip_relative: &[],
        hook: script_tick as *const () as usize,
        original: &ORIGINAL,
    }])?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn test_owner(id: u32) -> Owner {
    Owner {
        thread: 10,
        container: 20,
        id,
        script: 30,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn job(target: Option<Owner>) -> Job {
        Job {
            target,
            key: 8,
            run: |_, _| {},
        }
    }

    #[test]
    fn requires_stable_owner_then_rejects_reentry_and_reused_pointers() {
        let mut m = Manager::new();
        let a = test_owner(1);
        assert!(m.offer(job(None)));
        assert!(m.claim(a).is_none());
        m.advance(119);
        assert_eq!(m.filter(), 0);
        m.advance(120);
        assert_eq!(m.filter(), a.thread);
        assert!(m.claim(test_owner(2)).is_none());
        assert!(m.claim(Owner { container: 99, ..a }).is_none());
        assert!(m.claim(Owner { script: 31, ..a }).is_none());
        assert_eq!(m.claim(a).unwrap().key, 8);
        assert!(!m.offer(job(None)));
        m.running = false;
        assert!(m.offer(job(Some(a))));
        assert!(m.claim(test_owner(2)).is_none());
        m.advance(241);
        assert!(m.claim(a).is_none());
        assert!(m.offer(job(Some(a))));
        assert!(m.claim(a).is_some());
    }

    #[test]
    fn expired_candidate_can_be_replaced() {
        let mut m = Manager::new();
        m.offer(job(None));
        m.claim(test_owner(1));
        m.advance(240);
        assert!(m.offer(job(None)));
        assert_eq!(m.filter(), ANY);
        m.claim(test_owner(2));
        m.advance(360);
        assert!(m.claim(test_owner(2)).is_some());
    }

    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_script_context_sites() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(rva, bytes) in CHECKS {
            assert!(code.iter().any(|&(start, data)| rva >= start
                && data.get(rva - start..rva - start + bytes.len()) == Some(bytes)));
        }
        let natives = crate::natives::Natives::scan_pe_file(&exe);
        for (hash, rva) in HANDLERS {
            assert_eq!(natives.find(hash), Some(rva as u32));
        }
    }
}
