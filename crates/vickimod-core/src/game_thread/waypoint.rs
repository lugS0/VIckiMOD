//! Validation-only movement and native waypoint requests. The caller owns
//! landing verification. No native address, pointer or handle crosses the ABI.
use super::{CachedBridgeAddrs, call_native, native_rva};
use crate::{economy::managed_playground, host, title_v1021};
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::{abi::PlayerKinematics, math::Vec3};

const ACTIVE: (u64, usize) = (0x3954A11BDFD4E440, 0x44c0de0);
const COORDS: (u64, usize) = (0x3C0878C4D64CF2F8, 0x44be440);
const SET: (u64, usize) = (0x43D5F41AED047FF0, 0x44c3730);
const WINDOW: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Read,
    Set(Vec3),
    Verify(Vec3),
    Teleport(Vec3),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Pending(Action),
    Confirmed(Vec3),
    Dispatched,
    Inactive,
    Failed,
}

#[derive(Clone, Copy)]
struct Job {
    id: u64,
    at: Instant,
    revision: u64,
    actor: u8,
    state: State,
}
impl Job {
    fn accepts(self, next: u64, now: Instant) -> bool {
        next > self.id
            && (!matches!(self.state, State::Pending(_)) || now.duration_since(self.at) >= WINDOW)
    }
    fn current(self, actor: u8) -> bool {
        self.actor == actor && self.revision == host::economy_revision()
    }
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);
static PENDING: AtomicBool = AtomicBool::new(false);

fn valid(p: Vec3) -> bool {
    p != Vec3::ZERO
        && p.x.abs() <= 15000.
        && p.y.abs() <= 15000.
        && (-200.0..=2000.0).contains(&p.z)
}

fn actor() -> Option<u8> {
    host::with_host(|h| h.economy_subject().map(|(who, _)| who as u8))
}

/// 0 polls, 1 reads, 2 places a waypoint and 3 queues a single player move.
/// Results: 0 refused/expired, 1 pending, 2 verified map point, 3 inactive,
/// 4 failed/mismatched, 5 dispatched. A queued move is never a claim of arrival.
///
/// # Safety
/// `point` must refer to a writable Vec3, initialized for ops 2 and 3.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_playground_waypoint_v1(
    op: u32,
    id: u64,
    point: *mut Vec3,
) -> u32 {
    if point.is_null() || op > 3 || id == 0 || !managed_playground() {
        return 0;
    }
    let Some(actor) = actor() else { return 0 };
    let now = Instant::now();
    let mut job = JOB.lock();
    if op == 0 {
        let Some(j) =
            job.filter(|j| j.id == id && j.current(actor) && now.duration_since(j.at) < WINDOW * 2)
        else {
            return 0;
        };
        return match j.state {
            State::Pending(_) if now.duration_since(j.at) < WINDOW => 1,
            State::Confirmed(p) => {
                unsafe { point.write(p) };
                2
            }
            State::Inactive => 3,
            State::Dispatched => 5,
            _ => 4,
        };
    }
    if job.is_some_and(|j| !j.accepts(id, now)) {
        return 0;
    }
    let action = if op == 1 {
        Action::Read
    } else {
        let p = unsafe { point.read() };
        if !valid(p) {
            return 0;
        }
        if op == 2 {
            Action::Set(p)
        } else {
            Action::Teleport(p)
        }
    };
    *job = Some(Job {
        id,
        at: now,
        actor,
        revision: host::economy_revision(),
        state: State::Pending(action),
    });
    PENDING.store(true, Ordering::Release);
    1
}

fn map_action(a: Action, mut call: impl FnMut(usize, &[u64]) -> [u64; 4]) -> State {
    if let Action::Set(p) = a {
        // HUD takes three separate f32 cells and a flag. MAP returns a packed vector.
        call(
            SET.1,
            &[
                p.x.to_bits() as u64,
                p.y.to_bits() as u64,
                p.z.to_bits() as u64,
                0,
            ],
        );
        return State::Pending(Action::Verify(p));
    }
    let retry = matches!(a, Action::Verify(_));
    if call(ACTIVE.1, &[])[0] == 0 {
        return if retry {
            State::Pending(a)
        } else {
            State::Inactive
        };
    }
    let raw = call(COORDS.1, &[]);
    let p = Vec3::new(
        f32::from_bits(raw[0] as u32),
        f32::from_bits((raw[0] >> 32) as u32),
        f32::from_bits(raw[1] as u32),
    );
    if !valid(p) {
        return State::Failed;
    }
    // The map may resolve its own elevation. Verify horizontal placement
    // within two metres and always report the native elevation to the client.
    if let Action::Verify(target) = a
        && p.dist_sq_2d(target) > 4.0
    {
        // The player map may still contain the old pin. Only repeat the read.
        return State::Pending(a);
    }
    State::Confirmed(p)
}

fn run(j: Job, a: Action, addrs: &CachedBridgeAddrs, ped: [u64; 2]) -> State {
    let mut kin = PlayerKinematics::default();
    if ped[0] == 0
        || !unsafe { host::api_get_player_kinematics(&mut kin) }
        || !j.current(kin.active_actor)
        || kin.inside_interior_collision
        || !(0.0..=1.0).contains(&kin.vel.length())
        || super::live_wanted_level() != 0
        || crate::dev_overlay::menu_open()
        || title_v1021::read_clock_snapshot_fast(addrs.base, addrs.image_size)
            .is_none_or(|c| c.on_mission || c.clock_paused)
        || !managed_playground()
        || actor() != Some(j.actor)
        || j.at.elapsed() >= WINDOW
    {
        return State::Failed;
    }
    if let Action::Teleport(p) = a {
        let Some(handler) = addrs.set_coords_fn else {
            return State::Failed;
        };
        let xy = u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32);
        unsafe {
            call_native(
                handler,
                &[ped[0], ped[1], xy, u64::from(p.z.to_bits()), 0, 0, 0, 1, 0],
            )
        };
        return State::Dispatched; // Landing is observed separately, never a verified map result.
    }
    if [ACTIVE, COORDS, SET]
        .iter()
        .any(|&(hash, rva)| rva >= addrs.image_size || native_rva(hash) != Some(rva as u32))
    {
        return State::Failed;
    }
    map_action(a, |offset, args| unsafe {
        call_native(addrs.base + offset, args)
    })
}

// Called just after the game thread refreshed the ped, protagonist and vehicle.
pub(super) fn sample(addrs: &CachedBridgeAddrs, ped: [u64; 2], in_vehicle: bool) {
    if !PENDING.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(j) = *JOB.lock() else { return };
    let State::Pending(a) = j.state else { return };
    let result = if in_vehicle || j.at.elapsed() >= WINDOW {
        State::Failed
    } else {
        host::with_economy_permit(j.revision, || run(j, a, addrs, ped)).unwrap_or(State::Failed)
    };
    if let Some(active) = JOB.lock().as_mut().filter(|q| q.id == j.id) {
        active.state = result;
        if matches!(result, State::Pending(_)) {
            PENDING.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_moves_and_fresh_ids() {
        let now = Instant::now();
        let job = Job {
            id: 7,
            at: now,
            revision: 1,
            actor: 0,
            state: State::Pending(Action::Read),
        };
        assert!(!job.accepts(8, now));
        assert!(!job.accepts(7, now + WINDOW));
        assert!(job.accepts(8, now + WINDOW));
        assert!(
            Job {
                state: State::Inactive,
                ..job
            }
            .accepts(8, now)
        );
        assert!(valid(Vec3::new(-15000., 15000., -200.)));
        for v in [f32::NAN, f32::INFINITY, 15001., -15001.] {
            assert!(!valid(Vec3::new(v, 0., 0.)));
            assert!(!valid(Vec3::new(0., v, 0.)));
            assert!(!valid(Vec3::new(0., 0., v)));
        }
        assert!(!valid(Vec3::new(1., 2., 2001.)));
        assert!(!valid(Vec3::new(1., 2., -201.)));
    }

    #[test]
    fn set_once_then_verify_active_and_matching_packed_readback() {
        let p = Vec3::new(12.5, -4., 3.);
        let [x, y, z] = [p.x, p.y, p.z].map(|v| u64::from(v.to_bits()));
        let mut calls = 0;
        let queued = map_action(Action::Set(p), |handler, args| {
            assert_eq!(handler, SET.1);
            assert_eq!(args, &[x, y, z, 0]);
            calls += 1;
            [0; 4]
        });
        assert_eq!(calls, 1);
        let verify = Action::Verify(p);
        assert_eq!(queued, State::Pending(verify));
        for (a, expect) in [(Action::Read, State::Inactive), (verify, queued)] {
            assert_eq!(
                map_action(a, |h, _| {
                    assert_eq!(h, ACTIVE.1);
                    [0; 4]
                }),
                expect
            );
        }
        let read = |raw| {
            map_action(verify, |handler, args| {
                assert!(args.is_empty());
                match handler {
                    h if h == ACTIVE.1 => [1, 0, 0, 0],
                    h if h == COORDS.1 => raw,
                    _ => panic!("unexpected write"),
                }
            })
        };
        assert_eq!(read([0; 4]), State::Failed);
        assert_eq!(read([x, z, 0, 0]), queued);
        assert_eq!(read([u64::MAX; 4]), State::Failed);
        assert_eq!(read([x | (y << 32), z, 0, 0]), State::Confirmed(p));
    }

    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_waypoint_handlers() {
        let file = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = crate::natives::Natives::scan_pe_file(&file);
        for (hash, rva) in [ACTIVE, COORDS, SET] {
            assert_eq!(natives.find(hash), Some(rva as u32));
        }
    }
}
