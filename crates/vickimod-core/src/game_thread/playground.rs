//! Managed validation only. Keep entity pointers local to the game thread.
use super::*;
use crate::economy::managed_playground;
use std::time::{Duration, Instant};
const PREFIX: u64 = 0x56494d5000000000;
struct Demo {
    tag: u64,
    id: u32,
    model: u64,
    ptr: usize,
    pos: Vec3,
    state: u32,
    sampled: Instant,
    remove: Option<(Instant, u64)>,
    absent_since: Option<Instant>,
}
static DEMO: Mutex<Option<Demo>> = Mutex::new(None);
static FOCUS: Mutex<Option<(Vec3, Instant, Option<Vec3>)>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

fn lookup(a: &CachedBridgeAddrs, id: u32) -> Option<usize> {
    // SAFETY: Same checked entity resolver as vehicle spawn and removal.
    let get: unsafe extern "system" fn(u32) -> usize =
        unsafe { std::mem::transmute(a.veh_from_entity_id_fn?) };
    Some(unsafe { get(id) })
}
fn matches(ptr: usize, id: u32, model: u64) -> bool {
    use crate::memory::peek_val;
    ptr > 0x10000
        && peek_val::<u32>(ptr + ENTITY_ID_AT) == Some(id)
        && peek_val::<usize>(ptr + 0x20)
            .is_some_and(|p| p > 0x10000 && peek_val::<u64>(p + 0x60) == Some(model))
}
pub(super) fn spawned(a: &CachedBridgeAddrs, j: &VehicleSpawnJob, id: u32) {
    if j.tag >> 32 != PREFIX >> 32 || !managed_playground() {
        return;
    }
    let Some(ptr) = lookup(a, id).filter(|p| matches(*p, id, j.model_key)) else {
        return;
    };
    *DEMO.lock() = Some(Demo {
        tag: j.tag,
        id,
        model: j.model_key,
        ptr,
        pos: j.pos,
        state: 1,
        sampled: Instant::now(),
        remove: None,
        absent_since: None,
    });
    ACTIVE.store(true, Ordering::Release);
}

/// Return 1 for a matching spawn, 2 for removal in progress, 3 for
/// verified disappearance. An identity mismatch is never a removal receipt.
/// # Safety
/// out must be writable for one Vec3.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_playground_vehicle_v1(
    tag: u64,
    id: u32,
    remove: bool,
    out: *mut Vec3,
) -> u32 {
    if out.is_null() || !managed_playground() {
        return 0;
    }
    let mut guard = DEMO.lock();
    let Some(d) = guard.as_mut().filter(|d| d.tag == tag && d.id == id) else {
        return 0;
    };
    if d.state != 3 && d.sampled.elapsed() > Duration::from_millis(700) {
        return 0;
    }
    if remove {
        if d.state != 1 || d.remove.is_some() {
            return 0;
        }
        d.remove = Some((Instant::now(), crate::host::economy_revision()));
    }
    unsafe { out.write(d.pos) };
    if d.remove.is_some() { 2 } else { d.state }
}

/// Request projection of a tracked target and read the most recent matching
/// result. Repeated queries keep the probe alive for at most one second each.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_playground_project_v1(point: Vec3) -> Vec3 {
    if !managed_playground() || !vickimod_sdk::loot::nearby::valid(point) {
        return Vec3::ZERO;
    }
    let mut row = FOCUS.lock();
    let v = row
        .as_ref()
        .filter(|(p, t, _)| *p == point && t.elapsed() < Duration::from_secs(1))
        .and_then(|r| r.2);
    *row = Some((point, Instant::now(), v));
    ACTIVE.store(true, Ordering::Release);
    v.unwrap_or_default()
}

fn project(a: &CachedBridgeAddrs, p: Vec3) -> Option<Vec3> {
    let (mut x, mut y) = (-1f32, -1f32);
    let xy = p.x.to_bits() as u64 | ((p.y.to_bits() as u64) << 32);
    // SAFETY: The checked projection handler writes both floats synchronously.
    let ok = unsafe {
        call_native(
            a.project_fn?,
            &[
                xy,
                p.z.to_bits() as u64,
                (&raw mut x) as u64,
                (&raw mut y) as u64,
            ],
        )[0]
    };
    Some(
        if ok == 1 && (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y) {
            Vec3::new(x, y, 1.)
        } else {
            Vec3::new(-1., -1., -1.)
        },
    )
}
pub(super) fn sample(a: &CachedBridgeAddrs, in_vehicle: bool) {
    if !ACTIVE.swap(false, Ordering::AcqRel) {
        return;
    }
    let focus = *FOCUS.lock();
    if let Some((p, t, _)) = focus
        && t.elapsed() < Duration::from_secs(1)
    {
        let result = project(a, p);
        if let Some(row) = FOCUS.lock().as_mut().filter(|r| r.0 == p) {
            row.2 = result;
        }
        ACTIVE.store(true, Ordering::Release);
    }
    let mut guard = DEMO.lock();
    let Some(d) = guard.as_mut().filter(|d| matches!(d.state, 1 | 2)) else {
        return;
    };
    let Some(ptr) = lookup(a, d.id) else { return };
    if ptr == 0 && d.state == 2 {
        // The title can retain a driven car under a different identity.
        // Only report sustained release of the original ID.
        d.sampled = Instant::now();
        if d.absent_since.get_or_insert(d.sampled).elapsed() >= Duration::from_secs(2) {
            d.state = 3;
        } else {
            ACTIVE.store(true, Ordering::Release);
        }
        return;
    }
    d.absent_since = None;
    if ptr != d.ptr || !matches(ptr, d.id, d.model) {
        d.state = 0;
        return;
    }
    ACTIVE.store(true, Ordering::Release);
    if let (Some(e2s), Some(gc)) = (a.entity_to_script_handle_fn, a.get_coords_fn) {
        let mut h = [0u64; 2];
        // SAFETY: Same model and live entity as the recorded spawn.
        unsafe {
            let convert: unsafe extern "system" fn(usize, *mut [u64; 2], u32) =
                std::mem::transmute(e2s);
            convert(ptr, &mut h, 2);
            if h[0] != 0 {
                let v = call_native(gc, &[h[0], h[1], 1]);
                let p = Vec3::new(
                    f32::from_bits(v[0] as u32),
                    f32::from_bits((v[0] >> 32) as u32),
                    f32::from_bits(v[1] as u32),
                );
                if vickimod_sdk::loot::nearby::valid(p) {
                    d.pos = p;
                    d.sampled = Instant::now();
                }
            }
        }
    }
    if let Some((at, revision)) = d.remove.take()
        && !in_vehicle
        && at.elapsed() < Duration::from_secs(1)
        && !crate::dev_overlay::menu_open()
        && live_wanted_level() == 0
        && let Some(del) = a.delete_vehicle_fn
        && managed_playground()
        && crate::title_v1021::read_clock_snapshot_fast(a.base, a.image_size)
            .is_some_and(|c| !c.clock_paused && !c.on_mission)
    {
        crate::host::with_economy_permit(revision, || {
            // SAFETY: Validated spawn identity, no current vehicle, single dispatch.
            let delete: unsafe extern "system" fn(usize, u32) = unsafe { std::mem::transmute(del) };
            d.state = 2;
            unsafe { delete(ptr, 0) };
        });
    }
}
