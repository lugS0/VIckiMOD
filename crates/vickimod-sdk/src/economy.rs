//! Convenience interface over the three independently versioned VIckiMOD Core exports.
//! Resolve once after Core loads and read again each tick. Observations are
//! advisory. Never authorize a reward from a balance or the last settlement.
//!
//! ```no_run
//! # #[cfg(windows)]
//! fn draw() -> Option<()> {
//!     let economy = vickimod_sdk::economy::Economy::resolve()?;
//!     let view = economy.snapshot()?;
//!     if let Some(bag) = view.bag {
//!         for stack in bag.contents().unwrap_or_default() {
//!             if let Some(item) = economy.item(stack.item) {
//!                 println!("{:08X} {:?} x{}", stack.item, item.name(), stack.count);
//!             }
//!         }
//!     }
//!     Some(())
//! }
//! ```
use crate::{accounts, cash, loot, payments};

pub struct Economy {
    accounts: &'static accounts::AccountsApiV1,
    loot: Option<&'static loot::LootApiV1>,
    cash: Option<&'static cash::CashApiV1>,
    buckme: Option<&'static crate::buckme::BuckMeApiV1>,
    payments: Option<&'static payments::PaymentsApiV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub accounts: accounts::Snapshot,
    /// None means unavailable. A confirmed new empty bag has len zero.
    pub bag: Option<loot::Bag>,
    /// Last observation in this context. May repeat across many reads.
    pub settlement: Option<loot::Settlement>,
}

impl Economy {
    /// Accounts are required. Catalog, live observations and cash are optional.
    #[cfg(windows)]
    pub fn resolve() -> Option<Self> {
        Some(Self {
            accounts: accounts::resolve()?,
            loot: loot::resolve(),
            cash: cash::resolve(),
            buckme: crate::buckme::resolve(),
            payments: payments::resolve(),
        })
    }

    /// Reject an actor or account transition across the read. These exports
    /// do not provide an atomic game transaction.
    pub fn snapshot(&self) -> Option<View> {
        let accounts = (self.accounts.read)();
        if accounts.inventory == 0 {
            return None;
        }
        let bag = self
            .loot
            .map(|a| (a.carried)())
            .filter(|b| valid(b) && b.actor == accounts.actor);
        let settlement = self.loot.map(|a| (a.last_settlement)()).filter(|s| {
            s.actor == accounts.actor
                && matches!(s.kind, loot::SALE | loot::PURCHASE)
                && s.reports > 0
        });
        (accounts == (self.accounts.read)()).then_some(View {
            accounts,
            bag,
            settlement,
        })
    }
    /// Single observed debit while this actor and balance are current.
    /// The same transaction may be returned many times.
    pub fn last_debit(&self) -> Option<payments::Debit> {
        let before = (self.accounts.read)();
        let d = (self.payments?.last_debit)();
        d.amount()?;
        let balance = if d.method == payments::WALLET {
            before.cash.balance
        } else {
            before.chequing.balance
        };
        (before.inventory != 0
            && before.actor == d.actor
            && balance == d.after
            && before == (self.accounts.read)())
        .then_some(d)
    }
    /// Most recent matching checking observation, including multi-report vehicle sales.
    pub fn last_posting(&self) -> Option<crate::buckme::Posting> {
        let before = (self.accounts.read)();
        let p = (self.buckme?.last)();
        p.delta()?;
        (before.inventory != 0
            && before.actor == p.actor
            && before.chequing.balance == p.after
            && before == (self.accounts.read)())
        .then_some(p)
    }
    pub fn bank_trial(&self) -> Option<crate::buckme::Trial> {
        let t = (self.buckme?.trial)();
        let a = (self.accounts.read)();
        (t.sequence > 0 && a.inventory != 0 && t.actor == a.actor).then_some(t)
    }
    pub fn item(&self, id: u32) -> Option<loot::Item> {
        let item = (self.loot?.lookup)(id);
        (id != 0 && item.id == id).then_some(item)
    }
    /// Checked table total, never a dealer quote. Missing prices stay unknown.
    pub fn reference_total(&self, bag: &loot::Bag) -> Option<i64> {
        if !valid(bag) {
            return None;
        }
        bag.contents()
            .unwrap_or_default()
            .iter()
            .try_fold(0i64, |total, s| {
                let price = self.item(s.item)?.reference;
                if price < 0 {
                    return None;
                }
                total.checked_add(price.checked_mul(s.count)?)
            })
    }
    /// Validation-only cash capability. No request is made by reading a quote.
    pub fn cash_quote(&self) -> Option<cash::Quote> {
        let q = (self.cash?.quote)();
        let a = (self.accounts.read)();
        (q.token != 0
            && q.inventory != 0
            && q.inventory == a.inventory
            && q.actor == a.actor
            && q.cash == a.cash.balance)
            .then_some(q)
    }
    /// Submit only after explicit player confirmation. A ticket is not success.
    pub fn request_cash(&self, quote: cash::Quote, delta: i64) -> Option<u64> {
        quote.resulting_cash(delta)?;
        if self.cash_quote()? != quote {
            return None;
        }
        let ticket = (self.cash?.request)(quote.token, delta);
        (ticket != 0).then_some(ticket)
    }
    pub fn poll_cash(&self, ticket: u64) -> Option<cash::Receipt> {
        if ticket == 0 {
            return None;
        }
        let r = (self.cash?.poll)(ticket);
        (r.ticket == ticket && r.status != cash::UNKNOWN).then_some(r)
    }
}
pub(crate) fn valid(b: &loot::Bag) -> bool {
    if b.inventory == 0
        || !matches!(
            b.source,
            loot::TREE | loot::PICKUP | loot::OBJECT | loot::COLLECTION
        )
    {
        return false;
    }
    if b.len == 0 {
        return b.source == loot::COLLECTION;
    }
    b.contents().is_some_and(|items| {
        items.iter().enumerate().all(|(i, s)| {
            s.item != 0 && s.count > 0 && !items[..i].iter().any(|prior| prior.item == s.item)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    extern "system" fn accounts() -> accounts::Snapshot {
        accounts::Snapshot {
            inventory: 12,
            actor: 1,
            cash: accounts::Account::new(1, accounts::CHARACTER, Some(8), Some(20)),
            ..Default::default()
        }
    }
    extern "system" fn lookup(id: u32) -> loot::Item {
        loot::Item {
            id,
            reference: if id == 3 { 50 } else { -1 },
            ..Default::default()
        }
    }
    extern "system" fn bag() -> loot::Bag {
        loot::Bag {
            inventory: 10,
            actor: 0,
            source: loot::COLLECTION,
            ..Default::default()
        }
    }
    extern "system" fn last() -> loot::Settlement {
        loot::Settlement {
            kind: loot::SALE,
            actor: 0,
            reports: 1,
            ..Default::default()
        }
    }
    extern "system" fn quote() -> cash::Quote {
        cash::Quote {
            token: 45,
            cash: 8,
            limit: 20,
            max_change: 1,
            actor: 1,
            inventory: 12,
        }
    }
    extern "system" fn request(t: u64, d: i64) -> u64 {
        if t == 45 && d == 1 { 67 } else { 0 }
    }
    extern "system" fn poll(ticket: u64) -> cash::Receipt {
        cash::Receipt {
            ticket,
            status: cash::QUEUED,
            ..Default::default()
        }
    }
    fn api() -> Economy {
        Economy {
            accounts: &accounts::AccountsApiV1 {
                size: 0,
                version: 1,
                read: accounts,
            },
            loot: Some(&loot::LootApiV1 {
                size: 0,
                version: 1,
                lookup,
                at: lookup,
                carried: bag,
                last_settlement: last,
            }),
            payments: None,
            buckme: None,
            cash: Some(&cash::CashApiV1 {
                size: 0,
                version: 1,
                quote,
                request,
                poll,
            }),
        }
    }
    #[test]
    fn keeps_account_reads_when_actor_or_extensions_disagree() {
        let mut e = api();
        let view = e.snapshot().unwrap();
        assert_eq!(view.bag, None);
        assert_eq!(view.settlement, None);
        e.loot = None;
        e.cash = None;
        assert_eq!(e.snapshot(), Some(view));
        assert!(e.item(3).is_none() && e.cash_quote().is_none());
    }
    #[test]
    fn totals_distinguish_empty_unknown_invalid_and_overflow() {
        let e = api();
        let mut b = bag();
        assert_eq!(e.reference_total(&b), Some(0));
        b.source = loot::TREE;
        assert_eq!(e.reference_total(&b), None);
        b.len = 1;
        b.stacks[0] = loot::Stack { item: 3, count: 11 };
        assert_eq!(e.reference_total(&b), Some(550));
        b.stacks[0].count = i64::MAX;
        assert_eq!(e.reference_total(&b), None);
        b.stacks[0] = loot::Stack { item: 4, count: 1 };
        assert_eq!(e.reference_total(&b), None);
        b.len = 21;
        assert_eq!(e.reference_total(&b), None);
    }
    #[test]
    fn checks_cash_quote_and_ticket() {
        let e = api();
        let mut q = e.cash_quote().unwrap();
        assert_eq!(e.request_cash(q, 2), None);
        let ticket = e.request_cash(q, 1).unwrap();
        assert_eq!(e.poll_cash(ticket).unwrap().status, cash::QUEUED);
        assert!(e.poll_cash(0).is_none());
        q.actor = 0;
        assert_eq!(e.request_cash(q, 1), None);
    }
}
