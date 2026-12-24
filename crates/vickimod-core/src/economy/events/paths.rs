//! Read-only validation probes below the script wrappers. A registration
//! can mark an existing object. It does not demonstrate creation of loot.
use super::*;
use std::cell::Cell;

// Entry, caller and layout checks on the same 1.0.2.1 image as the report reader.
pub(in crate::economy) const CHECKS: &[(usize, u128)] = &[
    (0x3EA5F50, 0xfda6b250e8cf89d6894828ec83485756),
    (0x20837D0, 0x08498b48018b4848ec83485357565641),
    (0x509CE30, 0x44000000f8ec81485355575656415741),
    (0xDAABA0, 0x1d8d48108b49d6894820ec8348535756),
    (0xDAABD2, 0x5f5b20c483480689038bd3894808c283),
    (0x3EAE139, 0x48c189482c24748d48083e448d4c2774),
    (0x3EA5F89, 0x7510513948b28e5fa5ca551f78ba480e),
    (0x3E8B3D5, 0x8948c0b60f084e8b480001ab74e8088b),
    (0x3C10678, 0x0f084e8b48fe47314de80129f8c50010),
    (0x2083856, 0x95c8e95e415e5f5b48c48348c9314501),
    (0x13F48DA, 0xf4108f983c2950fc085000000808e8b),
];
static SUBMIT: AtomicUsize = AtomicUsize::new(0);
static COLLECTION: AtomicUsize = AtomicUsize::new(0);
static REGISTER: AtomicUsize = AtomicUsize::new(0);
static APPLY: AtomicUsize = AtomicUsize::new(0);
static MISSED: AtomicUsize = AtomicUsize::new(0);
static BUFFER: Mutex<VecDeque<Sample>> = Mutex::new(VecDeque::new());
thread_local! {
    // A nested application on the registering thread is evidence of a
    // path. Do not retain object handles or sample unrelated applications.
    static ACTIVE:Cell<Option<Application>>=const{Cell::new(None)};
}

pub(super) fn install(mgr: &mut DetourManager, base: usize) -> Result<usize, String> {
    if CHECKS
        .iter()
        .any(|&(at, sig)| peek_val::<u128>(base + at) != Some(sig))
    {
        return Err("unrecognized collection or entity registration path".into());
    }
    BUFFER.lock().reserve(LIMIT);
    let entries = CHECKS[..4]
        .iter()
        .map(|(_, sig)| sig.to_le_bytes())
        .collect::<Vec<_>>();
    // Only pushes and the complete stack allocation are displaced.
    let specs = [
        (
            "collection metadata",
            6,
            collection as *const () as usize,
            &COLLECTION,
        ),
        (
            "loot registration",
            9,
            register as *const () as usize,
            &REGISTER,
        ),
        (
            "registration flags",
            15,
            apply as *const () as usize,
            &APPLY,
        ),
        (
            "inventory submission",
            7,
            submit as *const () as usize,
            &SUBMIT,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, len, hook, original))| DetourSpec {
        name,
        target: base + CHECKS[i].0,
        entry: &entries[i][..len],
        rip_relative: &[],
        hook,
        original,
    })
    .collect::<Vec<_>>();
    mgr.install_all_atomic(&specs)
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Application {
    count: u32,
    flags: [u32; 3],
    accepted: bool,
}
enum Path {
    Submission {
        tx: u32,
        tags: Option<[u32; 3]>,
    },
    Collection {
        slot: u32,
        tags: Option<[u32; 3]>,
        accepted: bool,
    },
    Registration {
        nested: Application,
        accepted: bool,
    },
}
struct Sample {
    epoch: u64,
    at: Instant,
    revision: u64,
    path: Path,
}
fn push_path(path: Path) {
    let sample = Sample {
        epoch: super::super::accounts::epoch(),
        at: Instant::now(),
        revision: crate::host::economy_revision(),
        path,
    };
    if let Some(mut q) = BUFFER.try_lock()
        && q.len() < LIMIT
    {
        q.push_back(sample);
    } else {
        MISSED.fetch_add(1, Relaxed);
    }
}

fn collection_tags(request: usize) -> Option<[u32; 3]> {
    let descriptor = read::<usize>(request, 0)?;
    if read::<u64>(descriptor, 16)? != 0u64.wrapping_sub(0x4d71a05a35aae088) {
        return None;
    }
    Some([read(request, 8)?, read(request, 16)?, read(request, 20)?])
}

pub(in crate::economy) fn installed() -> bool {
    SUBMIT.load(Acquire) != 0
}

type Submit = unsafe extern "system" fn(usize, usize, usize) -> u32;

// 0x3EAE0F0 passes a pointer to the collection slot. Submission may
// consume the request, so copy only the three verified tags beforehand.
unsafe extern "system" fn submit(inventory: usize, out: usize, slot: usize) -> u32 {
    let tags = read::<usize>(slot, 0).and_then(|request| read(request, 0x114));
    // SAFETY: exact Win64 call site and prologue checked before installation.
    let original = unsafe { std::mem::transmute::<usize, Submit>(SUBMIT.load(Acquire)) };
    let result = unsafe { original(inventory, out, slot) };
    if let Some(tx) = read(out, 0) {
        push_path(Path::Submission { tx, tags });
    }
    result
}

type SetCollection = unsafe extern "system" fn(u32, usize) -> u8;
type Register = unsafe extern "system" fn(usize) -> u32;
type Apply = unsafe extern "system" fn(usize, u8, u8, u32) -> u32;

unsafe extern "system" fn collection(slot: u32, request: usize) -> u8 {
    // SAFETY: pinned Win64 receiver, borrowed managed request. The title
    // checks its descriptor and copies the three scalar fields on success.
    let original = unsafe { std::mem::transmute::<usize, SetCollection>(COLLECTION.load(Acquire)) };
    let result = unsafe { original(slot, request) };
    let tags = if result != 0 {
        collection_tags(request)
    } else {
        None
    };
    push_path(Path::Collection {
        slot,
        tags,
        accepted: result != 0,
    });
    result
}

unsafe extern "system" fn register(handle: usize) -> u32 {
    // SAFETY: one borrowed two-slot handle. Return the original EAX unchanged.
    let original = unsafe { std::mem::transmute::<usize, Register>(REGISTER.load(Acquire)) };
    let prior = ACTIVE.replace(Some(Application::default()));
    let result = unsafe { original(handle) };
    let nested = ACTIVE.replace(prior).unwrap_or_default();
    push_path(Path::Registration {
        nested,
        accepted: result as u8 != 0,
    });
    result
}

unsafe extern "system" fn apply(entity: usize, a: u8, b: u8, mode: u32) -> u32 {
    // SAFETY: registration tail-calls this function with RCX, DL, R8B,
    // R9D. Calls outside registration are forwarded without collecting data.
    let original = unsafe { std::mem::transmute::<usize, Apply>(APPLY.load(Acquire)) };
    let result = unsafe { original(entity, a, b, mode) };
    if let Some(mut state) = ACTIVE.get() {
        state.count = state.count.saturating_add(1);
        state.flags = [a as u32, b as u32, mode];
        state.accepted = result as u8 != 0;
        ACTIVE.set(Some(state));
    }
    result
}
pub(super) fn drain(
    now: Instant,
    logs: &mut Vec<String>,
    links: &mut Vec<super::links::Link>,
) -> bool {
    let lost = MISSED.swap(0, Relaxed);
    if lost > 0 {
        logs.push(format!("paths_dropped={lost}"));
    }
    let batch = BUFFER.lock().drain(..).collect::<Vec<_>>();
    for s in batch {
        let rev = s.revision;
        let age = now.saturating_duration_since(s.at).as_millis();
        if lost == 0
            && let Path::Submission { tx, .. } = s.path
        {
            links.push(super::links::Link {
                at: s.at,
                epoch: s.epoch,
                rev,
                tx,
                via: "inventory_submission",
            });
        }
        if lost == 0
            && let Path::Registration { nested, accepted } = s.path
            && nested.count == 1
        {
            super::tracker::world_request(
                now,
                s.at,
                s.epoch,
                s.revision,
                crate::economy::loot_spawn::Request::Registration {
                    flags: nested.flags,
                    accepted: accepted && nested.accepted,
                },
            );
        }
        let details = match s.path {
            Path::Submission { tx, tags } => {
                format!("inventory_submission tx={tx} tags={tags:08X?}")
            }
            Path::Collection {
                slot,
                tags,
                accepted,
            } => format!("collection_metadata slot={slot} accepted={accepted} tags={tags:08X?}"),
            Path::Registration { nested, accepted } => format!(
                "loot_registration accepted={accepted} applications={} last_flags={:?} last_ok={}",
                nested.count, nested.flags, nested.accepted
            ),
        };
        logs.push(format!("rev={rev} age_ms={age} {details}"));
    }
    lost != 0
}

// Run beside the other global callback tests so drains never race.
#[cfg(test)]
pub(super) fn verify_paths() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "system" fn fake_apply(_: usize, a: u8, b: u8, mode: u32) -> u32 {
        CALLS.fetch_add(1, Relaxed);
        u32::from(a == 1 && b == 1 && mode == 0)
    }
    unsafe extern "system" fn fake_register(p: usize) -> u32 {
        CALLS.fetch_add(1, Relaxed);
        unsafe { apply(p, 1, 1, 0) }
    }
    unsafe extern "system" fn fake_collection(n: u32, _: usize) -> u8 {
        CALLS.fetch_add(1, Relaxed);
        u8::from(n == 2)
    }
    unsafe extern "system" fn fake_submit(_: usize, out: usize, _: usize) -> u32 {
        CALLS.fetch_add(1, Relaxed);
        unsafe {
            *(out as *mut u32) = 26869760;
        }
        26869760
    }
    APPLY.store(fake_apply as *const () as usize, Release);
    REGISTER.store(fake_register as *const () as usize, Release);
    COLLECTION.store(fake_collection as *const () as usize, Release);
    SUBMIT.store(fake_submit as *const () as usize, Release);
    let descriptor = [0u64, 0, 0u64.wrapping_sub(0x4d71a05a35aae088)];
    let obj = [descriptor.as_ptr() as u64, 1, 2 | (3u64 << 32)];
    let mut request = [0u32; 76];
    request[69..72].copy_from_slice(&[1, 2, 3]);
    let ptr = request.as_ptr();
    let mut out = 0u32;
    unsafe {
        assert_eq!(apply(4, 0, 0, 1), 0);
        assert!(ACTIVE.get().is_none());
        assert_eq!(register(4), 1);
        assert!(ACTIVE.get().is_none());
        assert_eq!(collection(2, obj.as_ptr() as usize), 1);
        assert_eq!(collection(3, 0), 0);
        assert_eq!(
            submit(1, &mut out as *mut _ as usize, &ptr as *const _ as usize),
            26869760
        );
    }
    std::hint::black_box((&descriptor, &obj, &request, &ptr));
    assert_eq!(out, 26869760);
    assert_eq!(CALLS.load(Relaxed), 6);
    let mut logs = vec![];
    let mut links = vec![];
    drain(Instant::now(), &mut logs, &mut links);
    assert_eq!(logs.len(), 4);
    assert!(logs[0].contains("applications=1 last_flags=[1, 1, 0] last_ok=true"));
    assert!(logs[1].contains("00000001, 00000002, 00000003"));
    assert!(logs[2].contains("accepted=false tags=None"));
    assert!(logs[3].contains("00000001, 00000002, 00000003"));
    assert_eq!(links[0].tx, 26869760);
    for original in [&SUBMIT, &REGISTER, &APPLY, &COLLECTION] {
        original.store(0, Release);
    }
}
