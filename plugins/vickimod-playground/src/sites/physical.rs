//! One native object per spawn, optionally backed by a saved placement. A preview cannot turn into an
//! award. Only a fresh physical serial can enter the inventory planner.
use super::*;
use vickimod_sdk::{
    loot::{Stack, inventory::Slot},
    loot_spawn::{
        Plan,
        world::physical::{Manifest, Snapshot, resolve},
    },
};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Stage {
    Spawning,
    Present,
    Removing,
    Handoff,
    Equipped,
    Collecting,
    Confirmed,
    Cleared,
    Failed,
    Locked,
}

pub(super) struct Object {
    serial: u64,
    persistent: bool,
    destination: Option<Slot>,
    handoff: u32,
    manifest: Manifest,
    temp: Temporary,
    stage: Stage,
    binding: u32,
    bound: bool,
    inspections: u32,
    reason: &'static str,
    station: Station,
    review: Option<Instant>,
}
impl Object {
    fn active(&self) -> bool {
        matches!(
            self.stage,
            Stage::Spawning | Stage::Present | Stage::Removing | Stage::Collecting | Stage::Handoff
        )
    }
    fn near(&self, f: Frame) -> bool {
        f.actor == self.temp.actor
            && experiments::safe(f)
            && (1.0..=2.5).contains(&self.station.distance(f.position))
    }
    fn matches(&self, s: Snapshot) -> bool {
        s.serial == self.serial && s.manifest == self.manifest && s.serial != 0
    }
    fn bag(&self) -> bool {
        self.manifest.model_item == FILLABLE_BAG
    }
    fn inspect(&mut self, api: &VickiModCoreApiV1) -> &'static str {
        let text = format!(
            "{}  {}",
            if self.bound {
                "Bag contents (game)"
            } else if self.bag() {
                "Bag contents (VIckiMOD)"
            } else {
                "Loose item"
            },
            describe(&self.temp.plan)
        );
        // SAFETY: Core copies the text during the synchronous callback.
        unsafe { (api.post_hud_notification)(text.as_ptr().cast(), text.len()) };
        self.inspections = self.inspections.saturating_add(1);
        "Physical contents inspected"
    }
    fn claim(&mut self, db: &ApiV1, minute: u64, f: Frame) -> &'static str {
        if self.bag() {
            return "Inspect the bag. Only loose items support collection";
        }
        if !self.near(f)
            || !collection_enabled()
            || RESTORED.load(Acquire)
            || !SAVED.lock().collection.idle()
        {
            return "Collection unavailable";
        }
        if self.persistent && !persistent::reserve(&self.temp.plan, minute) {
            return "Persistent site unavailable";
        }
        let result = self
            .temp
            .start_in(db, minute, f, managed::view(), self.destination);
        if self.temp.collection.state() != CollectionState::Checking {
            if self.persistent {
                persistent::settle(&self.temp.plan, None, false);
            }
            return result;
        }
        self.stage = Stage::Collecting;
        self.reason = "Checking destination";
        "Physical collection queued"
    }
    fn offer_bag(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        minute: u64,
        s: Snapshot,
    ) -> &'static str {
        if !handoff_enabled()
            || !self.bag()
            || self.stage != Stage::Present
            || !self.near(f)
            || !self.matches(s)
            || !s.present
            || !s.bound
            || RESTORED.load(Acquire)
            || !SAVED.lock().collection.idle()
            || !managed::view().is_some_and(|v| {
                v.trial.actor == u32::from(f.actor)
                    && v.containers == [0; 2]
                    && v.counts == [[0; 6]; 2]
                    && v.trial.status == vickimod_sdk::loot_spawn::trial::NEED_BAG
                    && v.reason == vickimod_sdk::loot_spawn::trial::NO_EQUIPMENT
            })
        {
            return "Need a verified filled bag and both equipment slots empty";
        }
        if self.persistent && !persistent::reserve(&self.temp.plan, minute) {
            return "Persistent site unavailable";
        }
        if !world::physical::handoff(self.serial) {
            if self.persistent {
                persistent::settle(&self.temp.plan, None, false)
            }
            return "Bag handoff unavailable";
        }
        self.station.clear(api);
        self.handoff = world::physical::OFFERED;
        self.bound = true;
        self.binding = s.binding;
        self.stage = Stage::Handoff;
        self.reason = "Whole bag pickup queued";
        self.reason
    }
    fn poll_bag(&mut self, minute: Option<u64>) {
        use world::physical as h;
        self.handoff = h::handoff_status(self.serial);
        match self.handoff {
            h::EQUIPPED => {
                self.stage = Stage::Equipped;
                self.reason = "Bag equipped with verified contents";
                if self.persistent {
                    persistent::settle(&self.temp.plan, minute, true);
                }
            }
            h::DECLINED => {
                if self.persistent {
                    persistent::settle(&self.temp.plan, None, false)
                }
                self.stage = Stage::Failed;
                self.reason = "Game declined the bag before transfer";
                if let Some(a) = resolve() {
                    (a.remove)(self.serial, false);
                }
            }
            h::OFFERED => {}
            h::RELEASED => self.reason = "Use the game's pickup control",
            h::TASK_SENT => self.reason = "Waiting for native pickup",
            _ => {
                self.stage = Stage::Locked;
                self.reason = "Bag transfer uncertain. Do not retry";
            }
        }
    }
    fn fail(&mut self, why: &'static str) {
        self.stage = if matches!(
            self.temp.collection.state(),
            CollectionState::Submitted | CollectionState::Locked
        ) {
            Stage::Locked
        } else {
            Stage::Failed
        };
        self.temp.collection.abandon();
        self.reason = why;
    }
    fn collect_tick(&mut self, s: Snapshot, eligible: bool, minute: Option<u64>) {
        let stage = self.temp.collection.state();
        if stage != CollectionState::Submitted && (!eligible || minute.is_none()) {
            self.fail("Player or world changed");
            return;
        }
        match (stage, s.status) {
            (CollectionState::Checking, world::VISIBLE) if s.present => {
                self.temp.advance(true, minute);
                if self.temp.collection.idle() {
                    self.fail("No compatible route")
                }
            }
            (CollectionState::Ready(slot), world::VISIBLE) if s.present => {
                if !managed::view().is_some_and(|d| managed::reversible(d, slot))
                    || !resolve().is_some_and(|a| (a.remove)(self.serial, true))
                {
                    self.fail("Route or object changed");
                } else {
                    self.reason = "Waiting for verified object removal"
                }
            }
            (CollectionState::Ready(_), world::REMOVING) => {}
            (CollectionState::Ready(_) | CollectionState::Submitted, world::REMOVED)
                if s.consumed =>
            {
                self.temp.advance(eligible, minute);
                self.reason = self.temp.reason;
                if self.temp.result == "confirmed" {
                    self.stage = Stage::Confirmed
                } else if matches!(
                    self.temp.collection.state(),
                    CollectionState::Idle | CollectionState::Locked
                ) {
                    self.fail("Inventory did not confirm collection")
                }
            }
            _ => self.fail("Missing or unverified physical object"),
        }
    }
}
fn targeted_item(
    d: vickimod_sdk::loot_spawn::trial::BagView,
    actor: u8,
    slot: Slot,
) -> Option<usize> {
    if d.trial.actor != u32::from(actor) {
        return None;
    }
    // Prefer a unique stack so the game's own planner is unambiguous.
    let other = if slot == Slot::A { Slot::B } else { Slot::A };
    (0..2)
        .filter(|&i| d.select(slot, ITEMS[i].0, 1).is_some())
        .min_by_key(|&i| d.quantity(other, ITEMS[i].0).unwrap_or(0) > 0)
}
fn plan(
    point: Vec3,
    action: Action,
    actor: u8,
    destination: Option<Slot>,
    recipe: Option<Manifest>,
) -> Option<(Site, Manifest)> {
    let bag = matches!(
        action,
        Action::Spawnbag | Action::Keepbag | Action::Keepjewels
    );
    if recipe.is_some() && !matches!(action, Action::Spawnbag) {
        return None;
    }
    let plan = if bag {
        let counts = if let Some(m) = recipe {
            if !m.valid() || m.model_item != FILLABLE_BAG {
                return None;
            }
            m.counts
        } else if matches!(action, Action::Keepjewels) {
            persistent::JEWELS
        } else {
            persistent::MIXED
        };
        let stacks: Vec<_> = ITEMS
            .into_iter()
            .zip(counts)
            .filter(|(_, count)| *count > 0)
            .map(|((item, _), count)| Stack {
                item,
                count: count.into(),
            })
            .collect();
        Plan::filled(point, &stacks)
    } else {
        let view = managed::view();
        let i = if let Some(slot) = destination {
            targeted_item(view?, actor, slot)?
        } else {
            (0..2)
                .find(|&i| view.is_some_and(|v| managed::existing(v, actor, ITEMS[i].0)))
                .unwrap_or(0)
        };
        Plan::prop(point, ITEMS[i].0)
    }
    .ok()?;
    let m = Manifest::from_plan(&plan)?;
    let site = Site::new(
        point,
        bag.then(|| CASE.into()),
        plan.items().iter().map(|s| (item(s.item), s.count as u32)),
    )
    .ok()?;
    Some((site, m))
}

fn handoff_enabled() -> bool {
    collection_enabled() && std::env::var("VICKIMOD_PHYSICAL_BAG_HANDOFF").as_deref() == Ok("1")
}
impl Lab {
    pub(super) fn detach_physical(&mut self, api: &VickiModCoreApiV1) {
        if let Some(o) = self.physical.take() {
            o.station.clear(api);
            if matches!(o.stage, Stage::Present | Stage::Spawning)
                && let Some(a) = resolve()
            {
                (a.remove)(o.serial, false);
            }
        }
    }
    pub(crate) fn equipped_demo(&self, actor: u8) -> Option<(u64, u32)> {
        let o = self.physical.as_ref()?;
        if !handoff_enabled()
            || RESTORED.load(Acquire)
            || o.stage != Stage::Equipped
            || !o.bag()
            || o.temp.actor != actor
            || o.handoff != world::physical::EQUIPPED
        {
            return None;
        }
        let id = world::physical::equipped_demo(o.serial, u32::from(actor))?;
        Some((o.serial, id))
    }
    pub(crate) fn take_bag(&mut self, api: &VickiModCoreApiV1, f: Frame) -> &'static str {
        let (Some(o), Some(native), Some(minute)) = (&mut self.physical, resolve(), self.minute)
        else {
            return "No active bag";
        };
        o.offer_bag(api, f, minute, (native.read)())
    }
    pub(crate) fn physical_active(&self) -> bool {
        self.physical.as_ref().is_some_and(Object::active)
    }
    pub(crate) fn physical_busy(&self) -> bool {
        if let Some(obj) = self.physical.as_ref().filter(|o| o.active()) {
            obj.stage != Stage::Present
        } else {
            world::active()
        }
    }
    pub(crate) fn spawn_physical(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        action: Action,
    ) -> &'static str {
        self.submit_physical(api, f, action, &mut false)
    }

    pub(crate) fn submit_physical(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        action: Action,
        submitted: &mut bool,
    ) -> &'static str {
        self.submit_recipe(api, f, action, None, submitted)
    }
    pub(crate) fn submit_recipe(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        action: Action,
        recipe: Option<(Manifest, f32)>,
        submitted: &mut bool,
    ) -> &'static str {
        *submitted = false;
        let (Some(native), Some(db)) = (resolve(), self.registry) else {
            return "Physical loot unavailable";
        };
        if !self.loaded
            || RESTORED.load(Acquire)
            || self.physical_active()
            || self.temporary.is_some()
            || world::active()
            || !SAVED.lock().collection.idle()
        {
            return "Waiting for a free station";
        }
        let mut destination = match action {
            Action::Keeppropa => Some(Slot::A),
            Action::Keeppropb => Some(Slot::B),
            _ => None,
        };
        let keep = destination.is_some()
            || matches!(
                action,
                Action::Keepbag | Action::Keepprop | Action::Keepjewels
            );
        let show = matches!(action, Action::Showprop);
        let persistent = keep || show;
        let (mut site, manifest) = if show {
            let saved = SAVED.lock();
            let Some(s) = saved
                .placement(self.selected_site)
                .filter(|v| self.minute.is_some_and(|m| v.available(m)))
            else {
                return "No available persistent site";
            };
            let Some(m) = s.manifest() else {
                return "Invalid saved manifest";
            };
            destination = Slot::ALL
                .into_iter()
                .find(|slot| Some(slot.id()) == s.destination);
            (s.plan.clone(), m)
        } else {
            let mut point = f.ahead(2.25);
            // For a named case on level ground, use its native grounded
            // pose. The player's origin is roughly a metre above the floor.
            let recipe = if let Some((manifest, ground)) = recipe {
                if !ground.is_finite() || (ground - point.z).abs() > 1.5 {
                    return "No level ground at the case";
                }
                point.z = ground + 0.08;
                Some(manifest)
            } else {
                None
            };
            if keep {
                let saved = SAVED.lock();
                if saved.placement(self.selected_site).is_some() || self.minute.is_none() {
                    return "Persistent placement occupied or clock unavailable";
                }
                if !saved.clear_of_others(self.selected_site, point) {
                    return "Place sites more than 12 m apart";
                }
            }
            let Some((mut site, m)) = plan(point, action, f.actor, destination, recipe) else {
                return "No compatible stack or invalid manifest";
            };
            if keep {
                site.respawn = Some(60)
            }
            (site, m)
        };
        let point = site.position;
        if !(4.0..=64.).contains(&point.dist_sq_2d(f.position))
            || (point.z - f.position.z).abs() > 2.
        {
            return "Stand 2 to 8 m from the placement";
        }
        if site.resolve(|id| db.lookup(id)).is_err() {
            return "Unregistered item";
        }
        let Some(station) = Station::new(CHANNEL, 1, point) else {
            return "Invalid station";
        };
        let serial = (native.spawn)(manifest, point);
        if serial == 0 {
            return "Physical request refused";
        }
        *submitted = true;
        if persistent {
            let mut saved = SAVED.lock();
            if RESTORED.load(Acquire)
                || (keep
                    && (saved.placement(self.selected_site).is_some()
                        || !saved.clear_of_others(self.selected_site, point)))
                || (show
                    && saved.placement(self.selected_site).is_none_or(|s| {
                        s.plan != site
                            || s.destination != destination.map(Slot::id)
                            || !self.minute.is_some_and(|m| s.available(m))
                    }))
            {
                drop(saved);
                (native.remove)(serial, false);
                return "Save changed";
            }
            if keep {
                let mut p = persistent::Placement::new(site.clone());
                p.destination = destination.map(Slot::id);
                saved.set_placement(self.selected_site, Some(p));
            }
            self.materialize[self.selected_site] = false;
        }
        site.collected_at = None;
        self.hide(api);
        self.physical = Some(Object {
            serial,
            persistent,
            destination,
            handoff: 0,
            manifest,
            station,
            stage: Stage::Spawning,
            binding: 0,
            bound: false,
            inspections: 0,
            review: None,
            reason: "Waiting for the game object",
            temp: Temporary {
                plan: site,
                actor: f.actor,
                created: Instant::now(),
                collection: Collection::default(),
                result: "idle",
                reason: "",
            },
        });
        if persistent {
            "Persistent spawn queued"
        } else {
            "Physical spawn queued"
        }
    }
    pub(crate) fn clear_physical(&mut self, api: &VickiModCoreApiV1) -> &'static str {
        let Some(o) = self.physical.as_mut() else {
            return "No physical object";
        };
        if !matches!(o.stage, Stage::Present | Stage::Spawning)
            || !resolve().is_some_and(|a| (a.remove)(o.serial, false))
        {
            return "Physical cleanup unavailable";
        }
        o.station.clear(api);
        o.stage = Stage::Removing;
        o.reason = "Cleanup requested";
        "Physical removal queued"
    }
    pub(crate) fn use_physical(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        collect: bool,
    ) -> &'static str {
        let (Some(o), Some(db), Some(native), Some(minute)) =
            (&mut self.physical, self.registry, resolve(), self.minute)
        else {
            return "No active physical object";
        };
        let s = (native.read)();
        if o.stage != Stage::Present || !o.near(f) || !o.matches(s) || !s.present {
            return "Approach a verified physical object";
        }
        o.bound = s.bound;
        if collect {
            o.claim(db, minute, f)
        } else {
            o.inspect(api)
        }
    }
    pub(super) fn tick_physical(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Option<Frame>,
        eligible: bool,
    ) {
        let (Some(o), Some(native)) = (&mut self.physical, resolve()) else {
            return;
        };
        let s = (native.read)();
        if o.stage == Stage::Handoff {
            o.poll_bag(self.minute);
            self.materialize[self.selected_site] |= o.persistent && o.stage == Stage::Equipped;
            o.station.clear(api);
            return;
        }
        let valid = eligible
            && !RESTORED.load(Acquire)
            && f.is_some_and(|p| p.actor == o.temp.actor && p.wanted == 0);
        if !o.matches(s) {
            o.fail("Physical serial changed");
        } else if s.status == world::UNCERTAIN {
            o.stage = Stage::Locked;
            o.reason = "Object removal uncertain";
        } else if o.stage == Stage::Collecting {
            o.collect_tick(s, valid && f.is_some_and(|p| o.near(p)), self.minute);
        } else if matches!(s.status, world::REMOVED | world::CANCELLED) {
            o.stage = Stage::Cleared;
            o.reason = "Object cleared";
        } else if !matches!(
            s.status,
            world::WAITING | world::PLACED | world::VISIBLE | world::REMOVING
        ) {
            o.fail("Physical object unavailable");
        } else if s.status == world::REMOVING || !valid {
            if s.status != world::REMOVING {
                (native.remove)(o.serial, false);
            }
            o.stage = Stage::Removing;
        } else if s.present {
            o.stage = Stage::Present;
            o.binding = s.binding;
            o.bound = s.bound;
            o.reason = "Object present";
            if let Some(p) = f {
                let review = o
                    .review
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(5));
                let near = o.near(p);
                if !near {
                    o.review = None;
                }
                let label = if o.bound && review && handoff_enabled() {
                    "Pick up filled bag"
                } else if o.bound {
                    "Inspect filled bag"
                } else if o.bag() {
                    "Inspect VIckiMOD bag"
                } else if review {
                    match o.destination {
                        Some(Slot::A) => "Confirm +1 into bag A",
                        Some(Slot::B) => "Confirm +1 into bag B",
                        None => "Confirm one unit",
                    }
                } else {
                    "Review loose item"
                };
                if o.station.interact_with(
                    api,
                    p.position,
                    near,
                    vickimod_sdk::world::Interaction::Loot,
                    label,
                ) && near
                {
                    if o.bound
                        && review
                        && handoff_enabled()
                        && let Some(m) = self.minute
                    {
                        o.reason = o.offer_bag(api, p, m, s);
                        o.review = None;
                    } else if !o.bag()
                        && review
                        && let (Some(db), Some(minute)) = (self.registry, self.minute)
                    {
                        o.reason = o.claim(db, minute, p);
                        o.review = None;
                    } else {
                        o.inspect(api);
                        if !o.bag() || (o.bound && handoff_enabled()) {
                            o.review = Some(Instant::now());
                        }
                    }
                }
                return;
            }
        } else {
            o.stage = Stage::Spawning;
        }
        if o.persistent {
            match o.stage {
                Stage::Confirmed => {
                    persistent::settle(&o.temp.plan, self.minute, true);
                    self.materialize[self.selected_site] = true;
                }
                Stage::Failed => persistent::settle(&o.temp.plan, None, false),
                Stage::Locked => persistent::lock(&o.temp.plan),
                _ => {}
            }
        }
        o.station.clear(api);
        if o.stage == Stage::Failed && o.matches(s) {
            (native.remove)(o.serial, false);
        }
    }
    pub(crate) fn physical_evidence(&self, automation: bool) -> Value {
        let enabled = automation && collection_enabled() && resolve().is_some();
        let sites: [Option<Value>; persistent::SLOTS] = {
            let saved = SAVED.lock();
            std::array::from_fn(|i| saved.placement(i).map(|p| p.evidence(self.minute)))
        };
        let selected = self.selected_physical();
        let site = &sites[self.selected_site];
        let handoff_enabled = enabled && handoff_enabled();
        let Some(o) = &self.physical else {
            return json!({"enabled":enabled,"selected":selected,"sites":sites,"targeting":true,"stage":"idle","serial":0,"persistent":false,"site":site,"handoff_enabled":handoff_enabled,"handoff":0});
        };
        json!({"enabled":enabled,"selected":selected,"sites":sites,"targeting":true,"site":site,"persistent":o.persistent,"handoff":o.handoff,"handoff_enabled":handoff_enabled,"stage":o.stage,"kind":if o.bag(){"bag"}else{"loose"},
            "destination":o.destination.map(Slot::id),"review":o.review.is_some_and(|at| at.elapsed() < Duration::from_secs(5)),
            "serial":o.serial,"item":o.manifest.model_item,"quantity":o.manifest.counts.iter().sum::<u32>(),
            "contents":o.temp.plan.contents,"inspections":o.inspections,"description":describe(&o.temp.plan),
            "settling":o.bag() && !o.bound && o.stage == Stage::Present && o.temp.created.elapsed() < Duration::from_secs(2),
            "bound":o.bound,"inventory_probe":o.binding,"reason":o.reason,"source":if o.bound {"native_inventory"} else {"vickimod_manifest"},"position":o.temp.plan.position})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn destination_prefers_a_unique_stack_and_never_falls_back_to_another_bag() {
        use vickimod_sdk::loot_spawn::trial::{BagView, READY, Trial};
        let mut d = BagView {
            trial: Trial {
                actor: 1,
                status: READY,
                ..Default::default()
            },
            containers: [FILLABLE_BAG, FILLABLE_BAG],
            counts: [[2, 0, 0, 0, 0, 0], [3, 4, 0, 0, 0, 0]],
            ..Default::default()
        };
        assert_eq!(targeted_item(d, 1, Slot::B), Some(1));
        assert_eq!(targeted_item(d, 1, Slot::A), Some(0));
        assert_eq!(targeted_item(d, 0, Slot::B), None);
        d.counts[1] = [0; 6];
        assert_eq!(targeted_item(d, 1, Slot::B), None);
        d.spent = 1;
        assert_eq!(targeted_item(d, 1, Slot::A), None);
    }
    #[test]
    fn jewelry_recipe_is_distinct_and_restores_exactly() {
        let (mut s, m) = plan(Vec3::new(1., 2., 3.), Action::Keepjewels, 1, None, None).unwrap();
        assert_eq!(m.counts, [0, 0, 1, 1, 1, 0]);
        s.respawn = Some(60);
        let mut p = persistent::Placement::new(s);
        assert_eq!(p.manifest(), Some(m));
        p.plan.contents.insert(item(ITEMS[4].0), 2);
        assert!(!p.valid());
    }
    #[test]
    fn configured_bag_uses_the_authored_stacks_and_rejects_invalid_recipes() {
        let point = Vec3::new(1., 2., 3.);
        let mut recipe = Manifest {
            model_item: FILLABLE_BAG,
            counts: [0, 1, 2, 0, 0, 1],
        };
        let (site, receipt) = plan(point, Action::Spawnbag, 1, None, Some(recipe)).unwrap();
        assert!(receipt == recipe);
        assert_eq!(site.contents.len(), 3);
        assert!(plan(point, Action::Spawnprop, 1, None, Some(recipe)).is_none());
        recipe.counts[1] = 12;
        assert!(plan(point, Action::Spawnbag, 1, None, Some(recipe)).is_none());
    }
    #[test]
    fn bag_manifest_and_presented_items_are_identical() {
        let (site, m) = plan(Vec3::new(4., 5., 6.), Action::Keepbag, 1, None, None).unwrap();
        assert_eq!(m.model_item, FILLABLE_BAG);
        assert_eq!(m.counts, [3, 2, 0, 0, 0, 0]);
        assert_eq!(site.contents.len(), 2);
        for ((id, _), n) in ITEMS.into_iter().zip(m.counts) {
            assert_eq!(site.contents.get(&item(id)).copied().unwrap_or_default(), n);
        }
        assert!(site.station_item(|_| None).is_none());
    }
}
