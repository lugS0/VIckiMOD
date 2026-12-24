//! Mixed carried loot sold to one buyer, one selection per category.
//! Totals and stack changes reproduce the on-screen amounts without game files.
use super::*;
use vickimod_sdk::loot::FILLABLE_BAG;

fn balance(checking: i64, staged: i64) -> Snapshot {
    let mut s = bank(checking);
    let h = s.held.as_mut().unwrap();
    h.cash = Some(10611);
    h.secondary = Some(staged);
    s
}

fn mixed() -> Vec<Event> {
    let mut total = 0;
    let mut items = Vec::new();
    for (item, count, value) in [
        (0x0E75D177, 6, 5400),
        (vickimod_sdk::loot::WEED, 5, 1500),
        (0xC7E59BAC, 1, 1050),
        (0xF0C21B48, 6, 1260),
        (0x961EDE90, 2, 180),
    ] {
        total += value;
        let mut e = event(
            items.len() as u32 + 1,
            (0x76529583, 0x644AFCBE),
            item,
            &[
                staged(value, total),
                Line {
                    parent: FILLABLE_BAG,
                    ..child(item, -count)
                },
            ],
        );
        e.origin = 0xD058_819F;
        e.tags[0] = 0x0907BA2D;
        e.balances = [10611, 459509, 0];
        items.push(e);
    }
    let mut remove = event(
        6,
        (0x46EC9CB9, 0x518E5C1C),
        FILLABLE_BAG,
        &[line(FILLABLE_BAG, -1)],
    );
    remove.tags[0] = 0x0907BA2D;
    remove.balances = [10611, 459509, 0];
    items.push(remove);
    items
}

fn credits() -> [Event; 3] {
    [(7, 5400, 3990), (8, 1500, 2490), (9, 2490, 0)].map(|(id, amount, remaining)| {
        let mut e = post();
        e.origin = 0xD058_819F;
        e.id = id;
        e.balances = [10611, 468899 - remaining, 0];
        e.lines[0] = staged(-amount, remaining);
        e.lines[1].delta = amount;
        e.lines[1].quantity = 14640 - remaining;
        e
    })
}

#[test]
fn one_container_three_credits_across_ticks() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    let items = mixed();
    t.step(now, &balance(459509, 0), &[], false, &mut logs);
    for (amount, events) in [
        (5400, &items[0..1]),
        (6900, &items[1..2]),
        (9390, &items[2..]),
    ] {
        t.step(now, &balance(459509, amount), events, false, &mut logs);
    }
    let posts = credits();
    for e in &posts[..2] {
        let s = balance(e.balances[1], e.lines[0].quantity);
        t.step(now, &s, std::slice::from_ref(e), false, &mut logs);
        let rows = t.step(now, &s, &[], false, &mut logs);
        assert!(rows.iter().any(|r| r.contains("awaiting BuckMe")));
        assert_eq!(t.receipt, Settlement::default());
    }
    let rows = t.step(now, &balance(468899, 0), &posts[2..], false, &mut logs);
    assert!(
        rows.iter()
            .any(|r| r.contains("3 transfers [5400, 1500, 2490]"))
    );
    assert_eq!(
        t.receipt,
        Settlement {
            kind: vickimod_sdk::loot::SALE,
            actor: 0,
            transaction: 9,
            reports: 5,
            before: 459509,
            after: 468899,
        }
    );
    t.step(now, &balance(468899, 0), &posts[2..], false, &mut logs);
    assert_eq!(
        logs.iter()
            .filter(|l| l.starts_with("sale_transfer "))
            .count(),
        3
    );
    assert_eq!(
        logs.iter()
            .filter(|l| l.starts_with("sale_settled "))
            .count(),
        1
    );
    assert!(!logs.iter().any(|l| l.starts_with("sale_unresolved ")));
}

#[test]
fn grouped_transfers_reconcile_individual_reports_and_last_snapshot() {
    let now = Instant::now();
    let mut t = tracker(now);
    let mut logs = vec![];
    t.step(now, &balance(459509, 0), &[], false, &mut logs);
    let mut events = mixed();
    events.extend(credits());
    t.step(now, &balance(468899, 0), &events, false, &mut logs);
    assert_eq!(t.receipt.transaction, 9);
    assert_eq!(t.receipt.after - t.receipt.before, 9390);
}

#[test]
fn split_sale_rejects_wrong_stack_missing_report_and_unrelated_changes() {
    let now = Instant::now();
    for case in 0..15 {
        let mut t = tracker(now);
        let mut logs = vec![];
        t.step(now, &balance(459509, 9390), &mixed(), false, &mut logs);
        let mut posts = credits().to_vec();
        let mut end = balance(468899, 0);
        match case {
            0 => posts[0].lines[0].quantity += 1,
            1 => posts[0].lines[1].parent = 0,
            2 => posts[0].balances[1] += 1,
            3 => posts[1].id = 7,
            4 => {
                posts.remove(1);
            }
            5 => posts[2].lines[1].delta += 1,
            6 => posts[1].lines[0].delta = i64::MIN,
            7 => end.held.as_mut().unwrap().cash = Some(10610),
            8 => end.held.as_mut().unwrap().secondary = Some(1),
            9 => posts.push(event(10, PURCHASE, 0, &[line(CASH, -1)])),
            10 => posts[1].lines[1].delta = i64::MAX,
            11 => posts.push(posts[2].clone()),
            12 => posts[0].id = u32::MAX,
            13 => posts[1].balances[0] += 1,
            14 => posts[0].origin = 0x072B_3FF4,
            _ => unreachable!(),
        }
        t.step(now, &end, &posts, false, &mut logs);
        assert_eq!(t.receipt, Settlement::default(), "case {case}");
        assert!(!logs.iter().any(|l| l.starts_with("sale_settled ")));
    }
}

#[test]
fn partial_sale_lost_after_inconsistent_sample_drop_or_expiry() {
    let now = Instant::now();
    for case in 0..4 {
        let mut t = tracker(now);
        let mut logs = vec![];
        let posts = credits();
        t.step(now, &balance(459509, 9390), &mixed(), false, &mut logs);
        t.step(now, &balance(464909, 3990), &posts[..1], false, &mut logs);
        let mut s = balance(464909, 3990);
        let later = now + Duration::from_secs(if case == 0 { 10 } else { 1 });
        if case == 1 {
            s.held.as_mut().unwrap().bank = Some(464910);
        }
        if case == 2 {
            s.held.as_mut().unwrap().secondary = Some(3989);
        }
        t.step(later, &s, &[], case == 3, &mut logs);
        t.step(later, &balance(468899, 0), &posts[1..], false, &mut logs);
        assert_eq!(t.receipt, Settlement::default(), "case {case}");
    }
}

// Three bags, two phone entries, three internal transfers. The first pair
// shares a single post-transfer checking balance in the same poll.
fn three_bags() -> Vec<Event> {
    let mut items = vec![];
    let mut total = 0;
    for (item, count, amount) in [
        (0x0E75D177, 2, 1800),
        (vickimod_sdk::loot::WEED, 3, 900),
        (vickimod_sdk::loot::WEED, 13, 3900),
        (vickimod_sdk::loot::WEED, 10, 3000),
    ] {
        total += amount;
        items.push(event(
            items.len() as u32 + 1,
            (0x76529583, 0x644AFCBE),
            item,
            &[staged(amount, total), child(item, -count)],
        ));
        if item == vickimod_sdk::loot::WEED {
            items.push(event(
                items.len() as u32 + 1,
                (0x46EC9CB9, 0x518E5C1C),
                BAG,
                &[line(BAG, -1)],
            ));
        }
    }
    for e in &mut items {
        e.origin = 0x072B_3FF4;
        e.tags[0] = 0x0907BA2D;
    }
    items
}

fn split_posts() -> [Event; 3] {
    [
        (8, 838, 8762, 15000, 470221),
        (9, 962, 7800, 962, 470221),
        (10, 7800, 0, 8762, 478021),
    ]
    .map(|(id, value, remaining, quantity, checking)| {
        let mut e = post();
        e.id = id;
        e.origin = 0x072B_3FF4;
        e.balances = [10611, checking, 0];
        e.lines[0] = staged(-value, remaining);
        if id != 8 {
            e.lines[1].parent = 0x33894998;
            e.lines[1].slot = 0x81CC2559;
        }
        e.lines[1].quantity = quantity;
        e.lines[1].delta = value;
        e
    })
}

#[test]
fn yasmani_three_bags_split_across_checking_stacks() {
    let now = Instant::now();
    let mut t = tracker(now);
    t.context.actor = 1;
    let mut logs = vec![];
    t.step(now, &balance(468421, 0), &[], false, &mut logs);
    t.step(now, &balance(468421, 9600), &three_bags(), false, &mut logs);
    let posts = split_posts();
    let partial = t.step(now, &balance(470221, 7800), &posts[..2], false, &mut logs);
    assert_eq!(t.receipt, Settlement::default());
    assert!(
        partial.iter().any(|r| r.contains("1800 / 9600")),
        "{logs:?}"
    );
    let rows = t.step(now, &balance(478021, 0), &posts[2..], false, &mut logs);
    assert_eq!(
        t.receipt,
        Settlement {
            kind: vickimod_sdk::loot::SALE,
            actor: 1,
            transaction: 10,
            reports: 4,
            before: 468421,
            after: 478021,
        }
    );
    assert!(rows.iter().any(|r| r.contains("[2700, 3900, 3000]")));
    assert!(
        rows.iter()
            .any(|r| r.contains("3 transfers [838, 962, 7800]"))
    );
    assert_eq!(
        logs.iter()
            .filter(|l| l.starts_with("sale_settled "))
            .count(),
        1
    );
}

#[test]
fn one_award_can_cross_a_stack_boundary_with_shared_or_running_balances() {
    for running in [false, true] {
        let now = Instant::now();
        let mut t = tracker(now);
        t.context.actor = 1;
        let mut logs = vec![];
        t.step(
            now,
            &balance(468421, 1800),
            &three_bags()[..1],
            false,
            &mut logs,
        );
        let mut posts = split_posts();
        posts[0].lines[0].quantity = 962;
        posts[1].lines[0].quantity = 0;
        if running {
            posts[0].balances[1] = 469259;
        }
        t.step(now, &balance(470221, 0), &posts[..2], false, &mut logs);
        assert_eq!(t.receipt.transaction, 9);
        assert_eq!(t.receipt.reports, 1);
        assert_eq!(t.receipt.after - t.receipt.before, 1800);
    }
}

#[test]
fn inconsistent_split_never_becomes_a_receipt() {
    for case in 0..9 {
        let now = Instant::now();
        let mut t = tracker(now);
        t.context.actor = 1;
        let mut logs = vec![];
        t.step(now, &balance(468421, 9600), &three_bags(), false, &mut logs);
        let mut p = split_posts();
        match case {
            0 => p[0].balances[1] -= 1,
            1 => p[1].balances[1] += 1,
            2 => p[1].lines[1].slot = p[0].lines[1].slot,
            3 => p[2].lines[1].quantity += 1,
            4 => p[2].id = p[1].id,
            5 => p[1].lines[0].quantity -= 1,
            6 => {
                p[1].lines[1].parent = p[0].lines[1].parent;
                p[1].lines[1].slot = p[0].lines[1].slot;
                p[1].lines[1].quantity += 15000;
            }
            7 => {
                // A shared balance cannot predict a report from another poll.
                t.step(now, &balance(469259, 8762), &p[..1], false, &mut logs);
            }
            8 => p[2].lines[1].item = vickimod_sdk::loot::WEED,
            _ => unreachable!(),
        }
        let first = usize::from(case == 7);
        t.step(now, &balance(470221, 7800), &p[first..2], false, &mut logs);
        t.step(now, &balance(478021, 0), &p[2..], false, &mut logs);
        assert_eq!(t.receipt, Settlement::default(), "case {case}");
        assert!(logs.iter().any(|l| l.starts_with("sale_unresolved ")));
    }
}
