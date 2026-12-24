use super::*;
use std::cell::Cell;
use vickimod_sdk::accounts::{self, Account, AccountsApiV1};

const CURB: Vec3 = Vec3::new(1., 2., 3.);
const GARAGE: Vec3 = Vec3::new(4., 5., 6.);
thread_local! {
    static WALLET: Cell<i64> = const { Cell::new(7) };
    static BANK: Cell<i64> = const { Cell::new(800) };
    static ACTIVE_TAB: Cell<bool> = const { Cell::new(false) };
    static CASH_RECEIPT: Cell<cash::Receipt> = Cell::default();
    static BANK_RECEIPT: Cell<buckme::Receipt> = Cell::default();
    static REQUESTS: Cell<u64> = const { Cell::new(0) };
}
extern "system" fn read() -> accounts::Snapshot {
    accounts::Snapshot {
        actor: 1,
        inventory: 3,
        cash: Account::new(1, accounts::CHARACTER, Some(WALLET.get()), Some(20000)),
        chequing: Account::new(2, accounts::SHARED, Some(BANK.get()), Some(500000)),
        ..Default::default()
    }
}
extern "system" fn bank(request: buckme::Request) -> u64 {
    let token = REQUESTS.get() + 1;
    REQUESTS.set(token);
    BANK_RECEIPT.set(buckme::Receipt {
        token,
        request,
        trial: buckme::Trial {
            slot: 1,
            sequence: 1,
            actor: request.actor,
            status: buckme::QUEUED,
            before: BANK.get(),
            expected: BANK.get() + request.delta,
            delta: request.delta,
            ..Default::default()
        },
        ..Default::default()
    });
    token
}
extern "system" fn poll_bank(_: u64) -> buckme::Receipt {
    latest()
}
extern "system" fn latest() -> buckme::Receipt {
    BANK_RECEIPT.get()
}
extern "system" fn quote() -> cash::Quote {
    if !ACTIVE_TAB.get() {
        return cash::Quote::default();
    }
    cash::Quote {
        token: REQUESTS.get() + 1,
        actor: 1,
        inventory: 3,
        cash: WALLET.get(),
        limit: 20000,
        max_change: 1,
    }
}
extern "system" fn debit(ticket: u64, delta: i64) -> u64 {
    REQUESTS.set(REQUESTS.get() + 1);
    CASH_RECEIPT.set(cash::Receipt {
        ticket,
        delta,
        status: cash::CONFIRMING,
        native_id: 0,
    });
    ticket
}
extern "system" fn poll_cash(_: u64) -> cash::Receipt {
    CASH_RECEIPT.get()
}
fn start() -> (Booth, Saved) {
    WALLET.set(7);
    BANK.set(800);
    ACTIVE_TAB.set(false);
    REQUESTS.set(0);
    let cash = &cash::CashApiV1 {
        size: size_of::<cash::CashApiV1>() as u32,
        version: 1,
        quote,
        request: debit,
        poll: poll_cash,
    };
    let ledger = Checkout::from_services(
        &AccountsApiV1 {
            size: size_of::<AccountsApiV1>() as u32,
            version: 1,
            read,
        },
        Some(&buckme::RequestsV1 {
            size: size_of::<buckme::RequestsV1>() as u32,
            version: 1,
            request: bank,
            poll: poll_bank,
            latest,
        }),
        Some(cash),
    );
    let mut booth = Booth {
        ledger,
        cash: Some(cash),
        ..Default::default()
    };
    let mut saved = Saved::default();
    saved.restored();
    booth.reset(saved.generation);
    (booth, saved)
}
fn pay_bank() {
    let mut r = latest();
    r.trial.status = buckme::MATCHED;
    r.trial.transaction = 0x140000;
    r.submitted = 1;
    r.report = 0x140100;
    BANK.set(r.trial.expected);
    BANK_RECEIPT.set(r);
}
fn restore(saved: Saved) -> Saved {
    let bytes = serde_json::to_vec(&saved).unwrap();
    let mut data: Saved = serde_json::from_slice(&bytes).unwrap();
    assert!(data.valid());
    assert_eq!(data.generation, 0);
    data.restored();
    data
}

#[test]
fn cash_waits_for_quote_and_both_permits_follow_the_purchaser() {
    let (mut b, mut s) = start();
    let now = Instant::now();
    assert!(b.prepare(&s, 1, Method::Cash, CURB));
    b.advance(&mut s, now, false);
    assert_eq!(b.stage, Stage::Offered);
    b.advance(&mut s, now, true);
    b.advance(&mut s, now, true);
    assert_eq!(b.stage, Stage::Waiting);
    assert_eq!(REQUESTS.get(), 0);
    ACTIVE_TAB.set(true);
    b.advance(&mut s, now, false);
    assert_eq!(b.stage, Stage::Pending);
    assert!(!b.abandon());
    assert_eq!(s.holders[1], [Permit::Locked, Permit::Available]);
    assert!(!b.prepare(&s, 1, Method::Checking, GARAGE));
    let r = CASH_RECEIPT.get();
    assert_eq!(r.delta, -1);
    CASH_RECEIPT.set(cash::Receipt {
        native_id: 42,
        status: cash::OBSERVED,
        ..r
    });
    WALLET.set(6);
    b.advance(&mut s, now, true);
    assert_eq!(b.stage, Stage::Delivered);
    assert_eq!(s.holders[1], [Permit::Owned(CURB), Permit::Available]);
    assert!(!b.prepare(&s, 1, Method::Cash, CURB));
    assert!(b.prepare(&s, 1, Method::Checking, GARAGE));
    b.advance(&mut s, now, true);
    assert_eq!(latest().request.delta, -1);
    b.advance(&mut s, now, true);
    assert_eq!(b.stage, Stage::Pending);
    pay_bank();
    b.advance(&mut s, now, false);
    b.advance(&mut s, now, true);
    assert_eq!(b.stage, Stage::Delivered);
    let data = restore(s);
    b.reset(data.generation);
    assert_eq!(data.holders[0], [Permit::Available; 2]);
    assert_eq!(
        data.holders[1],
        [Permit::Owned(CURB), Permit::Owned(GARAGE)]
    );
    assert!(!b.prepare(&data, 1, Method::Checking, GARAGE));
    assert_eq!((REQUESTS.get(), WALLET.get(), BANK.get()), (2, 6, 799));
}

#[test]
fn entry_debit_keeps_both_existing_permits_without_replay() {
    let (mut b, mut s) = start();
    s.holders[1] = [Permit::Owned(CURB), Permit::Owned(GARAGE)];
    let prior = s.holders;
    assert!(b.prepare_order(&s, 1, Method::Checking, CURB, true));
    let now = Instant::now();
    b.advance(&mut s, now, true);
    assert_eq!(b.stage, Stage::Pending);
    pay_bank();
    b.advance(&mut s, now, false);
    assert_eq!(b.stage, Stage::Delivered);
    assert_eq!(s.holders, prior);
    assert!(!b.prepare_order(&s, 1, Method::Checking, CURB, true));
    assert_eq!((REQUESTS.get(), BANK.get()), (1, 799));
}
#[test]
fn previews_cancel_and_expire_without_charging() {
    let (mut b, mut s) = start();
    for method in [Method::Cash, Method::Checking] {
        assert!(b.prepare(&s, 1, method, CURB));
        assert!(b.abandon());
        b.advance(&mut s, Instant::now(), true);
        assert_eq!(b.stage, Stage::Cancelled);
        assert!(b.prepare(&s, 1, method, CURB));
        b.advance(&mut s, Instant::now() + Duration::from_secs(61), true);
        assert_eq!(b.stage, Stage::Cancelled);
    }
    assert!(b.prepare(&s, 1, Method::Cash, CURB));
    b.advance(&mut s, Instant::now(), true);
    ACTIVE_TAB.set(true);
    b.advance(&mut s, Instant::now() + Duration::from_secs(30), false);
    assert_eq!(b.stage, Stage::Cancelled);
    assert_eq!(REQUESTS.get(), 0);
    assert!(s.empty());
}

#[test]
fn definite_cancel_unlocks_but_a_missing_report_keeps_the_lock() {
    let (mut b, mut s) = start();
    let now = Instant::now();
    assert!(b.prepare(&s, 1, Method::Checking, GARAGE));
    b.advance(&mut s, now, true);
    let mut r = latest();
    r.trial.status = buckme::CANCELLED;
    BANK_RECEIPT.set(r);
    b.advance(&mut s, now, false);
    assert_eq!(b.stage, Stage::Cancelled);
    assert!(s.empty());
    assert!(b.prepare(&s, 1, Method::Checking, GARAGE));
    b.advance(&mut s, now, true);
    pay_bank();
    BANK_RECEIPT.set(buckme::Receipt {
        report: 0,
        ..latest()
    });
    b.advance(&mut s, now, false);
    assert_eq!(b.stage, Stage::Locked);
    assert_eq!(s.holders[1][1], Permit::Locked);
    assert!(!b.prepare(&s, 1, Method::Checking, GARAGE));
    assert_eq!(REQUESTS.get(), 2);
}

#[test]
fn replacing_a_world_never_delivers_a_late_receipt() {
    let (mut b, mut s) = start();
    let now = Instant::now();
    assert!(b.prepare(&s, 1, Method::Checking, GARAGE));
    b.advance(&mut s, now, true);
    let mut reloaded = restore(s);
    pay_bank();
    b.advance(&mut reloaded, now, false);
    assert_eq!(b.stage, Stage::Idle);
    assert_eq!(reloaded.holders[1][1], Permit::Locked);
    assert!(!b.prepare(&reloaded, 1, Method::Checking, GARAGE));
    assert_eq!(REQUESTS.get(), 1);
}

#[test]
fn invalid_owner_position_balance_or_unloaded_world_refuses_offer() {
    let (mut b, mut s) = start();
    assert!(!b.prepare(&Saved::default(), 1, Method::Cash, CURB));
    assert!(!b.prepare(&s, 0, Method::Cash, CURB));
    assert!(!b.prepare(&s, 2, Method::Cash, CURB));
    assert!(!b.prepare(&s, 1, Method::Checking, Vec3::ZERO));
    WALLET.set(0);
    assert!(!b.prepare(&s, 1, Method::Cash, CURB));
    s.holders[0][0] = Permit::Owned(Vec3::new(123456., 2., 1.));
    assert!(!s.valid());
    assert_eq!(REQUESTS.get(), 0);
}

#[test]
fn after_reload_only_the_owner_can_inspect_nearby_permits() {
    let mut s = Saved::default();
    s.holders[1] = [Permit::Owned(CURB), Permit::Owned(CURB)];
    let mut data = restore(s);
    assert!(data.marker(0, CURB).is_none());
    assert_eq!(
        data.marker(1, CURB),
        Some((CURB, "Curb and garage permits valid"))
    );
    data.holders[1][1] = Permit::Owned(GARAGE);
    assert_eq!(
        data.marker(1, GARAGE),
        Some((GARAGE, "Garage permit valid"))
    );
    assert!(data.marker(1, Vec3::new(100., 2., 1.)).is_none());
}

#[test]
fn review_selects_once_without_approving_or_replaying() {
    for (method, page) in [(Method::Cash, 1), (Method::Checking, 2)] {
        let (mut b, mut s) = start();
        assert!(b.prepare_review(&s, 1, method, CURB));
        assert!(!b.prepare_review(&s, 1, method, CURB));
        let now = Instant::now();
        assert!(!b.handoff(now, false, |_| panic!()));
        assert!(b.handoff(now, true, |p| p == page));
        b.advance(&mut s, now, true);
        assert!(!b.handoff(now, true, |_| panic!()));
        if method == Method::Cash {
            assert_eq!(b.stage, Stage::Waiting);
            assert_eq!(REQUESTS.get(), 0);
            ACTIVE_TAB.set(true);
            b.advance(&mut s, now, false);
        }
        assert_eq!(b.stage, Stage::Pending);
        assert_eq!((REQUESTS.get(), WALLET.get(), BANK.get()), (1, 7, 800));
        assert!(b.evidence()["receipt"].is_null());
    }
}

#[test]
fn review_timeout_cancel_stale_world_or_unavailable_page_never_submits() {
    for reason in 0..4 {
        let (mut b, mut s) = start();
        assert!(b.prepare_review(&s, 1, Method::Cash, CURB));
        let now = Instant::now();
        match reason {
            0 => assert!(b.abandon()),
            1 => assert!(!b.handoff(now + Duration::from_secs(61), true, |_| panic!())),
            2 => assert!(!b.handoff(now, true, |_| false)),
            _ => s.restored(),
        }
        b.advance(&mut s, now, false);
        assert!(!b.active());
        assert_eq!(REQUESTS.get(), 0);
        assert!(s.empty());
    }
}
