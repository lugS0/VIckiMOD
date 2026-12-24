//! Deterministic service tables. These tests cannot contact the game.
use super::*;
use std::{cell::Cell, ffi::c_void};
use vickimod_sdk::{accounts, native_objects as obj, save_events};

thread_local! {
    static MONEY:Cell<i64>=const { Cell::new(25) };
    static ORDERS:Cell<u64>=const { Cell::new(0) };
    static RECEIPT:Cell<buckme::Receipt>=Cell::default();
    static OBJECT:Cell<obj::Snapshot>=Cell::default();
    static BAG:Cell<physical::Snapshot>=Cell::default();
    static REFUSE:Cell<bool>=const { Cell::new(false) };
    static POINT:Cell<Vec3>=Cell::default();
    static SLOTS:Cell<trial::BagView>=Cell::default();
}
extern "system" fn inspect() -> trial::BagView {
    SLOTS.get()
}
extern "system" fn accounts() -> accounts::Snapshot {
    accounts::Snapshot {
        actor: 1,
        inventory: 42,
        chequing: accounts::Account::new(1, accounts::SHARED, Some(MONEY.get()), Some(200)),
        ..Default::default()
    }
}
extern "system" fn queue(request: buckme::Request) -> u64 {
    let token = ORDERS.get() + 1;
    ORDERS.set(token);
    RECEIPT.set(buckme::Receipt {
        token,
        request,
        trial: buckme::Trial {
            actor: request.actor,
            delta: request.delta,
            before: MONEY.get(),
            expected: MONEY.get() + request.delta,
            status: buckme::QUEUED,
            sequence: token,
            slot: 7,
            ..Default::default()
        },
        ..Default::default()
    });
    token
}
extern "system" fn poll(_: u64) -> buckme::Receipt {
    RECEIPT.get()
}
extern "system" fn latest() -> buckme::Receipt {
    RECEIPT.get()
}
extern "system" fn read(_: u64, _: u64) -> obj::Snapshot {
    OBJECT.get()
}
extern "system" fn submit(_: u64, _: u64, q: obj::Request) -> u64 {
    if q.op != obj::CREATE {
        return 0;
    }
    OBJECT.set(obj::Snapshot {
        serial: OBJECT.get().serial + 1,
        model: q.model,
        stage: obj::PRESENT,
        position: q.point,
        heading: q.heading,
        frozen: q.freeze,
        verified: 1,
        ..Default::default()
    });
    OBJECT.get().serial
}
extern "system" fn bag() -> physical::Snapshot {
    BAG.get()
}
extern "system" fn spawn(manifest: physical::Manifest, point: Vec3) -> u64 {
    if REFUSE.get() {
        return 0;
    }
    let serial = BAG.get().serial + 1;
    POINT.set(point);
    BAG.set(physical::Snapshot {
        serial,
        manifest,
        ..Default::default()
    });
    serial
}
extern "system" fn remove(_: u64, _: bool) -> bool {
    false
}
static PROPS: obj::Entities = obj::Entities {
    size: size_of::<obj::Entities>() as u32,
    version: 1,
    read,
    submit,
};
static BAGS: physical::ApiV1 = physical::ApiV1 {
    size: size_of::<physical::ApiV1>() as u32,
    version: 1,
    read: bag,
    spawn,
    remove,
};
fn player() -> Frame {
    Frame {
        actor: 1,
        position: ANCHOR,
        heading: HEADING,
        velocity: Vec3::ZERO,
        interior: false,
        mission: false,
        vehicle: None,
        clock_paused: false,
        time: [12, 0, 0],
        wanted: 0,
    }
}
fn tick(shop: &mut Shop) {
    shop.update(&PROPS, Some(ANCHOR), Duration::from_millis(50));
}
fn new() -> Shop {
    SLOTS.set(trial::BagView {
        trial: trial::Trial {
            actor: 1,
            status: trial::NEED_BAG,
            ..Default::default()
        },
        reason: trial::NO_EQUIPMENT,
        ..Default::default()
    });
    MONEY.set(25);
    ORDERS.set(0);
    RECEIPT.set(Default::default());
    OBJECT.set(Default::default());
    BAG.set(Default::default());
    REFUSE.set(false);
    let checkout = Checkout::from_services(
        &accounts::AccountsApiV1 {
            size: size_of::<accounts::AccountsApiV1>() as u32,
            version: 1,
            read: accounts,
        },
        Some(&buckme::RequestsV1 {
            size: size_of::<buckme::RequestsV1>() as u32,
            version: 1,
            request: queue,
            poll,
            latest,
        }),
        None,
    )
    .unwrap();
    // The test uses the SDK's built-in label without loading Core's registry.
    let mut shop = Shop::new(
        site(provider::fixture()).unwrap(),
        checkout,
        buckme::VICKIMOD_PROPERTIES,
        inspect,
    )
    .unwrap();
    assert!(shop.restore(None));
    tick(&mut shop);
    tick(&mut shop);
    assert_eq!(shop.prompt(player()), Some("Buy Workshop pass for $1"));
    assert_eq!(ORDERS.get(), 0);
    shop
}
unsafe extern "system" fn emit(ctx: *mut c_void, data: *const u8, len: usize) -> bool {
    // SAFETY: roundtrip supplies Vec<u8> and the SDK lends its encoding.
    unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(data, len)) };
    true
}
fn roundtrip(shop: &Shop) -> Saved {
    let mut bytes = Vec::<u8>::new();
    // SAFETY: the receiver borrows bytes synchronously. Decode only during its lifetime.
    unsafe {
        assert!(save_events::encode(
            &shop.saved(),
            emit,
            (&raw mut bytes).cast()
        ));
        save_events::decode::<Option<Saved>>(bytes.as_ptr(), bytes.len())
            .unwrap()
            .unwrap()
    }
}
fn match_receipt() {
    let mut r = RECEIPT.get();
    r.submitted = 1;
    r.trial.transaction = 0x140000;
    r.report = 0x140100;
    r.trial.status = buckme::MATCHED;
    MONEY.set(r.trial.expected);
    RECEIPT.set(r);
}

#[test]
fn one_matched_charge_persists_access_and_one_bag_across_reloads() {
    let mut s = new();
    s.interact(player(), &BAGS);
    tick(&mut s);
    s.interact(player(), &BAGS);
    assert_eq!(ORDERS.get(), 1);
    assert_eq!(MONEY.get(), 25);
    assert_eq!(s.state.owner(), None);
    assert_eq!(BAG.get().serial, 0);
    let q = RECEIPT.get().request;
    assert_eq!(
        (q.actor, q.delta, q.memo()),
        (1, -1, Some("Buy Workshop pass for $1"))
    );
    match_receipt();
    tick(&mut s);
    assert_eq!(s.state.owner(), Some(1));
    assert!(s.restore(Some(roundtrip(&s))));
    tick(&mut s);
    tick(&mut s);
    assert!(
        s.prompt(Frame {
            actor: 0,
            ..player()
        })
        .is_none()
    );
    s.interact(
        Frame {
            actor: 0,
            ..player()
        },
        &BAGS,
    );
    assert_eq!(BAG.get().serial, 0);
    assert_eq!(s.prompt(player()), Some("Claim Workshop bag once"));
    let empty = inspect();
    for v in [
        trial::BagView::default(),
        trial::BagView {
            containers: [1, 0],
            ..empty
        },
        trial::BagView {
            containers: [0, 1],
            ..empty
        },
        trial::BagView {
            reason: trial::WORLD_CHANGED,
            ..empty
        },
    ] {
        SLOTS.set(v);
        assert!(s.prompt(player()).is_none());
        s.interact(player(), &BAGS);
        assert!(!s.state.consumed());
        assert_eq!(BAG.get().serial, 0);
    }
    SLOTS.set(empty);
    REFUSE.set(true);
    s.interact(player(), &BAGS);
    assert!(!s.state.consumed());
    REFUSE.set(false);
    s.interact(player(), &BAGS);
    assert!(s.state.consumed());
    assert_eq!(BAG.get().manifest.counts, [0, 0, 3, 0, 0, 0]);
    assert_eq!(POINT.get().z, OBJECT.get().position.z + 0.10);
    assert_eq!(s.handoff(Some(player()), bag()), None);
    let bound = physical::Snapshot {
        present: true,
        bound: true,
        ..bag()
    };
    assert_eq!(s.handoff(Some(player()), bound), Some(1));
    assert_eq!(s.handoff(Some(player()), bound), None);
    assert!((POINT.get().dist_sq_2d(ANCHOR).sqrt() - 2.4).abs() < 0.01);
    assert!(s.restore(Some(roundtrip(&s))));
    tick(&mut s);
    tick(&mut s);
    assert!(s.prompt(player()).is_none());
    s.interact(player(), &BAGS);
    assert_eq!((ORDERS.get(), MONEY.get(), BAG.get().serial), (1, 24, 1));
}

#[test]
fn handoff_never_resumes_after_switch_range_loss_or_world_loss() {
    for frame in [
        None,
        Some(Frame {
            actor: 0,
            ..player()
        }),
        Some(Frame {
            position: ANCHOR + Vec3::new(10., 0., 0.),
            ..player()
        }),
    ] {
        let mut s = new();
        s.interact(player(), &BAGS);
        match_receipt();
        tick(&mut s);
        s.interact(player(), &BAGS);
        assert!(s.state.consumed());
        let bound = physical::Snapshot {
            present: true,
            bound: true,
            ..bag()
        };
        assert_eq!(s.handoff(frame, bound), None);
        assert_eq!(s.handoff(Some(player()), bound), None);
    }
}
#[test]
fn an_inflight_snapshot_stays_locked_against_delayed_receipts() {
    let mut s = new();
    s.interact(player(), &BAGS);
    assert!(s.restore(Some(roundtrip(&s))));
    match_receipt();
    for _ in 0..5 {
        tick(&mut s);
    }
    assert!(s.state.locked());
    assert_eq!(s.state.owner(), None);
    s.interact(player(), &BAGS);
    assert_eq!((ORDERS.get(), BAG.get().serial), (1, 0));
}
#[test]
fn cancellation_reopens_only_the_quote_and_ambiguous_charge_stays_locked() {
    let mut s = new();
    s.interact(player(), &BAGS);
    let mut r = RECEIPT.get();
    r.trial.status = buckme::CANCELLED;
    RECEIPT.set(r);
    tick(&mut s);
    assert!(!s.state.locked());
    s.interact(player(), &BAGS);
    assert_eq!(ORDERS.get(), 2);
    match_receipt();
    let mut r = RECEIPT.get();
    r.report = 123;
    RECEIPT.set(r);
    tick(&mut s);
    assert!(s.state.locked());
    assert_eq!(s.state.owner(), None);
    assert!(s.prompt(player()).is_none());
}
#[test]
fn mismatched_sites_and_unverified_or_distant_entities_are_inert() {
    let mut s = new();
    s.interact(
        Frame {
            position: Vec3::ZERO,
            ..player()
        },
        &BAGS,
    );
    OBJECT.set(obj::Snapshot {
        verified: 0,
        ..OBJECT.get()
    });
    tick(&mut s);
    s.interact(player(), &BAGS);
    assert_eq!(ORDERS.get(), 0);
    assert!(!s.restore(Some(Saved {
        workshop_v1: site(obj::STOCK).unwrap().initial()
    })));
    assert!(site(0).is_none());
}
