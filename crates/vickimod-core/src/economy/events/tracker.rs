//! Bind numeric observations to a confirmed player context. All state
//! expires on a context change. No balance writes or synthetic receipts.
mod bags;
mod payments;
mod postings;
mod sales;
use super::{Event, Instant, Line};
use crate::economy::{
    BAG_CONTENTS, CASH, Observation, Snapshot, accounts, bag_item, carry_slot, catalog,
};
use parking_lot::Mutex;
use std::{collections::BTreeMap, time::Duration};
use vickimod_sdk::loot::Settlement;
use vickimod_sdk::loot::{Bag, LootApiV1, PICKUP, Stack, TREE};

const PURCHASE: (u32, u32) = (0x61E068DF, 0x05A6C39D);
const ACQUIRE: (u32, u32) = (0x33535186, 0x43B7248B);
const REMOVE: (u32, u32) = (0x46EC9CB9, 0x2FC7F6CA);
static STATE: Mutex<Option<Tracker>> = Mutex::new(None);

#[derive(PartialEq, Eq)]
struct Context {
    revision: u64,
    epoch: u64,
    actor: u32,
    slot: String,
    player: u32,
}
struct Tracker {
    context: Context,
    at: Instant,
    previous: Option<[i64; 3]>,
    object: Option<u32>,
    bag: Bag,
    equipment: Vec<Stack>,
    tracking: bags::Tracking,
    loot: crate::economy::loot_spawn::Series,
    last_loot: Vec<String>,
    payment: Option<String>,
    sales: sales::Sales,
    receipt: Settlement,
    debit: vickimod_sdk::payments::Debit,
    posting: vickimod_sdk::buckme::Posting,
}
impl Tracker {
    fn new(context: Context, now: Instant) -> Self {
        Self {
            context,
            at: now,
            previous: None,
            object: None,
            bag: Bag::default(),
            equipment: Vec::new(),
            tracking: Default::default(),
            loot: Default::default(),
            last_loot: vec![],
            payment: None,
            sales: Default::default(),
            receipt: Default::default(),
            debit: Default::default(),
            posting: Default::default(),
        }
    }
    fn invalidate(&mut self) {
        self.equipment.clear();
        self.tracking = Default::default();
        self.bag = Bag::default();
    }
    fn current(&self, now: Instant, epoch: u64, revision: u64) -> bool {
        self.context.revision == revision
            && self.context.epoch == epoch
            && now.saturating_duration_since(self.at) < Duration::from_secs(2)
    }
    fn read(&self, now: Instant, epoch: u64, revision: u64) -> Bag {
        if self.current(now, epoch, revision) {
            self.bag
        } else {
            Bag::default()
        }
    }
    fn step(
        &mut self,
        now: Instant,
        s: &Snapshot,
        events: &[Event],
        lost: bool,
        log: &mut Vec<String>,
    ) -> Vec<String> {
        let mut rows = Vec::new();
        if lost || amounts(s).is_none() {
            self.loot = Default::default();
            self.sales = Default::default();
            self.receipt = Default::default();
            self.debit = Default::default();
            self.posting = Default::default();
            self.last_loot.clear();
            self.payment = None;
            self.previous = None;
        }
        let Some(amounts) = amounts(s) else {
            self.previous = None;
            self.invalidate();
            self.object = None;
            return rows;
        };
        if let Some(before) = self.previous {
            let cash = amounts[0] - before[0];
            let bank = amounts[1] - before[1];
            let savings = amounts[2] - before[2];
            let mut debits = Vec::new();
            for e in events {
                if let Some(cost) = purchase(e) {
                    debit_log(log, e, cost);
                    debits.push((e, cost));
                }
            }
            if !lost
                && cash == 0
                && savings == 0
                && bank < 0
                && !debits.is_empty()
                && debits
                    .iter()
                    .try_fold(0i64, |total, (_, cost)| total.checked_add(*cost))
                    == Some(-bank)
                && debits.last().is_some_and(|(e, _)| {
                    e.balances[1] == amounts[1] && e.balances[0] == amounts[0]
                })
            {
                self.sales = Default::default();
                self.receipt = Settlement {
                    kind: vickimod_sdk::loot::PURCHASE,
                    actor: self.context.actor,
                    transaction: debits[0].0.id,
                    reports: debits.len() as u32,
                    before: before[1],
                    after: amounts[1],
                };
                self.payment = Some(format!(
                    "BuckMe purchase  -{}  ({} tx)",
                    -bank,
                    debits.len()
                ));
                log.push(format!(
                    "bank_match amount={} reports={} history=unverified",
                    -bank,
                    debits.len()
                ));
            } else if bank != 0 || cash != 0 || savings != 0 {
                self.payment = Some(format!("Net cash {cash:+}   BuckMe {bank:+}"));
                log.push(format!(
                    "balance_change cash={cash:+} bank={bank:+} savings={savings:+}"
                ));
            }
            if before != amounts {
                self.debit = payments::single(self.context.actor, before, amounts, events)
                    .unwrap_or_default();
                self.posting = postings::classify(
                    self.context.actor,
                    before,
                    amounts,
                    events,
                    self.debit,
                    events
                        .iter()
                        .find(|e| e.rows().iter().any(|l| l.item == CASH && l.delta != 0))
                        .map_or(0, |event| super::routes::shop(event.at, self.context.epoch)),
                )
                .unwrap_or_default();
                let posting = self.posting;
                if let Some(delta) = posting.delta() {
                    log.push(format!("checking_observation kind={} tx={} companion={} delta={delta:+} parts={:?} shop_context={:08X} history=unverified",
                        posting.kind,posting.transaction,posting.companion,posting.parts,posting.shop));
                    if posting.kind == vickimod_sdk::buckme::VEHICLE_SALE {
                        self.payment = Some(format!(
                            "Sale {:+} {:+}  Net {delta:+}",
                            posting.parts[0], posting.parts[1]
                        ));
                    }
                }
                if let Some(total) = self.debit.amount() {
                    let d = self.debit;
                    let name = if d.resembles_vehicle_repair() {
                        "Repair pattern"
                    } else if d.resembles_motorcycle_registration() {
                        "Registration pattern"
                    } else {
                        "Payment"
                    };
                    let method = if d.method == vickimod_sdk::payments::WALLET {
                        "cash"
                    } else {
                        "BuckMe"
                    };
                    self.payment = Some(format!("{name}  {method} -{total}"));
                    log.push(format!("debit_match tx={} method={method} amount={total} parts={:?} source={} reason={:08X} merchant=unverified",d.transaction,d.parts,d.source_kind,d.reason));
                }
            }
        }
        if !lost
            && let Some(receipt) = self.sales.update(
                now,
                self.context.actor,
                self.previous.unwrap_or(amounts),
                s,
                events,
                log,
            )
        {
            self.receipt = receipt;
            self.payment = None;
            self.last_loot.clear();
        }
        self.previous = Some(amounts);
        self.at = now;
        let old = self.bag;
        let old_equipment = std::mem::take(&mut self.equipment);
        self.track(now, s, events, lost, log);
        if !lost {
            self.loot.expire(now);
            self.capture_loot(events);
        }
        let object = self.object;
        if self.bag.inventory == 0 {
            rows.extend(self.sales.rows.iter().cloned());
        }
        if let Some(p) = &self.payment {
            rows.push(p.clone());
            if self.debit.stacks == 2 {
                rows.push(format!(
                    "One debit  {} + {}",
                    self.debit.parts[0], self.debit.parts[1]
                ));
            }
        }
        if let Some(items) = self.bag.contents() {
            rows.extend(describe(
                match self.bag.source {
                    TREE => "Player bag",
                    vickimod_sdk::loot::COLLECTION => "Collected",
                    vickimod_sdk::loot::OBJECT => "Object",
                    _ => "Pickup",
                },
                items,
            ));
            if self.bag != old {
                // Validate the contents independently of a world placement.
                // No entity or inventory call is made by this dry run.
                if let Ok(plan) = vickimod_sdk::loot_spawn::Plan::from_bag(
                    vickimod_sdk::math::Vec3::ZERO,
                    &self.bag,
                ) {
                    let status = plan.check_catalog(|id| Some(catalog::lookup(id)));
                    log.push(format!(
                        "bag_manifest stacks={} catalog={status:?} spawn=unverified",
                        plan.items().len()
                    ));
                }
                log.push(format!(
                    "bag_snapshot id={:08X} source={} items={items:?}",
                    self.bag.inventory, self.bag.source
                ));
            }
        } else if self.bag.inventory != 0 {
            rows.push("New bag - no loot added yet".into());
        } else if !self.equipment.is_empty() {
            rows.extend(describe("Equipped (ID pending)", &self.equipment));
            if old_equipment != self.equipment {
                log.push(format!(
                    "bag_equipment pending_id items={:?}",
                    self.equipment
                ));
            }
        } else if s.filled_slots > 1 {
            rows.push("Multiple objects - no combined inventory".into());
        } else if object.is_some() {
            rows.push("No linked bag rows yet".into());
        }
        if self.bag.inventory == 0
            && self.equipment.is_empty()
            && self.sales.rows.is_empty()
            && !self.last_loot.is_empty()
        {
            rows.push("Last loot event".into());
            rows.extend(self.last_loot.iter().cloned());
        }
        rows
    }
}
impl Event {
    fn rows(&self) -> &[Line] {
        &self.lines[..self.lines.len().min(self.total as usize)]
    }
}
fn amounts(s: &Snapshot) -> Option<[i64; 3]> {
    let h = s.held?;
    let a = [h.cash?, h.bank?, h.savings?];
    a.iter().all(|v| *v >= 0).then_some(a)
}
fn purchase(e: &Event) -> Option<i64> {
    if (e.kind, e.code) != PURCHASE
        || e.total as usize > e.lines.len()
        || e.tags[2] == 0
        || !e.rows().iter().any(|l| l.item == e.tags[2] && l.delta > 0)
    {
        return None;
    }
    let mut n = 0i64;
    for l in e.rows().iter().filter(|l| l.item == CASH) {
        if l.delta >= 0 || l.quantity < 0 {
            return None;
        }
        n = n.checked_sub(l.delta)?;
    }
    (n > 0).then_some(n)
}
fn debit_log(log: &mut Vec<String>, e: &Event, cost: i64) {
    log.push(format!(
        "shop_debit tx={} item={:08X} stacks={} amount={cost} history=unverified",
        e.id,
        e.tags[2],
        e.rows().iter().filter(|l| l.item == CASH).count()
    ));
}
fn combine(rows: impl Iterator<Item = (u32, i64)>) -> Option<Vec<Stack>> {
    let mut totals = BTreeMap::<u32, i64>::new();
    for (item, n) in rows {
        if item == 0 || bag_item(item) || n <= 0 {
            return None;
        }
        let total = totals.entry(item).or_default();
        *total = total.checked_add(n)?;
    }
    if totals.is_empty() || totals.len() > 20 {
        return None;
    }
    Some(
        totals
            .into_iter()
            .map(|(item, count)| Stack { item, count })
            .collect(),
    )
}
fn make_bag(id: u32, actor: u32, source: u32, items: &[Stack]) -> Bag {
    let mut bag = Bag {
        inventory: id,
        actor,
        source,
        len: items.len() as u32,
        ..Default::default()
    };
    bag.stacks[..items.len()].copy_from_slice(items);
    bag
}
fn value(items: &[Stack], mut unit: impl FnMut(u32) -> i64) -> Option<i64> {
    if items.is_empty() {
        return None;
    }
    items.iter().try_fold(0i64, |n, s| {
        let v = unit(s.item);
        if v <= 0 || s.count <= 0 {
            return None;
        }
        n.checked_add(v.checked_mul(s.count)?)
    })
}
fn describe(action: &str, items: &[Stack]) -> Vec<String> {
    let v = value(items, |id| catalog::lookup(id).reference)
        .map_or_else(|| "?".into(), |v| v.to_string());
    let mut rows = vec![format!("{action}   Base table {v}")];
    let estimates = make_bag(1, 0, 0, items).comparisons();
    if estimates.yasmani >= 0 {
        rows.push(format!("Yasmani at observed rates {}", estimates.yasmani));
    }
    if estimates.tyrone >= 0 {
        rows.push(format!(
            "Prior quotes  Tyrone {}  Dunk {}",
            estimates.tyrone, estimates.dunk
        ));
    }
    rows.extend(
        items
            .iter()
            .map(|s| format!("{} x {}", s.count, catalog::label(s.item))),
    );
    rows
}
pub(super) fn observe(
    now: Instant,
    revision: u64,
    epoch: u64,
    obs: Option<&Observation>,
    events: &[Event],
    lost: bool,
    logs: &mut Vec<String>,
) -> Vec<String> {
    let mut guard = STATE.lock();
    let Some((o, s)) = obs.and_then(|o| Some((o, o.result.as_ref().ok()?))) else {
        *guard = None;
        return vec![];
    };
    let c = Context {
        epoch,
        revision,
        actor: o.actor as u32,
        slot: o.slot.clone(),
        player: s.inventory,
    };
    if guard.as_ref().is_none_or(|t| {
        t.context != c || now.saturating_duration_since(t.at) >= Duration::from_secs(2)
    }) {
        *guard = Some(Tracker::new(c, now));
    }
    let Some(t) = guard.as_mut() else {
        return vec![];
    };
    t.step(now, s, events, lost, logs)
}
// Only inventory reports whose player origin and one changed row are
// unambiguous contribute to the sample. The independent script-path calls
// below are world-wide and cannot establish where an item came from.
impl Tracker {
    fn capture_loot(&mut self, events: &[Event]) {
        for e in events {
            if !matches!(
                (self.context.actor, e.origin),
                (0, 0xD058_819F) | (1, 0x072B_3FF4)
            ) || e.metadata.is_some()
            {
                continue;
            }
            let [row] = e.rows() else { continue };
            match (e.kind, e.code) {
                (0x33535186, 0xC53CD33B)
                    if row.item == vickimod_sdk::loot::FILLABLE_BAG
                        && row.parent == 0xADD53A2D
                        && carry_slot(row.slot)
                        && row.quantity == 1
                        && row.delta == 1 =>
                {
                    self.loot.created(e.id)
                }
                (0x97039A97, 0xC53CD33B) if row.slot == BAG_CONTENTS && row.item == e.tags[2] => {
                    self.loot
                        .collected(e.id, row.parent, row.item, row.delta, row.quantity)
                }
                _ => {}
            }
        }
    }
}

pub(super) fn discard_world_links() {
    if let Some(t) = STATE.lock().as_mut() {
        t.loot.discard_links();
    }
}

pub(super) fn world_request(
    now: Instant,
    at: Instant,
    epoch: u64,
    revision: u64,
    request: crate::economy::loot_spawn::Request,
) -> Option<(u32, u32)> {
    if now.saturating_duration_since(at) >= Duration::from_secs(2) {
        return None;
    }
    if let Some(t) = STATE.lock().as_mut()
        && t.current(now, epoch, revision)
        && t.previous.is_some()
    {
        let links = t.loot.latest.same_entity_links;
        t.loot.request(request);
        let latest = &t.loot.latest;
        if latest.same_entity_links > links {
            return Some((latest.last_linked_kind, latest.last_linked_config));
        }
    }
    None
}

extern "system" fn latest_loot() -> vickimod_sdk::loot_spawn::Observation {
    if crate::host::economy_current()
        && let Some(t) = STATE.lock().as_ref()
        && t.current(
            Instant::now(),
            accounts::epoch(),
            crate::host::economy_revision(),
        )
        && t.previous.is_some()
    {
        return vickimod_sdk::loot_spawn::Observation {
            actor: t.context.actor,
            ..t.loot.latest
        };
    }
    Default::default()
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_observation_v1()
-> *const vickimod_sdk::loot_spawn::ObservationApiV1 {
    use vickimod_sdk::loot_spawn::ObservationApiV1;
    static API: ObservationApiV1 = ObservationApiV1 {
        version: 1,
        size: size_of::<ObservationApiV1>() as u32,
        latest: latest_loot,
    };
    &API
}

extern "system" fn carried() -> Bag {
    if !crate::host::economy_current() {
        return Bag::default();
    }
    STATE
        .lock()
        .as_ref()
        .map(|t| {
            t.read(
                Instant::now(),
                accounts::epoch(),
                crate::host::economy_revision(),
            )
        })
        .unwrap_or_default()
}
extern "system" fn last_settlement() -> Settlement {
    if !crate::host::economy_current() {
        return Settlement::default();
    }
    STATE
        .lock()
        .as_ref()
        .filter(|t| {
            t.current(
                Instant::now(),
                accounts::epoch(),
                crate::host::economy_revision(),
            )
        })
        .map(|t| t.receipt)
        .unwrap_or_default()
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_v1() -> *const LootApiV1 {
    static API: LootApiV1 = LootApiV1 {
        version: 1,
        size: size_of::<LootApiV1>() as u32,
        lookup: catalog::lookup,
        at: catalog::at,
        carried,
        last_settlement,
    };
    &API
}

#[cfg(test)]
#[test]
fn loot_spawn_requires_player_origin_and_one_exact_addition() {
    use vickimod_sdk::loot::{FILLABLE_BAG, WEED};
    let mut tracker = Tracker::new(
        Context {
            revision: 1,
            epoch: 1,
            actor: 0,
            slot: "example".into(),
            player: 0xC0000002,
        },
        Instant::now(),
    );
    let mut event = Event::new(7798784);
    event.kind = 0x33535186;
    event.code = 0xC53CD33B;
    event.origin = 0xD058819F;
    event.total = 1;
    event.lines[0] = Line {
        item: FILLABLE_BAG,
        parent: 0xADD53A2D,
        slot: 0x2A0DE6F6,
        quantity: 1,
        delta: 1,
    };
    tracker.capture_loot(&[event.clone()]);
    assert_eq!(tracker.loot.latest.bag_creations, 1);
    event.kind = 0x97039A97;
    event.id = 8_000_000;
    event.tags[2] = WEED;
    event.lines[0] = Line {
        item: WEED,
        parent: FILLABLE_BAG,
        slot: BAG_CONTENTS,
        quantity: 5,
        delta: 1,
    };
    let mut wrong = event.clone();
    wrong.origin = 0x072B3FF4;
    let mut mixed = event.clone();
    mixed.total = 2;
    let mut stale = event.clone();
    stale.tags[2] = 1;
    tracker.capture_loot(&[wrong, mixed, stale]);
    assert_eq!(tracker.loot.latest.collections, 0);
    tracker.capture_loot(&[event.clone(), event]);
    let report = tracker.loot.latest;
    assert_eq!(
        (report.last_item, report.last_delta, report.last_total),
        (WEED, 1, 5)
    );
    assert_eq!(report.collections, 1);
    assert_eq!(report.last_model, 0);
}

#[cfg(test)]
mod tests;
