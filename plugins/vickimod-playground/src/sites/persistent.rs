//! A saved location is distinct from the short-lived native object.
//! Serialize only the plan, game-time cooldown and uncertain-award lock.
use super::*;
use vickimod_sdk::loot_spawn::world::physical::Manifest;

// Retain "physical" as slot one, so a single old placement (including
// its lock and cooldown) round-trips without conversion or reordering.
pub(super) const SLOTS: usize = 4;
pub(super) type Extras = [Option<Placement>; SLOTS - 1];
pub(super) fn extras_empty(extra: &Extras) -> bool {
    extra.iter().all(Option::is_none)
}

pub(super) const MIXED: [u32; 6] = [3, 2, 0, 0, 0, 0];
pub(super) const JEWELS: [u32; 6] = [0, 0, 1, 1, 1, 0];

impl Saved {
    pub(super) fn placement(&self, i: usize) -> Option<&Placement> {
        if i == 0 {
            self.physical.as_ref()
        } else {
            self.extra_sites.get(i - 1)?.as_ref()
        }
    }

    pub(super) fn set_placement(&mut self, i: usize, value: Option<Placement>) {
        if i == 0 {
            self.physical = value
        } else {
            self.extra_sites[i - 1] = value
        }
    }

    // One owner-thread preview at a time. Keep all 6 m trigger rings
    // disjoint so a second placement cannot steal a pending spawn.
    pub(super) fn clear_of_others(&self, i: usize, point: Vec3) -> bool {
        (0..SLOTS).all(|j| {
            i == j
                || self
                    .placement(j)
                    .is_none_or(|v| v.plan.position.dist_sq_2d(point) > 144.)
        })
    }

    pub(super) fn placements_valid(&self) -> bool {
        (0..SLOTS).all(|i| {
            self.placement(i)
                .is_none_or(|v| v.valid() && self.clear_of_others(i, v.plan.position))
        })
    }

    fn matching(&mut self, plan: &Site) -> Option<&mut Placement> {
        self.physical
            .iter_mut()
            .chain(self.extra_sites.iter_mut().flatten())
            .find(|p| p.matches(plan))
    }

    fn nearby(&self, armed: &[bool; SLOTS], position: Vec3, minute: u64) -> Option<usize> {
        (0..SLOTS).find(|&i| {
            armed[i]
                && self.placement(i).is_some_and(|p| {
                    p.available(minute)
                        && (4.0..=36.).contains(&p.plan.position.dist_sq_2d(position))
                        && (p.plan.position.z - position.z).abs() <= 2.
                })
        })
    }
}

#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    pub(super) plan: Site,
    locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) destination: Option<u32>,
}

impl Placement {
    pub(super) fn new(plan: Site) -> Self {
        Self {
            plan,
            locked: false,
            destination: None,
        }
    }
    // Validation accepts exactly the same allowlisted recipes on restore as
    // on creation. Never reselect a different item from the current actor.
    pub(super) fn manifest(&self) -> Option<Manifest> {
        let p = self.plan.position;
        if self.destination.is_some_and(|id| {
            self.plan.container.is_some()
                || !vickimod_sdk::loot_spawn::trial::POSITIONS.contains(&id)
        }) || !self.plan.valid()
            || self.plan.respawn != Some(60)
            || p == Vec3::ZERO
            || p.x.abs() >= 50000.
            || p.y.abs() >= 50000.
            || p.z.abs() >= 5000.
            || self
                .plan
                .collected_at
                .is_some_and(|v| v.checked_add(60).is_none())
        {
            return None;
        }
        let mut counts = [0; 6];
        for (key, n) in &self.plan.contents {
            let i = ITEMS.iter().position(|&(hash, _)| item(hash) == *key)?;
            counts[i] = *n;
        }
        let model_item = match self.plan.container.as_deref() {
            Some(CASE) if matches!(counts, MIXED | JEWELS) => FILLABLE_BAG,
            None => ITEMS[counts.iter().position(|n| *n == 1)?].0,
            _ => return None,
        };
        let manifest = Manifest { model_item, counts };
        manifest.valid().then_some(manifest)
    }
    pub(super) fn valid(&self) -> bool {
        self.manifest().is_some()
    }
    pub(super) fn available(&self, minute: u64) -> bool {
        !self.locked && self.plan.available(minute)
    }
    pub(super) fn rearm(&self, position: Option<Vec3>, minute: Option<u64>) -> bool {
        !self.locked
            && (position.is_some_and(|p| self.plan.position.dist_sq_2d(p) > 64.)
                || minute.is_some_and(|m| !self.plan.available(m)))
    }
    pub(super) fn evidence(&self, minute: Option<u64>) -> Value {
        let state = if self.locked {
            "locked"
        } else if minute.is_some_and(|m| self.available(m)) {
            "available"
        } else {
            "cooldown"
        };
        json!({"kind":if self.plan.container.is_some() {"bag"} else {"loose"},
            "destination":self.destination,"state":state,"position":self.plan.position,"contents":self.plan.contents,
            "remaining":managed::respawn(&self.plan,minute)})
    }
    fn matches(&self, plan: &Site) -> bool {
        self.plan.position == plan.position
            && self.plan.container == plan.container
            && self.plan.contents == plan.contents
    }
    fn reserve(&mut self, plan: &Site, minute: u64) -> bool {
        if !self.available(minute) || !self.matches(plan) {
            return false;
        }
        self.locked = true;
        true
    }
    fn settle(&mut self, plan: &Site, minute: Option<u64>, confirmed: bool) {
        if !self.locked || !self.matches(plan) {
            return;
        }
        if !confirmed || minute.is_some_and(|m| self.plan.collected(m)) {
            self.locked = false;
        }
    }
}

pub(super) fn reserve(plan: &Site, minute: u64) -> bool {
    let mut saved = SAVED.lock();
    !RESTORED.load(Acquire)
        && saved.collection.idle()
        && saved
            .matching(plan)
            .is_some_and(|v| v.reserve(plan, minute))
}
pub(super) fn settle(plan: &Site, minute: Option<u64>, confirmed: bool) {
    let mut saved = SAVED.lock();
    if !RESTORED.load(Acquire)
        && let Some(v) = saved.matching(plan)
    {
        v.settle(plan, minute, confirmed);
    }
}
pub(super) fn lock(plan: &Site) {
    let mut saved = SAVED.lock();
    if !RESTORED.load(Acquire)
        && let Some(v) = saved.matching(plan)
    {
        v.locked = true;
    }
}

impl Lab {
    pub(crate) fn selected_physical(&self) -> u8 {
        (self.selected_site + 1) as u8
    }
    pub(crate) fn select_physical(&mut self, number: u8) -> &'static str {
        if !(1..=SLOTS as u8).contains(&number)
            || !self.loaded
            || !collection_enabled()
            || RESTORED.load(Acquire)
            || self.physical_active()
            || world::active()
            || matches!(world::state(), world::OFF | world::UNCERTAIN)
        {
            return "Persistent slot unavailable";
        }
        if self.selected_physical() != number {
            self.selected_site = usize::from(number - 1);
            self.physical = None;
        }
        "Persistent slot selected"
    }
    pub(crate) fn forget_physical(&mut self) -> &'static str {
        let mut saved = SAVED.lock();
        if !self.loaded
            || RESTORED.load(Acquire)
            || self.physical_active()
            || world::active()
            || saved.placement(self.selected_site).is_none_or(|v| v.locked)
        {
            return "No removable persistent site";
        }
        saved.set_placement(self.selected_site, None);
        self.materialize[self.selected_site] = false;
        "Persistent site cleared"
    }
    pub(super) fn stable_on_foot(&mut self, actor: u8, point: Vec3, now: Instant) -> bool {
        if let Some((owner, p, start)) = self.stationary
            && owner == actor
            && (point - p).length() < 0.25
        {
            return now.saturating_duration_since(start) >= Duration::from_secs(2);
        }
        self.stationary = Some((actor, point, now));
        false
    }
    pub(super) fn restore_physical(&mut self, api: &VickiModCoreApiV1, f: Frame) {
        if !self.loaded
            || self.temporary.is_some()
            || world::active()
            || !collection_enabled()
            || std::env::var("VICKIMOD_PLAYGROUND_AUTOMATION").as_deref() != Ok("1")
        {
            return;
        }
        let Some(minute) = self.minute else { return };
        // Drop the save lock before spawning, which rechecks the recipe.
        let candidate = SAVED.lock().nearby(&self.materialize, f.position, minute);
        if let Some(slot) = candidate
            && !matches!(world::state(), world::OFF | world::UNCERTAIN)
        {
            self.materialize[slot] = false;
            if self.selected_site != slot {
                self.physical = None;
                self.selected_site = slot;
            }
            self.spawn_physical(api, f, Action::Showprop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_an_actor_before_the_vehicle_cannot_materialize_a_bag() {
        let mut lab = Lab::default();
        let now = Instant::now();
        let p = Vec3::new(1., 2., 3.);
        assert!(!lab.stable_on_foot(1, p, now));
        assert!(!lab.stable_on_foot(1, p, now + Duration::from_secs(1)));
        lab.stationary = None;
        let later = now + Duration::from_secs(8);
        assert!(!lab.stable_on_foot(1, p, later));
        assert!(lab.stable_on_foot(1, p, later + Duration::from_secs(2)));
        assert!(!lab.stable_on_foot(0, p, later + Duration::from_secs(3)));
    }
    fn bag() -> Placement {
        let mut site = Site::new(
            Vec3::new(1., 2., 3.),
            Some(CASE.into()),
            [(item(ITEMS[0].0), 3), (item(ITEMS[1].0), 2)],
        )
        .unwrap();
        site.respawn = Some(60);
        Placement::new(site)
    }
    #[test]
    fn rearm_does_not_require_stopping_outside_or_during_cooldown() {
        let mut site = bag();
        let here = site.plan.position;
        assert!(!site.rearm(Some(here), Some(100)));
        assert!(site.rearm(Some(here + Vec3::new(9., 0., 0.)), Some(100)));
        let plan = site.plan.clone();
        assert!(site.reserve(&plan, 100));
        assert!(!site.rearm(Some(Vec3::new(100., 0., 0.)), Some(100)));
        site.settle(&plan, Some(100), true);
        assert!(site.rearm(None, Some(159)));
        assert!(!site.rearm(Some(here), Some(160)));
        assert!(site.available(160));
    }
    #[test]
    fn physical_save_is_compatible_and_rechecks_recipe() {
        let old: Saved = serde_json::from_str(r#"{"site":null}"#).unwrap();
        assert!(old.physical.is_none());
        let mut p = bag();
        assert!(p.valid());
        p.destination = Some(vickimod_sdk::loot_spawn::trial::POSITIONS[0]);
        assert!(!p.valid());
        p.destination = None;
        p.plan.contents.insert(item(ITEMS[0].0), 4);
        assert!(!p.valid());
        let mut p = bag();
        p.plan.respawn = Some(0);
        assert!(!p.valid());
        let mut p = bag();
        p.plan.container = None;
        p.plan.contents.clear();
        p.plan.contents.insert(item(ITEMS[1].0), 1);
        assert_eq!(p.manifest().unwrap().model_item, ITEMS[1].0);
        p.destination = Some(0);
        assert!(!p.valid());
        p.destination = Some(vickimod_sdk::loot_spawn::trial::POSITIONS[1]);
        let restored: Placement = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.destination, p.destination);
        p.plan.contents.insert(SAMPLE.into(), 1);
        assert!(!p.valid());
    }
    #[test]
    fn four_sites_survive_save_without_reassigning_slots_or_duplicate_spawns() {
        let legacy = serde_json::json!({"site": Value::Null,"physical":bag()});
        let mut s: Saved = serde_json::from_value(legacy).unwrap();
        assert!(s.placements_valid() && extras_empty(&s.extra_sites));
        assert!(
            serde_json::to_value(&s)
                .unwrap()
                .get("extra_sites")
                .is_none()
        );
        let origin = s.placement(0).unwrap().plan.clone();
        for slot in 1..SLOTS {
            let mut p = bag();
            p.plan.position.x += 14.0 * slot as f32;
            s.set_placement(slot, Some(p));
        }
        assert!(s.placements_valid());
        let second = s.placement(1).unwrap().plan.clone();
        assert!(s.matching(&second).unwrap().reserve(&second, 100));
        let fourth = s.placement(3).unwrap().plan.clone();
        assert!(s.matching(&fourth).unwrap().reserve(&fourth, 110));
        s.matching(&second)
            .unwrap()
            .settle(&second, Some(102), true);
        s.set_placement(2, None);
        let s: Saved = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(s.placements_valid());
        assert!(s.placement(0).unwrap().available(101));
        assert!(s.placement(2).is_none());
        assert!(!s.placement(3).unwrap().available(5000));
        let armed = [true; SLOTS];
        let away = Vec3::new(0., 3., 0.);
        assert_eq!(s.nearby(&armed, origin.position + away, 161), Some(0));
        assert_eq!(s.nearby(&armed, second.position + away, 161), None);
        assert_eq!(s.nearby(&armed, second.position + away, 162), Some(1));
        assert_eq!(
            s.nearby(&[true, false, true, true], second.position + away, 162),
            None
        );
        assert_eq!(s.nearby(&armed, fourth.position + away, 5000), None);
    }
    #[test]
    fn reject_overlapping_and_malformed_secondary_placements() {
        let mut s = Saved::default();
        s.set_placement(0, Some(bag()));
        s.set_placement(1, Some(bag()));
        assert!(!s.placements_valid());
        let mut other = bag();
        other.plan.position.x += 12.;
        assert!(!s.clear_of_others(1, other.plan.position));
        other.plan.position.x += 1.;
        other.plan.respawn = Some(5);
        s.set_placement(1, Some(other));
        assert!(!s.placements_valid());
        assert!(serde_json::from_str::<Saved>(r#"{"extra_sites":[null,null,null,null]}"#).is_err());
    }
    #[test]
    fn physical_lock_survives_capture_and_only_confirmation_starts_respawn() {
        let mut p = bag();
        let plan = p.plan.clone();
        assert!(p.reserve(&plan, 100));
        assert!(!p.reserve(&plan, 100));
        let wire = serde_json::to_vec(&Saved {
            physical: Some(p.clone()),
            ..Default::default()
        })
        .unwrap();
        let mut back = serde_json::from_slice::<Saved>(&wire)
            .unwrap()
            .physical
            .unwrap();
        assert!(!back.available(10000));
        let mut other = plan.clone();
        other.position.x = 30.;
        back.settle(&other, Some(100), true);
        assert!(!back.available(10000));
        p.settle(&plan, None, false);
        assert!(p.available(100));
        assert!(p.reserve(&plan, 101));
        p.settle(&plan, Some(103), true);
        let saved: Placement = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(!saved.available(5));
        assert!(!saved.available(162));
        assert!(saved.available(163));
    }
}
