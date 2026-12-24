//! Native object lab. Save the authored placement only. Re-activation is
//! explicit and never replays an opening or transfers an item by itself.
use super::*;
use native_provider::Fixture;
use vickimod_sdk::{native_objects as obj, world::Interaction};

#[derive(Clone, Copy, Serialize, serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    custom: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asset: Option<Fixture>,
    point: Vec3,
    heading: f32,
    opened: bool,
}
impl Placement {
    fn model(self) -> u64 {
        if let Some(asset) = self.asset {
            asset.model()
        } else if self.custom {
            obj::custom()
        } else {
            obj::STOCK
        }
    }
    pub(super) fn valid(self) -> bool {
        (self.asset.is_none() || self.custom)
            && obj::Request {
                op: obj::CREATE,
                model: self.model(),
                point: self.point,
                heading: self.heading,
                freeze: 1,
                serial: 0,
            }
            .valid()
    }
}
fn rollback(slot: &mut Option<Placement>, reserved: Placement) {
    if *slot == Some(reserved) {
        *slot = Some(Placement {
            opened: false,
            ..reserved
        });
    }
}
fn saved() -> Option<Placement> {
    sites::with_object(|p| *p).flatten()
}
#[derive(Default)]
pub(super) struct Scene {
    station: Option<Station>,
    serial: u64,
    inspections: u32,
    opened: bool,
    kept: bool,
}
fn legacy_status(s: obj::Snapshot) -> u32 {
    if matches!(s.model, 0 | obj::STOCK) || s.model == obj::custom() {
        s.stream
    } else {
        vickimod_sdk::native_assets::status(obj::custom())
    }
}
fn read() -> obj::Snapshot {
    obj::resolve().map(|api| (api.read)()).unwrap_or_default()
}
impl Scene {
    pub(super) fn target(&self) -> Option<Vec3> {
        let s = read();
        (s.live() && s.serial == self.serial).then_some(s.position)
    }
    pub(super) fn evidence(&self) -> serde_json::Value {
        let s = read();
        serde_json::json!({"stage":obj::phase(s.stage),"serial":s.serial,"verified":s.live(),
 "position":s.position,"heading":s.heading,"changes":s.changes,"samples":s.samples,
 "frozen":s.frozen==1,"reason":s.reason,"stream":s.stream,"saved":saved(),
 "assets":Fixture::evidence(),"model_key":format!("{:016x}",s.model),
 "asset":Fixture::find(s.model),"legacy_stream":legacy_status(s),
 "model":if s.model==obj::STOCK{"stock"}else if s.model==obj::custom()||Fixture::find(s.model).is_some(){"custom"}else{""},
 "inspections":self.inspections,"opened":self.opened,"kept":self.kept})
    }
    fn clear(&mut self, api: &VickiModCoreApiV1) {
        if let Some(old) = self.station.take() {
            old.clear(api)
        }
    }
}
impl Play {
    pub(super) fn object_tick(
        &mut self,
        current: Option<Frame>,
        invalid: bool,
        switched: bool,
    ) -> bool {
        let s = read();
        if switched {
            self.objects.kept = false;
        }
        let enabled = !invalid
            && !self.menus_open
            && !self.busy()
            && !self.sites.physical_active()
            && self.station.is_none();
        let Some(f) = current.filter(|f| {
            enabled
                && experiments::safe(*f)
                && s.live()
                && s.serial == self.objects.serial
                && s.frozen == 1
                && !self.objects.opened
                && s.position.distance(f.position) < 4.8
        }) else {
            self.objects.clear(self.api);
            return false;
        };
        if self
            .objects
            .station
            .as_ref()
            .is_none_or(|v| v.position.distance(s.position) > 0.1)
        {
            self.objects.clear(self.api);
            self.objects.station = Station::new(0xec00_0019, 1, s.position)
                .and_then(|st| st.styled(1, 10, 1.15, 4.8, Duration::from_secs(60)));
        }
        let (act, label) = if self.objects.inspections == 0 {
            (Action::Inspectobject, "Inspect supply crate")
        } else {
            (Action::Openobject, "Open supply crate")
        };
        if self.objects.station.as_ref().is_some_and(|st| {
            st.interact_with(self.api, f.position, true, Interaction::Loot, label)
        }) {
            self.status = self.object_action(act, f);
            return true;
        }
        false
    }
    pub(super) fn object_action(&mut self, act: Action, f: Frame) -> &'static str {
        use Action::*;
        let Some(api) = obj::resolve() else {
            return "Object API unavailable";
        };
        let s = (api.read)();
        let idle = matches!(s.stage, obj::READY | obj::REMOVED | obj::REFUSED);
        if matches!(act, Forgetobject)
            && idle
            && sites::with_object(Option::take).flatten().is_some()
        {
            self.objects.kept = false;
            return "Placement forgotten";
        }
        if matches!(
            act,
            Spawnobject | Spawncustom | Spawncase | Spawnsupply | Restoreobject
        ) && idle
        {
            let restore = matches!(act, Restoreobject);
            let p = if restore {
                let Some(p) = saved() else {
                    return "No saved placement";
                };
                p
            } else {
                Placement {
                    custom: !matches!(act, Spawnobject),
                    asset: match act {
                        Spawncase => Some(Fixture::Case),
                        Spawnsupply => Some(Fixture::Supply),
                        _ => None,
                    },
                    point: f.ahead(3.75),
                    heading: f.heading.rem_euclid(360.),
                    opened: false,
                }
            };
            if !p.valid()
                || !(4.0..=64.).contains(&p.point.dist_sq_2d(f.position))
                || (p.point.z - f.position.z).abs() > 2.
            {
                return "Stand 2 to 8 m from the placement";
            }
            if p.custom
                && !p.asset.map_or_else(
                    || legacy_status(s) == vickimod_sdk::native_assets::LOADED,
                    |_| Fixture::ready(),
                )
            {
                return "Custom archetype not loaded";
            }
            let serial = api.spawn(p.model(), p.point, p.heading, true);
            if serial == 0 {
                return "Object spawn refused";
            }
            self.objects.clear(self.api);
            self.objects = objects::Scene {
                serial,
                opened: p.opened,
                kept: restore,
                ..Default::default()
            };
            return "Object queued";
        }
        if !s.live() || s.serial != self.objects.serial {
            return "No verified crate";
        }
        if matches!(act, Removeobject) && api.remove(s) {
            return "Object removal queued";
        }
        if s.position.distance(f.position) > 4.8 {
            return "Move closer to the crate";
        }
        match act {
            Moveobject | Thawobject | Freezeobject if !self.objects.kept => {
                let mut p = s.position;
                let mut h = s.heading;
                if matches!(act, Moveobject) {
                    let (sin, cos) = f.heading.to_radians().sin_cos();
                    p.x += 0.8 * cos;
                    p.y += 0.8 * sin;
                    h = (h + 45.).rem_euclid(360.);
                }
                if api.transform(s, p, h, !matches!(act, Thawobject)) {
                    "Object update queued"
                } else {
                    "Object update refused"
                }
            }
            Keepobject if s.frozen == 1 && sites::enabled() && !self.objects.kept => {
                let p = Placement {
                    custom: s.model != obj::STOCK,
                    asset: Fixture::find(s.model),
                    point: s.position,
                    heading: s.heading,
                    opened: self.objects.opened,
                };
                if p.valid()
                    && sites::with_object(|slot| {
                        if slot.is_some() {
                            return false;
                        }
                        *slot = Some(p);
                        true
                    }) == Some(true)
                {
                    self.objects.kept = true;
                    "Placement retained"
                } else {
                    "Placement unavailable"
                }
            }
            Inspectobject if s.frozen == 1 => {
                self.objects.inspections = self.objects.inspections.saturating_add(1);
                "Crate inspected"
            }
            Openobject if self.objects.inspections > 0 && s.frozen == 1 && !self.objects.opened => {
                let delta = Vec3::new(s.position.x - f.position.x, s.position.y - f.position.y, 0.);
                let facing = (-delta.x).atan2(delta.y).to_degrees();
                let aimed = Frame {
                    heading: facing,
                    ..f
                };
                if !(3.4..=4.8).contains(&delta.x.hypot(delta.y)) {
                    return "Stand 3.4 to 4.8 m from the crate";
                }
                // Reserve before calling Core. A nonzero serial consumes the drop
                // even if its outcome later becomes uncertain.
                let reservation = if self.objects.kept {
                    let Some(reserved) = sites::with_object(|slot| {
                        let p = slot.as_mut()?;
                        if p.opened || p.model() != s.model || p.point.distance(s.position) > 0.65 {
                            return None;
                        }
                        p.opened = true;
                        Some(*p)
                    })
                    .flatten() else {
                        return "Placement changed";
                    };
                    Some(reserved)
                } else {
                    None
                };
                let mut submitted = false;
                let result =
                    self.sites
                        .submit_physical(self.api, aimed, Action::Spawnbag, &mut submitted);
                self.objects.opened = submitted;
                if !submitted && let Some(reserved) = reservation {
                    sites::with_object(|slot| rollback(slot, reserved));
                }
                result
            }
            _ => "Object operation unavailable",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_roundtrip_never_restores_an_entity() {
        let p = Placement {
            point: Vec3::new(12., 8., 2.),
            heading: 32.,
            opened: true,
            custom: true,
            asset: None,
        };
        let mut same = Some(p);
        rollback(&mut same, p);
        assert!(!same.unwrap().opened);
        let mut other = Some(Placement { heading: 12., ..p });
        rollback(&mut other, p);
        assert!(other.unwrap().opened);
        let mut value = serde_json::to_value(p).unwrap();
        let copy: Placement = serde_json::from_value(value.clone()).unwrap();
        assert!(copy.valid() && copy.opened && copy.model() == obj::custom());
        assert!(
            !Placement {
                heading: 360.,
                ..copy
            }
            .valid()
        );
        value["asset"] = "vickimod_playground_kit".into();
        let supply: Placement = serde_json::from_value(value.clone()).unwrap();
        assert!(supply.valid() && supply.model() == Fixture::Supply.model());
        assert!(
            !Placement {
                custom: false,
                ..supply
            }
            .valid()
        );
        value["asset"] = "missing".into();
        assert!(serde_json::from_value::<Placement>(value.clone()).is_err());
        value["asset"] = serde_json::Value::Null;
        value["serial"] = 1.into();
        assert!(serde_json::from_value::<Placement>(value).is_err());
    }
}
