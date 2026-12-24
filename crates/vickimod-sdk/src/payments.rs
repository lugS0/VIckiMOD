//! Validation payments. Only [Checkout::take_settlement] consumes a matched order.
//! Never grant goods or infer a named statement entry from a [Debit] observation.
use crate::{accounts, buckme, cash};
use std::collections::BTreeMap;

pub const WALLET: u32 = 1;
pub const CHEQUING: u32 = 2;

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Debit {
    /// Zero means unavailable.
    pub method: u32,
    pub actor: u32,
    pub transaction: u32,
    /// Raw game reason and source, neither identifies a merchant.
    pub reason: u32,
    pub source_kind: u32,
    pub stacks: u32,
    pub before: i64,
    pub after: i64,
    /// Positive component amounts, in report order. A split is one payment.
    pub parts: [i64; 2],
}
impl Debit {
    pub fn amount(self) -> Option<i64> {
        if self.transaction == 0
            || self.after < 0
            || self.reason == 0
            || !matches!((self.method, self.stacks), (WALLET, 1) | (CHEQUING, 1..=2))
        {
            return None;
        }
        let [a, b] = self.parts;
        if a <= 0 || b < 0 || (self.stacks == 2) != (b > 0) {
            return None;
        }
        let amount = a.checked_add(b)?;
        (self.before.checked_sub(self.after)? == amount).then_some(amount)
    }

    /// Matches observed 1.0.2.1 examples only. No merchant attribution.
    pub fn resembles_vehicle_repair(self) -> bool {
        self.method == WALLET
            && self.reason == 0x598EF90A
            && self.source_kind == 1
            && self.amount().is_some()
    }
    pub fn resembles_motorcycle_registration(self) -> bool {
        self.method == CHEQUING
            && self.reason == 0x0881C14E
            && self.source_kind == 11
            && self.amount().is_some()
    }
}

#[repr(C)]
pub struct PaymentsApiV1 {
    pub size: u32,
    pub version: u32,
    pub last_debit: extern "system" fn() -> Debit,
}

#[cfg(windows)]
pub fn resolve() -> Option<&'static PaymentsApiV1> {
    // SAFETY: this versioned getter returns a resident PaymentsApiV1 table.
    unsafe {
        crate::extension::table(
            c"vickimod_core_payments_v1",
            1,
            crate::extension::Layout::Prefix,
        )
    }
}
/// Select exactly one route. A failed route must never fall back to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Checking,
    Cash,
}

/// One nonzero key per merchant and logical payment for the entire Core session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OrderId {
    label: u32,
    key: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Prepared,
    Pending,
    Cancelled,
    Rejected,
    /// Missing or contradictory evidence after submission. Do not retry.
    Uncertain,
    Matched,
    Claimed,
    Refunding(OrderId),
    Refunded(OrderId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proof {
    pub method: Method,
    pub request: buckme::Request,
    pub token: u64,
    pub transaction: u32,
    /// Cash uses an observed wallet change and has no checking report.
    pub report: Option<u32>,
    pub before: i64,
    pub after: i64,
}

/// Intent tied to the original order. A compensating credit is never a reward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Purchase,
    Reward,
    Refund { purchase: OrderId },
}

/// Historical evidence only. Use Checkout::take_settlement for one-time delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub order: OrderId,
    pub operation: Operation,
    pub proof: Proof,
}

struct Order {
    method: Method,
    request: buckme::Request,
    original: Option<OrderId>,
    inventory: u32,
    before: i64,
    after: i64,
    status: Status,
    token: u64,
    proof: Option<Proof>,
}

/// Keep one ledger per plugin for the full lifetime of Core. Call
/// [Self::invalidate] whenever the active world is replaced. Requests and
/// refunds use the regular Core confirmation UI and all existing limits.
pub struct Checkout {
    accounts: &'static accounts::AccountsApiV1,
    checking: Option<&'static buckme::RequestsV1>,
    cash: Option<&'static cash::CashApiV1>,
    orders: BTreeMap<OrderId, Order>,
}

impl Checkout {
    /// Accounts alone can resolve a ledger. Each payment additionally
    /// requires the selected route ([`cash::resolve`] or [`buckme::requests`]).
    /// Player builds can expose account observations with both routes closed.
    #[cfg(windows)]
    pub fn resolve() -> Option<Self> {
        Self::from_services(accounts::resolve()?, buckme::requests(), cash::resolve())
    }

    /// Use resident service tables or inject deterministic test doubles.
    /// Registration and authorization still belong to the service provider.
    pub fn from_services(
        accounts: &'static accounts::AccountsApiV1,
        checking: Option<&'static buckme::RequestsV1>,
        cash: Option<&'static cash::CashApiV1>,
    ) -> Option<Self> {
        if accounts.version != 1
            || (accounts.size as usize) < size_of::<accounts::AccountsApiV1>()
            || checking.is_some_and(|v| {
                v.version != 1 || (v.size as usize) < size_of::<buckme::RequestsV1>()
            })
            || cash
                .is_some_and(|v| v.version != 1 || (v.size as usize) < size_of::<cash::CashApiV1>())
        {
            return None;
        }
        Some(Self {
            accounts,
            checking,
            cash,
            orders: BTreeMap::new(),
        })
    }

    /// Prepare a debit only. The request must already carry a negative delta.
    pub fn purchase(&mut self, method: Method, request: buckme::Request) -> Option<OrderId> {
        if request.delta >= 0 {
            return None;
        }
        self.prepare(method, request)
    }

    /// Prepare a credit only. Use refund for a linked purchase reversal.
    pub fn reward(&mut self, method: Method, request: buckme::Request) -> Option<OrderId> {
        if request.delta <= 0 {
            return None;
        }
        self.prepare(method, request)
    }

    /// Preview a signed amount. Debits are negative, rewards are positive.
    /// Exact replays return the original order, even after cancellation.
    pub fn prepare(&mut self, method: Method, request: buckme::Request) -> Option<OrderId> {
        self.insert(method, request, None)
    }

    fn insert(
        &mut self,
        method: Method,
        request: buckme::Request,
        original: Option<OrderId>,
    ) -> Option<OrderId> {
        let id = OrderId {
            label: request.label,
            key: request.key,
        };
        if let Some(saved) = self.orders.get(&id) {
            return (saved.method == method
                && saved.request == request
                && saved.original == original)
                .then_some(id);
        }
        // Never evict keys. A delayed replay must not become a new payment.
        if self.orders.len() >= 256 || !request.valid() {
            return None;
        }
        let s = (self.accounts.read)();
        let a = match method {
            Method::Checking
                if self.checking.is_some() && s.chequing.ownership == accounts::SHARED =>
            {
                s.chequing
            }
            Method::Cash if self.cash.is_some() && s.cash.ownership == accounts::CHARACTER => {
                s.cash
            }
            _ => return None,
        };
        let after = a.balance.checked_add(request.delta)?;
        if s.inventory == 0
            || s.actor != request.actor
            || a.capacity <= 0
            || !(0..=a.capacity).contains(&a.balance)
            || !(0..=a.capacity).contains(&after)
        {
            return None;
        }
        if let Some(source) = original {
            let debit = self.orders.get_mut(&source)?;
            if debit.status != Status::Matched
                || debit.inventory != s.inventory
                || debit.proof.is_none()
            {
                return None;
            }
            debit.status = Status::Refunding(id);
        }
        self.orders.insert(
            id,
            Order {
                method,
                request,
                original,
                inventory: s.inventory,
                before: a.balance,
                after,
                status: Status::Prepared,
                token: 0,
                proof: None,
            },
        );
        Some(id)
    }

    /// Reserve an unclaimed matched purchase for one full refund. The
    /// compensating credit needs its own key, confirmation and matched proof.
    pub fn refund(&mut self, source: OrderId, key: u64) -> Option<OrderId> {
        let order = self.orders.get(&source)?;
        if order.request.delta >= 0 || order.original.is_some() {
            return None;
        }
        let mut request = order.request;
        request.key = key;
        request.delta = request.delta.checked_neg()?;
        self.insert(order.method, request, Some(source))
    }

    /// Cancel a local preview. After submission, only Core can confirm a
    /// cancellation, so keep polling the existing order.
    pub fn cancel(&mut self, id: OrderId) -> bool {
        if self.status(id) != Some(Status::Prepared) {
            return false;
        }
        self.finish(id, Status::Cancelled, None);
        true
    }

    pub fn status(&self, id: OrderId) -> Option<Status> {
        self.orders.get(&id).map(|o| o.status)
    }

    /// Correlate the currently pending confirmation with the provider.
    /// A ticket only identifies the request. Never deliver without settlement.
    pub fn pending_ticket(&self, id: OrderId) -> Option<u64> {
        let order = self.orders.get(&id)?;
        (order.status == Status::Pending && order.token != 0).then_some(order.token)
    }

    /// Diagnostic copy only. Repeated reads cannot consume a purchase.
    pub fn proof(&self, id: OrderId) -> Option<Proof> {
        self.orders.get(&id)?.proof
    }

    /// Read a verified receipt, including the original order for a refund.
    /// A historical receipt grants no new claim, including after a world change.
    pub fn receipt(&self, id: OrderId) -> Option<Receipt> {
        let order = self.orders.get(&id)?;
        let operation = match order.original {
            Some(purchase) => Operation::Refund { purchase },
            None if order.request.delta < 0 => Operation::Purchase,
            None => Operation::Reward,
        };
        Some(Receipt {
            order: id,
            operation,
            proof: order.proof?,
        })
    }

    /// Queue Core's confirmation once. A ticket alone cannot deliver goods.
    pub fn submit(&mut self, id: OrderId) -> Option<Status> {
        let o = self.orders.get(&id)?;
        if o.status != Status::Prepared {
            return Some(o.status);
        }
        let token = if !o.current((self.accounts.read)(), o.before) {
            0
        } else {
            match o.method {
                Method::Checking => (self.checking?.request)(o.request),
                Method::Cash => {
                    let api = self.cash?;
                    let quote = (api.quote)();
                    if quote.actor == o.request.actor
                        && quote.inventory == o.inventory
                        && quote.cash == o.before
                        && quote.resulting_cash(o.request.delta) == Some(o.after)
                    {
                        let ticket = (api.request)(quote.token, o.request.delta);
                        if ticket != 0 && ticket != quote.token {
                            self.finish(id, Status::Uncertain, None);
                            return Some(Status::Uncertain);
                        }
                        ticket
                    } else {
                        0
                    }
                }
            }
        };
        if token == 0 {
            self.finish(id, Status::Rejected, None);
        } else {
            let o = self.orders.get_mut(&id)?;
            o.token = token;
            o.status = Status::Pending;
        }
        self.status(id)
    }

    /// Retry reads on subsequent ticks. A contended poll returns no receipt.
    /// A contradictory terminal receipt locks the order against resubmission.
    pub fn poll(&mut self, id: OrderId) -> Option<Status> {
        let o = self.orders.get(&id)?;
        if o.status != Status::Pending {
            return Some(o.status);
        }
        let (status, proof) = match o.method {
            Method::Checking => o.checking((self.checking?.poll)(o.token)),
            Method::Cash => o.cash((self.cash?.poll)(o.token)),
        };
        let reused = proof.is_some_and(|new| {
            self.orders
                .values()
                .filter_map(|entry| entry.proof)
                .any(|other| {
                    other.method == new.method
                        && (other.token == new.token
                            || other.transaction == new.transaction
                            || (other.report.is_some() && other.report == new.report))
                })
        });
        if reused || (proof.is_some() && !o.current((self.accounts.read)(), o.after)) {
            self.finish(id, Status::Uncertain, None);
        } else {
            self.finish(id, status, proof);
        }
        self.status(id)
    }

    fn finish(&mut self, id: OrderId, status: Status, proof: Option<Proof>) {
        let Some(o) = self.orders.get_mut(&id) else {
            return;
        };
        o.status = status;
        o.proof = proof;
        if let Some(debit) = o.original.and_then(|source| self.orders.get_mut(&source)) {
            debit.status = match status {
                Status::Cancelled | Status::Rejected => Status::Matched,
                Status::Matched => Status::Refunded(id),
                Status::Uncertain => Status::Uncertain,
                _ => return,
            };
        }
    }

    /// Call only when ready to apply a purchase or record a reward. A refund
    /// cannot authorize delivery. A consumed order cannot be refunded.
    pub fn take_settlement(&mut self, id: OrderId) -> Option<Proof> {
        let o = self.orders.get_mut(&id)?;
        if o.status != Status::Matched
            || o.original.is_some()
            || !o.current((self.accounts.read)(), o.after)
        {
            return None;
        }
        let proof = o.proof?;
        o.status = Status::Claimed;
        Some(proof)
    }

    /// Invalidate outstanding work before entering a new world. Retain keys
    /// and receipts so an old order cannot deliver goods after a reload.
    pub fn invalidate(&mut self) {
        for o in self.orders.values_mut() {
            o.status = match o.status {
                Status::Prepared => Status::Cancelled,
                Status::Pending | Status::Matched | Status::Refunding(_) => Status::Uncertain,
                other => other,
            };
        }
    }
}

impl Order {
    fn current(&self, s: accounts::Snapshot, expected: i64) -> bool {
        s.inventory == self.inventory
            && s.actor == self.request.actor
            && match self.method {
                Method::Checking => {
                    s.chequing.ownership == accounts::SHARED && s.chequing.balance == expected
                }
                Method::Cash => {
                    s.cash.ownership == accounts::CHARACTER && s.cash.balance == expected
                }
            }
    }

    fn matched(&self, transaction: u32, report: Option<u32>) -> (Status, Option<Proof>) {
        if matches!(transaction, 0 | u32::MAX) {
            return (Status::Uncertain, None);
        }
        (
            Status::Matched,
            Some(Proof {
                request: self.request,
                method: self.method,
                token: self.token,
                before: self.before,
                after: self.after,
                transaction,
                report,
            }),
        )
    }

    fn cash(&self, r: cash::Receipt) -> (Status, Option<Proof>) {
        if r == cash::Receipt::default() {
            return (Status::Pending, None);
        }
        if r.ticket != self.token || r.delta != self.request.delta {
            return (Status::Uncertain, None);
        }
        match r.status {
            cash::QUEUED | cash::CONFIRMING | cash::SUBMITTED => (Status::Pending, None),
            cash::CANCELLED if r.native_id == 0 => (Status::Cancelled, None),
            cash::OBSERVED => self.matched(r.native_id, None),
            _ => (Status::Uncertain, None),
        }
    }

    fn checking(&self, r: buckme::Receipt) -> (Status, Option<Proof>) {
        if r == buckme::Receipt::default() {
            return (Status::Pending, None);
        }
        let t = r.trial;
        if r.token != self.token
            || r.request != self.request
            || t.actor != self.request.actor
            || t.delta != self.request.delta
            || t.sequence == 0
        {
            return (Status::Uncertain, None);
        }
        let unsubmitted = r.submitted == 0 && t.transaction == 0 && r.report == 0;
        match t.status {
            buckme::QUEUED | buckme::PREVIEW | buckme::PENDING => (Status::Pending, None),
            buckme::CANCELLED if unsubmitted => (Status::Cancelled, None),
            buckme::BLOCKED if unsubmitted => (Status::Rejected, None),
            buckme::MATCHED
                if t.before == self.before
                    && t.expected == self.after
                    && t.slot != 0
                    && r.submitted == 1
                    && (r.report == t.transaction
                        || (t.transaction & 0xffff == 0
                            && r.report == (t.transaction | 0x100))) =>
            {
                self.matched(t.transaction, Some(r.report))
            }
            _ => (Status::Uncertain, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static MONEY: Cell<i64> = const { Cell::new(50) };
        static CALLS: Cell<u64> = const { Cell::new(0) };
        static BANK: Cell<buckme::Receipt> = Cell::default();
        static CASH: Cell<cash::Receipt> = Cell::default();
    }
    extern "system" fn snapshot() -> accounts::Snapshot {
        accounts::Snapshot {
            actor: 1,
            inventory: 123,
            cash: accounts::Account::new(10, accounts::CHARACTER, Some(MONEY.get()), Some(100)),
            chequing: accounts::Account::new(11, accounts::SHARED, Some(MONEY.get()), Some(100)),
            ..Default::default()
        }
    }
    extern "system" fn queue(request: buckme::Request) -> u64 {
        let token = CALLS.get() + 1;
        CALLS.set(token);
        BANK.set(buckme::Receipt {
            request,
            token,
            trial: buckme::Trial {
                actor: 1,
                delta: request.delta,
                before: MONEY.get(),
                expected: MONEY.get() + request.delta,
                slot: 7,
                status: buckme::QUEUED,
                sequence: token,
                ..Default::default()
            },
            ..Default::default()
        });
        token
    }
    extern "system" fn poll(_: u64) -> buckme::Receipt {
        BANK.get()
    }
    extern "system" fn latest() -> buckme::Receipt {
        BANK.get()
    }
    extern "system" fn quote() -> cash::Quote {
        cash::Quote {
            token: CALLS.get() + 1,
            actor: 1,
            inventory: 123,
            cash: MONEY.get(),
            limit: 100,
            max_change: 5,
        }
    }
    extern "system" fn enqueue(ticket: u64, delta: i64) -> u64 {
        CALLS.set(CALLS.get() + 1);
        CASH.set(cash::Receipt {
            ticket,
            delta,
            status: cash::QUEUED,
            native_id: 0,
        });
        ticket
    }
    extern "system" fn cash_poll(_: u64) -> cash::Receipt {
        CASH.get()
    }

    fn checkout() -> Checkout {
        MONEY.set(50);
        CALLS.set(0);
        Checkout::from_services(
            &accounts::AccountsApiV1 {
                size: size_of::<accounts::AccountsApiV1>() as u32,
                version: 1,
                read: snapshot,
            },
            Some(&buckme::RequestsV1 {
                size: size_of::<buckme::RequestsV1>() as u32,
                version: 1,
                request: queue,
                poll,
                latest,
            }),
            Some(&cash::CashApiV1 {
                size: size_of::<cash::CashApiV1>() as u32,
                version: 1,
                quote,
                request: enqueue,
                poll: cash_poll,
            }),
        )
        .unwrap()
    }
    fn buy(key: u64) -> buckme::Request {
        buckme::Request::new(key, 1, -5, buckme::VICKIMOD_PROPERTIES, "Purchase", 1).unwrap()
    }
    fn paid() -> buckme::Receipt {
        let mut r = BANK.get();
        r.trial.status = buckme::MATCHED;
        r.trial.transaction = 0x140000;
        r.submitted = 1;
        r.report = 0x140100;
        MONEY.set(r.trial.expected);
        r
    }
    #[test]
    fn observations_never_enable_a_missing_payment_route() {
        let services = checkout();
        for (bank, cash) in [
            (None, None),
            (services.checking, None),
            (None, services.cash),
        ] {
            let mut checkout = Checkout::from_services(services.accounts, bank, cash).unwrap();
            assert_eq!(
                checkout.purchase(Method::Checking, buy(1)).is_some(),
                bank.is_some()
            );
            assert_eq!(
                checkout.purchase(Method::Cash, buy(2)).is_some(),
                cash.is_some()
            );
        }
        assert_eq!(CALLS.get(), 0);
    }
    #[test]
    fn intent_and_ticket_are_separate_from_settlement() {
        let mut c = checkout();
        let charge = buy(1);
        let mut reward = charge;
        reward.delta = 5;
        assert_eq!(c.purchase(Method::Checking, reward), None);
        assert_eq!(c.reward(Method::Checking, charge), None);
        let id = c.reward(Method::Checking, reward).unwrap();
        assert_eq!(c.pending_ticket(id), None);
        assert_eq!(c.submit(id), Some(Status::Pending));
        assert_eq!(c.pending_ticket(id), Some(BANK.get().token));
        assert!(c.receipt(id).is_none());
        BANK.set(paid());
        assert_eq!(c.poll(id), Some(Status::Matched));
        assert_eq!(c.pending_ticket(id), None);
        let receipt = c.receipt(id).unwrap();
        assert_eq!(receipt.operation, Operation::Reward);
        assert_eq!(c.take_settlement(id), Some(receipt.proof));
        assert_eq!(c.receipt(id), Some(receipt));
        assert_eq!(c.take_settlement(id), None);
        assert_eq!(c.refund(id, 2), None);
    }
    #[test]
    fn checking_claims_once_and_never_reissues() {
        let mut c = checkout();
        let id = c.prepare(Method::Checking, buy(1)).unwrap();
        assert_eq!(c.submit(id), Some(Status::Pending));
        assert_eq!(c.prepare(Method::Checking, buy(1)), Some(id));
        assert_eq!(c.prepare(Method::Cash, buy(1)), None);
        assert!(!c.cancel(id));
        assert!(c.refund(id, 2).is_none());
        assert_eq!(c.poll(id), Some(Status::Pending));
        assert!(c.take_settlement(id).is_none());
        let r = paid();
        BANK.set(Default::default());
        assert_eq!(c.poll(id), Some(Status::Pending));
        BANK.set(r);
        assert_eq!(c.poll(id), Some(Status::Matched));
        assert_eq!(c.take_settlement(id).unwrap().report, Some(0x140100));
        assert!(c.take_settlement(id).is_none());
        assert_eq!(c.submit(id), Some(Status::Claimed));
        assert!(c.refund(id, 2).is_none());
        assert_eq!(CALLS.get(), 1);
    }
    #[test]
    fn refund_reserves_original_and_requires_separate_proof() {
        let mut c = checkout();
        let id = c.purchase(Method::Checking, buy(1)).unwrap();
        c.submit(id);
        BANK.set(paid());
        assert_eq!(c.poll(id), Some(Status::Matched));
        assert!(c.refund(id, 1).is_none());
        let f = c.refund(id, 2).unwrap();
        assert!(c.take_settlement(id).is_none());
        assert!(c.cancel(f));
        assert_eq!(c.status(id), Some(Status::Matched));
        let f = c.refund(id, 3).unwrap();
        assert_eq!(c.submit(f), Some(Status::Pending));
        assert_eq!(BANK.get().request.delta, 5);
        assert_eq!(c.refund(id, 3), Some(f));
        assert_eq!(c.refund(id, 4), None);
        assert_eq!(c.status(id), Some(Status::Refunding(f)));
        let mut r = paid();
        r.trial.transaction = 42;
        r.report = 42;
        BANK.set(r);
        assert_eq!(c.poll(f), Some(Status::Matched));
        assert_eq!(c.status(id), Some(Status::Refunded(f)));
        assert_eq!(c.receipt(id).unwrap().operation, Operation::Purchase);
        assert_eq!(
            c.receipt(f).unwrap().operation,
            Operation::Refund { purchase: id }
        );
        assert!(c.take_settlement(f).is_none() && c.take_settlement(id).is_none());
        assert_eq!(CALLS.get(), 2);
    }
    #[test]
    fn refund_cannot_reuse_the_original_transaction() {
        let mut c = checkout();
        let id = c.prepare(Method::Checking, buy(1)).unwrap();
        c.submit(id);
        BANK.set(paid());
        assert_eq!(c.poll(id), Some(Status::Matched));
        let f = c.refund(id, 2).unwrap();
        c.submit(f);
        BANK.set(paid());
        assert_eq!(c.poll(f), Some(Status::Uncertain));
        assert_eq!(c.status(id), Some(Status::Uncertain));
        assert_eq!(c.proof(f), None);
    }
    #[test]
    fn forged_receipts_and_changed_balances_never_settle() {
        for bad in 0..10 {
            let mut c = checkout();
            let id = c.prepare(Method::Checking, buy(1)).unwrap();
            c.submit(id);
            let mut r = paid();
            match bad {
                0 => r.submitted = 0,
                1 => r.report = 0x140200,
                2 => r.token = 100,
                3 => r.request = buy(2),
                4 => r.trial.delta = 5,
                5 => r.trial.actor = 0,
                6 => r.trial.expected = 46,
                7 => r.trial.status = buckme::CANCELLED,
                8 => r.trial.transaction = 0,
                _ => MONEY.set(50),
            }
            BANK.set(r);
            assert_eq!(c.poll(id), Some(Status::Uncertain));
            assert_eq!(c.submit(id), Some(Status::Uncertain));
            assert_eq!(c.take_settlement(id), None);
            assert!(c.refund(id, 2).is_none());
            assert_eq!(CALLS.get(), 1);
        }
    }
    #[test]
    fn cash_requires_the_same_quote_and_native_observation() {
        let mut c = checkout();
        let mut request = buy(1);
        request.delta = -51;
        assert!(c.prepare(Method::Cash, request).is_none());
        request.delta = -10;
        let large = c.prepare(Method::Cash, request).unwrap();
        assert_eq!(c.submit(large), Some(Status::Rejected));
        assert_eq!(CALLS.get(), 0);
        let id = c.prepare(Method::Cash, buy(2)).unwrap();
        assert_eq!(c.submit(id), Some(Status::Pending));
        assert_eq!(c.poll(id), Some(Status::Pending));
        let mut r = CASH.get();
        r.status = cash::OBSERVED;
        r.native_id = 123;
        CASH.set(r);
        MONEY.set(45);
        assert_eq!(c.poll(id), Some(Status::Matched));
        let f = c.refund(id, 3).unwrap();
        assert_eq!(c.submit(f), Some(Status::Pending));
        let mut refund = CASH.get();
        assert_eq!(refund.delta, 5);
        refund.status = cash::OBSERVED;
        CASH.set(refund);
        MONEY.set(50);
        assert_eq!(c.poll(f), Some(Status::Uncertain));
        assert_eq!(c.status(id), Some(Status::Uncertain));
        assert_eq!(c.refund(id, 4), None);
    }
    #[test]
    fn user_cancellation_and_world_changes_are_final() {
        let mut c = checkout();
        let id = c.prepare(Method::Cash, buy(1)).unwrap();
        c.submit(id);
        CASH.set(cash::Receipt {
            status: cash::CANCELLED,
            ..CASH.get()
        });
        assert_eq!(c.poll(id), Some(Status::Cancelled));
        let pending = c.prepare(Method::Checking, buy(2)).unwrap();
        c.submit(pending);
        let other = c.prepare(Method::Cash, buy(3)).unwrap();
        c.invalidate();
        BANK.set(paid());
        assert_eq!(c.poll(pending), Some(Status::Uncertain));
        assert_eq!(c.submit(other), Some(Status::Cancelled));
        assert_eq!(c.submit(id), Some(Status::Cancelled));
        assert_eq!(CALLS.get(), 2);
    }
    #[test]
    fn rejects_partial_splits_and_overflow() {
        let mut d = Debit {
            method: CHEQUING,
            reason: 0x0881C14E,
            source_kind: 11,
            transaction: 12,
            stacks: 2,
            before: 493964,
            after: 483464,
            parts: [10150, 350],
            ..Default::default()
        };
        assert_eq!(d.amount(), Some(10500));
        assert!(d.resembles_motorcycle_registration());
        d.stacks = 1;
        assert_eq!(d.amount(), None);
        d.stacks = 2;
        d.parts = [i64::MAX, 1];
        assert_eq!(d.amount(), None);
        d.parts = [10500, 0];
        assert_eq!(d.amount(), None);
        d.parts = [10150, 350];
        d.method = WALLET;
        assert_eq!(d.amount(), None);
    }
}
