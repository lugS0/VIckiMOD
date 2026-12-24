use super::*;
fn plan(key: u64) -> Placement {
    Placement {
        key,
        model: obj::STOCK,
        point: Vec3::new(3., 4., 1.),
        heading: 90.,
        frozen: true,
        radius: 3.,
        respawn_ms: Some(2100),
        consumed: false,
        cooldown_ms: 0,
    }
}
extern "system" fn submit(owner: u64, key: u64, q: obj::Request) -> u64 {
    if owner != 17 || key == 0 {
        return 0;
    }
    if q.op == obj::CREATE {
        key + 5
    } else {
        q.serial
    }
}
extern "system" fn read(_: u64, key: u64) -> obj::Snapshot {
    obj::Snapshot {
        stage: obj::REMOVED,
        model: obj::STOCK,
        serial: key + 5,
        ..Default::default()
    }
}
static API: obj::Entities = obj::Entities {
    size: size_of::<obj::Entities>() as u32,
    version: 1,
    read,
    submit,
};
fn ready(key: u64) -> Entity {
    let mut e = Entity::new(17, plan(key)).unwrap();
    assert!(e.spawn(&API));
    assert!(!e.spawn(&API));
    e.observe(obj::Snapshot {
        stage: obj::PRESENT,
        verified: 1,
        frozen: 1,
        ..e.state
    });
    e
}
#[test]
fn edits_are_persisted_only_after_verification() {
    let mut e = ready(3);
    let first = e.placement();
    let point = Vec3::new(4., 6., 3.);
    assert!(e.transform(&API, point, 100., false));
    assert!(!e.can_interact(point));
    assert_eq!(e.placement(), first);
    e.observe(obj::Snapshot {
        stage: obj::PRESENT,
        verified: 1,
        position: point,
        heading: 100.,
        frozen: 0,
        ..e.state
    });
    assert_eq!(
        e.placement(),
        Placement {
            point,
            heading: 100.,
            frozen: false,
            ..first
        }
    );
    assert!(e.remove(&API));
    e.poll(&API, Duration::ZERO);
    assert!(!e.placement().consumed);
    assert!(e.spawn(&API));
}
#[test]
fn only_verified_removal_spends_cooldown_then_explicit_respawn() {
    let mut e = ready(1);
    let p = e.placement().point;
    assert!(!e.consume(&API, Vec3::ZERO));
    assert!(e.consume(&API, p));
    assert!(!e.consume(&API, p));
    e.poll(&API, Duration::from_secs(10));
    assert_eq!(e.placement().cooldown_ms, 2100);
    for _ in 0..2000 {
        e.poll(&API, Duration::from_micros(550))
    }
    let data = serde_json::to_string(&e.placement()).unwrap();
    assert!(!data.contains("serial"));
    let mut e = Entity::new(17, serde_json::from_str(&data).unwrap()).unwrap();
    assert_eq!(e.placement().cooldown_ms, 1000);
    assert!(!e.spawn(&API));
    e.poll(&API, Duration::from_secs(1));
    assert!(e.spawn(&API));
    assert!(e.placement().consumed);
    e.observe(obj::Snapshot {
        stage: obj::PRESENT,
        verified: 1,
        ..e.state
    });
    assert!(!e.placement().consumed);
}
#[test]
fn one_shot_and_stale_or_replaced_receipts_do_not_reopen() {
    let p = Placement {
        consumed: true,
        respawn_ms: None,
        ..plan(2)
    };
    assert!(!Entity::new(17, p).unwrap().spawn(&API));
    for (serial, model) in [(7, obj::STOCK), (6, 18)] {
        let mut e = ready(1);
        assert!(e.consume(&API, e.state.position));
        e.observe(obj::Snapshot {
            stage: obj::REMOVED,
            serial,
            model,
            ..Default::default()
        });
        e.poll(&API, Duration::from_secs(200));
        assert_eq!(e.state.stage, obj::UNCERTAIN);
        assert!(!e.spawn(&API));
        assert_eq!(e.placement().cooldown_ms, 2100);
    }
}
#[test]
fn interaction_selection_and_rejected_operations_are_scoped() {
    let mut a = ready(2);
    let b = ready(1);
    let player = a.state.position;
    assert_eq!(nearest(player, [&a, &b]).unwrap().placement().key, 1);
    assert!(nearest(Vec3::ZERO, [&a, &b]).is_none());
    a.owner = 9;
    assert!(!a.consume(&API, player));
    assert!(!a.placement().consumed);
    assert!(b.can_interact(player));
}
#[test]
fn bad_saved_plans_are_rejected() {
    assert!(Entity::new(0, plan(1)).is_none());
    for p in [
        plan(0),
        Placement {
            heading: f32::NAN,
            ..plan(2)
        },
        Placement {
            radius: 8.1,
            ..plan(2)
        },
        Placement {
            cooldown_ms: 1,
            ..plan(2)
        },
        Placement {
            cooldown_ms: 2101,
            consumed: true,
            ..plan(2)
        },
    ] {
        assert!(Entity::new(17, p).is_none())
    }
}
