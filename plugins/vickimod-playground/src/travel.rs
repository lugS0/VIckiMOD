//! Managed validation only. Map writes require native readback. Movement
//! requires a settled player frame and never retries on ambiguous results.
use super::*;
use bridge::Request;

#[derive(Clone, Copy, Debug, serde::Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Destination {
    PhysicalSite,
    LootPlan,
    Interaction,
    CurbPermit,
    GaragePermit,
    DemoVehicle,
}

impl Request {
    pub(crate) fn valid_arguments(&self) -> bool {
        let none = self.x.is_none() && self.y.is_none() && self.z.is_none();
        if matches!(
            self.action,
            Action::Inspectplacement | Action::Openplacement
        ) {
            return none
                && self.actor.is_none()
                && self.placement.is_none()
                && self.site.is_none()
                && self
                    .name
                    .as_deref()
                    .is_some_and(vickimod_sdk::loot_spawn::content::key);
        }
        if self.name.is_some()
            || (self.placement.is_some()
                && matches!(
                    self.action,
                    Action::Loadplacements | Action::Clearplacements
                ))
        {
            return false;
        }
        let actor = matches!(self.actor, Some(0 | 1));
        match self.action {
            Action::ToSite => actor && none && self.site.is_some(),
            Action::Return | Action::ToWaypoint => actor && none && self.site.is_none(),
            Action::SetWaypoint | Action::ToCoordinates => {
                actor
                    && self.site.is_none()
                    && self.x.is_some_and(|x| x.abs() <= 15000.)
                    && self.y.is_some_and(|y| y.abs() <= 15000.)
                    && self.z.is_some_and(|z| (-200.0..=2000.).contains(&z))
            }
            _ => self.actor.is_none() && none && self.site.is_none(),
        }
    }

    fn point(&self) -> Option<Vec3> {
        Some(Vec3::new(self.x? as f32, self.y? as f32, self.z? as f32))
    }
}

fn valid(p: Vec3) -> bool {
    p != Vec3::ZERO && p.x.abs() <= 15000. && p.y.abs() <= 15000. && (-200.0..=2000.).contains(&p.z)
}

fn landing(player: Vec3, site: Vec3, vehicle: bool) -> Option<Vec3> {
    // Stay on the approach side, within both the 2-6 m spawn and 1-2.5 m inspection ranges.
    let delta = player - site;
    let d = delta.x.hypot(delta.y);
    if !valid(site) || d < 0.1 {
        return None;
    }
    // A 2.25 m rear approach landed on the trunk of the validation car.
    // Stay outside the body, within the 4.5 m entry range.
    let distance = if vehicle { 3.5 } else { 2.25 };
    Some(site + Vec3::new(delta.x, delta.y, 0.).scale(distance / d))
}

const POLL: u32 = 0;
const READ: u32 = 1;
const WRITE: u32 = 2;
const MOVE: u32 = 3;

#[cfg(windows)]
fn native(op: u32, id: u64, point: &mut Vec3) -> u32 {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Core remains resident during the callback. The v1 service
    // copies one repr(C) vector synchronously and retains no caller pointer.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return 0;
        }
        let Some(sym) = GetProcAddress(
            module,
            c"vickimod_core_playground_waypoint_v1".as_ptr().cast(),
        ) else {
            return 0;
        };
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(u32, u64, *mut Vec3) -> u32,
        >(sym)(op, id, point)
    }
}

#[cfg(not(windows))]
fn native(_: u32, _: u64, _: &mut Vec3) -> u32 {
    0
}

struct Pending {
    action: Action,
    ticket: u64,
    actor: u8,
    origin: Vec3,
    target: Vec3,
    op: u32,
    start: Instant,
    dispatched: bool,
    settled: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Travel {
    pending: Option<Pending>,
    previous: Option<Vec3>,
    receipt: Value,
    last: Option<Instant>,
}

impl Play {
    pub(super) fn request_travel(&mut self, r: &Request, f: Frame) -> &'static str {
        if !self.automation {
            return "Playground automation disabled";
        }
        if self.busy()
            || self.sites.physical_active()
            || !experiments::safe(f)
            || !valid(f.position)
            || r.actor != Some(f.actor)
            || self.observer.as_ref().and_then(|s| s.read()).is_none()
        {
            return "Wait for idle outdoor free roam with the same actor";
        }
        let site = match r.site {
            Some(Destination::DemoVehicle) => self.demo.target(),
            _ => r.site.and_then(|s| self.sites.destination(s, f)),
        };
        self.travel.begin(r, f, site, self.seq, native)
    }
}

impl Travel {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn evidence(&self) -> Value {
        if self.receipt.is_null() {
            json!({"status":"idle"})
        } else {
            self.receipt.clone()
        }
    }
    fn begin(
        &mut self,
        r: &Request,
        f: Frame,
        site: Option<Vec3>,
        seq: u64,
        service: impl Fn(u32, u64, &mut Vec3) -> u32,
    ) -> &'static str {
        if self.busy()
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return "Travel cooling down";
        }
        let (op, point) = match r.action {
            Action::ToSite => (
                MOVE,
                site.and_then(|p| {
                    landing(
                        f.position,
                        p,
                        matches!(r.site, Some(Destination::DemoVehicle)),
                    )
                }),
            ),
            Action::Return => (MOVE, self.previous),
            Action::ToCoordinates => (MOVE, r.point()),
            Action::ToWaypoint => (READ, Some(Vec3::ZERO)),
            Action::SetWaypoint => (WRITE, r.point()),
            _ => return "Unknown travel request",
        };
        let Some(mut target) = point.filter(|p| op == READ || valid(*p)) else {
            return "No valid destination for this actor and world";
        };
        if op == MOVE && f.position.distance(target) < 1. {
            return "Already at destination";
        }
        let ticket = seq * 2;
        if service(op, ticket, &mut target) != 1 {
            return "Core refused travel request";
        }
        let start = Instant::now();
        self.last = Some(start);
        self.receipt = json!({"id":r.id,"action":r.action,"status":"pending","actor":f.actor,
            "origin":f.position,"target":(op!=READ).then_some(target),"site":r.site,"site_position":site});
        self.pending = Some(Pending {
            action: r.action,
            ticket,
            actor: f.actor,
            origin: f.position,
            target,
            op,
            start,
            dispatched: false,
            settled: None,
        });
        "Travel queued"
    }

    pub(super) fn tick(
        &mut self,
        current: Option<Frame>,
        invalid: bool,
        menus: bool,
        now: Instant,
    ) -> bool {
        self.advance(current, invalid, menus, now, native)
    }

    fn advance(
        &mut self,
        current: Option<Frame>,
        invalid: bool,
        menus: bool,
        now: Instant,
        service: impl Fn(u32, u64, &mut Vec3) -> u32,
    ) -> bool {
        if invalid || current.is_none_or(|f| f.mission) {
            self.previous = None;
            self.pending = None;
            self.receipt = Value::Null;
            return false;
        }
        let Some(p) = &mut self.pending else {
            return false;
        };
        let Some(f) = current else { return false };
        let mut observed = None;
        let outcome = if f.actor != p.actor
            || f.vehicle.is_some()
            || f.interior
            || f.wanted != 0
            || f.clock_paused
            || menus
        {
            "Context changed"
        } else if now.saturating_duration_since(p.start) >= Duration::from_secs(4) {
            "Confirmation timed out"
        } else if p.op == MOVE && !p.dispatched {
            match service(POLL, p.ticket, &mut Vec3::default()) {
                1 => return false,
                5 => {
                    p.dispatched = true;
                    return false;
                }
                _ => "Move expired or refused by Core",
            }
        } else if p.op == MOVE {
            if f.position.dist_sq_2d(p.target) > 0.64
                || (f.position.z - p.target.z).abs() > 1.75
                || !experiments::safe(f)
                || f.position.distance(p.origin) < 0.75
            {
                p.settled = None;
                return false;
            }
            if now.saturating_duration_since(*p.settled.get_or_insert(now))
                < Duration::from_millis(350)
            {
                return false;
            }
            self.previous = (!matches!(p.action, Action::Return)).then_some(p.origin);
            observed = Some(f.position);
            "Position settled"
        } else {
            let mut pin = Vec3::ZERO;
            match service(POLL, p.ticket, &mut pin) {
                1 => return false,
                3 => "No active waypoint",
                2 if valid(pin) && p.op == WRITE && pin.dist_sq_2d(p.target) <= 4. => {
                    observed = Some(pin);
                    "Waypoint read back"
                }
                2 if valid(pin) && p.op == READ => {
                    self.receipt["waypoint"] = json!(pin);
                    if !experiments::safe(f) || f.position.distance(p.origin) > 0.5 {
                        "Player moved before waypoint resolved"
                    } else if f.position.distance(pin) < 1. {
                        "Already at waypoint"
                    } else if service(MOVE, p.ticket + 1, &mut pin) == 1 {
                        p.ticket += 1;
                        p.target = pin;
                        p.op = MOVE;
                        self.receipt["target"] = json!(pin);
                        return true;
                    } else {
                        "Core refused waypoint move"
                    }
                }
                _ => "Waypoint unavailable or mismatched",
            }
        };
        self.receipt["status"] = json!(if observed.is_some() {
            "confirmed"
        } else {
            "failed"
        });
        self.receipt["observed"] = json!(observed);
        self.receipt["position"] = json!(f.position);
        self.receipt["reason"] = json!(outcome);
        self.receipt["previous"] = json!(self.previous);
        self.pending = None;
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn command(action: &str, extra: Value) -> Request {
        let mut v = json!({"seq":8,"session":"s","utc_ms":1000,"id":"f".repeat(32),"action":action,"actor":1});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }
    fn player(x: f32) -> Frame {
        Frame {
            actor: 1,
            position: Vec3::new(x, 2., 3.),
            velocity: Vec3::ZERO,
            heading: 0.,
            interior: false,
            wanted: 0,
            mission: false,
            clock_paused: false,
            time: [0; 3],
            vehicle: None,
        }
    }
    fn queued(_: u32, _: u64, _: &mut Vec3) -> u32 {
        1
    }
    fn settle(t: &mut Travel, x: f32) {
        let now = Instant::now();
        let f = Some(player(x));
        t.advance(f, false, false, now, |op, _, _| {
            assert_eq!(op, POLL);
            5
        });
        t.advance(f, false, false, now, queued);
        assert_eq!(t.evidence()["status"], "pending");
        assert!(t.advance(f, false, false, now + Duration::from_millis(400), queued));
        assert_eq!(t.evidence()["status"], "confirmed");
    }

    #[test]
    fn tools_accept_only_their_own_bounded_payloads() {
        for name in ["set_waypoint", "teleport_to_coordinates"] {
            assert!(command(name, json!({"x":15000,"y":-15000,"z":2000})).valid_arguments());
            for bad in [
                json!({"x":1,"y":1}),
                json!({"x":15000.00001,"y":1,"z":1}),
                json!({"x":1,"y":1,"z":-201}),
                json!({"x":1,"y":1,"z":1,"site":"interaction"}),
            ] {
                assert!(!command(name, bad).valid_arguments());
            }
        }
        assert!(command("teleport_to_site", json!({"site":"garage_permit"})).valid_arguments());
        for name in [
            "teleport_to_site",
            "ping",
            "teleport_to_waypoint",
            "return_to_previous_position",
        ] {
            assert!(!command(name, json!({"x":1})).valid_arguments());
            assert!(!command(name, json!({"actor":2})).valid_arguments());
        }
        assert!(!valid(Vec3::new(f32::NAN, 2., 0.)));
        assert!(!valid(Vec3::ZERO));
    }
    #[test]
    fn vehicle_approach_clears_the_rear_of_the_test_car() {
        let site = player(60.).position;
        let target = landing(player(1.).position, site, true).unwrap();
        assert!((target.distance(site) - 3.5).abs() < 0.01);
    }
    #[test]
    fn site_move_stays_in_spawn_annulus_and_return_is_consumed_only_after_landing() {
        let mut t = Travel::default();
        let r = command("teleport_to_site", json!({"site":"physical_site"}));
        assert_ne!(t.begin(&r, player(1.), None, 8, queued), "Travel queued");
        let site = player(60.).position;
        t.begin(&r, player(1.), Some(site), 8, |op, _, p| {
            assert_eq!(op, MOVE);
            assert!((p.distance(site) - 2.25).abs() < 0.01);
            1
        });
        assert!(!t.advance(Some(player(57.75)), false, false, Instant::now(), queued));
        assert!(t.previous.is_none());
        settle(&mut t, 57.75);
        assert_eq!(t.previous, Some(player(1.).position));
        let back = command("return_to_previous_position", json!({}));
        assert_eq!(
            t.begin(&back, player(57.75), None, 11, queued),
            "Travel cooling down"
        );
        t.last = None;
        t.begin(&back, player(57.75), None, 11, queued);
        settle(&mut t, 1.);
        assert!(t.previous.is_none());
    }
    #[test]
    fn waypoint_requires_native_pin_and_then_independent_dispatch_and_arrival() {
        for code in [2, 3, 4] {
            let mut t = Travel::default();
            t.begin(
                &command("teleport_to_waypoint", json!({})),
                player(1.),
                None,
                8,
                queued,
            );
            t.advance(
                Some(player(1.)),
                false,
                false,
                Instant::now(),
                |op, id, p| {
                    if op == POLL {
                        assert_eq!(id, 16);
                        *p = player(20.).position;
                        code
                    } else {
                        assert_eq!((op, id, *p), (MOVE, 17, player(20.).position));
                        1
                    }
                },
            );
            if code == 2 {
                settle(&mut t, 20.)
            } else {
                assert_eq!(t.evidence()["status"], "failed");
                assert!(t.previous.is_none())
            }
        }
    }
    #[test]
    fn pin_requires_matching_readback_and_preserves_return() {
        for x in [10., 20.] {
            let mut t = Travel {
                previous: Some(player(7.).position),
                ..Default::default()
            };
            t.begin(
                &command("set_waypoint", json!({"x":10,"y":2,"z":3})),
                player(1.),
                None,
                8,
                queued,
            );
            t.advance(
                Some(player(1.)),
                false,
                false,
                Instant::now(),
                |op, _, p| {
                    assert_eq!(op, POLL);
                    *p = player(x).position;
                    2
                },
            );
            assert_eq!(
                t.evidence()["status"],
                if x == 10. { "confirmed" } else { "failed" }
            );
            assert_eq!(t.previous, Some(player(7.).position));
        }
    }
    #[test]
    fn failed_dispatch_or_timeout_never_confirm_and_reload_clears_return() {
        for secs in [0, 5] {
            let mut t = Travel {
                previous: Some(player(7.).position),
                ..Default::default()
            };
            t.begin(
                &command("teleport_to_coordinates", json!({"x":10,"y":2,"z":3})),
                player(1.),
                None,
                8,
                queued,
            );
            t.advance(
                Some(player(10.)),
                false,
                false,
                Instant::now() + Duration::from_secs(secs),
                |_, _, _| 4,
            );
            assert_eq!(t.evidence()["status"], "failed");
            assert_eq!(t.previous, Some(player(7.).position));
            t.tick(Some(player(1.)), true, false, Instant::now());
            assert!(t.previous.is_none());
            assert!(!t.busy());
        }
    }
}
