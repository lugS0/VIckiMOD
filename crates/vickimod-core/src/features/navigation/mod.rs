//! Guarded slot-0 waypoint bridge. Slot 2 is borrowed only when idle.
//! See docs/feature-notices.txt for x3GPS research provenance.
mod icons;
use super::{EPOCH, GPS, GPS_ACTIVE, Game, Handlers, Sites, matches};
use crate::{
    memory::{DetourManager, DetourSpec, peek_val},
    script_context::{self, Context, Owner},
    title_v1021::*,
};
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::{features::*, hash::joaat_ci, math::Vec3};

const START: usize = 0x2a780b0;
const INNER: usize = 0x2a780e0;
const MANAGER: usize = 0x7457d40;
const MANAGER_PTR: usize = 0x7bc7e88;
const ACTIVE: usize = 0x44c0de0;
const HAS: usize = 0x3c0d490;
const PENDING: usize = 0x3c0ee30;
const LENGTH: usize = 0x3c0c4b0;
const COUNT: usize = 0x3c0c0f0;
const POINT: usize = 0x3c0c090;
const STOP: usize = 0x3c17590;
const COORDS: usize = 0x44be560;
const MOVE: usize = 0x44c28c0;
const CREATE: usize = 0x44bbfe0;
const REMOVE: usize = 0x44c2080;
const EXISTS: usize = 0x44bdb20;
const SCALE: usize = 0x44bce30;
const MODIFY: usize = 0x44bc2f0;
const TRIAL: u64 = 2;
// VIckiMOD uses the inner request function. A public request on slot 2 therefore
// belongs to the game. Never stop it as part of trial completion or cleanup.
static TRIAL_OWNED: AtomicBool = AtomicBool::new(false);
pub(super) const HANDLERS: Handlers = &[
    (0x3954A11BDFD4E440, ACTIVE),
    (0xA62271C0366ECBA9, HAS),
    (0x985F76BAEAD4B959, PENDING),
    (0x8831E3130CC3E2F3, LENGTH),
    (0x5A9D873E78161EBA, COUNT),
    (0xD60E129B40A3CD50, POINT),
    (0xFD65655FBAC675BE, STOP),
    (0x684259FCDFE3CE68, COORDS),
    (0x1DC2B631B0098B0A, MOVE),
    (0x09692FFDAAB262AC, CREATE),
    (0xB8555AB50D3C3625, REMOVE),
    (0xBF7F4C4E327D05E8, EXISTS),
    (0x84D05DA82C78BBE9, SCALE),
    (0x40E921D099D2C9B5, MODIFY),
];
pub(super) const SITES: Sites = &[
    (START, &[0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd6]),
    (INNER, &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54]),
    (
        RVA_LOCK_MUTEX,
        &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53],
    ),
    (
        RVA_UNLOCK_MUTEX,
        &[0x48, 0x8b, 1, 0xff, 0x49, 0x10, 0x75, 0x2a],
    ),
    (0x39f9786, &[0x48, 0x8d, 0x0d, 0x63, 0x70, 0x76, 0x05]),
    (0x39f9e78, &[0x48, 0x8d, 0x0d, 0x71, 0x69, 0x76, 0x05]),
    (0x39f4792, &[0x48, 0x8d, 0x0d, 0x57, 0xc0, 0x76, 0x05]),
    (0x39f4630, &[0x48, 0x8d, 0x0d, 0xb9, 0xc1, 0x76, 0x05]),
];
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static DRIVING: AtomicBool = AtomicBool::new(false);
static LINE: Mutex<Option<Box<RouteLine>>> = Mutex::new(None);
pub(super) extern "system" fn route_line(out: &mut RouteLine) -> bool {
    out.count = 0;
    let g = LINE.lock();
    let Some(line) = g.as_ref() else { return false };
    out.player = line.player;
    let n = line.count as usize;
    out.points[..n].copy_from_slice(&line.points[..n]);
    out.count = n as u32;
    n > 1
}
pub(super) fn install(base: usize, d: &mut DetourManager) -> Result<(), String> {
    if !matches(base, SITES, HANDLERS) {
        return Err("unsupported or occupied navigation site".into());
    }
    d.install_all_atomic(&[DetourSpec {
        name: "player_waypoint",
        target: base + START,
        entry: SITES[0].1,
        rip_relative: &[],
        hook: route as *const () as usize,
        original: &ORIGINAL,
    }])?;
    Ok(())
}
type Request = [u8; 88];
type Destination = [u8; 24];
#[derive(Clone, Copy)]
struct Pin {
    request: Request,
    destination: Destination,
    handle: u32,
    epoch: u64,
    id: u64,
}
#[derive(Default)]
struct Capture {
    pin: Option<Pin>,
    serial: u64,
    redirect: u32,
    allow_highway: bool,
}
static CAPTURE: Mutex<Capture> = Mutex::new(Capture {
    pin: None,
    serial: 0,
    redirect: 0,
    allow_highway: false,
});
type Start = unsafe extern "system" fn(usize, *mut Request);
fn rules(req: &mut Request, r: RouteRules, allow_highway: bool) {
    req[0x18] = (req[0x18] & !6) | if r.wrong_way { 0 } else { 2 } | if r.shortest { 4 } else { 0 };
    if r.avoid_highways && !allow_highway {
        req[0x24] &= !1
    }
}
fn handle(d: &Destination) -> u32 {
    u32::from_le_bytes(d[16..20].try_into().unwrap())
}
fn capture(
    c: &mut Capture,
    q: &mut Request,
    d: &mut Destination,
    settings: RouteRules,
    epoch: u64,
) {
    let h = handle(d);
    if q[0] != 0 || d[8] != 4 || h == 0 {
        return;
    }
    let same = c
        .pin
        .filter(|p| p.epoch == epoch && (h == p.handle || h == c.redirect));
    if let Some(old) = same {
        q[0x24] = (q[0x24] & !1) | (old.request[0x24] & 1);
        if c.redirect != 0 {
            d[16..20].copy_from_slice(&c.redirect.to_le_bytes());
        }
    } else {
        c.serial = c.serial.wrapping_add(1);
        c.redirect = 0;
        c.allow_highway = false;
        let mut request = *q;
        request[72..80].fill(0); // never retain the game's temporary destination pointer
        c.pin = Some(Pin {
            request,
            destination: *d,
            handle: h,
            epoch,
            id: c.serial,
        });
    }
    rules(q, settings, c.allow_highway);
}
unsafe extern "system" fn route(manager: usize, request: *mut Request) {
    let original = ORIGINAL.load(Ordering::Acquire);
    if original == 0 {
        return;
    }
    let (base, _) = crate::host::fast_title_image();
    if manager == base + MANAGER && !request.is_null() && unsafe { (*request)[0] } == TRIAL as u8 {
        TRIAL_OWNED.store(false, Ordering::Release);
    }
    if ENABLED.load(Ordering::Acquire)
        && manager == base + MANAGER
        && let Some(n) = GPS.get()
        && !request.is_null()
        && unsafe { (*request)[0] } == 0
        && peek_val::<u8>(base + RVA_ON_MISSION) == Some(0)
    {
        // v1.0.2.1 StartRoute borrows a mutable request and consumes its destination.
        let ptr = unsafe {
            request
                .cast::<u8>()
                .add(72)
                .cast::<*mut Destination>()
                .read_unaligned()
        };
        if !ptr.is_null() {
            let mut c = CAPTURE.lock();
            capture(
                &mut c,
                unsafe { &mut *request },
                unsafe { &mut *ptr },
                n.rules,
                EPOCH.load(Ordering::Acquire),
            );
        }
    }
    let run: Start = unsafe { std::mem::transmute(original) };
    unsafe { run(manager, request) }
}
fn sane(p: Vec3) -> bool {
    p.x.abs() < 100000. && p.y.abs() < 100000. && p.z.abs() < 10000.
}
fn args(p: Vec3) -> [u64; 2] {
    [
        p.x.to_bits() as u64 | ((p.y.to_bits() as u64) << 32),
        p.z.to_bits() as u64,
    ]
}
fn unpack(v: [u64; 4]) -> Vec3 {
    Vec3::new(
        f32::from_bits(v[0] as u32),
        f32::from_bits((v[0] >> 32) as u32),
        f32::from_bits(v[1] as u32),
    )
}
impl Game {
    fn ready(&self, slot: u64) -> bool {
        self.word(HAS, &[slot]) != 0 && self.word(PENDING, &[slot]) == 0
    }
    fn result(&self, slot: u64) -> Option<RouteResult> {
        let n = self.word(COUNT, &[slot]);
        if !(1..=2559).contains(&n) {
            return None;
        }
        let length = f32::from_bits(self.word(LENGTH, &[slot]));
        let mut i = n - 1;
        #[repr(align(16))]
        struct Position([f32; 4]);
        let mut v = Position([0.; 4]);
        if self.word(POINT, &[slot, (&raw mut i) as u64, v.0.as_mut_ptr() as u64]) == 0 {
            return None;
        }
        let end = Vec3::new(v.0[0], v.0[1], v.0[2]);
        (sane(end) && length > 0. && length.is_finite()).then_some(RouteResult { length, end })
    }
    fn ask(&self, pin: Pin, slot: u8, blip: u32, n: &Navigation, allow: bool) {
        let mut q = pin.request;
        let mut d = pin.destination;
        q[0] = slot;
        if slot != 0 {
            q[1] = 0;
            q[2] = 0;
        }
        rules(&mut q, n.rules, allow);
        d[16..20].copy_from_slice(&blip.to_le_bytes());
        q[72..80].copy_from_slice(&(d.as_mut_ptr() as usize).to_le_bytes());
        // Use the non-owning inner routine under the game's native lock. The
        // public wrapper releases heap destinations and cannot accept our copy.
        unsafe {
            let lock: unsafe extern "system" fn(usize) =
                std::mem::transmute(self.0 + RVA_LOCK_MUTEX);
            let unlock: unsafe extern "system" fn(usize) =
                std::mem::transmute(self.0 + RVA_UNLOCK_MUTEX);
            let start: Start = std::mem::transmute(self.0 + INNER);
            lock(self.0 + RVA_SCRIPT_MUTEX);
            start(self.0 + MANAGER, &mut q);
            unlock(self.0 + RVA_SCRIPT_MUTEX);
        }
    }
    fn line(&self, out: &mut RouteLine) -> bool {
        out.count = 0;
        let ptr = self.0 + MANAGER + 0x30;
        let Some(slot) = peek_val::<usize>(ptr).filter(|p| *p > 65536 && *p < 0x800000000000)
        else {
            return false;
        };
        let Some(count) = peek_val::<u32>(slot + 16).filter(|n| (2..=2559).contains(n)) else {
            return false;
        };
        let n = (count as usize).min(POINTS);
        let Some(bytes) = crate::memory::peek_bytes(slot + 160, n * 16) else {
            return false;
        };
        for (v, b) in out.points.iter_mut().zip(bytes.as_chunks::<16>().0) {
            let f = |i| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            *v = Vec3::new(f(0), f(4), f(8));
            if !sane(*v) {
                return false;
            }
        }
        if peek_val::<usize>(ptr) != Some(slot) || peek_val::<u32>(slot + 16) != Some(count) {
            return false;
        }
        out.count = n as u32;
        true
    }
}

#[derive(Default)]
struct Job {
    epoch: u64,
    player: Vec3,
    waypoint: Option<Vec3>,
    owner: Option<Owner>,
    serial: u64,
    helper: u32,
    trial: Trial,
    started: Option<Instant>,
    finished: bool,
    asked: Option<Instant>,
    icons: icons::Trail,
}
impl Job {
    fn cleanup(&mut self, g: &Game) {
        if self.started.take().is_some() && TRIAL_OWNED.swap(false, Ordering::AcqRel) {
            g.native(STOP, &[TRIAL]);
        }
        if self.helper != 0 && g.word(EXISTS, &[self.helper as u64]) != 0 {
            g.native(REMOVE, &[(&raw mut self.helper) as u64]);
        }
        self.icons.clear(g.0);
        *self = Self {
            epoch: self.epoch,
            player: self.player,
            ..Default::default()
        };
        *LINE.lock() = None;
    }
    fn update(&mut self, g: &Game, n: &Navigation, pin: Pin, allow: bool) {
        if self.finished {
            return;
        }
        let mut trial = self.trial;
        if let Some(start) = self.started {
            if !TRIAL_OWNED.load(Ordering::Acquire) {
                self.started = None;
                self.finished = true;
                if self.helper != 0 {
                    g.native(REMOVE, &[(&raw mut self.helper) as u64]);
                    self.helper = 0;
                }
                return;
            }
            let ready = g.ready(TRIAL);
            if !ready && start.elapsed() < Duration::from_millis(2500) {
                return;
            }
            trial.result = if ready {
                g.result(TRIAL).unwrap_or_default()
            } else {
                RouteResult::default()
            };
            trial.completed += 1;
            if !TRIAL_OWNED.swap(false, Ordering::AcqRel) {
                return;
            }
            self.started = None;
            g.native(STOP, &[TRIAL]);
        } else {
            if !g.ready(0) {
                if n.rules.avoid_highways
                    && !allow
                    && self
                        .asked
                        .is_some_and(|t| t.elapsed() > Duration::from_millis(1500))
                    && g.word(PENDING, &[0]) == 0
                    && g.word(HAS, &[0]) == 0
                {
                    {
                        let mut c = CAPTURE.lock();
                        if c.pin.is_none_or(|p| p.id != pin.id) {
                            return;
                        }
                        c.allow_highway = true;
                    }
                    g.ask(pin, 0, pin.handle, n, true);
                }
                return;
            }
            self.finished = true;
            if g.word(HAS, &[TRIAL]) != 0 || g.word(PENDING, &[TRIAL]) != 0 {
                return;
            }
            let Some(baseline) = g.result(0) else { return };
            let pos = unpack(g.native(COORDS, &[pin.handle as u64]));
            if !sane(pos) {
                return;
            }
            trial = Trial {
                generation: pin.id,
                pin: pos,
                baseline,
                ..Default::default()
            };
        }
        let plan = (n.plan)(trial);
        self.finished = true;
        if (!plan.probe && !plan.accept)
            || !sane(plan.point)
            || trial.pin.distance(plan.point) > 30.
            || trial.completed > 16
        {
            if self.helper != 0 {
                g.native(REMOVE, &[(&raw mut self.helper) as u64]);
                self.helper = 0;
            }
            return;
        }
        let [xy, z] = args(plan.point);
        if self.helper == 0 {
            self.helper = g.word(CREATE, &[0x1857a152, xy, z]);
            if self.helper == 0 {
                return;
            }
            g.native(
                MODIFY,
                &[self.helper as u64, joaat_ci("blip_modifier_hidden") as u64],
            );
            g.native(SCALE, &[self.helper as u64, 0]);
        } else {
            g.native(MOVE, &[self.helper as u64, xy, z]);
        }
        {
            let mut c = CAPTURE.lock();
            if c.pin.is_none_or(|p| p.id != pin.id) {
                return;
            }
            if plan.accept {
                c.redirect = self.helper;
            }
        }
        if plan.accept {
            g.ask(pin, 0, self.helper, n, allow);
        } else {
            trial.candidate = plan.point;
            self.trial = trial;
            self.finished = false;
            self.started = Some(Instant::now());
            TRIAL_OWNED.store(true, Ordering::Release);
            g.ask(pin, TRIAL as u8, self.helper, n, allow);
        }
    }
}
static JOB: Mutex<Option<Job>> = Mutex::new(None);
fn tick(ctx: &Context, _: usize) {
    let Some(n) = GPS.get() else { return };
    let g = Game(ctx.base);
    let Some(mut state) = JOB.try_lock() else {
        return;
    };
    let job = state.get_or_insert_with(Job::default);
    if job.epoch != EPOCH.load(Ordering::Acquire) {
        return;
    }
    let (pin, allow) = {
        let c = CAPTURE.lock();
        (c.pin, c.allow_highway)
    };
    let running = ENABLED.load(Ordering::Acquire) && g.word(ACTIVE, &[]) != 0;
    let current = pin.filter(|p| {
        running
            && p.epoch == EPOCH.load(Ordering::Acquire)
            && g.word(EXISTS, &[p.handle as u64]) != 0
    });
    if peek_val::<usize>(ctx.base + MANAGER_PTR) != Some(ctx.base + MANAGER) {
        return;
    }
    if job.owner.is_some_and(|o| o != ctx.owner) {
        return;
    }
    let Some(pin) = current else {
        if job.serial != 0 {
            job.cleanup(&g);
        }
        let mut c = CAPTURE.lock();
        if c.pin.map(|p| p.id) == pin.map(|p| p.id) {
            c.pin = None;
            c.redirect = 0;
        }
        return;
    };
    let position = unpack(g.native(COORDS, &[pin.handle as u64]));
    if !sane(position) {
        return;
    }
    if job.serial != pin.id {
        if job.serial != 0 {
            job.cleanup(&g)
        }
        job.waypoint = Some(position);
        job.serial = pin.id;
        job.asked = Some(Instant::now());
        job.owner = Some(ctx.owner);
        return;
    }
    if job.waypoint.is_some_and(|old| old.distance(position) > 2.) {
        // A moved map pin can keep its handle. Forget any previous winning side.
        {
            let mut c = CAPTURE.lock();
            if c.pin.is_none_or(|p| p.id != pin.id) {
                return;
            }
            c.redirect = 0;
            c.allow_highway = false;
            c.serial = c.serial.wrapping_add(1);
            c.pin = Some(Pin {
                id: c.serial,
                ..pin
            });
        }
        job.cleanup(&g);
        g.ask(pin, 0, pin.handle, n, false);
        return;
    }
    if job.helper != 0 && g.word(EXISTS, &[job.helper as u64]) == 0 {
        CAPTURE.lock().redirect = 0;
        job.cleanup(&g);
        return;
    }
    job.update(&g, n, pin, allow);
    let mut arrows = [Arrow::default(); ARROWS];
    let mut line = RouteLine {
        player: job.player,
        ..Default::default()
    };
    let count = if g.ready(0) && g.line(&mut line) && DRIVING.load(Ordering::Acquire) {
        (n.guidance)(&line, &mut arrows) as usize
    } else {
        0
    };
    **LINE.lock().get_or_insert_with(Box::default) = line;
    job.icons.render(ctx.base, &arrows[..count.min(ARROWS)]);
}
pub(super) fn sample(base: usize, active: bool, paused: bool, driving: bool, pos: Vec3) {
    if !GPS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    ENABLED.store(active, Ordering::Release);
    DRIVING.store(driving, Ordering::Release);
    if let Some(n) = GPS.get() {
        zoom(
            base,
            if !active {
                100
            } else if driving {
                n.rules.zoom_vehicle
            } else {
                n.rules.zoom_foot
            },
        );
    }
    // A script callback may be waiting for the native lock on this thread.
    // A missed frame is preferable to blocking the owner of that lock.
    let Some(mut state) = JOB.try_lock() else {
        return;
    };
    let job = state.get_or_insert_with(Job::default);
    let epoch = EPOCH.load(Ordering::Acquire);
    if job.epoch != epoch {
        // Never reuse a previous world’s blip handle or script identity.
        TRIAL_OWNED.store(false, Ordering::Release);
        job.icons.clear(base);
        *job = Job {
            epoch,
            ..Default::default()
        };
        *LINE.lock() = None;
        let mut c = CAPTURE.lock();
        if c.pin.is_some_and(|p| p.epoch != epoch) {
            c.pin = None;
            c.redirect = 0
        }
    }
    job.player = pos;
    if !active || !driving || paused {
        job.icons.clear(base)
    }
    if paused {
        return;
    }
    if job.serial == 0 && CAPTURE.lock().pin.is_none() {
        return;
    }
    script_context::offer(job.owner, 0, tick);
}

fn zoom(base: usize, percent: u32) {
    use windows_sys::Win32::System::{
        Diagnostics::Debug::WriteProcessMemory, Threading::GetCurrentProcess,
    };
    // A radar config can be swapped out and reused later. Only ever write
    // through the currently selected pointer, and never scale our own value.
    static ZOOM: Mutex<Vec<(usize, f32, f32)>> = Mutex::new(Vec::new());
    let mut configs = ZOOM.lock();
    if percent == 100 && configs.is_empty() {
        return;
    }
    let Some(ptr) = peek_val::<usize>(base + 0x74fc260)
        .filter(|p| *p > 65536)
        .and_then(|p| p.checked_add(0x498))
        .and_then(peek_val::<usize>)
    else {
        return;
    };
    let Some(value) = peek_val::<f32>(ptr).filter(|f| (0.01..1000.).contains(f)) else {
        return;
    };
    let index = configs.iter().position(|&(address, _, _)| address == ptr);
    let stock = index
        .map(|i| configs[i])
        .filter(|&(_, _, written)| written == value)
        .map_or(value, |(_, original, _)| original);
    if index.is_none() && configs.len() >= 16 {
        return;
    }
    let next = stock * (percent.clamp(30, 300) as f32 / 100.);
    if next == value {
        return;
    }
    if unsafe {
        WriteProcessMemory(
            GetCurrentProcess(),
            ptr as _,
            (&raw const next).cast(),
            4,
            std::ptr::null_mut(),
        )
    } != 0
    {
        if let Some(i) = index {
            configs.swap_remove(i);
        }
        if percent != 100 {
            configs.push((ptr, stock, next));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_preserve_one_way_and_choose_time() {
        let mut q = [0; 88];
        q[24] = 0x8c;
        q[36] = 0xff;
        rules(&mut q, RouteRules::default(), false);
        assert_eq!(q[24], 0x8a);
        assert_eq!(q[36], 0xff);
    }
    #[test]
    fn restrict_to_waypoint_and_preserve_other_bits() {
        let mut c = Capture::default();
        let mut d = [0; 24];
        d[8] = 4;
        d[16] = 5;
        let mut q = [0; 88];
        q[0] = 1;
        q[24] = 0x82;
        q[36] = 0x85;
        let r = RouteRules {
            wrong_way: true,
            shortest: true,
            avoid_highways: true,
            ..Default::default()
        };
        capture(&mut c, &mut q, &mut d, r, 0);
        assert_eq!(q[24], 0x82);
        assert!(c.pin.is_none());
        q[0] = 0;
        capture(&mut c, &mut q, &mut d, r, 0);
        assert_eq!(q[24], 0x84);
        assert_eq!(q[36], 0x84);
        c.allow_highway = true;
        c.redirect = 42;
        capture(&mut c, &mut q, &mut d, r, 0);
        assert_eq!(q[36], 0x85);
        assert_eq!(handle(&d), 42);
        d[16] = 6;
        capture(&mut c, &mut q, &mut d, r, 0);
        assert_eq!(c.redirect, 0);
    }
}
