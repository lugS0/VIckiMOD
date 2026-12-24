use super::*;
use crate::native_objects as obj;
use serde_json::{Value, json};

const HERE: Vec3 = Vec3::new(10., 20., 3.);
fn row() -> Value {
    json!({"name":"playground.supply","model":"test_case","offset":[1,3,0],
        "heading":45,"radius":4.5,"label":"Open case","access":"anyone",
        "loot":[{"item":3204155295u32,"count":3},{"item":242602359,"count":2}]})
}
fn world(rows: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({"version":1,"placements":rows})).unwrap()
}
fn site(v: Value) -> Site {
    compile(&world(&[v]), HERE, 90., |_| Some(obj::STOCK))
        .unwrap()
        .remove(0)
}
fn live(s: &Site) -> Entity {
    let mut e = Entity::new(7, s.placement).unwrap();
    e.state.stage = obj::PRESENT;
    e.state.verified = 1;
    e.state.frozen = 1;
    e.state.serial = 33;
    e
}

#[test]
fn local_axes_and_bounded_manifest() {
    let s = site(row());
    assert_eq!(s.placement.heading, 135.);
    assert!(s.placement.point.distance(Vec3::new(7., 21., 3.)) < 0.001);
    assert_eq!(s.manifest().unwrap().counts, [3, 2, 0, 0, 0, 0]);
    assert_eq!(s.access(&s.initial(), 2), Access::Denied);
}

#[test]
fn invalid_content_does_not_compile() {
    let rejects = |bytes: &[u8]| compile(bytes, HERE, 0., |_| Some(obj::STOCK)).is_err();
    assert!(rejects(&world(&[])));
    assert!(rejects(&world(&[row(), row()])));
    assert!(rejects(&vec![b' '; 16385]));
    assert!(rejects(br#"{"version":2,"placements":[]}"#));
    let rows: Vec<_> = (0..33)
        .map(|i| {
            let mut v = row();
            v["name"] = json!(format!("case{i}"));
            v
        })
        .collect();
    assert!(rejects(&world(&rows)));
    assert!(compile(&world(&[row()]), HERE, 0., |_| None).is_err());
    for (k, v) in [
        ("model", json!("../bad")),
        ("label", json!("~r~Fake")),
        ("name", json!("a..b")),
        ("offset", json!([2, 0, 10001])),
        ("radius", json!(0)),
        ("respawn_ms", json!(86400001)),
        ("unknown", json!(true)),
        ("actor", json!(1)),
        ("access", json!("owner")),
        ("payment", json!({"method":"cash","amount":1})),
        ("loot", json!([])),
        ("loot", json!([{"item":1,"count":3}])),
        ("loot", json!([{"item":242602359,"count":0}])),
        ("loot", json!([{"item":242602359,"count":13}])),
        (
            "loot",
            json!([{"item":242602359,"count":1},{"item":242602359,"count":1}]),
        ),
    ] {
        let mut vrow = row();
        vrow[k] = v;
        assert!(rejects(&world(&[vrow])), "{k}");
    }
}

fn restore(s: State) -> State {
    serde_json::from_value(serde_json::to_value(s).unwrap()).unwrap()
}

#[test]
fn ownership_is_actor_specific_and_grants_persist_only_for_opted_in_sites() {
    let mut v = row();
    v["access"] = json!("actor");
    v["actor"] = json!(0);
    let locked = site(v);
    assert_eq!(locked.access(&locked.initial(), 1), Access::Denied);
    assert_eq!(locked.access(&locked.initial(), 0), Access::Allowed);
    let mut v = row();
    v["access"] = json!("owner");
    v["owner"] = json!(1);
    let owned = site(v);
    let mut st = owned.initial();
    assert!(!owned.set_grant(&mut st, 0, true));
    assert_eq!(owned.access(&st, 1), Access::Allowed);
    assert_eq!(owned.access(&st, 0), Access::Denied);
    let mut v = row();
    v["access"] = json!("grant");
    v["grants"] = json!([0]);
    let grants = site(v);
    assert!(!grants.valid(&st));
    let mut st = grants.initial();
    assert_eq!(grants.access(&st, 1), Access::Denied);
    assert!(grants.set_grant(&mut st, 1, true));
    assert!(grants.set_grant(&mut st, 0, false));
    assert_eq!(grants.access(&restore(st), 1), Access::Allowed);
    assert_eq!(grants.access(&restore(st), 0), Access::Denied);
}

#[test]
fn reservations_require_the_live_site_and_never_replay_after_restore() {
    let s = site(row());
    let mut st = s.initial();
    let mut e = live(&s);
    e.state.serial = 0;
    assert!(s.reserve(&mut st, &e, HERE, 1).is_none());
    e.state.serial = 33;
    e.state.verified = 0;
    assert!(s.reserve(&mut st, &e, HERE, 1).is_none());
    e.state.verified = 1;
    assert!(s.reserve(&mut st, &e, Vec3::ZERO, 1).is_none());
    let mut other = row();
    other["name"] = json!("playground.other");
    let other = site(other);
    assert!(s.reserve(&mut st, &live(&other), HERE, 1).is_none());
    let token = s.reserve(&mut st, &e, HERE, 1).unwrap();
    assert_eq!(token.serial(), 33);
    assert_eq!(token.manifest(), s.manifest().unwrap());
    assert!(s.reserve(&mut st, &e, HERE, 1).is_none());
    let mut restored = restore(st);
    assert!(restored.locked());
    assert!(s.finish(&mut st, token, false));
    let token = s.reserve(&mut st, &e, HERE, 1).unwrap();
    assert!(!s.finish(&mut restored, token, false));
    assert_eq!(s.access(&restored, 1), Access::Locked);
    let mut st = s.initial();
    let token = s.reserve(&mut st, &e, HERE, 1).unwrap();
    assert!(s.finish(&mut st, token, true));
    assert_eq!(s.access(&restore(st), 1), Access::Consumed);
    assert!(s.reserve(&mut st, &e, HERE, 0).is_none());
}

mod checkout {
    use super::*;
    use crate::{accounts, cash};
    use std::cell::Cell;
    thread_local! {
        static BALANCE:Cell<i64>=const {Cell::new(11)};
        static RESULT:Cell<cash::Receipt>=Cell::default();
    }
    extern "system" fn read() -> accounts::Snapshot {
        accounts::Snapshot {
            actor: 1,
            inventory: 77,
            cash: accounts::Account::new(10, accounts::CHARACTER, Some(BALANCE.get()), Some(50)),
            ..Default::default()
        }
    }
    extern "system" fn quote() -> cash::Quote {
        cash::Quote {
            token: 12,
            actor: 1,
            inventory: 77,
            cash: BALANCE.get(),
            limit: 50,
            max_change: 5,
        }
    }
    extern "system" fn debit(token: u64, delta: i64) -> u64 {
        BALANCE.set(BALANCE.get() + delta);
        token
    }
    extern "system" fn readback(_: u64) -> cash::Receipt {
        RESULT.get()
    }
    fn ledger() -> Checkout {
        BALANCE.set(11);
        RESULT.set(cash::Receipt::default());
        Checkout::from_services(
            &accounts::AccountsApiV1 {
                size: size_of::<accounts::AccountsApiV1>() as u32,
                version: 1,
                read,
            },
            None,
            Some(&cash::CashApiV1 {
                size: size_of::<cash::CashApiV1>() as u32,
                version: 1,
                quote,
                request: debit,
                poll: readback,
            }),
        )
        .unwrap()
    }
    fn paid() -> Site {
        let mut v = row();
        v["access"] = json!("owner");
        v["payment"] = json!({"method":"cash","amount":1});
        site(v)
    }
    fn request(key: u64, delta: i64) -> buckme::Request {
        buckme::Request::new(
            key,
            1,
            delta,
            buckme::VICKIMOD_PLAYGROUND,
            "Open case",
            buckme::ICON_GARAGE,
        )
        .unwrap()
    }
    #[test]
    fn a_quote_never_debits_and_only_one_matching_claim_can_grant_ownership() {
        let s = paid();
        let e = live(&s);
        let mut state = s.initial();
        let mut checkout = ledger();
        assert!(!s.set_grant(&mut state, 1, true));
        assert!(s.reserve(&mut state, &e, HERE, 1).is_none());
        assert!(
            s.prepare(&mut state, &e, HERE, 0, &mut checkout, request(1, -1))
                .is_none()
        );
        assert!(
            s.prepare(&mut state, &e, HERE, 1, &mut checkout, request(1, -2))
                .is_none()
        );
        let order = s
            .prepare(&mut state, &e, HERE, 1, &mut checkout, request(1, -1))
            .unwrap();
        assert_eq!(BALANCE.get(), 11);
        assert!(!s.settle(&mut state, order, &mut checkout));
        assert!(checkout.cancel(order.id()));
        assert!(!s.settle(&mut state, order, &mut checkout));
        assert_eq!(s.access(&state, 1), Access::Purchase);
        let paid = s
            .prepare(&mut state, &e, HERE, 1, &mut checkout, request(2, -1))
            .unwrap();
        assert!(!s.settle(&mut state, order, &mut checkout));
        assert!(state.locked());
        assert_eq!(checkout.submit(paid.id()), Some(Status::Pending));
        assert_eq!(BALANCE.get(), 10);
        assert!(!s.settle(&mut state, paid, &mut checkout));
        RESULT.set(cash::Receipt {
            ticket: 12,
            delta: -1,
            status: cash::OBSERVED,
            native_id: 123,
        });
        assert_eq!(checkout.poll(paid.id()), Some(Status::Matched));
        let mut restored = restore(state);
        assert!(!s.settle(&mut restored, paid, &mut checkout));
        assert!(restored.locked());
        assert!(s.settle(&mut state, paid, &mut checkout));
        assert_eq!(checkout.status(paid.id()), Some(Status::Claimed));
        assert!(!s.settle(&mut state, paid, &mut checkout));
        assert_eq!(s.access(&restore(state), 1), Access::Allowed);
        assert_eq!(s.access(&restore(state), 0), Access::Denied);
        let mut damaged = serde_json::to_value(state).unwrap();
        damaged.as_object_mut().unwrap().remove("owner");
        assert!(serde_json::from_value::<State>(damaged).is_err());
    }
}
