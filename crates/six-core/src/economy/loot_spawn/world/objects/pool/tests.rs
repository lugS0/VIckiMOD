use super::*;

fn pool() -> Pool {
    Pool {
        enabled: true,
        ..Default::default()
    }
}
fn request() -> Request {
    Request {
        op: CREATE,
        point: Vec3::new(1., 2., 3.),
        model: STOCK,
        ..Default::default()
    }
}
fn delete(serial: u64) -> Request {
    Request {
        op: DELETE,
        serial,
        ..Default::default()
    }
}
fn entity(key: u64) -> Route {
    Route::entity(42, key).unwrap()
}
fn live(s: &mut Slot) {
    s.snap.stage = PRESENT;
    s.snap.verified = 1;
}

#[test]
fn routes_are_independent_and_stale_tickets_never_reach_replacements() {
    let mut p = Pool::default();
    assert_eq!(Route::entity(0, 1), None);
    assert_eq!(Route::entity(1, 0), None);
    let a = entity(1);
    let b = Route::entity(99, 1).unwrap();
    assert_eq!(p.snapshot(a, 1).stage, OFF);
    assert_eq!(p.submit(a, request(), 1, 1), 0);
    p.enabled = true;
    assert_eq!(p.snapshot(a, 1).stage, READY);
    let id = p.submit(a, request(), 1, 1);
    assert_ne!(id, 0);
    assert_eq!(p.submit(a, request(), 1, 1), 0);
    let id2 = p.submit(b, request(), 1, 1);
    assert_ne!(id, id2);
    live(&mut p.slots[1]);
    live(&mut p.slots[2]);
    assert!(p.snapshot(a, 1).live());
    assert!(!p.snapshot(a, 2).live());
    assert_eq!(p.submit(a, delete(id), 2, 1), 0);
    assert_eq!(p.submit(b, delete(id), 1, 1), 0);
    assert_eq!(p.submit(a, delete(id), 1, 2), id);
    assert_eq!(p.submit(a, delete(id), 1, 2), 0);
    assert!(p.snapshot(b, 1).live());
    p.slots[1].job = None;
    stop(&mut p.slots[1].snap, REMOVED, 0);
    assert_eq!(p.snapshot(a, 1).stage, REMOVED);
    let new = p.submit(a, request(), 1, 2);
    assert!(new > id2);
    live(&mut p.slots[1]);
    assert!(
        p.lookup(id as usize, script_context::test_owner(7))
            .is_none()
    );
    assert_eq!(p.submit(a, delete(id), 1, 2), 0);
    let q = Request {
        op: TRANSFORM,
        serial: new,
        ..request()
    };
    assert_eq!(p.submit(a, Request { model: 999, ..q }, 1, 2), 0);
    assert_eq!(p.submit(a, q, 1, 2), new);
    assert_eq!(p.snapshot(a, 1).stage, UPDATING);
    assert!(p.snapshot(b, 1).live());
}

#[test]
fn full_pool_preserves_quarantine_and_the_legacy_slot() {
    let mut p = pool();
    for key in 1..=ENTITY_CAPACITY as u64 {
        assert_ne!(p.submit(entity(key), request(), 1, 1), 0);
    }
    assert_eq!(p.submit(entity(99), request(), 1, 1), 0);
    assert_eq!(p.snapshot(Route::Legacy, 1).stage, READY);
    assert_ne!(p.submit(Route::Legacy, request(), 1, 1), 0);
    p.slots[1].job = None;
    stop(&mut p.slots[1].snap, UNCERTAIN, 7);
    assert_eq!(p.submit(entity(1), request(), 1, 1), 0);
    assert_eq!(p.submit(entity(99), request(), 1, 1), 0);
    p.slots[2].job = None;
    stop(&mut p.slots[2].snap, REFUSED, 3);
    assert_ne!(p.submit(entity(99), request(), 1, 1), 0);
    assert_eq!(p.snapshot(entity(1), 1).stage, UNCERTAIN);
    assert_eq!(p.snapshot(entity(2), 1).stage, READY);
    assert_eq!(p.snapshot(Route::Legacy, 1).stage, REQUEST);
    p.serial = usize::MAX;
    p.slots[3].job = None;
    stop(&mut p.slots[3].snap, REMOVED, 0);
    assert_eq!(p.submit(entity(3), request(), 1, 1), 0);
}

#[test]
fn fair_dispatch_yields_to_other_clients_and_skips_expired_jobs() {
    let mut p = pool();
    for key in 1..=3 {
        p.submit(entity(key), request(), 1, 1);
    }
    p.slots[2].job.as_mut().unwrap().start -= Duration::from_secs(73);
    let mut sent = Vec::new();
    p.offer(|_, serial| {
        assert_eq!(serial, LEGACY_MAX + 1);
        false
    });
    for _ in 0..6 {
        p.offer(|_, serial| {
            sent.push(serial);
            true
        });
    }
    assert_eq!(sent, [1, 3, 1].map(|i| LEGACY_MAX + i));
    assert_eq!(p.snapshot(entity(2), 1).stage, REFUSED);
}

#[test]
fn model_requests_only_share_within_one_world_and_script() {
    let mut p = pool();
    let a = script_context::test_owner(1);
    let b = script_context::test_owner(2);
    let first = p.submit(entity(1), request(), 1, 1) as usize;
    let second = p.submit(entity(2), request(), 1, 1) as usize;
    let other = p.submit(entity(3), request(), 2, 1) as usize;
    let job = p.slots[1].job.as_mut().unwrap();
    job.owner = Some(a);
    job.pinned = true;
    assert!(!p.lookup(first, a).unwrap().1);
    assert!(p.lookup(second, a).unwrap().1);
    assert!(!p.lookup(second, b).unwrap().1);
    assert!(!p.lookup(other, a).unwrap().1);
    assert!(p.legacy_owner(1).is_none());
    p.slots[1].job = None;
    assert!(!p.lookup(second, a).unwrap().1);
}

#[test]
fn only_a_confirmed_world_change_retires_quarantine_and_live_references() {
    let mut p = pool();
    p.confirm_world(1);
    assert_eq!(p.submit(Route::Legacy, request(), 1, 1), 1);
    let id = p.submit(entity(1), request(), 1, 1);
    assert!(id > LEGACY_MAX as u64);
    p.submit(entity(2), request(), 1, 1);
    p.submit(entity(3), request(), 1, 1);
    live(&mut p.slots[1]);
    stop(&mut p.slots[2].snap, UNCERTAIN, 7);
    p.confirm_world(1);
    assert!(p.snapshot(entity(1), 1).live());
    assert_eq!(p.submit(entity(2), request(), 1, 2), 0);
    assert_eq!(p.snapshot(entity(3), 1).stage, REQUEST);
    p.confirm_world(2);
    assert!(
        p.lookup(id as usize, script_context::test_owner(1))
            .is_none()
    );
    for key in 1..=3 {
        assert_eq!(p.snapshot(entity(key), 2).stage, READY);
        assert!(p.submit(entity(key), request(), 2, 3) > id);
    }
    assert_eq!(p.submit(Route::Legacy, request(), 2, 3), 2);
}
