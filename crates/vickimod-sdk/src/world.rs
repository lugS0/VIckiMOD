//! Read-only frame data and channel-scoped world interaction helpers.
//! Sample from the VIckiMOD tick callback. No additional native hooks.
use crate::{
    abi::*,
    math::Vec3,
    native_map::{AreaStyle, MapArea},
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Vehicle {
    pub entity: u32,
    pub model: u64,
    pub position: Vec3,
    pub heading: f32,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Frame {
    pub actor: u8,
    pub position: Vec3,
    pub velocity: Vec3,
    pub heading: f32,
    pub interior: bool,
    pub wanted: u8,
    pub mission: bool,
    pub clock_paused: bool,
    pub time: [i32; 3],
    pub vehicle: Option<Vehicle>,
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}
impl Frame {
    pub fn read(api: &VickiModCoreApiV1, clock: GameClockSnapshot) -> Option<Self> {
        let mut player = PlayerKinematics::default();
        let mut vehicle = PlayerVehicleSnapshot::default();
        // SAFETY: API owns the functions, all outputs are local to this call.
        unsafe {
            if !clock.valid
                || !(api.get_player_kinematics)(&mut player)
                || !player.valid
                || player.active_actor > 1
                || !finite(player.pos)
                || !finite(player.vel)
                || !player.heading_deg.is_finite()
            {
                return None;
            }
            let car = (api.get_player_vehicle)(&mut vehicle) && vehicle.in_vehicle;
            Some(Self {
                actor: player.active_actor,
                position: player.pos,
                velocity: player.vel,
                heading: player.heading_deg,
                interior: player.inside_interior_collision,
                wanted: (api.get_wanted_level)(),
                mission: clock.on_mission,
                clock_paused: clock.clock_paused,
                time: [clock.hour, clock.minute, clock.second],
                vehicle: car.then_some(Vehicle {
                    entity: vehicle.entity_id,
                    model: vehicle.model_key,
                    position: vehicle.pos,
                    heading: vehicle.heading_deg,
                }),
            })
        }
    }
    pub fn ahead(self, meters: f32) -> Vec3 {
        let (s, c) = self.heading.to_radians().sin_cos();
        Vec3::new(
            self.position.x - s * meters,
            self.position.y + c * meters,
            self.position.z,
        )
    }
    pub fn changes(&self, prior: &Self) -> Vec<&'static str> {
        let mut out = vec![];
        if self.actor != prior.actor {
            out.push("actor_changed");
        }
        if self.vehicle.map(|v| v.entity) != prior.vehicle.map(|v| v.entity) {
            if prior.vehicle.is_some() {
                out.push("vehicle_exited");
            }
            if self.vehicle.is_some() {
                out.push("vehicle_entered");
            }
        }
        if self.interior != prior.interior {
            out.push(if self.interior {
                "interior_entered"
            } else {
                "interior_exited"
            });
        }
        if self.wanted != prior.wanted {
            out.push("wanted_changed");
        }
        if self.mission != prior.mission {
            out.push(if self.mission {
                "mission_started"
            } else {
                "mission_ended"
            });
        }
        if self.clock_paused != prior.clock_paused {
            out.push(if self.clock_paused {
                "clock_paused"
            } else {
                "clock_resumed"
            });
        }
        out
    }
}

/// Native actions from the game's input table. The prompt token and
/// control watched by Core always come from the same definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    Loot,
    Pickup,
    Talk,
    Context,
    Secondary,
}

impl Interaction {
    pub fn binding(self) -> (u32, &'static str) {
        match self {
            Self::Loot => (0x41ac_83d1, "~INPUT_LOOT~"),
            Self::Pickup => (0xe636_0a8e, "~INPUT_PICKUP~"),
            Self::Talk => (0x7dca_9c75, "~INPUT_TALK~"),
            Self::Context => (0xb73b_ca77, "~INPUT_CONTEXT~"),
            Self::Secondary => (0xf19b_e385, "~INPUT_CONTEXT_SECONDARY~"),
        }
    }
    pub fn prompt(self, label: &str) -> Option<String> {
        let text = label.trim();
        if text.is_empty()
            || text.contains('~')
            || text.chars().any(char::is_control)
            || text.len() > 120
        {
            return None;
        }
        Some(format!("{} {text}", self.binding().1))
    }
}

/// A disposable interaction point owned by a single plugin channel.
pub struct Station {
    pub position: Vec3,
    pub channel: u32,
    pub area: MapArea,
    style: u8,
    size: u8,
    lift: f32,
    radius: f32,
    expires: Option<std::time::Instant>,
}
/// Choose a single in-range station for an action. Pass enabled candidates
/// only. Higher priority wins, then closer distance, then lower channel ID.
/// Submit inactive stations with enabled=false or clear their old prompts.
pub fn select_station<'a>(
    player: Vec3,
    candidates: impl IntoIterator<Item = (&'a Station, i16)>,
) -> Option<&'a Station> {
    let now = std::time::Instant::now();
    candidates
        .into_iter()
        .filter_map(|(s, p)| {
            let d = s.distance(player);
            (d <= s.radius && s.expires.is_none_or(|end| now < end)).then_some((s, p, d))
        })
        .min_by(|(a, p, d), (b, q, e)| {
            q.cmp(p)
                .then_with(|| d.total_cmp(e))
                .then_with(|| a.channel.cmp(&b.channel))
        })
        .map(|(s, _, _)| s)
}
impl Station {
    pub fn new(channel: u32, key: u32, position: Vec3) -> Option<Self> {
        let Vec3 { x, y, z } = position;
        if !finite(position) {
            return None;
        }
        let area = MapArea::footprint(
            channel,
            key,
            AreaStyle::BuildingBlue,
            &[
                [x - 4., y - 4.],
                [x - 4., y + 4.],
                [x + 4., y + 4.],
                [x + 4., y - 4.],
            ],
            z - 3.,
            7.,
        )?;
        Some(Self {
            position,
            channel,
            area,
            style: 2,
            size: 14,
            lift: 0.35,
            radius: 2.5,
            expires: None,
        })
    }
    /// Configure the native marker and activation radius. Map areas are opt-in via area.show().
    pub fn styled(
        mut self,
        style: u8,
        size: u8,
        lift: f32,
        radius: f32,
        lifetime: std::time::Duration,
    ) -> Option<Self> {
        if style > 5
            || !(6..=28).contains(&size)
            || !(-2.0..=4.).contains(&lift)
            || !(0.25..=8.).contains(&radius)
            || lifetime.is_zero()
        {
            return None;
        }
        self.style = style;
        self.size = size;
        self.lift = lift;
        self.radius = radius;
        self.expires = Some(std::time::Instant::now().checked_add(lifetime)?);
        Some(self)
    }
    pub fn distance(&self, v: Vec3) -> f32 {
        let p = self.position;
        (v.x - p.x).hypot(v.y - p.y).hypot(v.z - p.z)
    }
    /// Show a world indicator and watch the standard loot action only in range.
    pub fn interact(
        &self,
        api: &VickiModCoreApiV1,
        player: Vec3,
        enabled: bool,
        prompt: &str,
    ) -> bool {
        self.submit(api, player, enabled, Interaction::Loot, prompt)
    }
    /// Submit a native action and a plain label. Invalid labels withdraw the
    /// previous prompt and release its action rather than leaving a stale bind.
    pub fn interact_with(
        &self,
        api: &VickiModCoreApiV1,
        player: Vec3,
        enabled: bool,
        action: Interaction,
        label: &str,
    ) -> bool {
        let Some(text) = action.prompt(label) else {
            self.clear(api);
            return false;
        };
        self.submit(api, player, enabled, action, &text)
    }
    fn submit(
        &self,
        api: &VickiModCoreApiV1,
        player: Vec3,
        enabled: bool,
        action: Interaction,
        prompt: &str,
    ) -> bool {
        let mut input = WatchedActionV1 {
            action_hash: action.binding().0,
            suppress_vanilla: true,
            ..Default::default()
        };
        if self
            .expires
            .is_some_and(|end| std::time::Instant::now() >= end)
        {
            self.clear(api);
            return false;
        }
        let near = enabled && self.distance(player) <= self.radius;
        let text = if near { prompt } else { "" };
        let indicator = DoorIndicatorV1 {
            pos: self.position + Vec3::new(0., 0., self.lift),
            state: self.style,
            alpha: 235,
            _pad: [0, self.size],
        };
        // SAFETY: the channel copies all three borrowed inputs synchronously.
        unsafe {
            let pressed = near
                && (api.poll_input_actions)(self.channel, &mut input, 1) > 0
                && input.just_pressed;
            (api.submit_world_ui)(
                self.channel,
                &input,
                usize::from(near),
                text.as_ptr().cast(),
                text.len(),
                &indicator,
                1,
            );
            pressed
        }
    }
    pub fn clear(&self, api: &VickiModCoreApiV1) {
        // SAFETY: lengths are zero and no data is read.
        unsafe {
            (api.submit_world_ui)(
                self.channel,
                [WatchedActionV1::default()].as_ptr(),
                0,
                c"".as_ptr(),
                0,
                [DoorIndicatorV1::default()].as_ptr(),
                0,
            );
        }
        let _ = self.area.hide();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority_ties_and_expiry_are_deterministic() {
        let p = Vec3::new(1., 2., 3.);
        let a = Station::new(2, 1, p).unwrap();
        let b = Station::new(1, 1, p).unwrap();
        let mut c = Station::new(3, 1, Vec3::new(2., 2., 3.)).unwrap();
        assert_eq!(
            select_station(p, [(&a, 1), (&b, 1), (&c, 1)])
                .unwrap()
                .channel,
            1
        );
        assert_eq!(select_station(p, [(&a, 1), (&c, 2)]).unwrap().channel, 3);
        c.expires = Some(std::time::Instant::now());
        assert_eq!(select_station(p, [(&c, 2), (&a, 1)]).unwrap().channel, 2);
        assert!(select_station(Vec3::new(1., 2., 8.), [(&a, 3)]).is_none());
    }
    #[test]
    fn native_actions_keep_the_matching_glyph_and_reject_markup() {
        for action in [
            Interaction::Loot,
            Interaction::Talk,
            Interaction::Context,
            Interaction::Secondary,
            Interaction::Pickup,
        ] {
            let (id, token) = action.binding();
            assert_ne!(id, 0);
            assert_eq!(
                action.prompt(" Inspect ").unwrap(),
                format!("{token} Inspect")
            );
            assert!(action.prompt("~INPUT_TALK~").is_none());
            assert!(action.prompt("").is_none());
        }
        assert_eq!(Interaction::Loot.binding(), (0x41ac_83d1, "~INPUT_LOOT~"));
    }
    #[test]
    fn station_and_changes() {
        let mut f = Frame {
            actor: 1,
            position: Vec3::new(12., 13., 4.),
            velocity: Vec3::ZERO,
            heading: 0.,
            interior: false,
            wanted: 0,
            mission: false,
            clock_paused: false,
            time: [1, 2, 3],
            vehicle: None,
        };
        let p = Station::new(12, 1, f.ahead(6.)).unwrap();
        assert_eq!(p.distance(f.position), 6.);
        assert!(Station::new(12, 1, Vec3::new(f32::NAN, 0., 0.)).is_none());
        let old = f;
        f.actor = 0;
        f.mission = true;
        f.interior = true;
        f.wanted = 1;
        assert_eq!(
            f.changes(&old),
            [
                "actor_changed",
                "interior_entered",
                "wanted_changed",
                "mission_started"
            ]
        );
        assert!(f.changes(&f).is_empty());
    }
}
