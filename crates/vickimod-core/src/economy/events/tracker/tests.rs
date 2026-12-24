use super::*;
#[path = "tests_fillable.rs"]
mod fillable;
#[path = "tests_sales.rs"]
mod split_sales;
use crate::economy::BAG;
use crate::economy::{inspector::tests::sample, native::Contents};
fn tracker(now: Instant) -> Tracker {
    Tracker::new(
        Context {
            revision: 9,
            epoch: 4,
            actor: 0,
            player: 0xC0000002,
            slot: "example".into(),
        },
        now,
    )
}
fn bank(n: i64) -> Snapshot {
    let mut s = sample(100).result.unwrap();
    s.held.as_mut().unwrap().bank = Some(n);
    s.held.as_mut().unwrap().secondary = Some(0);
    s
}
fn line(item: u32, delta: i64) -> Line {
    Line {
        item,
        quantity: delta.max(0),
        delta,
        ..Default::default()
    }
}
fn child(id: u32, q: i64) -> Line {
    Line {
        parent: BAG,
        slot: BAG_CONTENTS,
        ..line(id, q)
    }
}
fn event(id: u32, kind: (u32, u32), reason: u32, lines: &[Line]) -> Event {
    let mut e = Event::new(id);
    e.kind = kind.0;
    e.code = kind.1;
    e.tags[2] = reason;
    e.total = lines.len() as u32;
    e.lines[..lines.len()].copy_from_slice(lines);
    e
}
fn carry() -> Snapshot {
    let mut s = bank(10);
    s.filled_slots = 1;
    s.contents.push(Contents {
        loot: None,
        id: 0xA30000F6,
        model: 0xCC8B2EC5037E818D,
        items: vec![],
        partial: false,
        index: Default::default(),
    });
    s
}
fn pickup() -> [Event; 2] {
    [
        event(
            1900800,
            ACQUIRE,
            0,
            &[Line {
                parent: 0xADD53A2D,
                slot: 0x2A0DE6F6,
                ..line(BAG, 1)
            }],
        ),
        event(
            1901056,
            ACQUIRE,
            0,
            &[
                child(0x8F07F1C7, 11),
                child(0x961EDE90, 44),
                child(0xC7E59BAC, 1),
            ],
        ),
    ]
}
#[test]
fn pickup_survives_idle_then_drop_purges_snapshot() {
    let now = Instant::now();
    let mut t = tracker(now);
    let s = carry();
    let mut logs = vec![];
    let events = pickup();
    for batch in events.chunks(1) {
        t.step(now, &s, batch, false, &mut logs);
    }
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!(t.read(now, 4, 9).comparisons().yasmani, 5560);
    assert_eq!(t.read(now, 4, 10).inventory, 0);
    assert_eq!(t.read(now, 5, 9).inventory, 0);
    assert_eq!(t.read(now + Duration::from_secs(2), 4, 9).inventory, 0);
    let rows = t.step(
        now,
        &bank(10),
        &[event(
            2031616,
            REMOVE,
            BAG,
            &[
                child(0x8F07F1C7, -11),
                child(0x961EDE90, -44),
                child(0xC7E59BAC, -1),
                line(BAG, -1),
            ],
        )],
        false,
        &mut logs,
    );
    assert!(rows.iter().any(|s| s.contains("5560")));
    assert_eq!(t.bag.inventory, 0);
}
#[test]
fn no_orphaned_rows_ambiguous_objects_or_stale_cached_loot() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut s = carry();
    let mut logs = vec![];
    t.step(now, &s, &pickup()[1..], false, &mut logs);
    assert_eq!(t.bag.inventory, 0);
    t.step(now, &s, &pickup(), true, &mut logs);
    assert_eq!(t.bag.inventory, 0);
    t.step(now, &s, &pickup(), false, &mut logs);
    assert_eq!(t.bag.len, 3);
    s.filled_slots = 2;
    t.step(now, &s, &pickup(), false, &mut logs);
    assert_eq!(t.bag.inventory, 0);
    assert!(combine([(11, i64::MAX), (11, 1)].into_iter()).is_none());
    assert_eq!(value(&[Stack { item: 12, count: 7 }], |_| -1), None);
}
#[test]
fn prestige_debits_match_all_five_purchases_once() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    t.step(now, &bank(489740), &[], false, &mut logs);
    for (id, item, cost, after) in [
        (7471360, 0xD964B0E1, 3000, 486740),
        (7864576, 0xE0A915AD, 3650, 483090),
        (8192256, 0x6B9F99FB, 2900, 480190),
        (8519936, 0xCF5303F3, 1850, 478340),
        (8847616, 0x1CDB2CBB, 5150, 473190),
    ] {
        let mut lines = if cost == 3650 {
            vec![line(CASH, -2926), line(CASH, -724)]
        } else {
            vec![line(CASH, -cost)]
        };
        lines.push(line(item, 1));
        let mut e = event(id, PURCHASE, item, &lines);
        e.balances = [100, after, 0];
        t.step(now, &bank(after), &[e], false, &mut logs);
        assert_eq!(t.receipt.transaction, id);
        assert_eq!(t.receipt.before - t.receipt.after, cost);
    }
    assert_eq!(
        logs.iter().filter(|s| s.starts_with("bank_match")).count(),
        5
    );
}
#[test]
fn no_purchase_on_missing_item_mixed_currency_overflow_or_wrong_debit() {
    for lines in [
        vec![line(CASH, -400)],
        vec![line(CASH, -1), line(1, 1), line(CASH, 2)],
        vec![line(CASH, i64::MIN), line(1, 1)],
    ] {
        assert!(purchase(&event(3, PURCHASE, 1, &lines)).is_none());
    }
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    t.step(now, &bank(100), &[], false, &mut logs);
    let mut e = event(2, PURCHASE, 1, &[line(CASH, -10), line(1, 1)]);
    e.balances = [100, 80, 0];
    t.step(now, &bank(80), &[e], false, &mut logs);
    assert_eq!(t.receipt.kind, 0);
}
fn staged(delta: i64, n: i64) -> Line {
    Line {
        parent: 0x72151AC3,
        slot: 0xCE548CF5,
        quantity: n,
        ..line(CASH, delta)
    }
}
fn sale() -> Vec<Event> {
    let mut events = Vec::new();
    let mut total = 0;
    for (id, count, amount) in [
        (0x8F07F1C7, 11, 550),
        (0x961EDE90, 44, 3960),
        (0xC7E59BAC, 1, 1050),
        (BAG, 1, 0),
        (0x961EDE90, 25, 2250),
        (0x8F07F1C7, 10, 500),
        (BAG, 1, 0),
    ] {
        total += amount;
        let mut e = if id == BAG {
            event(1, (0x46EC9CB9, 0x518E5C1C), BAG, &[line(BAG, -1)])
        } else {
            event(
                2,
                (0x76529583, 0x644AFCBE),
                id,
                &[staged(amount, total), child(id, -count)],
            )
        };
        e.tags[0] = 0x0907BA2D;
        events.push(e);
    }
    events
}
fn post() -> Event {
    let mut e = event(
        13697280,
        (0xB5AE6C17, 0xDFADCFB3),
        0,
        &[
            staged(-8310, 0),
            Line {
                parent: 0x26457C8E,
                slot: 0x006854CF,
                ..line(CASH, 8310)
            },
        ],
    );
    e.balances = [100, 481500, 0];
    e
}
#[test]
fn yasmani_two_bags_one_credit_even_across_ticks() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    t.step(now, &bank(473190), &[], false, &mut logs);
    let mut s = bank(473190);
    s.held.as_mut().unwrap().secondary = Some(8310);
    t.step(now, &s, &sale(), false, &mut logs);
    assert_eq!(t.receipt.kind, 0);
    let rows = t.step(
        now + Duration::from_millis(1765),
        &bank(481500),
        &[post()],
        false,
        &mut logs,
    );
    assert_eq!(t.receipt.kind, vickimod_sdk::loot::SALE);
    assert_eq!(t.receipt.after - t.receipt.before, 8310);
    assert!(rows.iter().any(|s| s.contains("[5560, 2750]")));
    assert!(
        rows.iter()
            .any(|s| s.contains("5730") && s.contains("2790"))
    );
}
#[test]
fn settlement_rejects_gaps_expiry_and_unrelated_bank_credits() {
    let now = Instant::now();
    for i in 0..5 {
        let mut t = tracker(now);
        let mut logs = vec![];
        let mut s = bank(473190);
        s.held.as_mut().unwrap().secondary = Some(8310);
        t.step(now, &s, &sale()[usize::from(i == 0)..], false, &mut logs);
        let mut after = bank(if i == 2 { 481501 } else { 481500 });
        if i == 4 {
            after.held.as_mut().unwrap().secondary = None;
        }
        t.step(
            now + Duration::from_secs(if i == 1 { 11 } else { 1 }),
            &after,
            &[post()],
            i == 3,
            &mut logs,
        );
        assert_eq!(t.receipt.kind, 0);
    }
}

#[test]
fn sniper_repair_and_registration_are_three_distinct_payments() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    let balance = |cash, n| {
        let mut s = bank(n);
        s.held.as_mut().unwrap().cash = Some(cash);
        s
    };
    let bucket = |n| Line {
        parent: 0x26457C8E,
        slot: 0x006854CF,
        ..line(CASH, n)
    };
    t.step(now, &balance(11548, 495814), &[], false, &mut logs);
    let mut sale = event(
        22085888,
        PURCHASE,
        0xCF5303F3,
        &[bucket(-1850), line(0xCF5303F3, 1)],
    );
    sale.balances = [11548, 493964, 0];
    sale.source_kind = 7;
    t.step(now, &balance(11548, 493964), &[sale], false, &mut logs);
    assert_eq!(t.debit.amount(), Some(1850));
    let mut repair = event(
        26804224,
        (0xC2ED5A52, 0x05A6C39D),
        0x598EF90A,
        &[Line {
            parent: 0xED7F9A66,
            slot: 0xF8248DC6,
            quantity: 11328,
            ..line(CASH, -220)
        }],
    );
    repair.balances = [11328, 493964, 0];
    repair.source_kind = 1;
    t.step(now, &balance(11328, 493964), &[repair], false, &mut logs);
    assert!(t.debit.resembles_vehicle_repair());
    assert_eq!(t.debit.amount(), Some(220));
    let mut reg = event(
        26869760,
        PURCHASE,
        0x0881C14E,
        &[
            bucket(-10150),
            Line {
                parent: 0x00FC0216,
                slot: 0x9E5F7B71,
                quantity: 35115,
                ..line(CASH, -350)
            },
            line(0x0881C14E, 1),
        ],
    );
    reg.balances = [11328, 483464, 0];
    reg.source_kind = 11;
    let rows = t.step(
        now,
        &balance(11328, 483464),
        std::slice::from_ref(&reg),
        false,
        &mut logs,
    );
    assert!(t.debit.resembles_motorcycle_registration());
    assert_eq!(t.debit.parts, [10150, 350]);
    assert_eq!(t.debit.amount(), Some(10500));
    assert_eq!(t.receipt.transaction, 26869760);
    assert!(rows.iter().any(|l| l.contains("10150 + 350")));
    let check =
        |events: &[Event]| payments::single(0, [11328, 493964, 0], [11328, 483464, 0], events);
    assert!(check(&[reg.clone(), reg.clone()]).is_none());
    reg.lines[1].parent = 0x26457C8E;
    reg.lines[1].slot = 0x006854CF;
    assert!(check(&[reg]).is_none());
    t.step(now, &balance(11328, 483464), &[], true, &mut logs);
    assert_eq!(t.debit.transaction, 0);
}
