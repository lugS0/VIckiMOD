//! Developer pickup station. At most one submission per direction. Title
//! inventory is only touched here, on the next eligible sampling tick.
use super::super::*;
use native::award::{Outcome, Request, Route};
use std::{collections::BTreeMap, sync::LazyLock};
use vickimod_sdk::{loot, loot_spawn::trial::*};

const FRESH: Duration = Duration::from_millis(1500);
const TIMEOUT: Duration = Duration::from_secs(8);
static SERVICE: LazyLock<Mutex<Service>> = LazyLock::new(Default::default);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    actor: u32,
    slot: String,
    revision: u64,
    epoch: u64,
    inventory: u32,
    held: native::Balances,
    bags: BTreeMap<u32, Bag>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bag {
    container: u32,
    keys: storage::BagKeys,
    items: BTreeMap<u32, i64>,
}
impl Bag {
    fn quantity(&self, item: u32) -> i64 {
        self.items.get(&item).copied().unwrap_or_default()
    }
    fn allows(&self, item: u32, delta: i64) -> bool {
        self.quantity(item)
            .checked_add(delta)
            .is_some_and(|n| (1..i64::from(i32::MAX)).contains(&n))
    }
}
impl Target {
    fn new(obs: &Observation, revision: u64, epoch: u64) -> Option<Self> {
        let s = obs.result.as_ref().ok()?;
        let held = s.held?;
        // The player index can be partial outside the equipped subtrees.
        // Physical carry objects frequently have no inventory of their own.
        if !obs.actor.is_campaign_protagonist()
            || obs.slot.is_empty()
            || s.inventory >> 24 != 0xC0
            || held.blocked.is_some()
            || held.secondary != Some(0)
            || [held.cash, held.bank, held.savings, held.stash]
                .iter()
                .any(|v| v.is_none_or(|n| n < 0))
            || !(1..=2).contains(&s.filled_slots)
            || s.index.bags.len() != s.filled_slots as usize
            || s.index.keys.len() != s.index.bags.len()
        {
            return None;
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut bags = BTreeMap::new();
        for &(slot, container, ref contents) in &s.index.bags {
            let keys = s.index.keys.get(&slot)?;
            if !carry_slot(slot)
                || !storage::supported_container(container, !contents.is_empty())
                || contents.len() > 20
                || keys.stacks.len() != contents.len()
                || bags.contains_key(&slot)
                || keys.owner.contains(&0)
                || !seen.insert(keys.owner)
            {
                return None;
            }
            let mut items = BTreeMap::new();
            for row in contents {
                let key = *keys.stacks.get(&row.item)?;
                if row.slot != BAG_CONTENTS
                    || row.root
                    || matches!(row.item, 0 | u32::MAX)
                    || row.item == container
                    || row.count <= 0
                    || row.count >= i64::from(i32::MAX)
                    || key.contains(&0)
                    || !seen.insert(key)
                    || items.insert(row.item, row.count).is_some()
                {
                    return None;
                }
            }
            bags.insert(
                slot,
                Bag {
                    container,
                    keys: keys.clone(),
                    items,
                },
            );
        }
        Some(Self {
            actor: obs.actor as u32,
            slot: obs.slot.clone(),
            revision,
            epoch,
            inventory: s.inventory,
            held,
            bags,
        })
    }
    fn same_equipment(
        &self,
        actor: u32,
        inventory: u32,
        proof: &(u32, u32, storage::BagKeys),
        manifest: vickimod_sdk::loot_spawn::world::physical::Manifest,
    ) -> bool {
        let (slot, container, keys) = proof;
        self.actor == actor
            && self.inventory == inventory
            && self.bags.len() == 1
            && manifest.model_item == loot::FILLABLE_BAG
            && manifest.valid()
            && self.bags.get(slot).is_some_and(|bag| {
                bag.container == *container
                    && bag.keys == *keys
                    && bag.items.len() == manifest.counts.iter().filter(|&&n| n > 0).count()
                    && ITEMS.map(|(item, _)| bag.quantity(item)) == manifest.counts.map(i64::from)
            })
    }
    fn counts(&self, item: u32) -> [i64; 2] {
        POSITIONS.map(|slot| self.bags.get(&slot).map_or(-1, |b| b.quantity(item)))
    }
    fn matches_change(&self, after: &Self, slot: u32, item: u32, amount: i64) -> bool {
        let mut expected = self.clone();
        let Some(b) = expected.bags.get_mut(&slot) else {
            return false;
        };
        // A new stack gets its identity from the game. Every previously
        // observed identity and every other count must remain identical.
        if b.items.insert(item, amount).is_none()
            && let Some(&key) = after.bags.get(&slot).and_then(|a| a.keys.stacks.get(&item))
        {
            b.keys.stacks.insert(item, key);
        }
        expected == *after
    }
    fn current(&self) -> bool {
        crate::host::economy_current()
            && self.epoch == accounts::epoch()
            && self.revision == crate::host::economy_revision()
    }
}

#[derive(Default)]
struct Service {
    view: Trial,
    detail: BagView,
    route: Option<Route>,
    delta: i64,
    direct: bool,
    input_epoch: u64,
    spent: [bool; 2],
    target: Option<Target>,
    empty_owner: Option<(u32, u64, u64)>,
    sampled: Option<Instant>,
    started: Option<Instant>,
    confirm: bool,
    submitted: bool,
    conflict: bool,
}
impl Service {
    fn fresh(&self, now: Instant) -> bool {
        self.sampled
            .is_some_and(|t| now.saturating_duration_since(t) < FRESH)
    }
    fn arm(&mut self, item: u32, actor: u32, now: Instant) -> bool {
        self.plan(item, actor, 1, false, now)
    }
    fn plan(&mut self, item: u32, actor: u32, delta: i64, direct: bool, now: Instant) -> bool {
        self.plan_slot(item, actor, delta, direct, 0, now)
    }
    fn plan_slot(
        &mut self,
        item: u32,
        actor: u32,
        delta: i64,
        direct: bool,
        slot: u32,
        now: Instant,
    ) -> bool {
        if !matches!(self.view.status, READY | REFUSED | NO_ROUTE | CONFIRMED)
            || !PRESETS.contains(&delta)
            || (!direct && delta != 1)
            || !self.fresh(now)
            || !ITEMS.iter().any(|i| i.0 == item)
        {
            return false;
        }
        let Some(t) = &self.target else { return false };
        if t.actor != actor {
            return false;
        }
        if self.spent[usize::from(delta < 0)] {
            self.detail.reason = USED;
            return false;
        }
        if slot != 0 && !t.bags.contains_key(&slot) {
            self.detail.reason = MISSING_SLOT;
            return false;
        }
        if !t
            .bags
            .iter()
            .any(|(&k, b)| (slot == 0 || slot == k) && b.allows(item, delta))
        {
            self.detail.reason = LEAVE_ONE;
            return false;
        }
        self.route = None;
        let counts = t.counts(item);
        self.detail = BagView {
            requested: slot,
            delta,
            before: counts,
            observed: counts,
            ..Default::default()
        };
        let qty = if slot != 0 || t.bags.len() == 1 {
            t.bags
                .iter()
                .find(|&(&k, _)| slot == 0 || slot == k)
                .map_or(0, |(_, b)| b.quantity(item))
        } else {
            0
        };
        self.direct = direct;
        self.input_epoch = crate::dev_overlay::input_epoch();
        self.delta = delta;
        self.submitted = false;
        self.conflict = false;
        self.view = Trial {
            status: CHECKING,
            actor,
            item,
            before: qty,
            after: qty,
            sequence: self.view.sequence.saturating_add(1),
            ..Default::default()
        };
        self.started = Some(now);
        self.confirm = false;
        true
    }
    fn confirm(&mut self, item: u32, actor: u32, sequence: u64, now: Instant) -> bool {
        let v = self.view;
        if (self.direct && self.input_epoch != crate::dev_overlay::input_epoch())
            || v.status != ARMED
            || self.confirm
            || !self.fresh(now)
            || (v.item, v.actor, v.sequence) != (item, actor, sequence)
            || !self
                .started
                .is_some_and(|t| now.saturating_duration_since(t) < TIMEOUT)
        {
            return false;
        }
        self.confirm = true;
        true
    }
    fn cancel(&mut self) {
        if matches!(self.view.status, CHECKING | ARMED) {
            self.view.status = REFUSED;
            self.detail.reason = CANCELLED;
            self.confirm = false;
        }
    }
    fn receipt(
        &mut self,
        events: &[events::Event],
        submissions: impl Iterator<Item = (Instant, u32)>,
        lost: bool,
    ) {
        if self.view.status != PENDING {
            return;
        }
        let (Some(since), Some(t)) = (self.started, &self.target) else {
            self.conflict = true;
            return;
        };
        self.conflict |= lost;
        for (at, id) in submissions {
            if at >= since && id == self.view.transaction {
                self.conflict |= self.submitted;
                self.submitted = true;
            }
        }
        let [Some(cash), Some(bank), Some(stash)] = [t.held.cash, t.held.bank, t.held.stash] else {
            self.conflict = true;
            return;
        };
        let Some(bag) = t.bags.get(&self.detail.routed) else {
            self.conflict = true;
            return;
        };
        for e in events {
            match e.loot_match(
                self.view,
                self.delta,
                bag.container,
                since,
                [cash, bank, stash],
            ) {
                Some(Ok(id)) if self.view.report == 0 => self.view.report = id,
                Some(_) => self.conflict = true,
                None => {}
            }
        }
    }
    fn step(
        &mut self,
        now: Instant,
        current: Option<Target>,
        run: impl FnOnce(&Target, u32, bool) -> Option<Outcome>,
    ) {
        // A lost focus, tab switch or closing F11 invalidates the direct
        // quote even after the confirm edge and before native dispatch.
        if self.direct
            && self.input_epoch != crate::dev_overlay::input_epoch()
            && matches!(self.view.status, CHECKING | ARMED)
        {
            self.cancel();
            return;
        }
        let fresh = self.fresh(now);
        self.sampled = Some(now);
        let timely = self
            .started
            .is_some_and(|t| now.saturating_duration_since(t) < TIMEOUT);
        let v = &mut self.view;
        match v.status {
            OFF | UNCERTAIN => {}
            CONFIRMED if self.target == current => {}
            PENDING => {
                // Lock even when a submission or report is missing. Never retry a
                // possibly successful award or attempt a compensating debit.
                v.status = UNCERTAIN;
                self.detail.observed = [-1; 2];
                let (Some(before), Some(after)) = (&self.target, current) else {
                    return;
                };
                self.detail.observed = after.counts(v.item);
                let slot = self.detail.routed;
                let Some(bag) = after.bags.get(&slot) else {
                    return;
                };
                v.after = bag.quantity(v.item);
                if self.conflict || !timely || !fresh {
                    return;
                }
                let exact = before.matches_change(&after, slot, v.item, v.before + self.delta);
                if exact && self.submitted && v.report != 0 {
                    self.target = Some(after);
                    v.status = CONFIRMED
                } else if exact || *before == after {
                    v.status = PENDING
                }
            }
            CHECKING | ARMED => {
                let Some(t) = &self.target else {
                    self.cancel();
                    return;
                };
                if !fresh || !timely || Some(t) != current.as_ref() {
                    self.cancel();
                    return;
                }
                let send = v.status == ARMED && self.confirm;
                if v.status == ARMED && !send {
                    return;
                }
                self.confirm = false;
                v.status = match run(t, v.item, send) {
                    Some(Outcome::Preview(route)) if !send => {
                        let Some((&slot, b)) =
                            t.bags.iter().find(|(_, b)| b.keys.owner == route.owner)
                        else {
                            self.detail.reason = UNKNOWN_OWNER;
                            v.status = NO_ROUTE;
                            return;
                        };
                        self.detail.routed = slot;
                        v.before = b.quantity(v.item);
                        v.after = v.before;
                        if self.detail.requested != 0 && self.detail.requested != slot {
                            self.detail.reason = OTHER_SLOT;
                            NO_ROUTE
                        } else if !b.allows(v.item, self.delta) {
                            self.detail.reason = LEAVE_ONE;
                            NO_ROUTE
                        } else if b.keys.stacks.get(&v.item).copied().unwrap_or_default()
                            != route.existing
                        {
                            self.detail.reason = STACK_CHANGED;
                            NO_ROUTE
                        } else {
                            self.route = Some(route);
                            ARMED
                        }
                    }
                    Some(Outcome::Refused) => {
                        self.detail.reason = BAD_PLAN;
                        NO_ROUTE
                    }
                    Some(Outcome::Split) => {
                        self.detail.reason = SPLIT;
                        NO_ROUTE
                    }
                    Some(Outcome::Changed) => {
                        self.detail.reason = PLAN_CHANGED;
                        NO_ROUTE
                    }
                    Some(Outcome::Sent(tx)) if send && self.route.is_some() => {
                        self.spent[usize::from(self.delta < 0)] = true;
                        self.started = Some(now);
                        self.detail.observed = [-1; 2];
                        v.transaction = tx;
                        if matches!(tx, 0 | u32::MAX) {
                            UNCERTAIN
                        } else {
                            PENDING
                        }
                    }
                    _ => {
                        self.detail.reason = WORLD_CHANGED;
                        REFUSED
                    }
                };
            }
            _ => {
                if self.target != current || v.status == NEED_BAG {
                    self.detail = BagView::default();
                    *v = Trial {
                        status: if current.is_some() { READY } else { NEED_BAG },
                        actor: current.as_ref().map_or(0, |t| t.actor),
                        sequence: v.sequence,
                        ..Default::default()
                    };
                }
                self.target = current;
            }
        }
    }
}

pub(in crate::economy) fn reports(
    events: &[events::Event],
    submissions: impl Iterator<Item = (Instant, u32)>,
    lost: bool,
) {
    SERVICE.lock().receipt(events, submissions, lost);
}
pub(in crate::economy) fn configure(_: &Natives, image: &[u8]) {
    // Probe::configure already checked the isolated profile, explicit unit
    // opt-in and session token. sample() requires the tracing/writes flags.
    if native::matches(image) && native::bank::matches(image) {
        let mut s = SERVICE.lock();
        if s.view.status == OFF {
            s.view.status = NEED_BAG
        }
    }
}
// An empty inventory has no award Target. Preserve its observed owner
// separately so a missing observation cannot masquerade as empty equipment.
fn empty_owner(o: &Observation, revision: u64, epoch: u64) -> Option<(u32, u64, u64)> {
    let s = o.result.as_ref().ok()?;
    (o.actor.is_campaign_protagonist()
        && !o.slot.is_empty()
        && s.inventory >> 24 == 0xc0
        && s.filled_slots == 0
        && s.index.bags.is_empty()
        && s.index.keys.is_empty())
    .then_some((o.actor as u32, revision, epoch))
}

pub(in crate::economy) fn sample(
    now: Instant,
    obs: Option<&Observation>,
    revision: u64,
    epoch: u64,
    base: usize,
) {
    let mut s = SERVICE.lock();
    let was = s.view.status;
    if matches!(was, OFF | UNCERTAIN) {
        return;
    }
    let free = crate::title_v1021::read_clock_snapshot(base)
        .is_some_and(|c| c.valid && !c.on_mission && !c.clock_paused);
    let current = obs
        .and_then(|o| Target::new(o, revision, epoch))
        .filter(|t| t.current() && events::bank_ready() && (free || was == PENDING));
    let mut diagnostic = String::new();
    let delta = s.delta;
    let approved = s.route;
    let missing = match obs.and_then(|o| o.result.as_ref().ok()) {
        Some(snapshot) if free && events::bank_ready() => {
            if snapshot.filled_slots == 0 && snapshot.index.bags.is_empty() {
                NO_EQUIPMENT
            } else if snapshot.index.bags.len() != snapshot.filled_slots as usize
                || snapshot.index.keys.len() != snapshot.index.bags.len()
                || current.is_none()
            {
                INCOMPLETE
            } else {
                WORLD_CHANGED
            }
        }
        _ => WORLD_CHANGED,
    };
    s.step(now, current, |t, item, send| {
        let entry = catalog::lookup(item);
        if entry.id != item
            || !matches!(
                entry.category,
                loot::JEWELRY | loot::MARKED_BILLS | loot::NARCOTICS
            )
        {
            diagnostic = "catalog_refused".into();
            return None;
        }
        crate::host::with_economy_permit(revision, || {
            if !free || !t.current() || !events::bank_ready() {
                return None;
            }
            // SAFETY: verified 1.0.2.1, on sampling thread with current permit and
            // verified equipment tree. No handles survive the native call.
            unsafe {
                native::award::run(
                    base,
                    t.inventory,
                    t.held,
                    item,
                    Request {
                        delta,
                        approved: if send { Some(approved?) } else { None },
                    },
                    &mut diagnostic,
                )
            }
        })?
    });
    s.empty_owner = obs
        .filter(|_| s.view.status == NEED_BAG && missing == NO_EQUIPMENT)
        .and_then(|o| empty_owner(o, revision, epoch));
    let v = s.view;
    if v.status == NEED_BAG {
        s.detail.reason = missing;
    }
    let detail = s.detail;
    let container = s
        .target
        .as_ref()
        .and_then(|t| t.bags.get(&detail.routed))
        .map_or(0, |b| b.container);
    drop(s);
    if v.status != was {
        with_host(|h| {
            h.log(2, &format!(
                "native_loot_test status={} actor={} item={:08X} before={} after={} tx={} report={} seq={} container={container:08X} delta={delta} requested={:08X} routed={:08X} reason={} both_before={:?} observed={:?} {diagnostic}",
                v.status,v.actor,v.item,v.before,v.after,v.transaction,v.report,v.sequence,detail.requested,detail.routed,detail.reason,detail.before,detail.observed
            ))
        });
    }
}

fn status_of(s: &Service) -> Trial {
    if matches!(s.view.status, READY | ARMED | CHECKING | REFUSED | NO_ROUTE)
        && (!s.fresh(Instant::now()) || !s.target.as_ref().is_some_and(Target::current))
    {
        return Trial {
            status: NEED_BAG,
            ..Default::default()
        };
    }
    s.view
}
extern "system" fn status() -> Trial {
    status_of(&SERVICE.lock())
}
impl Service {
    fn snapshot(&self, trial: Trial, live: Option<&Target>) -> BagView {
        let mut d = self.detail;
        d.trial = trial;
        d.spent = u32::from(self.spent[0]) | (u32::from(self.spent[1]) << 1);
        if let Some(t) = live {
            for (i, slot) in POSITIONS.into_iter().enumerate() {
                if let Some(b) = t.bags.get(&slot) {
                    d.containers[i] = b.container;
                    d.counts[i] = ITEMS.map(|(item, _)| b.quantity(item));
                }
            }
        } else if trial.status == NEED_BAG && self.view.status != NEED_BAG {
            d.reason = WORLD_CHANGED;
        }
        d
    }
}
pub(super) fn equipped_demo(
    actor: u32,
    inventory: u32,
    proof: &(u32, u32, storage::BagKeys),
    manifest: vickimod_sdk::loot_spawn::world::physical::Manifest,
    epoch: u64,
) -> Option<u32> {
    let s = SERVICE.lock();
    let t = s.target.as_ref()?;
    (s.fresh(Instant::now())
        && t.current()
        && t.epoch == epoch
        && matches!(s.view.status, READY | CONFIRMED | REFUSED | NO_ROUTE)
        && t.same_equipment(actor, inventory, proof, manifest))
    .then_some(proof.1)
}

extern "system" fn inspect() -> BagView {
    let s = SERVICE.lock();
    let trial = status_of(&s);
    let live = s.target.as_ref().filter(|t| {
        !matches!(trial.status, OFF | UNCERTAIN | PENDING | NEED_BAG)
            && s.fresh(Instant::now())
            && t.current()
    });
    let mut view = s.snapshot(trial, live);
    if trial.status == NEED_BAG && view.reason == NO_EQUIPMENT {
        if let Some((actor, revision, epoch)) = s.empty_owner
            && s.fresh(Instant::now())
            && crate::host::economy_current()
            && epoch == accounts::epoch()
            && revision == crate::host::economy_revision()
        {
            view.trial.actor = actor;
        } else {
            view.reason = WORLD_CHANGED;
        }
    }
    view
}
extern "system" fn plan_bag(item: u32, actor: u32, delta: i64, slot: u32) -> u64 {
    let mut s = SERVICE.lock();
    if s.target.as_ref().is_some_and(Target::current)
        && s.plan_slot(item, actor, delta, true, slot, Instant::now())
    {
        s.view.sequence
    } else {
        0
    }
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_bags_v3() -> *const BagsV3 {
    static API: BagsV3 = BagsV3 {
        size: size_of::<BagsV3>() as u32,
        version: 3,
        inspect,
        arm: plan_bag,
    };
    crate::validation_api(&API)
}
extern "system" fn request(item: u32, actor: u32) -> bool {
    let mut s = SERVICE.lock();
    s.target.as_ref().is_some_and(Target::current) && s.arm(item, actor, Instant::now())
}
extern "system" fn accept(item: u32, actor: u32, sequence: u64) -> bool {
    let mut s = SERVICE.lock();
    !s.direct
        && s.target.as_ref().is_some_and(Target::current)
        && s.confirm(item, actor, sequence, Instant::now())
}
extern "system" fn plan_direct(item: u32, actor: u32, delta: i64) -> u64 {
    let mut s = SERVICE.lock();
    if s.target.as_ref().is_some_and(Target::current)
        && s.plan(item, actor, delta, true, Instant::now())
    {
        s.view.sequence
    } else {
        0
    }
}
extern "system" fn accept_direct(item: u32, actor: u32, delta: i64, sequence: u64) -> bool {
    let mut s = SERVICE.lock();
    s.direct
        && s.delta == delta
        && s.target.as_ref().is_some_and(Target::current)
        && s.confirm(item, actor, sequence, Instant::now())
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_direct_v2() -> *const DirectV2 {
    static API: DirectV2 = DirectV2 {
        size: size_of::<DirectV2>() as u32,
        version: 2,
        arm: plan_direct,
        confirm: accept_direct,
    };
    crate::validation_api(&API)
}
extern "system" fn withdraw() {
    SERVICE.lock().cancel()
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_trial_v1() -> *const ApiV1 {
    static API: ApiV1 = ApiV1 {
        size: size_of::<ApiV1>() as u32,
        version: 1,
        read: status,
        arm: request,
        confirm: accept,
        cancel: withdraw,
    };
    crate::validation_api(&API)
}

#[cfg(test)]
mod tests {
    use super::*;
    use loot::{FILLABLE_BAG, WEED};
    fn observation() -> Observation {
        let mut o = inspector::tests::sample(11496);
        let s = o.result.as_mut().unwrap();
        let held = s.held.as_mut().unwrap();
        held.secondary = Some(0);
        held.bank = Some(468900);
        s.index.partial = true;
        s.index.keys.insert(
            POSITIONS[0],
            storage::BagKeys {
                owner: [11, 22],
                ..Default::default()
            },
        );
        s.index.bags.push((0x2A0DE6F6, FILLABLE_BAG, vec![]));
        let (id, model) = (0xA30003F7, 0xCC8B2EC5037E818D);
        s.contents.push(native::Contents {
            loot: None,
            id,
            model,
            items: vec![],
            index: Default::default(),
            partial: false,
        });
        s.carried = Carried::Object {
            model,
            inventory: Some(id),
        };
        s.filled_slots = 1;
        o
    }
    #[test]
    fn no_equipment_preserves_actor_without_creating_an_award_target() {
        let mut o = observation();
        o.actor = OwnerId::Jason;
        assert_eq!(empty_owner(&o, 5, 6), None);
        let s = o.result.as_mut().unwrap();
        s.filled_slots = 0;
        s.index.bags.clear();
        s.index.keys.clear();
        assert_eq!(empty_owner(&o, 5, 6), Some((1, 5, 6)));
        assert!(Target::new(&o, 5, 6).is_none());
        o.actor = OwnerId::Lucia;
        assert_eq!(empty_owner(&o, 5, 6), Some((0, 5, 6)));
        o.slot.clear();
        assert_eq!(empty_owner(&o, 5, 6), None);
    }
    fn preview(t: &Target, item: u32, slot: u32) -> Outcome {
        let keys = &t.bags[&slot].keys;
        Outcome::Preview(Route {
            owner: keys.owner,
            existing: keys.stacks.get(&item).copied().unwrap_or_default(),
        })
    }
    fn first(t: &mut Target) -> &mut Bag {
        t.bags.get_mut(&POSITIONS[0]).unwrap()
    }
    fn target() -> Target {
        Target::new(&observation(), 1, 2).unwrap()
    }
    #[test]
    fn demo_bag_requires_exact_identity_and_unchanged_contents() {
        let mut t = target();
        let b = first(&mut t);
        b.items.insert(WEED, 1);
        b.keys.stacks.insert(WEED, [123, 456]);
        let p = (POSITIONS[0], b.container, b.keys.clone());
        let m = vickimod_sdk::loot_spawn::world::physical::Manifest {
            model_item: FILLABLE_BAG,
            counts: [1, 0, 0, 0, 0, 0],
        };
        assert!(t.same_equipment(t.actor, t.inventory, &p, m));
        assert!(!t.same_equipment(1 - t.actor, t.inventory, &p, m));
        assert!(!t.same_equipment(t.actor, 0, &p, m));
        let duplicate = first(&mut t).clone();
        t.bags.insert(POSITIONS[1], duplicate);
        assert!(!t.same_equipment(t.actor, t.inventory, &p, m));
        t.bags.remove(&POSITIONS[1]);
        first(&mut t).items.insert(WEED, 2);
        assert!(!t.same_equipment(t.actor, t.inventory, &p, m));
        first(&mut t).items.insert(WEED, 1);
        first(&mut t).keys.owner = [3, 4];
        assert!(!t.same_equipment(t.actor, t.inventory, &p, m));
    }
    fn never(_: &Target, _: u32, _: bool) -> Option<Outcome> {
        panic!("must not enter title")
    }
    fn ready(now: Instant) -> Service {
        let mut s = Service::default();
        s.view.status = NEED_BAG;
        s.step(now, Some(target()), never);
        assert_eq!(s.view.status, READY);
        s
    }
    fn armed(now: Instant) -> Service {
        let mut s = ready(now);
        assert!(s.arm(WEED, 0, now));
        assert!(!s.confirm(WEED, 0, s.view.sequence, now));
        s.step(now, Some(target()), |t0, item, send| {
            assert!(!send);
            assert_eq!(item, WEED);
            Some(preview(t0, item, POSITIONS[0]))
        });
        assert_eq!(s.view.status, ARMED);
        s
    }
    fn pending(now: Instant) -> Service {
        let mut s = armed(now);
        let n = s.view.sequence;
        assert!(!s.confirm(WEED, 1, n, now));
        assert!(!s.confirm(WEED, 0, n + 1, now));
        assert!(!s.confirm(ITEMS[1].0, 0, n, now));
        assert!(s.confirm(WEED, 0, n, now));
        assert!(!s.confirm(WEED, 0, n, now));
        s.step(now, Some(target()), |_, item, send| {
            assert!(send);
            assert_eq!(item, WEED);
            Some(Outcome::Sent(0x140000))
        });
        assert_eq!(s.view.status, PENDING);
        s
    }
    #[test]
    fn require_complete_equipment_without_physical_handle() {
        let mut o = observation();
        assert!(Target::new(&o, 1, 2).is_some());
        o.result.as_mut().unwrap().index.bags[0].1 = loot::BAG;
        assert!(Target::new(&o, 1, 2).is_some());
        o.result.as_mut().unwrap().index.bags[0].1 = 0x1234;
        assert!(Target::new(&o, 1, 2).is_none());
        let mut o = observation();
        o.result
            .as_mut()
            .unwrap()
            .index
            .bags
            .push((0x42ED18B0, FILLABLE_BAG, vec![]));
        assert!(Target::new(&o, 1, 2).is_none());
        let mut o = observation();
        o.result.as_mut().unwrap().carried = Carried::None;
        o.result.as_mut().unwrap().contents.clear();
        assert!(Target::new(&o, 1, 2).is_some());
        o.result.as_mut().unwrap().index.keys.clear();
        assert!(Target::new(&o, 1, 2).is_none());
    }
    fn pair() -> Observation {
        let mut o = observation();
        let s = o.result.as_mut().unwrap();
        s.contents.clear();
        s.carried = Carried::Object {
            model: 0xCC8B2EC5037E818D,
            inventory: None,
        };
        s.filled_slots = 2;
        s.index.bags.clear();
        for (slot, n) in [(POSITIONS[1], 13), (POSITIONS[0], 9)] {
            s.index.bags.push((
                slot,
                loot::BAG,
                vec![storage::Stack {
                    item: WEED,
                    slot: BAG_CONTENTS,
                    count: n,
                    root: false,
                    class_tag: None,
                }],
            ));
            s.index.keys.insert(
                slot,
                storage::BagKeys {
                    owner: [n as u64, 1],
                    stacks: BTreeMap::from([(WEED, [n as u64, 2])]),
                },
            );
        }
        o
    }
    #[test]
    fn unlisted_container_requires_existing_contents_and_exact_native_report() {
        const CUSTOM: u32 = 0xdedededd;
        let now = Instant::now();
        for parent in [CUSTOM, loot::BAG] {
            let mut o = pair();
            let slot = POSITIONS[1];
            let b = &mut o.result.as_mut().unwrap().index.bags[0];
            assert_eq!(b.0, slot);
            b.1 = CUSTOM;
            let t = Target::new(&o, 1, 2).unwrap();
            let mut s = ready(now);
            s.step(now, Some(t.clone()), never);
            assert!(s.plan_slot(WEED, 0, 1, true, slot, now));
            s.step(now, Some(t.clone()), |t, item, _| {
                Some(preview(t, item, slot))
            });
            assert!(s.confirm(WEED, 0, s.view.sequence, now));
            s.step(now, Some(t.clone()), |_, _, send| {
                assert!(send);
                Some(Outcome::Sent(0x140000))
            });
            s.receipt(
                &[events::bag_report(now, parent, WEED, 14)],
                std::iter::once((now, 0x140000)),
                false,
            );
            let mut after = t;
            after.bags.get_mut(&slot).unwrap().items.insert(WEED, 14);
            s.step(now, Some(after), never);
            assert_eq!(
                s.view.status,
                if parent == CUSTOM {
                    CONFIRMED
                } else {
                    UNCERTAIN
                }
            );
        }
        for id in [0, u32::MAX, WEED, CASH, BANK] {
            let mut o = pair();
            o.result.as_mut().unwrap().index.bags[0].1 = id;
            assert!(Target::new(&o, 1, 2).is_none());
        }
    }
    #[test]
    fn two_identical_models_are_resolved_by_equipment_and_unique_keys() {
        let mut o = pair();
        let t = Target::new(&o, 1, 2).unwrap();
        assert_eq!(t.counts(WEED), [9, 13]);
        let [a, b] = POSITIONS;
        o.result.as_mut().unwrap().index.bags.reverse();
        assert_eq!(Target::new(&o, 1, 2), Some(t));
        for case in 0..6 {
            let mut o = pair();
            let s = o.result.as_mut().unwrap();
            let keys = s.index.keys.get_mut(&b).unwrap();
            match case {
                0 => keys.owner = [9, 1],
                1 => {
                    keys.stacks.insert(WEED, [9, 2]);
                }
                2 => keys.owner = [0, 0],
                3 => s.filled_slots = 1,
                4 => s.index.bags[0].0 = a,
                _ => keys.stacks.clear(),
            }
            assert!(Target::new(&o, 1, 2).is_none());
        }
    }
    #[test]
    fn different_route_split_unknown_and_stale_stack_spend_nothing() {
        let now = Instant::now();
        let t = Target::new(&pair(), 1, 2).unwrap();
        let [a, b] = POSITIONS;
        let mut s = ready(now);
        s.step(now, Some(t.clone()), never);
        assert!(!s.plan_slot(WEED, 0, 1, true, 99, now));
        assert_eq!(s.detail.reason, MISSING_SLOT);
        for (result, reason) in [
            (preview(&t, WEED, b), OTHER_SLOT),
            (Outcome::Split, SPLIT),
            (
                Outcome::Preview(Route {
                    owner: [42, 42],
                    existing: [9, 2],
                }),
                UNKNOWN_OWNER,
            ),
            (
                Outcome::Preview(Route {
                    owner: [9, 1],
                    existing: [13, 2],
                }),
                STACK_CHANGED,
            ),
        ] {
            assert!(s.plan_slot(WEED, 0, 1, true, a, now));
            s.step(now, Some(t.clone()), |_, _, send| {
                assert!(!send);
                Some(result)
            });
            assert_eq!((s.view.status, s.detail.reason), (NO_ROUTE, reason));
            assert!(!s.confirm(WEED, 0, s.view.sequence, now));
        }
        assert!(s.plan_slot(WEED, 0, 1, true, a, now));
        s.step(now, Some(t.clone()), |_, _, _| Some(preview(&t, WEED, a)));
        assert!(s.confirm(WEED, 0, s.view.sequence, now));
        s.step(now, Some(t), |_, _, send| {
            assert!(send);
            Some(Outcome::Changed)
        });
        assert_eq!(s.detail.reason, PLAN_CHANGED);
        assert_eq!(s.spent, [false; 2]);
    }
    #[test]
    fn two_bags_require_exact_destination_and_unchanged_peer() {
        let now = Instant::now();
        let [a, b] = POSITIONS;
        for (slot, delta, requested) in [(b, 1, 0), (a, -1, a), (a, 1, a), (b, -1, 0)] {
            for other in 0..4 {
                let t = Target::new(&pair(), 1, 2).unwrap();
                let mut s = ready(now);
                s.step(now, Some(t.clone()), never);
                assert!(s.plan_slot(WEED, 0, delta, true, requested, now));
                s.step(now, Some(t.clone()), |_, _, send| {
                    assert!(!send);
                    Some(preview(&t, WEED, slot))
                });
                let d = s.snapshot(s.view, Some(&t));
                assert_eq!(d.before, [9, 13]);
                assert_eq!(d.routed, slot);
                assert_eq!(d.trial.before, t.bags[&slot].quantity(WEED));
                assert!(s.confirm(WEED, 0, s.view.sequence, now));
                s.step(now, Some(t.clone()), |_, _, send| {
                    assert!(send);
                    Some(Outcome::Sent(0x140000))
                });
                let count = d.trial.before + delta;
                let event = if delta > 0 {
                    events::bag_report(now, loot::BAG, WEED, count)
                } else {
                    events::removal_report(now, loot::BAG, WEED, count)
                };
                s.receipt(&[event], std::iter::once((now, 0x140000)), false);
                let mut after = t.clone();
                let peer = if slot == a { b } else { a };
                if other != 1 {
                    after.bags.get_mut(&slot).unwrap().items.insert(WEED, count);
                }
                if matches!(other, 1 | 2) {
                    *after
                        .bags
                        .get_mut(&peer)
                        .unwrap()
                        .items
                        .get_mut(&WEED)
                        .unwrap() += delta;
                }
                if other == 3 {
                    after.bags.get_mut(&peer).unwrap().keys.owner[0] += 1;
                }
                let observed = after.counts(WEED);
                s.step(now, Some(after), never);
                assert_eq!(s.detail.observed, observed);
                assert_eq!(
                    s.view.status,
                    if other == 0 { CONFIRMED } else { UNCERTAIN }
                );
            }
        }
    }
    #[test]
    fn peer_swap_during_review_cancels_and_debit_checks_actual_bag() {
        let now = Instant::now();
        let mut t = Target::new(&pair(), 1, 2).unwrap();
        let [a, b] = POSITIONS;
        let mut s = ready(now);
        s.step(now, Some(t.clone()), never);
        assert!(s.plan(WEED, 0, -10, true, now));
        s.step(now, Some(t.clone()), |_, _, _| Some(preview(&t, WEED, a)));
        assert_eq!(s.detail.reason, LEAVE_ONE);
        assert!(s.plan(WEED, 0, -10, true, now));
        s.step(now, Some(t.clone()), |_, _, _| Some(preview(&t, WEED, b)));
        assert!(s.confirm(WEED, 0, s.view.sequence, now));
        first(&mut t).keys.owner[0] += 1;
        s.step(now, Some(t), never);
        assert_eq!(s.view.status, REFUSED);
        assert_eq!(s.spent, [false; 2]);
    }
    #[test]
    fn standard_bag_with_two_jewelry_stacks_needs_its_own_report() {
        let now = Instant::now();
        let mut o = observation();
        let s = o.result.as_mut().unwrap();
        let item = 0x961EDE90;
        let stack = |item, count| storage::Stack {
            item,
            count,
            class_tag: None,
            slot: BAG_CONTENTS,
            root: false,
        };
        s.index.bags[0] = (
            0x2A0DE6F6,
            loot::BAG,
            vec![stack(0x8F07F1C7, 10), stack(item, 25)],
        );
        s.index.keys.get_mut(&POSITIONS[0]).unwrap().stacks =
            BTreeMap::from([(item, [1, 2]), (0x8F07F1C7, [3, 4])]);
        let t = Target::new(&o, 1, 2).unwrap();
        for parent in [loot::BAG, FILLABLE_BAG] {
            let mut service = ready(now);
            service.step(now, Some(t.clone()), never);
            assert!(service.arm(item, 0, now));
            assert_eq!(service.view.before, 25);
            service.step(now, Some(t.clone()), |t0, item, send| {
                assert!(!send);
                Some(preview(t0, item, POSITIONS[0]))
            });
            assert!(service.confirm(item, 0, service.view.sequence, now));
            service.step(now, Some(t.clone()), |_, _, send| {
                assert!(send);
                Some(Outcome::Sent(0x140000))
            });
            service.receipt(
                &[events::bag_report(now, parent, item, 26)],
                std::iter::once((now, 0x140000)),
                false,
            );
            let mut after = t.clone();
            first(&mut after).items.insert(item, 26);
            service.step(now, Some(after), never);
            assert_eq!(
                service.view.status,
                if parent == loot::BAG {
                    CONFIRMED
                } else {
                    UNCERTAIN
                }
            );
        }
        let mut service = ready(now);
        service.step(now, Some(t.clone()), never);
        assert!(service.arm(item, 0, now));
        service.step(now, Some(t.clone()), |_, _, send| {
            assert!(!send);
            Some(Outcome::Refused)
        });
        assert_eq!(service.view.status, NO_ROUTE);
        assert!(!service.confirm(item, 0, service.view.sequence, now));
        assert!(service.arm(item, 0, now));
        let mut swapped = t;
        first(&mut swapped).container = FILLABLE_BAG;
        service.step(now, Some(swapped), never);
        assert_eq!(service.view.status, REFUSED);
    }

    #[test]
    fn direct_epoch_change_rejects_held_key_and_queued_dispatch() {
        let now = Instant::now();
        for queued in [true, false] {
            let mut s = ready(now);
            assert!(s.plan(WEED, 0, 1, true, now));
            s.step(now, Some(target()), |t0, item, _| {
                Some(preview(t0, item, POSITIONS[0]))
            });
            if queued {
                assert!(s.confirm(WEED, 0, s.view.sequence, now));
            }
            s.input_epoch ^= 1;
            assert!(!s.confirm(WEED, 0, s.view.sequence, now));
            s.step(now, Some(target()), never);
            assert_eq!(s.view.status, REFUSED);
        }
    }
    #[test]
    fn direct_requires_presets_complete_route_and_a_remaining_stack() {
        let now = Instant::now();
        for delta in PRESETS {
            let mut t = target();
            first(&mut t).items.insert(WEED, 10);
            let mut s = ready(now);
            s.step(now, Some(t.clone()), never);
            for bad in [0, 3, -11, i64::MIN, -10] {
                assert!(!s.plan(WEED, 0, bad, true, now));
            }
            first(&mut t).items.insert(WEED, 11);
            s.step(now, Some(t.clone()), never);
            assert!(s.plan(WEED, 0, delta, true, now));
            assert!(!s.confirm(WEED, 0, s.view.sequence, now));
            s.step(now, Some(t.clone()), |t0, item, send| {
                assert!(!send);
                Some(preview(t0, item, POSITIONS[0]))
            });
            assert!(s.confirm(WEED, 0, s.view.sequence, now));
            s.step(now, Some(t.clone()), |_, _, send| {
                assert!(send);
                Some(Outcome::Sent(0x140000))
            });
            first(&mut t).items.insert(WEED, 11 + delta);
            s.step(now, Some(t), never);
            assert_eq!(s.view.status, PENDING);
            assert!(s.spent[usize::from(delta < 0)]);
            assert!(!s.spent[usize::from(delta > 0)]);
        }
    }
    #[test]
    fn matched_direction_stays_locked_and_opposite_requires_new_report() {
        let now = Instant::now();
        let mut s = pending(now);
        s.receipt(
            &[events::loot_report(now)],
            std::iter::once((now, 0x140000)),
            false,
        );
        let mut t = target();
        first(&mut t).items.insert(WEED, 1);
        s.step(now, Some(t.clone()), never);
        assert_eq!(s.view.status, CONFIRMED);
        assert!(!s.plan(WEED, 0, -1, true, now));
        first(&mut t).items.insert(WEED, 2);
        s.step(now, Some(t), never);
        assert!(!s.plan(WEED, 0, 2, true, now));
        assert!(s.plan(WEED, 0, -1, true, now));
        assert_eq!(s.view.report, 0);
        assert!(!s.submitted);
    }
    #[test]
    fn only_explicit_current_preview_can_send() {
        let now = Instant::now();
        let mut s = Service::default();
        s.step(now, Some(target()), never);
        assert!(!s.arm(WEED, 0, now));
        let mut s = ready(now);
        for item in [CASH, 0, u32::MAX, FILLABLE_BAG] {
            assert!(!s.arm(item, 0, now))
        }
        assert!(!s.arm(WEED, 1, now));
        assert!(!s.arm(WEED, 0, now + FRESH));
        assert!(s.arm(WEED, 0, now));
        s.step(now, Some(target()), |_, _, _| Some(Outcome::Refused));
        assert_eq!(s.view.status, NO_ROUTE);
        let mut s = armed(now);
        assert!(s.confirm(WEED, 0, s.view.sequence, now));
        s.cancel();
        s.step(now, Some(target()), never);
        assert_eq!(s.view.status, REFUSED);
        for (i, mut t) in [target(), target(), target()].into_iter().enumerate() {
            let mut s = armed(now);
            assert!(s.confirm(WEED, 0, s.view.sequence, now));
            match i {
                0 => t.epoch += 1,
                1 => t.held.cash = Some(11),
                _ => first(&mut t).keys.owner[0] += 1,
            }
            s.step(now, Some(t), never);
            assert_eq!(s.view.status, REFUSED);
        }
    }
    #[test]
    fn confirm_only_after_submit_report_and_matching_single_bag_delta() {
        let now = Instant::now();
        let mut s = pending(now);
        let mut after = target();
        first(&mut after).items.insert(WEED, 1);
        s.step(now, Some(after.clone()), never);
        assert_eq!(s.view.status, PENDING);
        s.receipt(&[events::loot_report(now)], std::iter::empty(), false);
        s.step(now, Some(after.clone()), never);
        assert_eq!(s.view.status, PENDING);
        s.receipt(&[], std::iter::once((now, 0x140000)), false);
        s.step(now, Some(after), never);
        assert_eq!(s.view.status, CONFIRMED);
        assert_eq!(s.view.report, 0x140100);
        assert!(!s.arm(WEED, 0, now));
    }
    #[test]
    fn uncertain_or_conflicting_results_lock_instead_of_retrying() {
        let now = Instant::now();
        for i in 0..6 {
            let mut after = target();
            first(&mut after).items.insert(WEED, 1);
            let mut s = pending(now);
            let mut events = vec![events::loot_report(now)];
            match i {
                0 => first(&mut after).keys.owner[0] += 1,
                1 => after.held.cash = Some(1),
                2 => events.push(events::loot_report(now)),
                3 => events[0] = events::unit_report(now),
                4 => {
                    first(&mut after).items.insert(ITEMS[1].0, 1);
                }
                _ => {}
            }
            s.receipt(&events, std::iter::once((now, 0x140000)), i == 5);
            s.step(now, Some(after), never);
            assert_eq!(s.view.status, UNCERTAIN);
            assert!(!s.arm(WEED, 0, now));
        }
        let mut s = pending(now);
        s.step(now + TIMEOUT, Some(target()), never);
        assert_eq!(s.view.status, UNCERTAIN);
    }
}
