//! Validation-only loose-stack station. Native pickup previews never enter
//! this path. Every attempt owns a Core inventory sequence returned by arm.
use super::{ApiV1, Definition, Kind, Site};
use crate::loot::inventory::Slot;
use crate::loot_spawn::trial::{self, BagView, ITEMS, POSITIONS};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CollectionState {
    Idle,
    Checking,
    Ready(u32),
    Submitted,
    Locked,
}

/// Store beside exactly one site in the same synchronized save component.
/// A save overlapping dispatch must retain the lock. A loaded snapshot has
/// no authority to resume an old sequence or to repeat an uncertain grant.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    locked: bool,
    #[serde(skip)]
    attempt: Option<Attempt>,
}

#[derive(Debug)]
struct Attempt {
    site: Site,
    actor: u32,
    item: u32,
    sequence: u64,
    requested: u32,
    minute: u64,
    plan: Option<BagView>,
}

impl Site {
    /// The only supported binding is a Core-defined, loose, single unit.
    /// A custom alias or model cannot become an inventory write target.
    pub fn station_item(&self, lookup: impl FnOnce(&str) -> Option<Definition>) -> Option<u32> {
        if self.container.is_some() || !self.valid() {
            return None;
        }
        let (id, &count) = self.contents.first_key_value()?;
        let d = lookup(id)?;
        (count == 1
            && d.id == *id
            && d.valid()
            && matches!(d.kind, Kind::Item {ref group} if group == "vickimod.loot")
            && ITEMS.iter().any(|(n, _)| *n == d.native)
            && *id == format!("vickimod.loot_{:08x}", d.native))
        .then_some(d.native)
    }
}

impl Collection {
    pub fn state(&self) -> CollectionState {
        match (&self.attempt, self.locked) {
            (None, true) => CollectionState::Locked,
            (None, false) => CollectionState::Idle,
            (Some(_), true) => CollectionState::Submitted,
            (Some(a), false) => a.plan.map_or(CollectionState::Checking, |p| {
                CollectionState::Ready(p.routed)
            }),
        }
    }
    pub fn idle(&self) -> bool {
        self.state() == CollectionState::Idle
    }

    /// Request a route preview after the first interaction. No submission.
    pub fn arm(&mut self, site: &Site, db: &ApiV1, actor: u32, minute: u64) -> bool {
        self.arm_for_slot(site, db, actor, minute, None)
    }

    /// Limit a loose pickup to one equipped position. A different native
    /// route fails the preview before removal. The caller cannot force it.
    pub fn arm_for_slot(
        &mut self,
        site: &Site,
        db: &ApiV1,
        actor: u32,
        minute: u64,
        slot: Option<Slot>,
    ) -> bool {
        if !self.idle() || actor > 1 || !site.available(minute) {
            return false;
        }
        let (Some(item), Some(bags), Some(_)) = (
            site.station_item(|id| db.lookup(id)),
            trial::bags(),
            trial::direct(),
        ) else {
            return false;
        };
        let requested = slot.map_or(0, Slot::id);
        let sequence = (bags.arm)(item, actor, 1, requested);
        if sequence == 0 {
            return false;
        }
        self.attempt = Some(Attempt {
            site: site.clone(),
            item,
            actor,
            minute,
            sequence,
            requested,
            plan: None,
        });
        true
    }

    /// Require a second distinct interaction by the same actor in range.
    /// Hold the save component lock throughout this call.
    pub fn confirm(&mut self, site: &Site, actor: u32, minute: u64) -> bool {
        let Some(a) = self.attempt.as_ref() else {
            return false;
        };
        if self.locked
            || actor != a.actor
            || site != &a.site
            || minute < a.minute
            || a.plan.is_none()
        {
            return false;
        }
        let (Some(api), Some(bags)) = (trial::direct(), trial::bags()) else {
            return false;
        };
        if Some((bags.inspect)()) != a.plan {
            return false;
        }
        self.locked = (api.confirm)(a.item, actor, 1, a.sequence);
        self.locked
    }

    /// Abandon a preview. Core expires its quote without dispatch. Never
    /// issue the global cancel command since another caller may own it now.
    pub fn abandon(&mut self) {
        if !self.locked {
            self.attempt = None;
        }
    }

    /// Poll on later game ticks, including while input is blocked. Only a
    /// matching Core receipt with the exact selected change consumes a site.
    pub fn poll(&mut self, site: &mut Site, minute: u64) -> bool {
        if self.attempt.is_none() {
            return false;
        }
        let view = trial::bags().map(|b| (b.inspect)());
        self.observe(site, minute, view)
    }

    fn observe(&mut self, site: &mut Site, minute: u64, view: Option<BagView>) -> bool {
        let Some(mut a) = self.attempt.take() else {
            return false;
        };
        let Some(d) = view else { return false };
        let t = d.trial;
        if site != &a.site
            || minute < a.minute
            || d.delta != 1
            || d.requested != a.requested
            || (a.requested != 0
                && matches!(t.status, trial::ARMED | trial::CONFIRMED)
                && d.routed != a.requested)
            || (t.sequence, t.item, t.actor) != (a.sequence, a.item, a.actor)
        {
            return false;
        }
        if self.locked {
            if t.status == trial::CONFIRMED && a.plan.is_some_and(|p| verified(p, d)) {
                if site.collected(minute) {
                    self.locked = false;
                    return true;
                }
            } else if matches!(t.status, trial::PENDING | trial::ARMED) {
                self.attempt = Some(a);
            } else if matches!(t.status, trial::REFUSED | trial::NO_ROUTE)
                && d.spent & 1 == 0
                && t.transaction == 0
                && t.report == 0
            {
                self.locked = false;
            }
        } else if t.status == trial::CHECKING && a.plan.is_none() {
            self.attempt = Some(a);
        } else if t.status == trial::ARMED
            && d.spent & 1 == 0
            && valid_plan(d)
            && a.plan.is_none_or(|p| p == d)
        {
            a.plan = Some(d);
            self.attempt = Some(a);
        }
        false
    }
}

fn valid_plan(d: BagView) -> bool {
    let Some(i) = POSITIONS.iter().position(|p| *p == d.routed) else {
        return false;
    };
    let Some(k) = ITEMS.iter().position(|p| p.0 == d.trial.item) else {
        return false;
    };
    d.containers[i] != 0
        && d.trial.before == d.before[i]
        && (0..i64::from(i32::MAX) - 1).contains(&d.trial.before)
        && d.trial.transaction == 0
        && d.trial.report == 0
        && (0..2).all(|j| {
            d.before[j]
                == if d.containers[j] == 0 {
                    -1
                } else {
                    d.counts[j][k]
                }
        })
}

fn verified(plan: BagView, d: BagView) -> bool {
    let Some(i) = POSITIONS.iter().position(|p| *p == d.routed) else {
        return false;
    };
    let Some(k) = ITEMS.iter().position(|p| p.0 == d.trial.item) else {
        return false;
    };
    let mut expected = plan.before;
    expected[i] += 1;
    let mut counts = plan.counts;
    counts[i][k] += 1;
    let t = d.trial;
    let tx = t.transaction;
    !matches!(tx, 0 | u32::MAX)
        && (t.report == tx || tx & 0xffff == 0 && t.report == tx | 0x100)
        && d.routed == plan.routed
        && d.spent & 1 != 0
        && d.reason == 0
        && d.containers == plan.containers
        && d.counts == counts
        && d.before == plan.before
        && d.observed == expected
        && t.before == plan.trial.before
        && t.after == expected[i]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{loot_spawn::trial::Trial, math::Vec3};

    fn unit() -> (Site, Definition) {
        let native = ITEMS[0].0;
        let d = Definition {
            id: format!("vickimod.loot_{native:08x}"),
            name: ITEMS[0].1.into(),
            native,
            model: None,
            icon: None,
            label: None,
            kind: Kind::Item {
                group: "vickimod.loot".into(),
            },
        };
        let mut site = Site::new(Vec3::ZERO, None, [(d.id.clone(), 1)]).unwrap();
        site.respawn = Some(60);
        (site, d)
    }

    fn pending() -> (Site, Collection, BagView) {
        let (site, d) = unit();
        let mut plan = BagView {
            trial: Trial {
                status: trial::ARMED,
                actor: 1,
                item: d.native,
                before: 4,
                after: 4,
                sequence: 5,
                ..Default::default()
            },
            before: [2, 4],
            observed: [2, 4],
            containers: [1, 1],
            delta: 1,
            routed: POSITIONS[1],
            ..Default::default()
        };
        plan.counts[0][0] = 2;
        plan.counts[1][0] = 4;
        let mut c = Collection {
            locked: false,
            attempt: Some(Attempt {
                site: site.clone(),
                actor: 1,
                item: d.native,
                sequence: 5,
                requested: 0,
                minute: 12,
                plan: None,
            }),
        };
        let mut site = site;
        assert!(!c.observe(&mut site, 12, Some(plan)));
        assert_eq!(c.state(), CollectionState::Ready(POSITIONS[1]));
        c.locked = true;
        plan.trial.status = trial::CONFIRMED;
        plan.trial.transaction = 0x10000;
        plan.trial.report = 0x10100;
        plan.trial.after = 5;
        plan.observed[1] = 5;
        plan.counts[1][0] = 5;
        plan.spent = 1;
        (site, c, plan)
    }

    #[test]
    fn refuses_custom_aliases_missing_dependencies_containers_or_non_unit_stacks() {
        let (mut site, mut d) = unit();
        assert_eq!(site.station_item(|_| Some(d.clone())), Some(d.native));
        assert_eq!(site.station_item(|_| None), None);
        site.container = Some("example.case".into());
        assert_eq!(site.station_item(|_| Some(d.clone())), None);
        site.container = None;
        site.contents.insert(d.id.clone(), 2);
        assert_eq!(site.station_item(|_| Some(d.clone())), None);
        d.id = "example.alias".into();
        site.contents = [(d.id.clone(), 1)].into();
        assert_eq!(site.station_item(|_| Some(d)), None);
    }

    #[test]
    fn selected_slot_requires_matching_request_route_and_untouched_other_bag() {
        for scenario in 0..4 {
            let (mut site, mut c, mut d) = pending();
            let a = c.attempt.as_mut().unwrap();
            a.requested = Slot::B.id();
            a.plan.as_mut().unwrap().requested = a.requested;
            d.requested = a.requested;
            match scenario {
                1 => d.requested = 0,
                2 => d.routed = Slot::A.id(),
                3 => d.counts[0][1] += 1,
                _ => {}
            }
            assert_eq!(c.observe(&mut site, 14, Some(d)), scenario == 0);
            assert_eq!(site.collected_at.is_some(), scenario == 0);
            assert_eq!(c.locked, scenario != 0);
        }
    }

    #[test]
    fn matching_receipt_consumes_once_and_respawns_only_at_deadline() {
        let (mut s, mut c, d) = pending();
        assert!(c.observe(&mut s, 13, Some(d)));
        assert!(c.idle());
        let save = serde_json::to_vec(&s).unwrap();
        let s: Site = serde_json::from_slice(&save).unwrap();
        assert!(!s.available(12));
        assert!(!s.available(72));
        assert!(s.available(73));
        let mut s = s;
        assert!(!c.observe(&mut s, 74, Some(d)));
        assert_eq!(s.collected_at, Some(13));
    }

    #[test]
    fn mismatched_or_ambiguous_confirmation_persists_lock_without_native_state() {
        for scenario in 0..12 {
            let (mut s, mut c, mut d) = pending();
            match scenario {
                0 => d.trial.item = ITEMS[1].0,
                1 => d.trial.actor = 0,
                2 => d.trial.sequence += 1,
                3 => d.trial.report = 0x10200,
                4 => d.trial.status = trial::UNCERTAIN,
                5 => d.observed[0] += 1,
                6 => d.routed = POSITIONS[0],
                7 => d.containers[1] = 2,
                8 => d.counts[0][3] += 1,
                9 => s.position.x += 1.,
                10 => d.trial.transaction = 0,
                _ => d.spent = 0,
            }
            assert!(!c.observe(&mut s, 12, Some(d)));
            assert_eq!(s.collected_at, None);
            assert_eq!(c.state(), CollectionState::Locked);
        }
        let (_, mut c, _) = pending();
        c.abandon();
        let raw = serde_json::to_string(&c).unwrap();
        assert_eq!(raw, r#"{"locked":true}"#);
        let restored: Collection = serde_json::from_str(&raw).unwrap();
        assert_eq!(restored.state(), CollectionState::Locked);
    }
}
