use super::*;
extern "system" fn submit(_: u64, key: u64, _: obj::Request) -> u64 {
    key
}
extern "system" fn read(_: u64, key: u64) -> obj::Snapshot {
    obj::Snapshot {
        serial: key,
        model: MODELS[key as usize - 1].model(),
        stage: if key == 1 { obj::REFUSED } else { obj::PRESENT },
        frozen: 1,
        verified: 1,
        ..Default::default()
    }
}
static API: obj::Entities = obj::Entities {
    size: size_of::<obj::Entities>() as u32,
    version: 1,
    read,
    submit,
};
#[test]
fn failed_left_spawn_retires_right_but_consumed_save_keeps_it() {
    for consumed in [true, false] {
        let rows = MODELS.map(|model| {
            let left = model == Fixture::Case;
            let p = Placement {
                model: model.model(),
                key: if left { 1 } else { 2 },
                point: Vec3::new(3., 2., 1.),
                heading: 0.,
                radius: 3.,
                frozen: true,
                respawn_ms: None,
                consumed: consumed && left,
                cooldown_ms: 0,
            };
            let mut e = Entity::new(OWNER, p).unwrap();
            if !p.consumed {
                assert!(e.spawn(&API))
            }
            e
        });
        let mut pair = Pair {
            rows: Some(rows),
            forming: true,
            ..Default::default()
        };
        pair.advance(&API, Duration::ZERO);
        assert!(!pair.forming);
        assert_eq!(pair.clearing, !consumed);
        assert_eq!(
            pair.rows.unwrap()[1].snapshot().stage,
            if consumed {
                obj::PRESENT
            } else {
                obj::REMOVING
            }
        );
    }
}
#[test]
fn restored_pair_requires_distinct_keys_models_and_a_valid_cooldown() {
    let f = Frame {
        actor: 1,
        position: Vec3::new(6., 5., 1.),
        velocity: Vec3::ZERO,
        heading: 358.,
        mission: false,
        clock_paused: false,
        interior: false,
        wanted: 0,
        time: [0; 3],
        vehicle: None,
    };
    let p = authored(f);
    assert!(valid(p) && p.iter().all(|e| e.nearby(f.position)));
    assert!(!valid([p[1], p[0]]));
    assert!(!valid([p[0], p[0]]));
    let mut saved = p;
    saved[0].consumed = true;
    saved[0].cooldown_ms = 3890;
    let bytes = serde_json::to_vec(&saved).unwrap();
    let back: Placements = serde_json::from_slice(&bytes).unwrap();
    assert!(valid(back));
    assert_eq!(back, saved);
    assert!(!back[0].available() && back[1].available());
    saved[0].cooldown_ms = 6000;
    assert!(!valid(saved));
    saved = p;
    saved[0].point = p[1].point;
    assert!(!valid(saved));
}
