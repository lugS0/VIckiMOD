//! A temporary placement gets its own live attempt. It cannot mutate the
//! saved placement, and a model preview can never start this operation.
use super::*;
use vickimod_sdk::{
    loot::inventory::Slot,
    loot_spawn::trial::{self, BagView},
};

pub(super) fn view() -> Option<BagView> {
    trial::bags().map(|api| (api.inspect)())
}

fn refusal(d: Option<BagView>) -> &'static str {
    let Some(d) = d else {
        return "Inventory service unavailable";
    };
    if d.trial.status == trial::UNCERTAIN {
        return "Uncertain inventory result. Stop testing";
    }
    if d.spent & 1 != 0 {
        return "Addition already used this session";
    }
    if d.trial.status == trial::OFF {
        return "Inventory trials disabled";
    }
    if let Some(reason) = crate::collection::reason(d.reason) {
        return reason;
    }
    if d.containers == [0; 2] {
        return "Equip a bag in free roam";
    }
    "No verified inventory route"
}

pub(super) fn existing(d: BagView, actor: u8, item: u32) -> bool {
    d.trial.actor == u32::from(actor)
        && Slot::ALL
            .into_iter()
            .any(|s| d.select(s, item, 1).is_some())
}

pub(super) fn candidate(actor: u8, snapshot: Option<BagView>) -> usize {
    snapshot
        .and_then(|d| ITEMS.iter().position(|&(item, _)| existing(d, actor, item)))
        .unwrap_or(0)
}

pub(super) fn respawn(site: &Site, now: Option<u64>) -> Option<u64> {
    let end = site.collected_at?.checked_add(u64::from(site.respawn?))?;
    Some(end.saturating_sub(now?))
}

impl Lab {
    pub(crate) fn collect_test(&mut self, f: Frame) -> &'static str {
        let near = self.near
            && self.station.as_ref().is_some_and(|marker| {
                self.temporary
                    .as_ref()
                    .is_some_and(|t| marker.position == t.plan.position)
                    && marker.distance(f.position) <= 2.5
            });
        let Some(t) = self.temporary.as_mut() else {
            return "Place a temporary loose site first";
        };
        let ack = if !collection_enabled() {
            "Site collection disabled"
        } else if !self.loaded || RESTORED.load(Acquire) || !SAVED.lock().collection.idle() {
            "Save transition or unresolved saved collection"
        } else if !near {
            "Approach within 2.5 m"
        } else if self.native == world::UNCERTAIN || world::active() {
            "Resolve pickup preview first"
        } else if let (Some(db), Some(minute)) = (self.registry, self.minute) {
            return t.start(db, minute, f, view());
        } else {
            "Waiting for clock and item registry"
        };
        t.refuse(ack)
    }
}

impl Temporary {
    fn refuse(&mut self, why: &'static str) -> &'static str {
        if !matches!(self.result, "confirmed" | "submitted" | "locked") {
            self.collection.abandon();
            self.result = "refused";
            self.reason = why;
        }
        why
    }

    pub(super) fn start(
        &mut self,
        db: &ApiV1,
        minute: u64,
        f: Frame,
        snapshot: Option<BagView>,
    ) -> &'static str {
        self.start_in(db, minute, f, snapshot, None)
    }

    pub(super) fn start_in(
        &mut self,
        db: &ApiV1,
        minute: u64,
        f: Frame,
        snapshot: Option<BagView>,
        target: Option<Slot>,
    ) -> &'static str {
        if !self.collection.idle() || self.plan.collected_at.is_some() {
            return "Collection already requested";
        }
        if self.actor != f.actor || !experiments::safe(f) {
            return self.refuse("Player or world changed");
        }
        let Some(item) = self.plan.station_item(|id| db.lookup(id)) else {
            return self.refuse("Only a loose unit supports collection");
        };
        let Some(d) = snapshot else {
            return self.refuse(refusal(None));
        };
        if !existing(d, f.actor, item) {
            let why = if d.trial.actor == u32::from(f.actor)
                && d.containers != [0; 2]
                && d.spent & 1 == 0
                && d.trial.status == trial::READY
            {
                "Need an existing stack of this item for a reversible test"
            } else {
                refusal(snapshot)
            };
            return self.refuse(why);
        }
        if target.is_some_and(|slot| d.select(slot, item, 1).is_none()) {
            return self.refuse("Target bag needs a compatible stack");
        }
        if !self
            .collection
            .arm_for_slot(&self.plan, db, f.actor.into(), minute, target)
        {
            return self.refuse(refusal(view()));
        }
        self.result = "reviewing";
        self.reason = "Checking destination";
        "Site collection queued"
    }

    pub(super) fn advance(&mut self, eligible: bool, minute: Option<u64>) -> bool {
        let old = self.collection.state();
        if matches!(old, CollectionState::Idle | CollectionState::Locked) {
            return false;
        }
        if old != CollectionState::Submitted && (!eligible || minute.is_none()) {
            self.refuse("Player, menu, range or world changed");
            return true;
        }
        let Some(minute) = minute else { return false };
        if self.collection.poll(&mut self.plan, minute) {
            self.result = "confirmed";
            self.reason = "Collection verified";
            return true;
        }
        let stage = self.collection.state();
        match stage {
            CollectionState::Locked => {
                self.result = "locked";
                self.reason = "Uncertain collection. Do not retry";
            }
            CollectionState::Idle => {
                self.refuse(refusal(view()));
            }
            // Require a complete review tick before a separate confirmation.
            // The SDK compares the entire quote again, including the sequence.
            CollectionState::Ready(slot) if old == stage => {
                if !view().is_some_and(|d| reversible(d, slot)) {
                    self.refuse("Game route must target an existing stack");
                } else if self
                    .collection
                    .confirm(&self.plan, self.actor.into(), minute)
                {
                    self.result = "submitted";
                    self.reason = "Waiting for inventory report";
                } else {
                    self.refuse("Route changed during review");
                }
                return true;
            }
            _ => {}
        }
        stage != old
    }
}

pub(super) fn reversible(d: BagView, route: u32) -> bool {
    let Some(slot) = Slot::ALL.into_iter().find(|s| s.id() == route) else {
        return false;
    };
    d.routed == route
        && d.trial.status == trial::ARMED
        && d.trial.before > 0
        && d.quantity(slot, d.trial.item) == Some(d.trial.before)
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn lookup(_: Key) -> Record {
        Record::encode(&Definition {
            id: item(ITEMS[0].0),
            name: "Weed".into(),
            native: ITEMS[0].0,
            kind: Kind::Item {
                group: "vickimod.loot".into(),
            },
            model: None,
            label: None,
            icon: None,
        })
        .unwrap()
    }
    extern "system" fn register(_: Record) -> bool {
        false
    }
    extern "system" fn at(_: u32) -> Record {
        Record([0; WIRE])
    }
    const API: ApiV1 = ApiV1 {
        size: size_of::<ApiV1>() as u32,
        version: 1,
        register,
        at,
        find: lookup,
    };

    fn fixture() -> (Temporary, Frame, BagView) {
        let f = Frame {
            actor: 1,
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            heading: 0.,
            interior: false,
            wanted: 0,
            mission: false,
            clock_paused: false,
            time: [0; 3],
            vehicle: None,
        };
        let mut plan = make(0, 0, 1, f.ahead(2.)).unwrap();
        plan.respawn = Some(60);
        let t = Temporary {
            plan,
            actor: 1,
            created: Instant::now(),
            collection: Collection::default(),
            result: "idle",
            reason: "",
        };
        let d = BagView {
            trial: trial::Trial {
                status: trial::NEED_BAG,
                actor: 1,
                ..Default::default()
            },
            reason: trial::NO_EQUIPMENT,
            ..Default::default()
        };
        (t, f, d)
    }

    #[test]
    fn no_bag_case_and_actor_change_refuse_without_dispatch() {
        let (mut t, f, mut d) = fixture();
        assert_eq!(t.start(&API, 25, f, Some(d)), "Equip a bag in free roam");
        assert_eq!(t.result, "refused");
        assert_eq!(
            t.start(&API, 25, Frame { actor: 0, ..f }, Some(d)),
            "Player or world changed"
        );
        d.trial.status = trial::READY;
        d.containers[1] = 100;
        assert!(t.start(&API, 25, f, Some(d)).contains("existing stack"));
        t.plan = make(2, 0, 1, f.ahead(2.)).unwrap();
        assert!(t.start(&API, 25, f, Some(d)).contains("loose unit"));
        assert!(t.collection.idle());
        assert_eq!(t.plan.collected_at, None);
    }

    #[test]
    fn candidate_and_route_require_existing_reversible_stack_and_unused_budget() {
        let (_, f, mut d) = fixture();
        d.trial.status = trial::READY;
        d.containers = [20, 20];
        d.counts[1][3] = 4;
        assert_eq!(candidate(f.actor, Some(d)), 3);
        assert!(!existing(d, 0, ITEMS[3].0));
        d.spent = 1;
        assert!(!existing(d, 1, ITEMS[3].0));
        d.spent = 0;
        d.trial.status = trial::ARMED;
        d.trial.item = ITEMS[3].0;
        d.trial.before = 4;
        d.routed = Slot::B.id();
        assert!(reversible(d, Slot::B.id()));
        assert!(!reversible(d, Slot::A.id()));
        d.counts[1][3] = 0;
        d.trial.before = 0;
        assert!(!reversible(d, Slot::B.id()));
    }

    #[test]
    fn evidence_distinguishes_unknown_clock_from_expired_delay() {
        let (mut t, _, _) = fixture();
        assert_eq!(respawn(&t.plan, Some(25)), None);
        assert!(t.plan.collected(25));
        assert_eq!(respawn(&t.plan, None), None);
        assert_eq!(respawn(&t.plan, Some(24)), Some(61));
        assert_eq!(respawn(&t.plan, Some(25)), Some(60));
        assert_eq!(respawn(&t.plan, Some(85)), Some(0));
        assert_eq!(respawn(&t.plan, Some(90)), Some(0));
    }
}
