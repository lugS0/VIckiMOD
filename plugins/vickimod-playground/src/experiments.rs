//! Session diagnostics and reversible, named previews. No save component.
use super::*;
use vickimod_sdk::{
    loot::{FILLABLE_BAG, WEED},
    loot_spawn::world,
};
const TAB: u32 = 0xec00_0009;
pub(super) fn safe(f: Frame) -> bool {
    !f.interior
        && !f.mission
        && !f.clock_paused
        && f.wanted == 0
        && f.vehicle.is_none()
        && f.velocity.length() <= 1.0
}
#[derive(Default)]
pub(super) struct Tests {
    survey: u64,
    arm: Option<(usize, Instant, u8)>,
    selected: usize,
    active: bool,
    note: Option<&'static str>,
    last_scan: Option<Instant>,
}
impl Tests {
    pub fn clear(&mut self) {
        self.arm = None;
        world::cancel();
    }
    pub fn act(&mut self, a: Action, f: Frame) -> &'static str {
        match a {
            Action::Survey => {
                if self
                    .last_scan
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
                {
                    return "Scan cooling down";
                }
                self.last_scan = Some(Instant::now());
                self.survey += 1;
                "Registry scan queued"
            }
            Action::Bagpreview if self.arm.is_none() => Self::visual(f, FILLABLE_BAG),
            Action::Weedpreview if self.arm.is_none() => Self::visual(f, WEED),
            Action::Billspreview if self.arm.is_none() => Self::visual(f, 0x0e75d177),
            _ => "Unsupported test",
        }
    }
    fn visual(f: Frame, id: u32) -> &'static str {
        if world::request(id, f.ahead(4.)) {
            "Native request queued. Stay back"
        } else {
            "Native preview unavailable"
        }
    }
    pub fn tick(
        &mut self,
        api: &VickiModCoreApiV1,
        frame: Option<Frame>,
        reset: bool,
        busy: bool,
    ) -> bool {
        let i = tab_input(api, TAB);
        let active = tab_active(&i);
        let mut changed = false;
        if reset || busy || frame.is_none_or(|f| f.mission || f.interior || f.vehicle.is_some()) {
            self.arm = None;
        }
        if let Some(f) = frame {
            if !active
                || i.nav_back
                || self
                    .arm
                    .is_some_and(|(_, t, _)| t.elapsed() >= Duration::from_secs(8))
            {
                self.arm = None;
            }
            if active && self.active && !reset {
                if i.nav_up != i.nav_down {
                    self.selected = (self.selected + if i.nav_up { 4 } else { 1 }) % 5;
                    self.arm = None;
                    self.note = None;
                } else if only_confirm(&i) {
                    changed = true;
                    self.note = Some(if self.selected == 4 {
                        self.clear();
                        "Removal requested"
                    } else if !safe(f) || busy || world::active() {
                        "Stand still outside in free roam"
                    } else {
                        match self.selected {
                            0 => self.act(Action::Survey, f),
                            n => {
                                if self
                                    .arm
                                    .take()
                                    .is_some_and(|(s, _, a)| s == n && a == f.actor)
                                {
                                    Self::visual(f, [FILLABLE_BAG, WEED, 0x0e75d177][n - 1])
                                } else {
                                    self.arm = Some((n, Instant::now(), f.actor));
                                    "Enter again within 8 s. Stay back"
                                }
                            }
                        }
                    });
                }
            }
        }
        self.active = active;
        let lines = format!(
            "Scan pickup registry\nBag\nWeed (visual only)\nMarked bills (visual only)\nRemove preview\nStatus    {}",
            world::status()
        );
        publish_tab(
            api,
            TAB,
            "Native previews",
            self.note
                .unwrap_or("Enter twice to spawn. Stay back during cleanup."),
            &lines,
            self.selected,
        );
        changed
    }
    pub fn evidence(&self, busy: bool, merchants: Value, automation: bool) -> Value {
        json!({"busy":busy||self.arm.is_some(),"survey":self.survey,"automation":automation,
            "merchants":merchants,"visual":{"resolution":world::resolution().map(|r| {let mut v=json!(r);v["model"]=json!(format!("{:016X}",r.model));v}),"status":world::status(),"armed":self.arm.is_some(),"active":world::active()}})
    }
}
