//! Waypoint policy. Engine requests, native blips and world icons live in VIckiMOD Core.
use parking_lot::Mutex;
use serde::Deserialize;
use std::{path::Path, sync::OnceLock, time::Duration};
use vickimod_sdk::{features::*, math::Vec3};

vickimod_sdk::vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD GPS",
  "description": "Waypoint routing rules, world chevrons, and minimap zoom.",
  "options": [
    { "key": "wrong_way", "type": "toggle", "label": "Allow wrong-way routing", "group": "Routing", "default": false },
    { "key": "shortest", "type": "toggle", "label": "Shortest distance route", "group": "Routing", "default": false },
    { "key": "avoid_highways", "type": "toggle", "label": "Avoid highways", "group": "Routing", "default": false },
    { "key": "better_side", "type": "toggle", "label": "Better-side endpoint search", "group": "Routing", "default": true },
    { "key": "arrows", "type": "toggle", "label": "World route chevrons", "group": "World Chevrons", "default": true },
    {
      "key": "spacing_m",
      "type": "number",
      "label": "Chevron spacing",
      "group": "World Chevrons",
      "default": 12,
      "min": 5,
      "max": 50,
      "step": 1,
      "unit": "m",
      "dependsOn": { "key": "arrows", "equals": true }
    },
    {
      "key": "reach_m",
      "type": "number",
      "label": "Chevron reach",
      "group": "World Chevrons",
      "default": 180,
      "min": 30,
      "max": 600,
      "step": 10,
      "unit": "m",
      "dependsOn": { "key": "arrows", "equals": true }
    },
    {
      "key": "zoom_foot",
      "type": "number",
      "label": "Minimap zoom (on foot)",
      "group": "Minimap Zoom",
      "default": 100,
      "min": 30,
      "max": 300,
      "step": 5,
      "integer": true,
      "unit": "%"
    },
    {
      "key": "zoom_vehicle",
      "type": "number",
      "label": "Minimap zoom (in vehicle)",
      "group": "Minimap Zoom",
      "default": 100,
      "min": 30,
      "max": 300,
      "step": 5,
      "integer": true,
      "unit": "%"
    }
  ]
}"#
);

#[derive(Deserialize, Clone, Copy)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    wrong_way: bool,
    shortest: bool,
    avoid_highways: bool,
    better_side: bool,
    arrows: bool,
    spacing_m: f32,
    reach_m: f32,
    zoom_foot: u32,
    zoom_vehicle: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            wrong_way: false,
            shortest: false,
            avoid_highways: false,
            better_side: true,
            arrows: true,
            spacing_m: 12.,
            reach_m: 180.,
            zoom_foot: 100,
            zoom_vehicle: 100,
        }
    }
}
impl Settings {
    fn validate(&self) -> Result<(), String> {
        if !(5.0..=50.0).contains(&self.spacing_m)
            || !(30.0..=600.0).contains(&self.reach_m)
            || ![self.zoom_foot, self.zoom_vehicle]
                .iter()
                .all(|v| (30..=300).contains(v))
        {
            return Err("spacing_m must be 5–50, reach_m 30–600, zoom 30–300 percent".to_owned());
        }
        Ok(())
    }
}
static SETTINGS: OnceLock<Settings> = OnceLock::new();
#[derive(Default)]
struct Search {
    best: Option<(f32, Vec3)>,
    generation: u64,
}
impl Search {
    fn plan(&mut self, t: Trial) -> Plan {
        let baseline = t.baseline.length;
        if t.completed == 0 || t.generation != self.generation {
            self.best = None;
            self.generation = t.generation;
        }
        if !baseline.is_finite() || baseline < 150. {
            return Plan::default();
        }
        let length = t.result.length;
        let slack = t.pin.dist_sq_2d(t.baseline.end).sqrt() + 30.;
        if t.completed > 0
            && length > 0.
            && t.pin.dist_sq_2d(t.result.end).sqrt() <= slack
            && (t.result.end.z - t.pin.z).abs() <= (t.baseline.end.z - t.pin.z).abs() + 5.
            && baseline - length >= 60.
            && length <= baseline * 0.9
            && self.best.is_none_or(|(best, _)| length < best)
        {
            self.best = Some((length, t.candidate))
        }
        if let Some((best, point)) = self.best
            && (t.completed >= 8 || best <= baseline * 0.75)
        {
            return Plan {
                accept: true,
                point,
                ..Default::default()
            };
        }
        if t.completed >= 16 {
            return Plan::default();
        }
        let angle = std::f32::consts::FRAC_PI_4
            * [0., 4., 2., 6., 1., 5., 3., 7.][(t.completed % 8) as usize];
        let r = if t.completed < 8 { 14. } else { 28. };
        Plan {
            probe: true,
            point: t.pin + Vec3::new(angle.cos() * r, angle.sin() * r, 0.),
            ..Default::default()
        }
    }
}
extern "system" fn plan(t: Trial) -> Plan {
    static SEARCH: Mutex<Search> = Mutex::new(Search {
        best: None,
        generation: 0,
    });
    if SETTINGS.get().is_some_and(|s| s.better_side) {
        SEARCH.lock().plan(t)
    } else {
        Plan::default()
    }
}
fn layout(points: &[Vec3], player: Vec3, arrows: &mut [Arrow; ARROWS], s: Settings) -> usize {
    if !s.arrows {
        return 0;
    }
    // The line can start behind the car. Project in 3D to distinguish overpasses.
    let mut closest = 40.0_f32.powi(2);
    let mut here = None;
    let mut arc = 0.;
    for pair in points.windows(2) {
        let d = pair[1] - pair[0];
        let len = d.length();
        if !len.is_finite() {
            return 0;
        }
        if len < 0.01 {
            continue;
        }
        let v = player - pair[0];
        let t = ((d.x * v.x + d.y * v.y + d.z * v.z) / d.length_sq()).clamp(0., 1.);
        let error = (v - d.scale(t)).length_sq();
        if error < closest {
            here = Some(arc + t * len);
            closest = error;
        }
        arc += len;
    }
    let Some(here) = here else { return 0 };
    let mut next = here + 8.;
    let mut distance = 0.;
    let mut n = 0;
    for pair in points.windows(2) {
        let delta = pair[1] - pair[0];
        let length = delta.length();
        if !length.is_finite() {
            break;
        }
        if length < 0.01 {
            continue;
        }
        let direction = delta.scale(1. / length);
        while next <= distance + length && next <= here + s.reach_m && n < ARROWS {
            arrows[n] = Arrow {
                at: pair[0] + direction.scale(next - distance),
                direction,
            };
            n += 1;
            next += s.spacing_m;
        }
        distance += length;
        if n == ARROWS || next > here + s.reach_m {
            break;
        }
    }
    n
}
extern "system" fn guidance(line: &RouteLine, out: &mut [Arrow; ARROWS]) -> u32 {
    let Some(settings) = SETTINGS.get() else {
        return 0;
    };
    layout(
        &line.points[..(line.count as usize).min(POINTS)],
        line.player,
        out,
        *settings,
    ) as u32
}
pub fn init(api: &Services, dir: &Path) -> Result<bool, String> {
    let mut s: Settings = config(dir, "gps")?;
    if let Some(hs) = vickimod_sdk::host_settings::wait_for_settings(Duration::from_millis(150)) {
        if let Some(v) = hs.get_bool("wrong_way") {
            s.wrong_way = v;
        }
        if let Some(v) = hs.get_bool("shortest") {
            s.shortest = v;
        }
        if let Some(v) = hs.get_bool("avoid_highways") {
            s.avoid_highways = v;
        }
        if let Some(v) = hs.get_bool("better_side") {
            s.better_side = v;
        }
        if let Some(v) = hs.get_bool("arrows") {
            s.arrows = v;
        }
        if let Some(v) = hs.get_f32("spacing_m") {
            s.spacing_m = v;
        }
        if let Some(v) = hs.get_f32("reach_m") {
            s.reach_m = v;
        }
        if let Some(v) = hs.get_u32("zoom_foot") {
            s.zoom_foot = v;
        }
        if let Some(v) = hs.get_u32("zoom_vehicle") {
            s.zoom_vehicle = v;
        }
    }
    s.validate()?;
    SETTINGS.set(s).map_err(|_| "already initialized")?;
    let rules = RouteRules {
        wrong_way: s.wrong_way,
        shortest: s.shortest,
        avoid_highways: s.avoid_highways,
        zoom_foot: s.zoom_foot,
        zoom_vehicle: s.zoom_vehicle,
    };
    Ok((api.navigation)(Navigation {
        rules,
        plan,
        guidance,
    }))
}
vickimod_sdk::feature_plugin_host!(c"vickimod_gps", init);
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turn_and_duplicate_points() {
        let a = Vec3::new(10., 0., 0.);
        let mut arrows = [Arrow::default(); ARROWS];
        assert_eq!(
            layout(
                &[Vec3::ZERO, a, a, Vec3::new(10., 15., 0.)],
                Vec3::ZERO,
                &mut arrows,
                Settings::default()
            ),
            2
        );
        assert_eq!(arrows[0].at.x, 8.);
        assert_eq!(arrows[1].at.y, 10.);
        assert_eq!(arrows[1].direction.y, 1.);
    }
    #[test]
    fn ahead_of_car_only() {
        let route = [Vec3::ZERO, Vec3::new(100., 0., 0.)];
        let mut arrows = [Arrow::default(); ARROWS];
        assert_eq!(
            layout(
                &route,
                Vec3::new(80., 1., 0.),
                &mut arrows,
                Settings::default()
            ),
            2
        );
        assert_eq!(arrows[0].at.x, 88.);
        assert_eq!(
            layout(
                &route,
                Vec3::new(80., 100., 0.),
                &mut arrows,
                Settings::default()
            ),
            0
        );
    }
    #[test]
    fn better_side_rejects_bad_endpoints_and_small_savings() {
        let mut search = Search::default();
        let mut t = Trial::default();
        t.baseline.length = 1000.;
        assert!(search.plan(t).probe);
        for n in 1..=16 {
            t.completed = n;
            t.result.length = if n < 5 { 950. } else { 600. };
            t.result.end.z = if n < 5 { 0. } else { 40. };
            let p = search.plan(t);
            assert!(!p.accept);
            assert_eq!(p.probe, n < 16);
        }
        t.completed = 1;
        t.result.end.z = 0.;
        t.candidate.x = 14.;
        assert!(search.plan(t).accept);
        t.generation += 1;
        t.completed = 8;
        t.result.length = 990.;
        assert!(!search.plan(t).accept);
    }
    #[test]
    fn invalid_spacing_cannot_loop() {
        assert!(
            Settings {
                spacing_m: 0.,
                ..Default::default()
            }
            .validate()
            .is_err()
        );
    }
}
