//! A bag can generate multiple BuckMe transfers. Accumulate each transfer
//! separately and reconcile the full sale only when the staging stack empties.
use super::*;
use vickimod_sdk::loot::{SALE, Settlement};

const CHEQUING: (u32, u32) = (0x26457C8E, 0x006854CF);
const CHEQUING_NEXT: (u32, u32) = (0x33894998, 0x81CC2559);
const INTERMEDIATE: (u32, u32) = (0x72151AC3, 0xCE548CF5);
fn staging(l: &Line) -> bool {
    l.item == CASH && (l.parent, l.slot) == INTERMEDIATE
}
#[derive(Default)]
pub(super) struct Sales {
    pending: Option<Batch>,
    pub rows: Vec<String>,
}
struct Batch {
    start: Instant,
    before: [i64; 3],
    tag: u32,
    amount: i64,
    subtotal: i64,
    items: Vec<(u32, i64)>,
    parts: Vec<i64>,
    paid: i64,
    credits: Vec<(u32, i64)>,
    stacks: [Option<i64>; 2],
}
impl Batch {
    fn transfer(&mut self, e: &Event, split: &mut Option<i64>) -> bool {
        // The destination's quantity is one stack, not the whole account.
        let [debit, credit] = e.rows() else {
            return false;
        };
        let value = credit.delta;
        // One sale credit may spill over to the next checking stack.
        // Only allow an extra report when both destinations were observed.
        let stack = match (credit.parent, credit.slot) {
            CHEQUING if self.stacks[1].is_none() => 0,
            CHEQUING_NEXT => 1,
            _ => return false,
        };
        let spill = stack == 1 && self.stacks[0].is_some();
        if matches!(e.id, 0 | u32::MAX)
            || self.credits.len() >= self.items.len() + usize::from(spill)
            || self.credits.iter().any(|(tx, _)| *tx == e.id)
            || !staging(debit)
            || credit.item != CASH
            || value <= 0
            || credit.quantity < value
            || value > self.amount - self.paid
            || debit.delta != -value
            || debit.quantity != self.amount - self.paid - value
            || e.balances[0] != self.before[0]
            || self.stacks[stack]
                .is_some_and(|last| last.checked_add(value) != Some(credit.quantity))
        {
            return false;
        }
        let Some(expected) = self.before[1].checked_add(self.paid + value) else {
            return false;
        };
        // Both legs of a split can carry the same final balance. Defer
        // only until the matching second stack in this snapshot.
        if let Some(target) = split.take() {
            if stack != 1 || target != expected || e.balances[1] != target {
                return false;
            }
        } else if e.balances[1] != expected {
            if stack != 0 || e.balances[1] < expected {
                return false;
            }
            *split = Some(e.balances[1]);
        }
        self.stacks[stack] = Some(credit.quantity);
        self.paid += value;
        self.credits.push((e.id, value));
        true
    }
    fn matches(&self, current: [i64; 3], secondary: i64) -> bool {
        self.before[0] == current[0]
            && self.before[2] == current[2]
            && current[1] - self.before[1] == self.paid
            && secondary == self.amount - self.paid
    }
}
fn award(e: &Event) -> Option<(u32, i64, i64, i64)> {
    let [credit, item] = e.rows() else {
        return None;
    };
    if !staging(credit)
        || credit.delta <= 0
        || credit.quantity < credit.delta
        || !bag_item(item.parent)
        || item.slot != BAG_CONTENTS
        || item.item != e.tags[2]
        || item.delta >= 0
    {
        return None;
    }
    Some((
        item.item,
        item.delta.checked_neg()?,
        credit.delta,
        credit.quantity,
    ))
}
impl Sales {
    pub fn update(
        &mut self,
        now: Instant,
        actor: u32,
        before: [i64; 3],
        s: &Snapshot,
        events: &[Event],
        logs: &mut Vec<String>,
    ) -> Option<Settlement> {
        let current = amounts(s)?;
        let Some(secondary) = s.held?.secondary else {
            self.pending = None;
            self.rows.clear();
            return None;
        };
        if self
            .pending
            .as_ref()
            .is_some_and(|b| now.saturating_duration_since(b.start) >= Duration::from_secs(10))
        {
            self.pending = None;
            self.rows.clear();
            logs.push("sale_unresolved timeout".into());
        }
        let mut prior = self.pending.as_ref().map_or(0, |b| b.credits.len());
        let mut split = None;
        for e in events {
            // Older reports can lack origin data. A known different protagonist
            // must never contribute to a sale on the shared account.
            if e.origin != 0
                && !matches!((actor, e.origin), (0, 0xD058_819F) | (1, 0x072B_3FF4))
                && e.rows().iter().any(staging)
            {
                self.pending = None;
                self.rows.clear();
                logs.push("sale_unresolved wrong_actor".into());
                return None;
            }
            match (e.kind, e.code) {
                (0x76529583, 0x644AFCBE) => {
                    let Some((id, count, paid, quantity)) = award(e) else {
                        self.pending = None;
                        self.rows.clear();
                        continue;
                    };
                    if quantity == paid && self.pending.is_none() {
                        prior = 0;
                        split = None;
                        self.pending = Some(Batch {
                            start: now,
                            before,
                            tag: e.tags[0],
                            amount: 0,
                            subtotal: 0,
                            items: vec![],
                            parts: vec![],
                            paid: 0,
                            credits: vec![],
                            stacks: [None; 2],
                        });
                        self.rows.clear();
                    }
                    let Some(batch) = self.pending.as_mut() else {
                        continue;
                    };
                    if batch.paid != 0
                        || batch.tag != e.tags[0]
                        || batch.amount.checked_add(paid) != Some(quantity)
                        || batch.items.len() >= 64
                    {
                        self.pending = None;
                        self.rows.clear();
                        continue;
                    }
                    batch.amount = quantity;
                    batch.subtotal += paid;
                    batch.items.push((id, count));
                    logs.push(format!("sale_item tx={} tag={:08X} item={id:08X} count={count} paid={paid} table_unit={} intermediate={quantity}",e.id,batch.tag,catalog::lookup(id).reference));
                    self.rows = vec![format!("Sale +{quantity}  awaiting BuckMe")];
                }
                (0x46EC9CB9, 0x518E5C1C) if bag_item(e.tags[2]) => {
                    if let Some(batch) = &mut self.pending
                        && batch.tag == e.tags[0]
                        && batch.subtotal > 0
                        && e.rows()
                            .iter()
                            .any(|l| l.item == e.tags[2] && l.delta == -1)
                    {
                        batch.parts.push(batch.subtotal);
                        batch.subtotal = 0;
                    }
                }
                (0xB5AE6C17, 0xDFADCFB3) if e.rows().iter().any(staging) => {
                    let b = self.pending.as_mut()?;
                    if !b.transfer(e, &mut split) {
                        self.pending = None;
                        self.rows.clear();
                        logs.push("sale_unresolved unmatched_transfer".into());
                        return None;
                    }
                }
                _ if self.pending.is_some()
                    && e.rows().iter().any(|l| l.item == CASH && l.delta != 0) =>
                {
                    self.pending = None;
                    self.rows.clear();
                    logs.push("sale_unresolved unrelated_currency_change".into());
                    return None;
                }
                _ => {}
            }
        }
        // Multiple native reports may arrive with a single player snapshot.
        // Compare each report above, but only the last balances against it.
        let b = self.pending.as_ref()?;
        if split.is_some() || !b.matches(current, secondary) {
            self.pending = None;
            self.rows.clear();
            logs.push("sale_unresolved unmatched_balances".into());
            return None;
        }
        for &(tx, value) in &b.credits[prior..] {
            logs.push(format!(
                "sale_transfer tx={tx} tag={:08X} amount={value} history=unverified",
                b.tag
            ));
        }
        if secondary != 0 {
            if b.credits.len() > prior {
                self.rows = vec![format!("Sale +{} / {}  awaiting BuckMe", b.paid, b.amount)];
            }
            return None;
        }
        let b = self.pending.take()?;
        let transaction = b.credits.last()?.0;
        let credits: Vec<_> = b.credits.iter().map(|(_, value)| *value).collect();
        self.rows = vec![format!("Sale +{}  matched BuckMe", b.amount)];
        if credits.len() > 1 {
            self.rows
                .push(format!("{} transfers {credits:?}", credits.len()));
        }
        if !b.parts.is_empty() && b.subtotal == 0 {
            self.rows.push(format!("Bag totals {:?}", b.parts));
        }
        if let Some(items) = combine(b.items.iter().copied()) {
            self.rows.extend(describe("Sold", &items));
        }
        // v1 identifies a reconciled batch by its final transfer. The log
        // preserves every constituent credit independently of bag subtotals.
        logs.push(format!(
            "sale_settled tx={transaction} tag={:08X} amount={} parts={:?} credits={credits:?} before={} after={} history=unverified",
            b.tag, b.amount, b.parts, b.before[1], current[1]
        ));
        Some(Settlement {
            kind: SALE,
            actor,
            transaction,
            reports: b.items.len() as u32,
            before: b.before[1],
            after: current[1],
        })
    }
}
