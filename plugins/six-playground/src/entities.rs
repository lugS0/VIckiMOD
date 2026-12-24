//! Two registered props exercising the reusable entity API. No inventory writes.
use super::*;
use native_provider::Fixture;
use six_sdk::{
    entities::{Entity, Placement, nearest},
    native_objects as obj,
    world::Interaction,
};
pub(super) type Placements = [Placement; 2];
const OWNER: u64 = 0x7369785f706c6179;
const MODELS: [Fixture; 2] = [Fixture::Case, Fixture::Supply];
const COOLDOWN: u32 = 4000;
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
    sites::with_entities(|p| *p).flatten()
}
#[derive(Default)]
pub(super) struct Pair {
    rows: Option<[Entity; 2]>,
    retained: Option<Placements>,
    inspections: [u32; 2],
    last: Option<Instant>,
    station: Option<Station>,
    clearing: bool,
    forming: bool,
}
impl Pair {
    fn inactive(&self) -> bool {
        self.rows
            .as_ref()
            .is_none_or(|r| r.iter().all(Entity::inactive))
    }
    fn persist(&mut self) {
        let (Some(old), Some(rows)) = (self.retained, &self.rows) else {
            return;
        };
        let next = rows.each_ref().map(Entity::placement);
        if old != next && valid(next) {
            self.retained = sites::with_entities(|v| {
                if *v == Some(old) {
                    *v = Some(next);
                    Some(next)
                } else {
                    None
                }
            })
            .flatten();
        }
    }
    pub(super) fn evidence(&self) -> Value {
        let row = |i: usize| {
            let Some(rows) = &self.rows else {
                return json!({"stage":"idle","serial":0,"verified":false});
            };
            let s = rows[i].snapshot();
            let p = rows[i].placement();
            json!({"stage":obj::phase(s.stage),"serial":s.serial,"model_key":format!("{:016x}",s.model),
                "position":s.position,"heading":s.heading,"verified":s.live(),"changes":s.changes,"reason":s.reason,
                "inspections":self.inspections[i],"consumed":p.consumed,"cooldown_ms":p.cooldown_ms})
        };
        let p = saved();
        json!({"left":row(0),"right":row(1),"saved":p.is_some(),"placements":p,"clearing":self.clearing})
    }
    pub(super) fn action(&mut self, act: Action, f: Frame) -> &'static str {
        use Action::*;
        let Some(api) = obj::entities() else {
            return "Entity API unavailable";
        };
        if self.clearing || self.forming {
            return "Entity cleanup pending";
        }
        if matches!(act, Forgetpair)
            && self.inactive()
            && sites::with_entities(Option::take).flatten().is_some()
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
            let [Some(left), Some(right)] = p.map(|row| Entity::new(OWNER, row)) else {
                return "Invalid pair";
            };
            self.rows = Some([left, right]);
            self.inspections = [0; 2];
            self.forming = true;
            self.retained = restore.then_some(p);
            if let Some(rows) = &mut self.rows {
                for e in rows {
                    if !e.placement().consumed && !e.spawn(api) {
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
        let Some(rows) = &mut self.rows else {
            return "No pair";
        };
        if matches!(act, Removepair) && rows.iter().any(|e| e.snapshot().live()) {
            self.clearing = true;
            return "Pair removal queued";
        }
        if matches!(act, Respawnleft)
            && rows[0].placement().consumed
            && rows[0].placement().nearby(f.position)
            && rows[1].snapshot().live()
            && rows[0].spawn(api)
        {
            self.inspections[0] = 0;
            return "Entity respawn queued";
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
                    && rows[0].transform(api, point, (s.heading + 30.).rem_euclid(360.), true)
                {
                    "Entity move queued"
                } else {
                    "Entity move refused"
                }
            }
            Consumeleft
                if self.inspections[0] > 0
                    && rows[1].snapshot().live()
                    && rows[0].consume(api, f.position) =>
            {
                self.persist();
                "Entity consumption queued"
            }
            Keeppair if sites::enabled() && rows.iter().all(|e| e.snapshot().live()) => {
                let p = rows.each_ref().map(Entity::placement);
                if valid(p)
                    && sites::with_entities(|v| {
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
    fn clear(&mut self, api: &SixCoreApiV1) {
        if let Some(st) = self.station.take() {
            st.clear(api)
        }
    }
    fn poll(&mut self, now: Instant, active: bool) {
        let elapsed = self
            .last
            .replace(now)
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        let dt = if active && elapsed < Duration::from_secs(1) {
            elapsed
        } else {
            Duration::ZERO
        };
        if self.rows.is_some()
            && let Some(api) = obj::entities()
        {
            self.advance(api, dt);
        }
    }
    fn advance(&mut self, api: &obj::Entities, dt: Duration) {
        let Some(rows) = &mut self.rows else { return };
        for e in rows.iter_mut() {
            e.poll(api, dt);
        }
        if self.forming {
            let states = rows.each_ref().map(Entity::snapshot);
            let skip_left = rows[0].placement().consumed && states[0].serial == 0;
            let expected = &states[usize::from(skip_left)..];
            if expected
                .iter()
                .any(|s| matches!(s.stage, obj::REMOVED | obj::REFUSED | obj::UNCERTAIN))
            {
                self.clearing = true;
                self.retained = None;
            }
            self.forming = !self.clearing && !expected.iter().all(|s| s.live());
        }
        for e in rows.iter_mut() {
            if self.clearing && e.snapshot().live() {
                e.remove(api);
            }
        }
        if rows.iter().all(Entity::inactive) {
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
        if sites::ENTITIES_RESTORED.swap(false, AcqRel) {
            self.pair.clear(self.api);
            self.pair = Pair::default();
            return false;
        }
        // A load observation can also announce deletion of the running
        // slot. Only a confirmed component restore replaces our bindings.
        if switched {
            self.pair.clear(self.api);
            self.pair.last = None;
            return false;
        }
        self.pair
            .poll(now, !invalid && current.is_some_and(|f| !f.clock_paused));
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
        let Some(e) = self.pair.rows.as_ref().and_then(|r| nearest(f.position, r)) else {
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
        {
            self.pair.clear(self.api);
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
