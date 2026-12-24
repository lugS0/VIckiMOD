use super::*;
use vickimod_sdk::loot::{COLLECTION, FILLABLE_BAG, OBJECT};

const JEWELRY: u32 = 0x961EDE90;
fn new_bag() -> Event {
    event(
        1,
        (0x33535186, 0xC53CD33B),
        0,
        &[Line {
            parent: 0xADD53A2D,
            slot: 0x2A0DE6F6,
            ..line(FILLABLE_BAG, 1)
        }],
    )
}
fn collect(id: u32, item: u32, quantity: i64) -> Event {
    event(
        id,
        (0x97039A97, 0xC53CD33B),
        item,
        &[Line {
            parent: FILLABLE_BAG,
            quantity,
            ..child(item, 1)
        }],
    )
}

#[test]
fn lucia_loots_a_new_bag_then_drops_reacquires_and_stores_it() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut s = carry();
    s.contents[0].id = 0xA300040C;
    let mut logs = vec![];
    let rows = t.step(now, &s, &[new_bag()], false, &mut logs);
    assert!(rows.iter().any(|l| l.contains("New bag")));
    assert_eq!(t.bag.inventory, 0xA300040C);
    assert_eq!(t.bag.len, 0);
    t.step(
        now,
        &s,
        &[
            collect(2, JEWELRY, 1),
            collect(3, JEWELRY, 2),
            collect(4, JEWELRY, 3),
        ],
        false,
        &mut logs,
    );
    assert_eq!(t.bag.stacks[0].count, 3);
    t.step(now, &bank(10), &[], false, &mut logs);
    assert_eq!(t.read(now, 4, 9).inventory, 0);
    t.step(
        now,
        &s,
        &[
            collect(5, 0x0E75D177, 1),
            collect(6, 0xFAEF2A6A, 1),
            collect(7, 0x4D394EFD, 1),
            collect(8, JEWELRY, 4),
            collect(9, 0xC7E59BAC, 1),
            collect(10, 0xC7E59BAC, 2),
            collect(11, 0xC7E59BAC, 3),
        ],
        false,
        &mut logs,
    );
    let full = t.bag;
    assert_eq!((full.source, full.len), (COLLECTION, 5));
    let items = full.contents().unwrap();
    assert_eq!(items.iter().map(|s| s.count).sum::<i64>(), 10);
    let rows = |sign| {
        items
            .iter()
            .map(|s| Line {
                parent: FILLABLE_BAG,
                ..child(s.item, sign * s.count)
            })
            .collect::<Vec<_>>()
    };
    let mut drop = rows(-1);
    drop.push(line(FILLABLE_BAG, -1));
    t.step(
        now,
        &bank(10),
        &[event(12, REMOVE, FILLABLE_BAG, &drop)],
        false,
        &mut logs,
    );
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!(t.bag.inventory, 0);
    let mut root = new_bag().lines[0];
    t.step(
        now,
        &s,
        &[
            event(13, ACQUIRE, 0, &[root]),
            event(14, ACQUIRE, 0, &rows(1)),
        ],
        false,
        &mut logs,
    );
    assert_eq!(t.bag.source, PICKUP);
    assert_eq!(t.bag.contents(), Some(items));
    root.parent = 0xD9F82267;
    root.slot = 0x487186BE;
    root.delta = 0;
    t.step(
        now,
        &s,
        &[event(15, (0xB5AE6C17, 0xDFADCFB3), 0, &[root])],
        false,
        &mut logs,
    );
    assert_eq!(t.bag.inventory, 0);
}
#[test]
fn reject_gaps_duplicate_additions_and_unobserved_baselines() {
    let now = Instant::now();
    let s = carry();
    let mut logs = vec![];
    for (events, lost) in [
        (vec![collect(1, JEWELRY, 1)], false),
        (vec![new_bag(), collect(2, JEWELRY, 2)], false),
        (
            vec![new_bag(), collect(2, JEWELRY, 1), collect(3, JEWELRY, 1)],
            false,
        ),
        (vec![new_bag(), collect(2, JEWELRY, 1)], true),
    ] {
        let mut t = tracker(now);
        t.step(now, &s, &events, lost, &mut logs);
        assert_eq!(t.bag.inventory, 0);
    }
    let mut t = tracker(now);
    t.step(
        now,
        &s,
        &[new_bag(), collect(2, JEWELRY, 1)],
        false,
        &mut logs,
    );
    let mut other = carry();
    other.contents[0].id += 1;
    t.step(now, &other, &[], false, &mut logs);
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!(t.bag.inventory, 0);
}
#[test]
fn object_rows_and_carrier_tree_are_alternatives() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut s = carry();
    let mut logs = vec![];
    let stack = crate::economy::storage::Stack {
        item: JEWELRY,
        class_tag: None,
        slot: BAG_CONTENTS,
        count: 4,
        root: false,
    };
    s.contents[0].index.stacks.push(stack);
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!(t.bag.source, OBJECT);
    s.index.bags.push((0x2A0DE6F6, FILLABLE_BAG, vec![stack]));
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!((t.bag.source, t.bag.stacks[0].count), (TREE, 4));
    s.index.bags.clear();
    s.contents[0].index.partial = true;
    t.step(now, &s, &[], false, &mut logs);
    assert_eq!(t.bag.inventory, 0);
}

#[test]
fn weed_equipment_survives_prop_samples_without_publishing_an_unconfirmed_bag() {
    use vickimod_sdk::loot::WEED;
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    for count in 1..=10 {
        let hidden = matches!(count, 1 | 9);
        let mut s = carry();
        s.contents[0].id = 0xA3000329;
        if hidden {
            s.contents.clear();
            s.carried = crate::economy::Carried::Object {
                model: 0x6617D8869E9FB710,
                inventory: None,
            };
        }
        let stack = crate::economy::storage::Stack {
            item: WEED,
            class_tag: None,
            slot: BAG_CONTENTS,
            count,
            root: false,
        };
        s.index.bags.push((0x2A0DE6F6, FILLABLE_BAG, vec![stack]));
        let mut events = Vec::new();
        if count == 1 {
            events.push(new_bag());
        }
        events.push(collect(count as u32 + 1, WEED, count));
        let rows = t.step(now, &s, &events, false, &mut logs);
        if hidden {
            assert_eq!(t.read(now, 4, 9).inventory, 0);
            assert_eq!(t.equipment[0].count, count);
            assert!(rows.iter().any(|r| r.contains("ID pending")));
        } else {
            assert_eq!(
                (t.bag.inventory, t.bag.len, t.bag.stacks[0].count),
                (0xA3000329, 1, count)
            );
        }
    }
    assert!(!logs.iter().any(|l| l.contains("bag_link_reset")));
    assert_eq!(
        logs.iter()
            .filter(|l| l.contains("loot_prop_candidate"))
            .count(),
        2
    );
    let plan =
        vickimod_sdk::loot_spawn::Plan::from_bag(vickimod_sdk::math::Vec3::ZERO, &t.bag).unwrap();
    assert_eq!(
        plan.items(),
        &[Stack {
            item: WEED,
            count: 10
        }]
    );
}

#[test]
fn tyrone_sale_ten_items_one_transfer() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    let mut award = event(
        18088192,
        (0x76529583, 0x644AFCBE),
        vickimod_sdk::loot::WEED,
        &[
            staged(6000, 6000),
            Line {
                parent: FILLABLE_BAG,
                ..child(vickimod_sdk::loot::WEED, -10)
            },
        ],
    );
    let mut remove = event(
        18088448,
        (0x46EC9CB9, 0x518E5C1C),
        FILLABLE_BAG,
        &[line(FILLABLE_BAG, -1)],
    );
    award.tags[0] = 0x909572CC;
    remove.tags[0] = 0x909572CC;
    t.step(now, &bank(489814), &[], false, &mut logs);
    let mut mid = bank(489814);
    mid.held.as_mut().unwrap().secondary = Some(6000);
    t.step(now, &mid, &[award, remove], false, &mut logs);
    assert_eq!(t.receipt.kind, 0);
    let mut p = post();
    p.id = 18153728;
    p.lines[0] = staged(-6000, 0);
    p.lines[1].delta = 6000;
    p.lines[1].quantity = 12000;
    p.balances[1] = 495814;
    t.step(now, &bank(495814), &[p], false, &mut logs);
    assert_eq!(
        (t.receipt.kind, t.receipt.after - t.receipt.before),
        (vickimod_sdk::loot::SALE, 6000)
    );
    assert_eq!(t.debit.transaction, 0);
}
