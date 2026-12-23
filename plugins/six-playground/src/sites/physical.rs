//! Short-lived world pickup and manifest. A preview cannot turn into an
//! award. Only a fresh physical serial can enter the inventory planner.
use super::*;
use six_sdk::{
    loot::Stack,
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
    Collecting,
    Confirmed,
    Cleared,
    Failed,
    Locked,
}

pub(super) struct Object {
    serial: u64,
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
            Stage::Spawning | Stage::Present | Stage::Removing | Stage::Collecting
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
    fn inspect(&mut self, api: &SixCoreApiV1) -> &'static str {
        let text = format!(
            "{}  {}",
            if self.bound {
                "Bag contents (game)"
            } else if self.bag() {
                "Bag contents (Six)"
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
        let result = self.temp.start(db, minute, f, managed::view());
        if self.temp.collection.state() != CollectionState::Checking {
            return result;
        }
        self.stage = Stage::Collecting;
        self.reason = "Checking destination";
        "Physical collection queued"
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
fn plan(point: Vec3, bag: bool, actor: u8) -> Option<(Site, Manifest)> {
    let plan = if bag {
        Plan::filled(
            point,
            &[
                Stack {
                    item: ITEMS[0].0,
                    count: 3,
                },
                Stack {
                    item: ITEMS[1].0,
                    count: 2,
                },
            ],
        )
    } else {
        let view = managed::view();
        let i = (0..2)
            .find(|&i| view.is_some_and(|v| managed::existing(v, actor, ITEMS[i].0)))
            .unwrap_or(0);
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

impl Lab {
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
        api: &SixCoreApiV1,
        f: Frame,
        bag: bool,
    ) -> &'static str {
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
        let point = f.ahead(2.25);
        let Some((site, manifest)) = plan(point, bag, f.actor) else {
            return "Invalid manifest";
        };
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
        self.hide(api);
        self.physical = Some(Object {
            serial,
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
        "Physical spawn queued"
    }
    pub(crate) fn clear_physical(&mut self, api: &SixCoreApiV1) -> &'static str {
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
        api: &SixCoreApiV1,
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
    pub(super) fn tick_physical(&mut self, api: &SixCoreApiV1, f: Option<Frame>, eligible: bool) {
        let (Some(o), Some(native)) = (&mut self.physical, resolve()) else {
            return;
        };
        let s = (native.read)();
        let valid = eligible && f.is_some_and(|p| p.actor == o.temp.actor && p.wanted == 0);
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
                let label = if o.bound {
                    "Inspect filled bag"
                } else if o.bag() {
                    "Inspect Six bag"
                } else if review {
                    "Confirm one unit"
                } else {
                    "Review loose item"
                };
                if o.station.interact_with(
                    api,
                    p.position,
                    near,
                    six_sdk::world::Interaction::Loot,
                    label,
                ) && near
                {
                    if !o.bag()
                        && review
                        && let (Some(db), Some(minute)) = (self.registry, self.minute)
                    {
                        o.reason = o.claim(db, minute, p);
                        o.review = None;
                    } else {
                        o.inspect(api);
                        if !o.bag() {
                            o.review = Some(Instant::now());
                        }
                    }
                }
                return;
            }
        } else {
            o.stage = Stage::Spawning;
        }
        o.station.clear(api);
        if o.stage == Stage::Failed && o.matches(s) {
            (native.remove)(o.serial, false);
        }
    }
    pub(crate) fn physical_evidence(&self, automation: bool) -> Value {
        let enabled = automation && collection_enabled() && resolve().is_some();
        let Some(o) = &self.physical else {
            return json!({"enabled":enabled,"stage":"idle","serial":0});
        };
        json!({"enabled":enabled,"stage":o.stage,"kind":if o.bag(){"bag"}else{"loose"},
            "serial":o.serial,"item":o.manifest.model_item,"quantity":o.manifest.counts.iter().sum::<u32>(),
            "contents":o.temp.plan.contents,"inspections":o.inspections,"description":describe(&o.temp.plan),
            "settling":o.bag() && !o.bound && o.stage == Stage::Present && o.temp.created.elapsed() < Duration::from_secs(2),
            "bound":o.bound,"inventory_probe":o.binding,"reason":o.reason,"source":if o.bound {"native_inventory"} else {"six_manifest"},"position":o.temp.plan.position})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bag_manifest_and_presented_items_are_identical() {
        let (site, m) = plan(Vec3::new(4., 5., 6.), true, 1).unwrap();
        assert_eq!(m.model_item, FILLABLE_BAG);
        assert_eq!(m.counts, [3, 2, 0, 0, 0, 0]);
        assert_eq!(site.contents.len(), 2);
        for ((id, _), n) in ITEMS.into_iter().zip(m.counts) {
            assert_eq!(site.contents.get(&item(id)).copied().unwrap_or_default(), n);
        }
        assert!(site.station_item(|_| None).is_none());
    }
}
