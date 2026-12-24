use super::*;
use vickimod_sdk::loot::WEED;
fn point() -> Vec3 {
    Vec3::new(120.5, -21.0, 7.75)
}
fn queued(now: Instant) -> State {
    let mut s = State {
        stage: READY,
        ..Default::default()
    };
    assert!(s.begin(WEED, point(), now));
    s
}
fn placed(now: Instant) -> State {
    let mut s = queued(now);
    s.live = Some(Live {
        at: now,
        handle: [1, 2],
        owner: script_context::test_owner(9),
        seen: false,
        removal: None,
    });
    s.change(PLACED, "");
    s
}
#[test]
fn bounds_and_zero_quantity_are_explicit() {
    let p = point();
    assert!(!nearby(p, p));
    assert!(!nearby(p, p + Vec3::new(1.99, 0.0, 0.0)));
    assert!(nearby(p, p + Vec3::new(2.0, 0.0, 1.0)));
    assert!(!nearby(p, p + Vec3::new(9.0, 0.0, 0.0)));
    assert!(!nearby(p, p + Vec3::new(3.0, 0.0, 4.0)));
    let [
        key,
        xy,
        z,
        flags,
        qty,
        network,
        model,
        other,
        distance,
        h1,
        h2,
        extra,
    ] = args(
        catalog::Recipe {
            key: 11,
            model: 0xCC8B2EC5037E818D,
        },
        p,
    );
    assert_eq!(key, 11);
    assert_eq!(
        Vec3::new(
            f32::from_bits(xy as u32),
            f32::from_bits((xy >> 32) as u32),
            f32::from_bits(z as u32)
        ),
        p
    );
    assert_eq!(model, 0xCC8B2EC5037E818D);
    assert_eq!(
        [flags, qty, network, other, distance, h1, h2, extra],
        [0; 8]
    );
}
#[test]
fn no_replay_or_creation_after_cancellation_or_timeout() {
    let now = Instant::now();
    assert!(!State::default().begin(WEED, point(), now));
    let mut s = queued(now);
    let initial = s.serial;
    assert!(!s.begin(WEED, point(), now));
    s.cancel();
    assert!(s.request.is_none());
    assert!(!s.begin(WEED, Vec3::ZERO, now));
    assert!(!s.begin(WEED, Vec3::new(f32::NAN, 0.0, 0.0), now));
    assert!(!s.begin(0x7C407083, point(), now));
    assert!(s.begin(WEED, point(), now));
    assert_ne!(s.serial, initial);
    let q = s.request.unwrap();
    s.expire(now + QUEUE_LIMIT, q.epoch, q.revision);
    assert_eq!(s.stage, EXPIRED);
    assert!(s.request.is_none());
}
#[test]
fn model_evidence_outlives_verified_removal_but_never_a_new_attempt() {
    let now = Instant::now();
    let mut s = placed(now);
    s.resolution.proxy = true;
    s.resolution.model_previews = true;
    s.resolution.definition = 0x2C014CA6;
    s.resolution.model = 12;
    s.cancel();
    assert_eq!(s.resolution.status, REMOVING);
    assert_eq!(s.live.unwrap().handle, [1, 2]);
    s.change(REMOVED, "removal verified");
    assert!(s.live.is_none());
    assert!(s.resolution.proxy);
    assert_eq!(s.resolution.status, REMOVED);
    assert!(s.begin(0x0E75D177, point(), now));
    assert_eq!(
        s.resolution,
        Resolution {
            model_previews: true,
            serial: 2,
            status: WAITING,
            item: 0x0E75D177,
            ..Default::default()
        }
    );
}
#[test]
fn exact_owner_cleanup_only_until_world_invalidates() {
    let now = Instant::now();
    for action in 0..3 {
        let mut s = placed(now);
        let q = s.request.unwrap();
        match action {
            0 => s.cancel(),
            1 => s.expire(now + DISPLAY, q.epoch, q.revision),
            _ => s.expire(now, q.epoch, q.revision + 1),
        }
        assert_eq!(s.stage, REMOVING);
        let owner = s.live.unwrap();
        assert_eq!(owner.handle, [1, 2]);
        assert_eq!(owner.owner, script_context::test_owner(9));
        s.expire(now, q.epoch + 1, q.revision);
        assert_eq!(s.stage, UNCERTAIN);
        assert!(s.live.is_none());
        assert!(!s.begin(WEED, point(), now));
    }
}
#[test]
#[ignore = "requires local 1.0.2.1 executable"]
fn verify_local_pickup_sites() {
    let exe = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
    ))
    .unwrap();
    let n = Natives::scan_pe_file(&exe);
    for &(hash, at) in HANDLERS {
        assert_eq!(n.find(hash), Some(at as u32), "native {hash:X}")
    }
    let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
    for &(at, signature) in sites::SITES.iter() {
        let bytes = code
            .iter()
            .find_map(|(base, section)| section.get(at.checked_sub(*base)?..)?.get(..16))
            .unwrap();
        assert_eq!(bytes, signature.to_le_bytes(), "site {at:X}")
    }
}

#[test]
fn physical_pickup_requires_fresh_same_serial_object_and_explicit_removal() {
    let at = Instant::now();
    let mut s = placed(at);
    let q = s.request.unwrap();
    let recipe = catalog::Recipe {
        key: 0x2c014ca6,
        model: 1,
    };
    s.physical.serial = 1;
    s.physical.manifest = physical::Manifest {
        model_item: WEED,
        counts: [1, 0, 0, 0, 0, 0],
    };
    s.change(VISIBLE, "");
    assert!(!s.remove_physical(1, true, at, q.epoch, q.revision));
    s.observed = Some((at, recipe));
    assert!(!s.remove_physical(1, true, at + Duration::from_secs(1), q.epoch, q.revision));
    assert!(!s.remove_physical(1, true, at, q.epoch, q.revision + 1));
    assert!(!s.remove_physical(2, true, at, q.epoch, q.revision));
    s.physical.manifest.model_item = vickimod_sdk::loot::FILLABLE_BAG;
    assert!(!s.remove_physical(1, true, at, q.epoch, q.revision));
    s.physical.bound = true;
    s.initialized_inventory = Some(0xa3000001);
    assert!(s.physical_read(at, q.epoch, q.revision).bound);
    assert!(!s.physical_read(at, q.epoch + 1, q.revision).bound);
    s.invalidate_bag();
    assert!(!s.physical_read(at, q.epoch, q.revision).bound);
    assert!(s.initialized_inventory.is_none());
    s.physical.manifest.model_item = WEED;
    assert!(s.remove_physical(1, true, at, q.epoch, q.revision));
    assert!(!s.physical_read(at, q.epoch, q.revision).consumed);
    assert!(!s.remove_physical(1, true, at, q.epoch, q.revision));
    s.change(REMOVED, "");
    assert!(s.physical_read(at, q.epoch, q.revision).consumed);
    assert!(s.begin(WEED, point(), at));
    assert_eq!(s.physical.serial, 0);
}
