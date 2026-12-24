//! A single leased, script-owned world object in the copied Playground.
//! Resolve a streamed model, wait for a real entity and verify every write.
mod task;
use super::{
    Context, Mutex, Natives, Owner, Vec3, accounts, call_native, host, nearby, player,
    script_context,
};
use six_sdk::native_objects::*;
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

const NATIVES: &[(u64, usize)] = &[
    (0xF848F103C6D37271, 0x445f9b0),
    (0x9DB903CF05D701C5, 0x4461060),
    (0x622A2E49ED7C4747, 0x44695e0),
    (0xD742B065B5269106, 0x4460770),
    (0xD1F0E9882BD42914, 0x3c07510),
    (0x6DEF2C9A2589560C, 0x3c0a460),
    (0x5C8A0210F5D85AB9, 0x3c0d940),
    (crate::natives::GET_ENTITY_COORDS, 0x3c09d00),
    (0x91D0AAF83DCF226A, 0x3c09ed0),
    (0xA848BFF0F7C2B682, 0x3c0de10),
    (0xBA3B9AE430D463F9, 0x3c13b80),
    (0x294E68AB82610485, 0x3c08a00),
    (0x53E25C7ADC65CCAE, 0x3c136d0),
    (0x78DD3D9C6CE6EBD9, 0x4c12de0),
    (0x9CE61954D5D63565, 0x3e85910),
    (0xB5D931480F975EE7, 0x4c129c0),
];
#[repr(usize)]
#[derive(Clone, Copy)]
enum Op {
    Valid,
    Request,
    Loaded,
    Release,
    Exists,
    Model,
    Object,
    Position,
    Heading,
    Frozen,
    Rotate,
    Freeze,
    Move,
    Remove,
    Ground,
}
fn invoke(ctx: &Context, op: Op, args: &[u64]) -> [u64; 4] {
    // SAFETY: only from service on the owning interpreter callback. All handler
    // addresses are matched against the title native table before enabling.
    unsafe { call_native(ctx.base + NATIVES[op as usize].1, args) }
}
type Handle = [u64; 2];
#[derive(Default)]
struct State {
    snap: Snapshot,
    job: Option<Job>,
    serial: usize,
}
struct Job {
    q: Request,
    owner: Option<Owner>,
    epoch: u64,
    rev: u64,
    start: Instant,
    next: Instant,
    task: Option<task::Task>,
    handle: Option<Handle>,
    pinned: bool,
    write: bool,
    cancel: bool,
    deletion: Option<Instant>,
    missing: u8,
    last: Instant,
    submitted: Instant,
}
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
pub(super) fn configure(n: &Natives, image: &[u8]) {
    if crate::economy::managed_playground()
        && NATIVES
            .iter()
            .all(|&(hash, rva)| n.find(hash) == Some(rva as u32))
        && task::supported(image)
    {
        STATE.lock().snap.stage = READY;
    }
}
#[cfg(windows)]
fn streaming() -> u32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // SAFETY: named C ABI in the managed executable which lives for the process.
    unsafe {
        let Some(f) = GetProcAddress(
            GetModuleHandleW(std::ptr::null()),
            c"vodka_playground_native_crate_v1".as_ptr().cast(),
        ) else {
            return 0;
        };
        std::mem::transmute::<unsafe extern "system" fn() -> isize, extern "C" fn() -> u32>(f)()
    }
}
#[cfg(not(windows))]
fn streaming() -> u32 {
    0
}
fn stream_status(model: u64) -> u32 {
    if model == custom() {
        streaming()
    } else {
        six_sdk::native_assets::status(model)
    }
}
fn available(model: u64) -> bool {
    model == STOCK || stream_status(model) == six_sdk::native_assets::LOADED
}
extern "system" fn read() -> Snapshot {
    let s = STATE.lock();
    let mut out = s.snap;
    out.stream = if matches!(out.model, 0 | STOCK) {
        streaming()
    } else {
        stream_status(out.model)
    };
    if s.job
        .as_ref()
        .is_some_and(|j| j.last.elapsed() > Duration::from_millis(900))
    {
        out.verified = 0;
    }
    out
}
extern "system" fn submit(q: Request) -> u64 {
    if !q.valid() || !host::economy_current() || !crate::economy::managed_playground() {
        return 0;
    }
    let mut s = STATE.lock();
    let now = Instant::now();
    let epoch = accounts::epoch();
    let rev = host::economy_revision();
    if q.op == CREATE {
        if s.job.is_some()
            || !matches!(s.snap.stage, READY | REFUSED | REMOVED)
            || s.serial >= 32
            || !available(q.model)
        {
            return 0;
        }
        s.serial += 1;
        s.snap = Snapshot {
            serial: s.serial as u64,
            model: q.model,
            stage: REQUEST,
            ..Default::default()
        };
        s.job = Some(Job {
            q,
            epoch,
            rev,
            owner: None,
            start: now,
            next: now,
            handle: None,
            task: None,
            pinned: false,
            write: true,
            cancel: false,
            deletion: None,
            missing: 0,
            last: now,
            submitted: now,
        });
    } else {
        if !s.snap.live()
            || s.snap.serial != q.serial
            || q.op == TRANSFORM && q.model != s.snap.model
        {
            return 0;
        }
        let Some(j) = s.job.as_mut() else { return 0 };
        if j.epoch != epoch
            || j.cancel
            || j.deletion.is_some()
            || j.last.elapsed() > Duration::from_millis(900)
        {
            return 0;
        }
        j.submitted = now;
        j.rev = rev;
        if q.op == DELETE {
            j.cancel = true;
            s.snap.stage = REMOVING;
        } else {
            j.q = q;
            j.write = true;
            s.snap.stage = UPDATING;
        }
        s.snap.verified = 0;
    }
    s.snap.serial
}
static TABLE: Service = Service {
    size: size_of::<Service>() as u32,
    version: 1,
    read,
    submit,
};
#[unsafe(no_mangle)]
pub extern "system" fn six_core_objects_v1() -> *const Service {
    if crate::economy::managed_playground() {
        &TABLE
    } else {
        std::ptr::null()
    }
}
// Pausing can advance wall time without an interpreter callback. An
// expired queued request can be discarded. Anything that acquired an
// owner must be reclaimed only by that same script, or quarantined.
#[derive(Debug, PartialEq)]
enum Lease {
    Active,
    Discard,
    Cleanup,
    Quarantine,
}
fn lease(age: Duration, owned: bool, stage: u32) -> Lease {
    if stage == UNCERTAIN {
        Lease::Quarantine
    } else if age <= Duration::from_secs(72) {
        Lease::Active
    } else if owned {
        Lease::Cleanup
    } else {
        Lease::Discard
    }
}

pub(super) fn tick() {
    let Some(mut s) = STATE.try_lock() else {
        return;
    };
    let State { job, snap, serial } = &mut *s;
    let Some(j) = job else { return };
    if j.next > Instant::now() || !host::economy_current() {
        return;
    }
    match lease(j.start.elapsed(), j.owner.is_some(), snap.stage) {
        Lease::Active => {}
        Lease::Discard => {
            stop(snap, REFUSED, 1);
            *job = None;
            return;
        }
        Lease::Quarantine => return,
        Lease::Cleanup => {
            j.cancel = true;
            snap.stage = REMOVING;
            snap.verified = 0;
        }
    }
    script_context::offer(j.owner, *serial, service);
}
// A child pickup can share this script only after creation of the
// parent has completed. Never transfer a live pickup to another owner.
pub(super) fn active_owner() -> Option<Owner> {
    let s = STATE.try_lock()?;
    let job = s.job.as_ref()?;
    (s.snap.live() && !job.cancel && job.last.elapsed() < Duration::from_millis(900))
        .then_some(job.owner)
        .flatten()
}
fn service(ctx: &Context, key: usize) {
    let Some(mut s) = STATE.try_lock() else {
        return;
    };
    let State { job, snap, serial } = &mut *s;
    if key != *serial || !host::economy_current() {
        return;
    }
    let Some(j) = job else { return };
    if j.owner.is_some_and(|o| o != ctx.owner) {
        return;
    }
    let rev = host::economy_revision();
    let Some(clock) =
        crate::title_v1021::read_clock_snapshot(ctx.base).filter(|c| c.valid && !c.clock_paused)
    else {
        return;
    };
    let mut done = false;
    host::with_economy_permit(rev, || {
        j.next = Instant::now() + Duration::from_millis(100);
        if j.epoch != accounts::epoch() {
            if j.task.is_some() {
                let _ = j.poll_task(ctx);
            }
            snap.stage = UNCERTAIN;
            snap.reason = 2;
            snap.verified = 0;
            return;
        }
        if j.deletion.is_none()
            && (clock.on_mission
                || j.start.elapsed() > Duration::from_secs(55)
                || rev != j.rev && snap.stage != PRESENT)
        {
            j.cancel = true
        }
        if j.step(ctx, snap) {
            if j.pinned {
                invoke(ctx, Op::Release, &[j.q.model]);
                j.pinned = false;
            }
            done = true;
        }
    });
    if done {
        *job = None
    } else if snap.live() {
        // The interpreter accepts only one outstanding job. Poll the child
        // on the same callback after releasing both the economy and object
        // locks, so the parent cannot starve streaming or pickup removal.
        drop(s);
        super::service_child(ctx);
    }
}
#[repr(C, align(16))]
struct Cell([u64; 2]);
fn ground(ctx: &Context, p: Vec3) -> Option<Vec3> {
    let mut z = Cell([u64::MAX; 2]);
    let mut n = Cell([0; 2]);
    let r = invoke(
        ctx,
        Op::Ground,
        &[
            xy(p),
            (p.z + 1.5).to_bits() as u64,
            (&raw mut z) as u64,
            (&raw mut n) as u64,
        ],
    );
    let height = f32::from_bits(z.0[0] as u32);
    (r[0] == 1 && (height - p.z).abs() <= 1.5 && f32::from_bits(n.0[1] as u32) >= 0.90)
        .then_some(Vec3::new(p.x, p.y, height + 0.025))
}
fn xy(p: Vec3) -> u64 {
    u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32)
}
fn matches_pose(q: Request, s: &Snapshot) -> bool {
    let delta = (s.heading - q.heading + 180.).rem_euclid(360.) - 180.;
    s.position.dist_sq_2d(q.point) < 0.18 * 0.18
        && (s.position.z - q.point.z).abs() < 0.65
        && delta.abs() < 3.
        && s.frozen == q.freeze
}
fn note(message: &str) {
    if let Some(mut state) = super::STATE.try_lock()
        && state.logs.len() < 12
    {
        state.logs.push_back(format!("native object: {message}"));
    }
}
fn stop(s: &mut Snapshot, stage: u32, reason: u32) -> bool {
    s.stage = stage;
    s.reason = reason;
    s.verified = 0;
    true
}
impl Job {
    fn poll_task(&mut self, ctx: &Context) -> Result<(), &'static str> {
        if let Some(t) = &mut self.task
            && let Some(h) = t.poll(ctx)?
        {
            self.task = None;
            self.handle = Some(h)
        }
        Ok(())
    }
    fn step(&mut self, ctx: &Context, s: &mut Snapshot) -> bool {
        let model = self.q.model;
        if self.task.is_some() {
            if let Err(msg) = self.poll_task(ctx) {
                // Leave any uncertain task in place and stop new requests.
                note(msg);
                if self.task.as_ref().is_some_and(task::Task::retired) {
                    return stop(s, UNCERTAIN, 7);
                }
                s.stage = UNCERTAIN;
                s.reason = 7;
                self.cancel = true;
                self.next = Instant::now() + Duration::from_secs(90);
                return false;
            }
            if self.task.is_some() {
                self.cancel |= self.start.elapsed() > Duration::from_secs(12);
                return false;
            }
        }
        if let Some(h) = self.handle {
            return self.monitor(ctx, s, h);
        }
        if self.cancel || self.start.elapsed() > Duration::from_secs(10) {
            return stop(s, REFUSED, 3);
        }
        if !player(ctx).is_some_and(|p| nearby(p, self.q.point)) {
            return stop(s, REFUSED, 4);
        }
        if !self.pinned {
            if !task::eligible(ctx) {
                note("no eligible script owner");
                return stop(s, REFUSED, 16);
            }
            if invoke(ctx, Op::Valid, &[model])[0] != 1 {
                return stop(s, REFUSED, 5);
            }
            self.owner = Some(ctx.owner);
            invoke(ctx, Op::Request, &[model]);
            self.pinned = true;
            s.stage = STREAMING;
            return false;
        }
        if invoke(ctx, Op::Loaded, &[model])[0] != 1 {
            return false;
        }
        let Some(p) = ground(ctx, self.q.point) else {
            return stop(s, REFUSED, 6);
        };
        self.q.point = p;
        match task::Task::begin(ctx, model, p) {
            Ok(t) => {
                self.task = Some(t);
                s.stage = CREATING;
                false
            }
            Err(e) => {
                note(e.msg);
                stop(s, if e.uncertain { UNCERTAIN } else { REFUSED }, 8)
            }
        }
    }
    fn monitor(&mut self, ctx: &Context, s: &mut Snapshot, h: Handle) -> bool {
        if invoke(ctx, Op::Exists, &h)[0] != 1 {
            if let Some(when) = self.deletion {
                self.missing += 1;
                if self.missing >= 3 && when.elapsed() >= Duration::from_millis(320) {
                    return stop(s, REMOVED, s.reason);
                }
                return false;
            }
            return stop(s, UNCERTAIN, 9);
        }
        self.missing = 0;
        if invoke(ctx, Op::Object, &h)[0] != 1 || invoke(ctx, Op::Model, &h)[0] != self.q.model {
            return stop(s, UNCERTAIN, 10);
        }
        let args = [h[0], h[1], 1];
        let p = invoke(ctx, Op::Position, &args);
        s.position = Vec3::new(
            f32::from_bits(p[0] as u32),
            f32::from_bits((p[0] >> 32) as u32),
            f32::from_bits(p[1] as u32),
        );
        if !super::valid(s.position) {
            return stop(s, UNCERTAIN, 11);
        }
        s.samples = s.samples.saturating_add(1);
        self.last = Instant::now();
        if let Some(when) = self.deletion {
            return when.elapsed() > Duration::from_secs(4) && stop(s, UNCERTAIN, 12);
        }
        let actor = player(ctx);
        if actor.is_none_or(|p| p.distance(s.position) > 30.) {
            self.cancel = true
        }
        if self.cancel {
            let mut handle = Cell(h);
            invoke(ctx, Op::Remove, &[(&raw mut handle) as u64]);
            self.deletion = Some(Instant::now());
            s.stage = REMOVING;
            s.verified = 0;
            return false;
        }
        if self.write {
            if self.q.op == TRANSFORM {
                let Some(point) =
                    ground(ctx, self.q.point).filter(|p| actor.is_some_and(|a| nearby(a, *p)))
                else {
                    self.cancel = true;
                    s.reason = 13;
                    return false;
                };
                self.q.point = point;
                invoke(
                    ctx,
                    Op::Move,
                    &[h[0], h[1], xy(point), point.z.to_bits() as u64, 0, 0, 0, 0],
                );
            }
            invoke(
                ctx,
                Op::Rotate,
                &[h[0], h[1], self.q.heading.to_radians().to_bits() as u64],
            );
            invoke(ctx, Op::Freeze, &[h[0], h[1], self.q.freeze as u64]);
            self.submitted = Instant::now();
            self.write = false;
            s.stage = UPDATING;
            return false;
        }
        s.heading = f32::from_bits(invoke(ctx, Op::Heading, &h)[0] as u32)
            .to_degrees()
            .rem_euclid(360.);
        s.frozen = invoke(ctx, Op::Frozen, &h)[0] as u32;
        if !s.heading.is_finite() {
            return stop(s, UNCERTAIN, 14);
        }
        if s.stage != PRESENT {
            if matches_pose(self.q, s) {
                s.stage = PRESENT;
                s.verified = 1;
                s.changes += 1
            } else if self.submitted.elapsed() > Duration::from_secs(3) {
                s.reason = 15;
                self.cancel = true
            }
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_pauses_keep_cleanup_bound_to_the_original_owner() {
        let age = Duration::from_secs(100);
        assert_eq!(lease(age, false, REQUEST), Lease::Discard);
        for stage in [PRESENT, CREATING, UPDATING, REMOVING] {
            assert_eq!(lease(age, true, stage), Lease::Cleanup);
        }
        assert_eq!(lease(age, true, UNCERTAIN), Lease::Quarantine);
        assert_eq!(lease(Duration::from_secs(1), true, PRESENT), Lease::Active);
    }
    #[test]
    fn unresolved_models_cannot_reach_creation() {
        assert!(available(STOCK));
        assert!(!available(0x340650a609eb6958));
        assert!(!available(0xabcdef));
    }
    #[test]
    fn require_pose_and_frozen_readback() {
        let q = Request {
            heading: 359.,
            freeze: 1,
            point: Vec3::new(10., 10., 10.),
            ..Default::default()
        };
        let mut s = Snapshot {
            heading: 1.,
            position: q.point,
            ..Default::default()
        };
        assert!(!matches_pose(q, &s));
        s.frozen = 1;
        assert!(matches_pose(q, &s));
        s.heading = 45.;
        assert!(!matches_pose(q, &s));
        s.heading = 359.;
        s.position.x += 0.3;
        assert!(!matches_pose(q, &s));
    }
    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn object_handlers() {
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let db = Natives::scan_pe_file(&file);
        for &(h, rva) in NATIVES {
            assert_eq!(db.find(h), Some(rva as u32), "{h:X}")
        }
    }
}
