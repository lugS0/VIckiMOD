//! Read-only surface samples for the managed Playground scene.
//! The render thread never calls into the game or waits for a terrain query.
use super::{CachedBridgeAddrs, call_native, native_rva};
use crate::{economy::managed_playground, host};
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::math::Vec3;

const HASH: u64 = 0x9CE61954D5D63565;
const RVA: usize = 0x03E85910;
const WINDOW: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Query {
    id: u64,
    revision: u64,
    at: Instant,
    points: [Vec3; 2],
    normals: [Vec3; 2],
    count: usize,
    state: u32,
}
static JOB: Mutex<Option<Query>> = Mutex::new(None);
static PENDING: AtomicBool = AtomicBool::new(false);

/// Request a local surface sample or poll a ticket in the same world.
/// 0 unavailable, 1 pending, 2 all points resolved, 3 no suitable surface.
///
/// # Safety
/// Both buffers must cover count writable, disjoint Vec3 values. The caller
/// initializes points at request time. No caller pointer is retained.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_playground_ground_v1(
    request: bool,
    id: u64,
    points: *mut Vec3,
    normals: *mut Vec3,
    count: u32,
) -> u32 {
    if id == 0
        || !(1..=2).contains(&count)
        || points.is_null()
        || normals.is_null()
        || !points.is_aligned()
        || !normals.is_aligned()
        || !managed_playground()
    {
        return 0;
    }
    let count = count as usize;
    let mut slot = JOB.lock();
    let revision = host::economy_revision();
    if !request {
        let Some(q) = slot.as_ref().filter(|q| {
            q.id == id && q.revision == revision && q.count == count && q.at.elapsed() < WINDOW
        }) else {
            return 0;
        };
        if q.state == 2 {
            // SAFETY: caller provided room for both arrays. Only complete batches are published.
            unsafe {
                points.copy_from_nonoverlapping(q.points.as_ptr(), count);
                normals.copy_from_nonoverlapping(q.normals.as_ptr(), count);
            }
        }
        return q.state;
    }
    if slot.is_some_and(|q| q.id >= id || (q.state == 1 && q.at.elapsed() < WINDOW)) {
        return 0;
    }
    let mut q = Query {
        id,
        revision,
        count,
        at: Instant::now(),
        points: [Vec3::ZERO; 2],
        normals: [Vec3::ZERO; 2],
        state: 1,
    };
    // SAFETY: count is checked and the request owns both spans for this call.
    unsafe {
        q.points
            .as_mut_ptr()
            .copy_from_nonoverlapping(points, count);
    }
    *slot = Some(q);
    PENDING.store(true, Ordering::Release);
    1
}

fn local(origin: Vec3, p: Vec3) -> bool {
    p.x.abs() <= 15000.
        && p.y.abs() <= 15000.
        && (-200.0..=2000.).contains(&p.z)
        && p.distance(origin) <= 8.
        && (origin.z - p.z).abs() <= 1.5
}

fn surface(p: Vec3, z: f32, n: Vec3) -> bool {
    // Avoid snapping to roofs, distant levels or walls on another floor.
    (z - p.z).abs() <= 1.25 && (0.95..=1.05).contains(&n.length()) && n.z >= 0.90
}

#[repr(C, align(16))]
struct Aligned([f32; 4]);

fn resolve(q: &mut Query, origin: Vec3, addrs: &CachedBridgeAddrs) -> bool {
    if q.at.elapsed() >= WINDOW
        || q.revision != host::economy_revision()
        || !managed_playground()
        || !q.points[..q.count].iter().all(|&p| local(origin, p))
        || RVA >= addrs.image_size
        || native_rva(HASH) != Some(RVA as u32)
    {
        return false;
    }
    for i in 0..q.count {
        let p = q.points[i];
        let xy = u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32);
        let mut height = Aligned([f32::NAN; 4]);
        let mut normal = Aligned([f32::NAN; 4]);
        // SAFETY: verified v1.0.2.1 handler on the game thread. Two packed
        // input cells followed by two distinct, aligned output buffers.
        let hit = unsafe {
            call_native(
                addrs.base + RVA,
                &[
                    xy,
                    u64::from((p.z + 1.5).to_bits()),
                    (&raw mut height) as u64,
                    (&raw mut normal) as u64,
                ],
            )[0]
        };
        let [x, y, z, _] = normal.0;
        let n = Vec3::new(x, y, z);
        if hit != 1 || !surface(p, height.0[0], n) {
            return false;
        }
        q.points[i].z = height.0[0];
        q.normals[i] = n.scale(1. / n.length());
    }
    true
}

pub(super) fn sample(addrs: &CachedBridgeAddrs, player: Option<Vec3>, vehicle: bool) {
    if !PENDING.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(mut q) = *JOB.lock() else { return };
    q.state = if !vehicle && player.is_some_and(|p| resolve(&mut q, p, addrs)) {
        2
    } else {
        3
    };
    let mut slot = JOB.lock();
    if slot.is_some_and(|old| old.id == q.id) {
        *slot = Some(q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ground_is_bounded_finite_and_near_the_player() {
        let p = Vec3::new(10., 24., 3.);
        assert!(local(p, Vec3::new(10., 28., 2.05)));
        assert!(!local(p, Vec3::new(10., 34., 2.05)));
        assert!(!local(p, Vec3::new(10., 24., 5.)));
        let up = Vec3::new(0., 0., 1.);
        assert!(surface(p, 2.9, up));
        assert!(!surface(p, 7., up));
        assert!(!surface(p, 3., Vec3::new(0.8, 0., 0.6)));
        assert!(!surface(p, 3., Vec3::new(0., 0., f32::INFINITY)));
        assert!(!surface(p, f32::NAN, up));
        assert_eq!(align_of::<Aligned>(), 16);
    }
    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_ground_handler() {
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        assert_eq!(
            crate::natives::Natives::scan_pe_file(&file).find(HASH),
            Some(RVA as u32)
        );
    }
}
