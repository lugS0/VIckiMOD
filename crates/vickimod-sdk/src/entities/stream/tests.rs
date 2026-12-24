use super::*;
use std::{cell::RefCell, collections::BTreeMap};
const HERE: Vec3 = Vec3::new(1., 1., 1.);
const FAR: Vec3 = Vec3::new(18., 1., 1.);
const STEP: Duration = Duration::from_millis(250);
#[derive(Default)]
struct Fake {
    serial: u64,
    rows: BTreeMap<u64, obj::Snapshot>,
    reject: u64,
    creates: Vec<u64>,
}
thread_local! {static HOST:RefCell<Fake>=RefCell::new(Fake::default())}
extern "system" fn submit(_: u64, key: u64, q: obj::Request) -> u64 {
    HOST.with_borrow_mut(|h| {
        if q.op == obj::CREATE {
            h.creates.push(key);
            if key == h.reject {
                return 0;
            }
            h.serial += 1;
            h.rows.insert(
                key,
                obj::Snapshot {
                    model: q.model,
                    serial: h.serial,
                    stage: obj::PRESENT,
                    verified: 1,
                    position: q.point,
                    heading: q.heading,
                    frozen: q.freeze,
                    ..Default::default()
                },
            );
            return h.serial;
        }
        let Some(s) = h.rows.get_mut(&key) else {
            return 0;
        };
        if !s.live() || s.serial != q.serial {
            return 0;
        }
        if q.op == obj::DELETE {
            s.stage = obj::REMOVED;
            s.verified = 0
        }
        q.serial
    })
}
extern "system" fn read(_: u64, key: u64) -> obj::Snapshot {
    HOST.with_borrow(|h| h.rows.get(&key).copied().unwrap_or_default())
}
static API: obj::Entities = obj::Entities {
    size: size_of::<obj::Entities>() as u32,
    version: 1,
    read,
    submit,
};
fn plan(key: u64) -> Placement {
    Placement {
        key,
        model: obj::STOCK,
        point: Vec3::new(4., 1., 1.),
        heading: 0.,
        frozen: true,
        radius: 4.,
        respawn_ms: Some(4000),
        consumed: false,
        cooldown_ms: 0,
    }
}
fn world(n: u64) -> WorldStream {
    HOST.with_borrow_mut(|h| *h = Fake::default());
    WorldStream::new(17, (1..=n).rev().map(plan)).unwrap()
}
#[test]
fn duplicate_keys_invalid_coordinates_and_owner() {
    assert!(WorldStream::new(0, [plan(1)]).is_none());
    assert!(WorldStream::new(1, [plan(1), plan(1)]).is_none());
    assert!(
        WorldStream::new(
            1,
            [Placement {
                point: Vec3::ZERO,
                ..plan(2)
            }]
        )
        .is_none()
    );
}
#[test]
fn admission_window_hysteresis_renewal_and_reentry() {
    let mut w = world(1);
    for player in [
        None,
        Some(Vec3::ZERO),
        Some(Vec3::new(f32::NAN, 0., 0.)),
        Some(FAR),
        Some(plan(1).point),
        Some(Vec3::new(1., 1., 4.)),
    ] {
        w.tick(&API, player, STEP);
        assert!(w.entities()[0].inactive());
    }
    w.tick(&API, Some(HERE), STEP);
    let between = Some(Vec3::new(14., 1., 1.));
    w.update(
        &API,
        between,
        RENEW_INTERVAL,
        Instant::now() + RENEW_INTERVAL,
    );
    assert!(w.entities()[0].snapshot().live());
    assert_eq!(w.entities()[0].renewals(), 1);
    w.tick(&API, Some(FAR), STEP);
    assert_eq!(w.entities()[0].snapshot().stage, obj::REMOVING);
    w.tick(&API, Some(HERE), STEP);
    assert!(w.entities()[0].inactive());
    w.tick(&API, between, RETRY);
    assert!(w.entities()[0].inactive());
    w.tick(&API, Some(HERE), STEP);
    w.tick(&API, Some(HERE), STEP);
    assert_eq!(w.entities()[0].snapshot().serial, 2);
    assert_eq!(w.entities()[0].renewals(), 0);
    assert_eq!(w.placements().next().unwrap(), plan(1));
}
#[test]
fn paused_gameplay_does_not_delay_wall_clock_renewal() {
    let mut w = world(1);
    let now = Instant::now();
    w.update(&API, Some(HERE), STEP, now);
    w.update(&API, None, Duration::ZERO, now + Duration::from_secs(49));
    assert_eq!(w.entities()[0].renewals(), 0);
    w.update(
        &API,
        Some(HERE),
        Duration::ZERO,
        now + Duration::from_secs(50),
    );
    assert_eq!(w.entities()[0].renewals(), 1);
}
#[test]
fn zero_cooldown_preserves_the_removal_receipt() {
    let mut w = world(1);
    w.get_mut(1).unwrap().placement.respawn_ms = Some(0);
    for _ in 0..2 {
        w.tick(&API, Some(HERE), STEP)
    }
    assert!(w.get_mut(1).unwrap().consume(&API, HERE));
    w.tick(&API, Some(HERE), STEP);
    assert_eq!(w.entities()[0].snapshot().stage, obj::REMOVED);
    assert_eq!(w.entities()[0].snapshot().serial, 1);
    w.tick(&API, Some(HERE), STEP);
    assert_eq!(w.entities()[0].snapshot().serial, 2);
}
#[test]
fn prefer_closest_and_back_off_without_starving_or_exceeding_limit() {
    let mut w = world(12);
    w.get_mut(10).unwrap().placement.point.x = 3.5;
    HOST.with_borrow_mut(|h| h.reject = 10);
    w.tick(&API, Some(HERE), STEP);
    w.tick(&API, Some(HERE), Duration::from_millis(5));
    HOST.with_borrow(|h| assert_eq!(h.creates, [10]));
    for _ in 0..25 {
        w.tick(&API, Some(HERE), STEP)
    }
    assert_eq!(
        w.entities().iter().filter(|r| r.snapshot().live()).count(),
        obj::ENTITY_CAPACITY
    );
    HOST.with_borrow(|h| assert_eq!(h.creates[1], 1));
    w.poll(&API, STEP, true);
    w.poll(&API, STEP, true);
    assert!(w.entities().iter().all(Entity::inactive));
}
#[test]
fn consumed_state_roundtrips_without_replaying_or_counting_paused_time() {
    let mut w = world(2);
    for _ in 0..3 {
        w.tick(&API, Some(HERE), STEP)
    }
    assert!(w.get_mut(1).unwrap().consume(&API, HERE));
    w.tick(&API, Some(HERE), STEP);
    w.tick(&API, Some(FAR), Duration::from_secs(1));
    let plans = w.placements().collect::<Vec<_>>();
    assert_eq!(plans[1].cooldown_ms, 3000);
    let mut w = WorldStream::new(17, plans).unwrap();
    w.tick(&API, None, Duration::ZERO);
    w.tick(&API, Some(HERE), Duration::from_millis(2999));
    assert!(w.entities()[1].inactive());
    w.tick(&API, Some(HERE), STEP);
    w.tick(&API, Some(HERE), STEP);
    assert!(w.entities()[1].snapshot().live());
    assert!(!w.entities()[1].placement().consumed);
}
#[test]
fn one_shot_and_uncertain_never_reissue() {
    let mut w = world(2);
    w.get_mut(1).unwrap().placement.respawn_ms = None;
    for _ in 0..3 {
        w.tick(&API, Some(HERE), STEP)
    }
    assert!(w.get_mut(1).unwrap().consume(&API, HERE));
    HOST.with_borrow_mut(|h| h.rows.get_mut(&2).unwrap().serial = 951);
    for _ in 0..60 {
        w.tick(&API, Some(HERE), STEP)
    }
    assert_eq!(w.entities()[0].snapshot().stage, obj::UNCERTAIN);
    assert_eq!(w.entities()[1].snapshot().stage, obj::REMOVED);
    HOST.with_borrow(|h| assert_eq!(h.creates, [1, 2]));
}
