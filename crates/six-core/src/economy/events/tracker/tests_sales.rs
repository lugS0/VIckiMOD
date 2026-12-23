//! Mixed carried loot sold to one buyer, one selection per category.
//! Totals and stack changes reproduce the on-screen amounts without game files.
use super::*;
use six_sdk::loot::FILLABLE_BAG;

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
        (six_sdk::loot::WEED, 5, 1500),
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
            .any(|r| r.contains("3 credits [5400, 1500, 2490]"))
    );
    assert_eq!(
        t.receipt,
        Settlement {
            kind: six_sdk::loot::SALE,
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
