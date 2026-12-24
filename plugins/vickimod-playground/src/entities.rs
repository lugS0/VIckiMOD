//! Two registered props exercising the reusable entity API. No inventory writes.
use super::*;
use native_provider::Fixture;
use vickimod_sdk::{
    entities::{Entity, Placement, WorldStream, nearest},
    native_objects as obj,
    world::Interaction,
};
pub(super) type Placements = [Placement; 2];
const OWNER: u64 = 0x7369785f706c6179;
const MODELS: [Fixture; 2] = [Fixture::Case, Fixture::Supply];
const COOLDOWN: u32 = 4000;
// The game briefly exposes the last on-foot pose while it rebuilds the
// player's vehicle. Require consecutive eligible time after a save load.
const SETTLE: Duration = Duration::from_secs(4);
#[cfg(test)]
mod tests;
fn authored(f: Frame) -> Placements {
    let (sin, cos) = f.heading.to_radians().sin_cos();
    std::array::from_fn(|i| Placement {
        key: 1 + i as u64,
        model: MODELS[i].model(),
        point: f.ahead(3.3) + Vec3::new(cos, sin, 0.).scale(if i == 0 { -1.4 } else { 1.4 }),
        heading: f.heading.rem_euclid(360.),
        frozen: true,
        radius: 4.8,
        respawn_ms: (i == 0).then_some(COOLDOWN),
        consumed: false,
        cooldown_ms: 0,
    })
}
pub(super) fn valid(p: Placements) -> bool {
    p.iter().enumerate().all(|(i, row)| {
        row.valid()
            && row.key == i as u64 + 1
            && row.model == MODELS[i].model()
            && row.frozen
            && row.radius == 4.8
            && row.respawn_ms == (i == 0).then_some(COOLDOWN)
            && (i == 0 || !row.consumed)
    }) && (4.0..=25.).contains(&p[0].point.dist_sq_2d(p[1].point))
}
fn saved() -> Option<Placements> {
    sites::with_entities(|p, _| *p).flatten()
}
#[derive(Default)]
pub(super) struct Pair {
    world: Option<WorldStream>,
    streaming: bool,
    settling: Duration,
    retained: Option<Placements>,
    inspections: [u32; 2],
    last: Option<Instant>,
    station: Option<Station>,
    station_since: Option<Instant>,
    clearing: bool,
    forming: bool,
}
impl Pair {
    pub(super) fn occupied(&self) -> bool {
        self.streaming || self.clearing || self.forming || !self.inactive()
    }
    fn inactive(&self) -> bool {
        self.world
            .as_ref()
            .is_none_or(|r| r.entities().iter().all(Entity::inactive))
    }
    fn restored(plans: Placements) -> Option<Self> {
        if !valid(plans) {
            return None;
        }
        Some(Self {
            world: Some(WorldStream::new(OWNER, plans)?),
            retained: Some(plans),
            streaming: true,
            settling: SETTLE,
            ..Default::default()
        })
    }
    fn set_streaming(&mut self, enabled: bool) -> bool {
        if self.streaming == enabled || self.retained.is_none() {
            return false;
        }
        if sites::with_entities(|plans, stream| {
            if *plans != self.retained || *stream != self.streaming {
                return false;
            }
            *stream = enabled;
            true
        }) != Some(true)
        {
            return false;
        }
        self.streaming = enabled;
        self.settling = Duration::ZERO;
        self.clearing = !enabled && !self.inactive();
        true
    }
    fn persist(&mut self) {
        let (Some(old), Some(world)) = (self.retained, &self.world) else {
            return;
        };
        let next = std::array::from_fn(|i| world.entities()[i].placement());
        if old != next && valid(next) {
            self.retained = sites::with_entities(|v, _| {
                if *v == Some(old) {
                    *v = Some(next);
                    Some(next)
                } else {
                    None
                }
            })
            .flatten();
            if self.retained.is_none() && self.streaming {
                self.streaming = false;
                self.clearing = true;
            }
        }
    }
    pub(super) fn evidence(&self) -> Value {
        let row = |i: usize| {
            let Some(world) = &self.world else {
                return json!({"stage":"idle","serial":0,"verified":false});
            };
            let rows = world.entities();
            let s = rows[i].snapshot();
            let p = rows[i].placement();
            json!({"stage":obj::phase(s.stage),"serial":s.serial,"model_key":format!("{:016x}",s.model),
                "position":if s.stage==obj::REFUSED {p.point}else{s.position},
                "heading":if s.stage==obj::REFUSED {p.heading}else{s.heading},"verified":s.live(),"changes":s.changes,"reason":s.reason,
                "inspections":self.inspections[i],"consumed":p.consumed,"cooldown_ms":p.cooldown_ms,"renewals":rows[i].renewals()})
        };
        let p = saved();
        json!({"left":row(0),"right":row(1),"saved":p.is_some(),"placements":p,"clearing":self.clearing,"streaming":self.streaming,
        "settling_ms":self.settling.as_millis() as u32})
    }
    pub(super) fn action(&mut self, act: Action, f: Frame) -> &'static str {
        use Action::*;
        let Some(api) = obj::entities() else {
            return "Entity API unavailable";
        };
        if self.clearing || self.forming {
            return "Entity cleanup pending";
        }
        if matches!(act, Streampair | Stopstream) {
            let enable = matches!(act, Streampair);
            if enable
                && !self
                    .world
                    .as_ref()
                    .is_some_and(|w| w.entities().iter().all(|e| e.snapshot().live()))
            {
                return "Need both live entities";
            }
            return if !self.set_streaming(enable) {
                "Streaming change refused"
            } else if enable {
                "Streaming enabled"
            } else {
                "Streaming stopped"
            };
        }
        if self.streaming && !matches!(act, Inspectleft | Inspectright | Moveleft | Consumeleft) {
            return "Stop streaming first";
        }
        if matches!(act, Forgetpair)
            && self.inactive()
            && sites::with_entities(|p, s| if *s { None } else { p.take() })
                .flatten()
                .is_some()
        {
            self.retained = None;
            return "Pair forgotten";
        }
        if matches!(act, Spawnpair | Restorepair) && self.inactive() {
            let restore = matches!(act, Restorepair);
            let p = if restore {
                let Some(p) = saved() else {
                    return "No saved pair";
                };
                p
            } else {
                authored(f)
            };
            if !valid(p) || !Fixture::ready() || !p.iter().all(|v| v.nearby(f.position)) {
                return "Pair placement unavailable";
            }
            let Some(world) = WorldStream::new(OWNER, p) else {
                return "Invalid pair";
            };
            self.world = Some(world);
            self.inspections = [0; 2];
            self.forming = true;
            self.retained = restore.then_some(p);
            if let Some(world) = &mut self.world {
                for placement in p {
                    if !placement.consumed
                        && !world.get_mut(placement.key).is_some_and(|e| e.spawn(api))
                    {
                        self.clearing = true;
                        return "Pair refused, cleaning up";
                    }
                }
            }
            return if restore {
                "Pair restore queued"
            } else {
                "Pair queued"
            };
        }
        let Some(world) = &mut self.world else {
            return "No pair";
        };
        let rows = world.entities();
        if matches!(act, Removepair) && rows.iter().any(|e| e.snapshot().live()) {
            self.clearing = true;
            return "Pair removal queued";
        }
        if matches!(act, Respawnleft) {
            if rows[0].placement().consumed
                && rows[0].placement().nearby(f.position)
                && rows[1].snapshot().live()
                && world.get_mut(1).is_some_and(|e| e.spawn(api))
            {
                self.inspections[0] = 0;
                return "Entity respawn queued";
            }
            return "Entity respawn refused";
        }
        let i = usize::from(matches!(act, Inspectright));
        if !rows[i].can_interact(f.position) {
            return "Entity unavailable";
        }
        match act {
            Inspectleft | Inspectright => {
                self.inspections[i] = self.inspections[i].saturating_add(1);
                "Entity inspected"
            }
            Moveleft => {
                let s = rows[0].snapshot();
                let d = s.position - rows[1].snapshot().position;
                let delta = Vec3::new(d.x, d.y, 0.);
                let point = s.position + delta.scale(0.65 / delta.length());
                if rows[1].snapshot().live()
                    && point.dist_sq_2d(rows[1].snapshot().position) <= 25.
                    && (4.0..=64.).contains(&point.dist_sq_2d(f.position))
                    && world.get_mut(1).is_some_and(|e| {
                        e.transform(api, point, (s.heading + 30.).rem_euclid(360.), true)
                    })
                {
                    "Entity move queued"
                } else {
                    "Entity move refused"
                }
            }
            Consumeleft => {
                if self.inspections[0] == 0
                    || !rows[1].snapshot().live()
                    || !world.get_mut(1).is_some_and(|e| e.consume(api, f.position))
                {
                    return "Entity consumption refused";
                }
                self.persist();
                "Entity consumption queued"
            }
            Keeppair if sites::enabled() && rows.iter().all(|e| e.snapshot().live()) => {
                let p = std::array::from_fn(|i| rows[i].placement());
                if valid(p)
                    && sites::with_entities(|v, _| {
                        if v.is_none() {
                            *v = Some(p);
                            true
                        } else {
                            false
                        }
                    }) == Some(true)
                {
                    self.retained = Some(p);
                    "Pair retained"
                } else {
                    "Saved pair already exists"
                }
            }
            _ => "Entity operation unavailable",
        }
    }
    fn clear(&mut self, api: &VickiModCoreApiV1) {
        if let Some(st) = self.station.take() {
            st.clear(api)
        }
    }
    fn settled(&mut self, eligible: bool, dt: Duration) -> bool {
        if self.settling.is_zero() {
            return true;
        }
        self.settling = if eligible && !dt.is_zero() {
            self.settling.saturating_sub(dt)
        } else {
            SETTLE
        };
        self.settling.is_zero()
    }
    fn poll(&mut self, now: Instant, active: bool, player: Option<Vec3>) {
        let elapsed = self
            .last
            .replace(now)
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        let dt = if active && elapsed < Duration::from_secs(1) {
            elapsed
        } else {
            Duration::ZERO
        };
        if !self.settled(player.is_some(), dt) {
            return;
        }
        if let Some(world) = &mut self.world
            && let Some(api) = obj::entities()
        {
            if self.streaming {
                let before: [u64; 2] =
                    std::array::from_fn(|i| world.entities()[i].snapshot().serial);
                world.tick(api, player, dt);
                for (i, old) in before.into_iter().enumerate() {
                    if world.entities()[i].snapshot().serial != old {
                        self.inspections[i] = 0
                    }
                }
                self.persist();
            } else {
                self.advance(api, dt);
            }
        }
    }
    fn advance(&mut self, api: &obj::Entities, dt: Duration) {
        let Some(world) = &mut self.world else { return };
        world.poll(api, dt, self.clearing);
        let rows = world.entities();
        if self.forming {
            let states: [obj::Snapshot; 2] = std::array::from_fn(|i| rows[i].snapshot());
            let skip_left = rows[0].placement().consumed && states[0].serial == 0;
            let expected = &states[usize::from(skip_left)..];
            if expected
                .iter()
                .any(|s| matches!(s.stage, obj::REMOVED | obj::REFUSED | obj::UNCERTAIN))
            {
                self.clearing = true;
                self.retained = None;
                for key in [1, 2] {
                    if let Some(e) = world.get_mut(key) {
                        e.remove(api);
                    }
                }
            }
            self.forming = !self.clearing && !expected.iter().all(|s| s.live());
        }
        if self.inactive() {
            self.clearing = false
        }
        if !self.forming && !self.clearing {
            self.persist();
        }
    }
}
impl Play {
    pub(super) fn entity_tick(
        &mut self,
        current: Option<Frame>,
        invalid: bool,
        switched: bool,
        now: Instant,
    ) -> bool {
        if let Some(restored) = sites::take_entity_restore() {
            self.pair.clear(self.api);
            self.pair = restored.and_then(Pair::restored).unwrap_or_default();
            return false;
        }
        // A load observation can also announce deletion of the running
        // slot. Only a confirmed component restore replaces our bindings.
        if switched {
            self.pair.clear(self.api);
            self.pair.last = None;
            return false;
        }
        let active = !invalid && current.is_some_and(|f| !f.clock_paused);
        let player = current
            .filter(|f| {
                active
                    && !f.interior
                    && !f.mission
                    && f.wanted == 0
                    && f.vehicle.is_none()
                    && !self.travel.busy()
                    && !self.menus_open
                    && !self.sites.physical_active()
            })
            .map(|f| f.position);
        self.pair.poll(now, active, player);
        let Some(f) = current.filter(|f| {
            !invalid
                && !self.pair.clearing
                && !self.pair.forming
                && experiments::safe(*f)
                && !self.busy()
                && !self.sites.physical_active()
                && self.objects.target().is_none()
        }) else {
            self.pair.clear(self.api);
            return false;
        };
        let Some(e) = self
            .pair
            .world
            .as_ref()
            .and_then(|w| nearest(f.position, w.entities()))
        else {
            self.pair.clear(self.api);
            return false;
        };
        let p = e.placement();
        let channel = 0xec00_0020 + p.key as u32;
        if self
            .pair
            .station
            .as_ref()
            .is_none_or(|s| s.channel != channel || s.position.distance(p.point) > 0.1)
            || self
                .pair
                .station_since
                .is_none_or(|t| now.saturating_duration_since(t) > Duration::from_secs(50))
        {
            self.pair.clear(self.api);
            self.pair.station_since = Some(now);
            self.pair.station = Station::new(channel, 1, p.point)
                .and_then(|s| s.styled(1, 10, 1.12, p.radius, Duration::from_secs(60)));
        }
        let (action, label) = if p.key == 1 {
            (Action::Inspectleft, "Inspect flight case")
        } else {
            (Action::Inspectright, "Inspect supply case")
        };
        if self
            .pair
            .station
            .as_ref()
            .is_some_and(|s| s.interact_with(self.api, f.position, true, Interaction::Loot, label))
        {
            self.status = self.pair.action(action, f);
            return true;
        }
        false
    }
}
