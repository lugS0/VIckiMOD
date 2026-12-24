//! Validation scene. Component state belongs to the game save. Native bindings,
//! inspection counts and checkout tickets last only for the current world.
use super::*;
use native_provider::Fixture;
use std::collections::BTreeMap;
use vickimod_sdk::{
    entities::{
        Entity, WorldStream,
        components::{self, Access, Site, State},
        nearest,
    },
    loot_spawn::trial::ITEMS,
    native_objects as obj,
    world::Interaction,
};

const CONFIG: &[u8] = include_bytes!("../world.json");
const OWNER: u64 = 0x7369785f73697465;
const SUPPLY: &str = "playground.supply";
const PASS: &str = "playground.pass";
const SETTLE: Duration = Duration::from_secs(4);

#[derive(Clone, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    anchor: Vec3,
    heading: f32,
    states: BTreeMap<String, State>,
}
fn compile(anchor: Vec3, heading: f32) -> Option<Vec<Site>> {
    components::compile(CONFIG, anchor, heading, |name| {
        [Fixture::Case, Fixture::Supply]
            .into_iter()
            .find(|v| v.name() == name)
            .map(Fixture::model)
    })
    .ok()
}
impl Saved {
    fn scene(&self) -> Option<Scene> {
        let sites = compile(self.anchor, self.heading)?;
        if self.states.len() != sites.len()
            || !sites
                .iter()
                .all(|s| self.states.get(&s.name).is_some_and(|v| s.valid(v)))
        {
            return None;
        }
        Scene::new(self.anchor, sites)
    }
    pub(super) fn valid(&self) -> bool {
        self.scene().is_some()
    }
}
struct Scene {
    anchor: Vec3,
    sites: Vec<Site>,
    world: WorldStream,
    inspections: Vec<u32>,
}
impl Scene {
    fn new(anchor: Vec3, sites: Vec<Site>) -> Option<Self> {
        let world = WorldStream::new(OWNER, sites.iter().map(|s| s.placement))?;
        Some(Self {
            anchor,
            world,
            inspections: vec![0; sites.len()],
            sites,
        })
    }
    fn start(anchor: Vec3, heading: f32) -> Option<(Self, Saved)> {
        let sites = compile(anchor, heading)?;
        let states = sites
            .iter()
            .map(|s| (s.name.clone(), s.initial()))
            .collect();
        Some((
            Self::new(anchor, sites)?,
            Saved {
                anchor,
                heading,
                states,
            },
        ))
    }
    fn index(&self, name: &str) -> Option<usize> {
        self.sites.iter().position(|s| s.name == name)
    }
    fn entity(&self, i: usize) -> &Entity {
        &self.world.entities()[i]
    }
    fn nearest(&self, pos: Vec3) -> Option<usize> {
        let key = nearest(pos, self.world.entities())?.placement().key;
        self.sites.iter().position(|s| s.placement.key == key)
    }
    fn tick(&mut self, api: &obj::Entities, player: Option<Vec3>, dt: Duration, clearing: bool) {
        if clearing {
            self.world.poll(api, dt, true)
        } else {
            self.world.tick(api, player, dt)
        }
        // No inspection carries across removal or a replacement serial.
        for (count, e) in self.inspections.iter_mut().zip(self.world.entities()) {
            if !e.snapshot().live() {
                *count = 0;
            }
        }
    }
    fn rows(&self, current: Option<Frame>, saved: &Saved) -> Vec<Value> {
        self.sites.iter().enumerate().map(|(i,site)|{
            let entity=self.entity(i);
            let s=entity.snapshot();
            let p=entity.placement();
            let state=&saved.states[&site.name];
            let access=match current.map(|f|site.access(state,f.actor)){
                Some(Access::Allowed)=>"allowed",
                Some(Access::Purchase)=>"payment",
                Some(Access::Denied)=>"denied",
                _=>"unavailable",
            };
            let loot:Vec<_>=site.manifest().into_iter().flat_map(|m|ITEMS.into_iter().zip(m.counts))
                .filter(|(_,n)|*n>0).map(|((item,name),count)|json!({"item":item,"label":name,"count":count})).collect();
            json!({"name":site.name,"label":site.label,"point":p.point,"radius":p.radius,
                "model_key":format!("{:016x}",p.model),"stage":obj::phase(s.stage),"verified":s.live(),"serial":s.serial,
                "position":s.position,"reason":s.reason,"renewals":entity.renewals(),"inspections":self.inspections[i],
                "access":access,"owner":state.owner(),"locked":state.locked(),"consumed":state.consumed(),
                "cooldown_ms":p.cooldown_ms,"loot":loot})
        }).collect()
    }
}
fn with_state<T>(site: &Site, update: impl FnOnce(&mut State) -> T) -> Option<T> {
    sites::with_named(|slot| {
        let state = slot.as_mut()?.states.get_mut(&site.name)?;
        site.valid(state).then(|| update(state))
    })
    .flatten()
}
#[derive(Default)]
pub(super) struct Lab {
    scene: Option<Scene>,
    clearing: bool,
    last: Option<Instant>,
    settle: Duration,
    checkout: placement_checkout::Adapter,
    station: Option<(Station, usize, Instant)>,
}
impl Lab {
    pub(super) fn active(&self) -> bool {
        self.scene.is_some()
    }
    pub(super) fn paying(&self) -> bool {
        self.checkout.active()
    }
    pub(super) fn target(&self, pos: Vec3) -> Option<Vec3> {
        let scene = self.scene.as_ref()?;
        Some(scene.entity(scene.nearest(pos)?).snapshot().position)
    }
    fn clear_prompt(&mut self, api: &VickiModCoreApiV1) {
        if let Some((s, _, _)) = self.station.take() {
            s.clear(api)
        }
    }
    pub(super) fn evidence(&self, current: Option<Frame>) -> Value {
        let rows = sites::with_named(|slot| {
            self.scene
                .as_ref()
                .zip(slot.as_ref())
                .map(|(scene, s)| scene.rows(current, s))
        })
        .flatten()
        .unwrap_or_default();
        json!({"available":sites::enabled() && Fixture::ready() && obj::entities().is_some(),
            "config":"world.json","active":self.active(),"clearing":self.clearing,
            "settling_ms":self.settle.as_millis() as u32,"anchor":self.scene.as_ref().map(|s|s.anchor),
            "checkout":self.checkout.evidence(),"rows":rows})
    }
    fn load(&mut self, f: Frame) -> &'static str {
        if self.active() || !sites::enabled() || !Fixture::ready() || obj::entities().is_none() {
            return "Placements unavailable";
        }
        let Some((scene, saved)) = Scene::start(f.position, f.heading) else {
            return "Invalid world configuration";
        };
        if sites::with_named(|slot| {
            if slot.is_some() {
                return false;
            }
            *slot = Some(saved);
            true
        }) != Some(true)
        {
            return "Save not ready";
        }
        self.scene = Some(scene);
        self.settle = Duration::ZERO;
        "Placements enabled"
    }
    fn drain(&mut self, api: &VickiModCoreApiV1) -> &'static str {
        if self.paying()
            || !self.active()
            || sites::with_named(|slot| {
                slot.as_ref()
                    .is_some_and(|v| v.states.values().all(|s| !s.locked()))
            }) != Some(true)
        {
            return "Placement state locked";
        }
        self.clear_prompt(api);
        self.clearing = true;
        "Placements clearing"
    }
    fn advance(
        &mut self,
        api: &VickiModCoreApiV1,
        player: Option<Vec3>,
        now: Instant,
        active: bool,
    ) {
        if let Some(saved) = sites::take_named_restore() {
            self.clear_prompt(api);
            self.checkout.invalidate();
            self.scene = saved.and_then(|s| s.scene());
            self.clearing = false;
            self.last = None;
            self.settle = if self.active() {
                SETTLE
            } else {
                Duration::ZERO
            };
            return;
        }
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let dt = self
            .last
            .replace(now)
            .map(|t| now.saturating_duration_since(t))
            .filter(|t| active && *t < Duration::from_secs(1))
            .unwrap_or_default();
        if !self.clearing && !self.settle.is_zero() {
            self.settle = if player.is_some() && !dt.is_zero() {
                self.settle.saturating_sub(dt)
            } else {
                SETTLE
            };
            return;
        }
        let Some(entities) = obj::entities() else {
            return;
        };
        scene.tick(entities, player, dt, self.clearing);
        if self.clearing
            && scene.world.entities().iter().all(Entity::inactive)
            && sites::with_named(|slot| slot.take()).flatten().is_some()
        {
            self.scene = None;
            self.clearing = false;
            self.settle = Duration::ZERO;
            self.checkout.invalidate();
        }
    }

    fn interact(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Option<Frame>,
        now: Instant,
    ) -> Option<Outcome> {
        let scene = self.scene.as_ref()?;
        let pass = scene.index(PASS)?;
        let paying = self.paying();
        let result = if paying {
            let site = &scene.sites[pass];
            let f = f.filter(|f| scene.nearest(f.position) == Some(pass));
            with_state(site, |state| {
                self.checkout.tick(site, state, f, scene.entity(pass))
            })
            .flatten()
            .map(Outcome::Status)
        } else {
            None
        };
        let Some((f, i)) = f
            .and_then(|f| Some((f, scene.nearest(f.position)?)))
            .filter(|(_, i)| !self.clearing && (!paying || (*i == pass && self.paying())))
        else {
            self.clear_prompt(api);
            return result;
        };
        let p = scene.entity(i).placement();
        let channel = if i == pass { 0xec00_0011 } else { 0xec00_0030 };
        if self.station.as_ref().is_none_or(|(_, prev, t)| {
            *prev != i || now.saturating_duration_since(*t) > Duration::from_secs(50)
        }) {
            self.clear_prompt(api);
            self.station = Station::new(channel, 1, p.point)
                .and_then(|s| s.styled(1, 10, 1.12, p.radius, Duration::from_secs(60)))
                .map(|s| (s, i, now));
        }
        let (station, _, _) = self.station.as_ref()?;
        let scene = self.scene.as_mut()?;
        let site = &scene.sites[i];
        let Some(access) = with_state(site, |state| site.access(state, f.actor)) else {
            self.clear_prompt(api);
            return result;
        };
        let label = self.checkout.prompt().unwrap_or(match access {
            Access::Locked => "Case locked",
            Access::Consumed => "Supplies already issued",
            Access::Denied => "Private case - no access",
            Access::Allowed if i == pass => "Pass owned",
            Access::Allowed if site.manifest().is_some() && scene.inspections[i] > 0 => {
                if scene.entity(i).snapshot().position.dist_sq_2d(f.position) < 3.4 * 3.4 {
                    "Step back to 3.4-5.3 m"
                } else {
                    "Open supply case"
                }
            }
            _ => &site.label,
        });
        if !station.interact_with(api, f.position, true, Interaction::Loot, label) || paying {
            return result;
        }
        Some(Outcome::Status(match access {
            Access::Purchase if i == pass => {
                with_state(site, |s| self.checkout.begin(site, s, scene.entity(i), f))
                    .unwrap_or("Save changed")
            }
            Access::Allowed if site.manifest().is_some() && scene.inspections[i] > 0 => {
                return Some(Outcome::Open(f));
            }
            Access::Allowed => {
                scene.inspections[i] = scene.inspections[i].saturating_add(1);
                "Placement inspected"
            }
            _ => "Placement unavailable",
        }))
    }
}
enum Outcome {
    Status(&'static str),
    Open(Frame),
}
impl Play {
    pub(super) fn placement_action(
        &mut self,
        action: Action,
        name: Option<&str>,
        f: Frame,
    ) -> &'static str {
        if !self.automation
            || self.busy()
            || self.placements.clearing
            || self.sites.physical_active()
            || !experiments::safe(f)
            || self.observer.as_ref().and_then(|s| s.read()).is_none()
            || self.pair.occupied()
            || self.objects.target().is_some()
        {
            return "Wait for idle outdoor free roam";
        }
        match action {
            Action::Loadplacements => return self.placements.load(f),
            Action::Clearplacements => return self.placements.drain(self.api),
            Action::Inspectplacement | Action::Openplacement => {}
            _ => return "Invalid placement action",
        }
        let Some(scene) = self.placements.scene.as_mut() else {
            return "No placements";
        };
        let Some(i) = name.and_then(|n| scene.index(n)) else {
            return "Unknown placement";
        };
        if !scene.entity(i).can_interact(f.position) {
            return "Placement out of reach";
        }
        if matches!(action, Action::Inspectplacement) {
            scene.inspections[i] = scene.inspections[i].saturating_add(1);
            return "Placement inspected";
        }
        let site = &scene.sites[i];
        if site.name != SUPPLY || scene.inspections[i] == 0 {
            return "Inspect the free supply case first";
        }
        let d = scene.entity(i).snapshot().position - f.position;
        if !(3.4..=site.placement.radius).contains(&d.x.hypot(d.y)) {
            return "Stand 3.4 to 5.3 m from the supply case";
        }
        let Some(loot) = with_state(site, |s| {
            site.reserve(s, scene.entity(i), f.position, f.actor)
        })
        .flatten() else {
            return "No supplies available";
        };
        // Native dispatch takes the site mutex internally. Release it first.
        let aimed = Frame {
            heading: (-d.x).atan2(d.y).to_degrees(),
            ..f
        };
        let mut submitted = false;
        let result = self.sites.submit_recipe(
            self.api,
            aimed,
            Action::Spawnbag,
            Some((loot.manifest(), scene.entity(i).snapshot().position.z)),
            &mut submitted,
        );
        if with_state(site, |s| site.finish(s, loot, submitted)) != Some(true) {
            return "Save changed during delivery";
        }
        result
    }
    pub(super) fn placement_tick(
        &mut self,
        current: Option<Frame>,
        invalid: bool,
        now: Instant,
    ) -> bool {
        let active = !invalid && current.is_some_and(|f| !f.clock_paused);
        let frame = current.filter(|f| {
            active
                && !f.interior
                && !f.mission
                && f.wanted == 0
                && f.vehicle.is_none()
                && !self.travel.busy()
                && !self.menus_open
                && !self.sites.physical_active()
        });
        self.placements
            .advance(self.api, frame.map(|f| f.position), now, active);
        let eligible = frame.filter(|f| {
            experiments::safe(*f)
                && !self.other_busy()
                && self.objects.target().is_none()
                && !self.pair.occupied()
        });
        match self.placements.interact(self.api, eligible, now) {
            Some(Outcome::Open(f)) => {
                self.status = self.placement_action(Action::Openplacement, Some(SUPPLY), f);
                true
            }
            Some(Outcome::Status(status)) => {
                self.status = status;
                true
            }
            None => false,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_scene_has_one_public_drop_and_two_different_access_rules() {
        let (scene, s) = Scene::start(Vec3::new(-1250., 228., 1.), 216.956).unwrap();
        assert_eq!(scene.sites.len(), 3);
        let supply = &scene.sites[scene.index(SUPPLY).unwrap()];
        assert_eq!(supply.manifest().unwrap().counts, [3, 2, 0, 0, 0, 0]);
        let private = &scene.sites[scene.index("playground.locked").unwrap()];
        let pass = &scene.sites[scene.index(PASS).unwrap()];
        assert_eq!(private.access(&s.states[&private.name], 0), Access::Allowed);
        assert_eq!(private.access(&s.states[&private.name], 1), Access::Denied);
        assert_eq!(pass.access(&s.states[PASS], 1), Access::Purchase);
        assert_eq!(
            pass.price(),
            Some((vickimod_sdk::payments::Method::Checking, 1))
        );
        for site in &scene.sites {
            assert!(site.placement.nearby(s.anchor));
            assert!(site.placement.point.distance(s.anchor) < site.placement.radius);
        }
    }
    #[test]
    fn save_binds_names_and_geometry_without_native_handles() {
        let (_, s) = Scene::start(Vec3::new(-1286.9, 212.81, 1.096), 216.956).unwrap();
        let bytes = serde_json::to_string(&s).unwrap();
        assert!(!bytes.contains("serial"));
        let mut copy: Saved = serde_json::from_str(&bytes).unwrap();
        assert!(copy.valid());
        copy.heading += 1.;
        assert!(!copy.valid());
        copy.heading = s.heading;
        copy.states.insert(PASS.to_owned(), copy.states[SUPPLY]);
        assert!(!copy.valid());
        copy.states.remove(PASS);
        assert!(!copy.valid());
    }
    #[test]
    fn request_name_is_exclusive_and_bounded() {
        let parse = |action: &str, extra: Value| {
            let mut value = json!({"session":"s","seq":1,"utc_ms":1,"id":"x","action":action});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<bridge::Request>(value).is_ok_and(|r| r.valid_arguments())
        };
        for action in ["inspectplacement", "openplacement"] {
            assert!(parse(action, json!({"name":SUPPLY})));
            for bad in [
                json!({}),
                json!({"name":null}),
                json!({"name":"../file"}),
                json!({"name":SUPPLY,"actor":0}),
                json!({"name":SUPPLY,"x":10}),
                json!({"name":SUPPLY,"placement":1}),
            ] {
                assert!(!parse(action, bad));
            }
        }
        for action in ["loadplacements", "clearplacements", "ping"] {
            assert!(parse(action, json!({})));
            assert!(!parse(action, json!({"name":SUPPLY})));
        }
    }
}
