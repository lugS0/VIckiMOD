//! Separate manual and validation-runner reviews of the same bounded Core service.
use super::{
    Duration, Frame, Instant, Station, Value, VickiModCoreApiV1, json, only_confirm, publish_tab,
    tab_active, tab_input,
};
use vickimod_sdk::loot::inventory::{Change, Slot};
use vickimod_sdk::loot_spawn::trial::*;
const CHANNEL: u32 = LOOT_TRIAL_CHANNEL;
#[derive(Clone, Copy)]
struct Direct {
    item: u32,
    actor: u32,
    delta: i64,
    sequence: u64,
    reviewed: bool,
}
impl Direct {
    fn matches(self, t: Trial) -> bool {
        (self.sequence, self.actor, self.item) == (t.sequence, t.actor, t.item)
            && matches!(t.status, CHECKING | ARMED)
    }
    fn review(&mut self, t: Trial, enter: bool) -> bool {
        if !self.matches(t) || t.status != ARMED {
            return false;
        }
        if !enter {
            self.reviewed = true;
        }
        enter && self.reviewed
    }
}
struct Offer {
    point: Station,
    actor: u32,
    item: u32,
    at: Instant,
    opened: bool,
    in_range: bool,
    distance: f32,
    map: String,
}
fn unit_change(d: BagView, actor: u32, remove: bool, prior: Option<BagView>) -> Option<Change> {
    if d.trial.actor != actor {
        return None;
    }
    let delta = if remove { -1 } else { 1 };
    for (item, _) in ITEMS {
        for slot in Slot::ALL {
            let Some(change) = d.select(slot, item, delta) else {
                continue;
            };
            if remove
                && let Some(add) = prior
                && (add.trial.status != CONFIRMED
                    || add.trial.actor != actor
                    || add.trial.item != item
                    || add.delta != 1
                    || add.containers != d.containers
                    || add.observed != change.before
                    || add.routed != change.slot)
            {
                continue;
            }
            return Some(change);
        }
    }
    None
}
#[derive(Default)]
pub(super) struct Collection {
    automated: Option<Change>,
    selected: usize,
    destination: usize,
    choosing: bool,
    inventory: Option<BagView>,
    receipts: [Option<BagView>; 2],
    preset: usize,
    pending: Option<Direct>,
    previous_area: Option<vickimod_sdk::native_map::MapArea>,
    enter_count: u32,
    last: Trial,
    offer: Option<Offer>,
    active: bool,
    note: Option<&'static str>,
}

fn slot_name(slot: u32) -> &'static str {
    match POSITIONS.iter().position(|s| *s == slot) {
        Some(0) => "A",
        Some(1) => "B",
        _ => "Auto",
    }
}
pub(super) fn reason(code: u32) -> Option<&'static str> {
    Some(match code {
        NO_EQUIPMENT => "Equip a bag in free roam",
        INCOMPLETE => "Equipment slots or inventory identities incomplete",
        WORLD_CHANGED => "Wait for a fresh free-roam inventory",
        MISSING_SLOT => "Selected bag absent. Choose Auto or equip it",
        LEAVE_ONE => "Check quantity. Removal must leave one unit",
        USED => "Already submitted this direction this session",
        BAD_PLAN => "Game refused a single exact bag allocation",
        SPLIT => "Game split the change. Try a smaller amount",
        UNKNOWN_OWNER => "Game route did not match an equipped bag",
        OTHER_SLOT => "Game chose another bag. Check target row",
        STACK_CHANGED => "Planned stack ID differs from equipped stack",
        PLAN_CHANGED => "Route changed on review. Nothing sent",
        CANCELLED => "Review cancelled or inventory changed",
        _ => return None,
    })
}
fn quantity(q: i64) -> String {
    if q < 0 { "-".into() } else { q.to_string() }
}
fn label(status: u32) -> &'static str {
    match status {
        NEED_BAG => "Equip a bag on foot in free roam",
        READY => "Up / Down item, Left / Right mode, Enter preview",
        CHECKING => "Checking bag destination",
        ARMED => "Close F11 and use the loot control at the marker",
        PENDING => "Waiting for inventory report",
        CONFIRMED => "Item confirmed. Check your bag",
        NO_ROUTE => "No room or route. Try a bag filled by looting",
        REFUSED => "Request declined. Check bag and player",
        UNCERTAIN => "Uncertain result. Stop the loot test",
        _ => "Waiting for the inventory service",
    }
}
fn eligible(f: Frame) -> bool {
    !f.mission && !f.clock_paused && !f.interior && f.vehicle.is_none()
}
fn preview(frame: Option<Frame>, status: u32, item: u32) -> Result<Offer, &'static str> {
    let f = frame.ok_or("Blocked. Wait for the player to load")?;
    if !eligible(f) {
        return Err("Blocked. Stand outdoors on foot in free roam");
    }
    match status {
        NEED_BAG => return Err("Blocked. Equip a bag and wait for inventory"),
        READY | REFUSED | NO_ROUTE | CONFIRMED => {}
        OFF => return Err("Blocked. Pickup service unavailable"),
        _ => return Err(label(status)),
    }
    let point = Station::new(CHANNEL, 1, f.ahead(3.5)).ok_or("Blocked. Invalid marker position")?;
    let actor = f.actor.into();
    if !arm(item, actor) {
        return Err("Blocked. Bag or player changed. Check the bag");
    }
    Ok(Offer {
        point,
        item,
        actor,
        at: Instant::now(),
        opened: false,
        in_range: false,
        distance: 3.5,
        map: String::new(),
    })
}
impl Collection {
    pub(super) fn active_pickup(&self) -> bool {
        self.offer.is_some()
            || self.pending.is_some()
            || matches!(self.last.status, CHECKING | ARMED | PENDING)
    }
    pub(super) fn reset(&mut self, api: &VickiModCoreApiV1) {
        self.automated = None;
        if self.pending.take().is_some() {
            cancel();
        }
        if let Some(offer) = self.offer.take() {
            offer.point.clear(api);
            cancel();
        }
        self.note = None;
        self.choosing = false;
        self.destination = 0;
        self.active = false;
    }
    fn delta(&self) -> Option<i64> {
        PRESETS
            .get(self.preset)
            .copied()
            .filter(|_| direct().is_some())
    }
    fn requested(&self) -> u32 {
        if self.inventory.is_some() && self.preset < PRESETS.len() {
            [0, POSITIONS[0], POSITIONS[1]][self.destination]
        } else {
            0
        }
    }
    fn navigate(&mut self, down: bool) {
        let n = ITEMS.len() + usize::from(self.inventory.is_some());
        let row = if self.choosing {
            ITEMS.len()
        } else {
            self.selected
        };
        let next = (row + if down { 1 } else { n - 1 }) % n;
        self.choosing = next == ITEMS.len();
        if !self.choosing {
            self.selected = next;
        }
    }
    fn adjust(&mut self, right: bool) {
        let (i, n) = if self.choosing {
            (&mut self.destination, 3)
        } else {
            (&mut self.preset, PRESETS.len() + 1)
        };
        *i = (*i + if right { 1 } else { n - 1 }) % n;
    }
    fn state(&self) -> &'static str {
        if matches!(self.last.status, NEED_BAG | NO_ROUTE | REFUSED)
            && let Some(msg) = self.inventory.and_then(|d| reason(d.reason))
        {
            return msg;
        }
        if self.last.status == ARMED && self.automated.is_some() {
            "Checking test allocation"
        } else if self.last.status == ARMED && self.pending.is_some() {
            "Check projected quantity. Enter again to confirm"
        } else {
            label(self.last.status)
        }
    }
    fn start(&mut self, f: Option<Frame>, trial: Trial) -> &'static str {
        if self.choosing {
            return "Select an item row to preview";
        }
        let item = ITEMS[self.selected].0;
        if let Some(delta) = self.delta() {
            let Some(frame) = f.filter(|x| eligible(*x)) else {
                return "Stand outdoors on foot in free roam";
            };
            if !matches!(trial.status, READY | REFUSED | NO_ROUTE | CONFIRMED) {
                return self.state();
            }
            let actor = u32::from(frame.actor);
            let Some(api) = direct() else {
                return "Direct service unavailable";
            };
            let sequence = if let Some(b) = bags() {
                let seq = (b.arm)(item, actor, delta, self.requested());
                if seq == 0
                    && let Some(msg) = reason((b.inspect)().reason)
                {
                    return msg;
                }
                seq
            } else {
                (api.arm)(item, actor, delta)
            };
            if sequence == 0 {
                return if delta < 0 {
                    "Check bag, leave one unit, remove only once"
                } else {
                    "Check bag and actor. One add per session"
                };
            }
            self.pending = Some(Direct {
                item,
                actor,
                delta,
                sequence,
                reviewed: false,
            });
            return "Checking bag destination";
        }
        match preview(f, trial.status, item) {
            Ok(mut offer) => {
                let p = &offer.point;
                let area = self
                    .previous_area
                    .map_or_else(|| p.area.show(), |prev| prev.replace(&p.area));
                if matches!(
                    area,
                    vickimod_sdk::native_map::AreaStatus::Queued
                        | vickimod_sdk::native_map::AreaStatus::Created
                ) {
                    self.previous_area = Some(p.area);
                }
                offer.map = format!("{area:?}");
                self.offer = Some(offer);
                "Checking bag destination"
            }
            Err(reason) => reason,
        }
    }
    pub(super) fn automate(&mut self, f: Frame, remove: bool) -> &'static str {
        let (Some(service), Some(_)) = (bags(), direct()) else {
            return "Inventory service unavailable";
        };
        let d = (service.inspect)();
        let Some(unit) = unit_change(d, f.actor.into(), remove, self.receipts[0]) else {
            return "Need a matching equipped stack and unused direction";
        };
        let sequence = (service.arm)(unit.item, unit.actor, unit.delta, unit.slot);
        if sequence == 0 {
            return "Inventory request declined";
        }
        self.pending = Some(Direct {
            item: unit.item,
            actor: unit.actor,
            delta: unit.delta,
            sequence,
            reviewed: false,
        });
        self.automated = Some(unit);
        "Inventory trial queued"
    }
    pub(super) fn tick(&mut self, api: &VickiModCoreApiV1, f: Option<Frame>) -> bool {
        let snapshot = bags().map(|b| (b.inspect)());
        let trial = snapshot.map_or_else(read, |d| d.trial);
        let inventory_changed = self.inventory != snapshot;
        self.inventory = snapshot;
        if let Some(d) = snapshot
            && matches!(trial.status, CONFIRMED | UNCERTAIN)
            && trial.transaction != 0
        {
            let receipt = &mut self.receipts[usize::from(d.delta < 0)];
            if receipt.is_none() {
                *receipt = Some(d);
            }
        }
        let input = tab_input(api, CHANNEL);
        let active = tab_active(&input);
        let entered = active && only_confirm(&input);
        if entered {
            self.enter_count = self.enter_count.saturating_add(1);
        }
        let mut changed = self.last != trial;
        if changed {
            self.note = None;
        }
        self.last = trial;
        changed |= entered || inventory_changed;
        let nav =
            input.nav_left || input.nav_right || input.nav_up || input.nav_down || input.nav_back;
        if let Some(mut d) = self.pending.take() {
            let automated = self.automated.take();
            let valid = if let Some(unit) = automated {
                !input.inspector_open
                    && !input.f10_menu_open
                    && f.is_some_and(super::experiments::safe)
                    && (trial.status == CHECKING
                        || snapshot.is_some_and(|s| unit.matches_preview(&s, d.sequence)))
            } else {
                active && !nav
            };
            if !valid
                || !d.matches(trial)
                || !f.is_some_and(|frame| eligible(frame) && u32::from(frame.actor) == d.actor)
            {
                if d.matches(trial) {
                    cancel();
                    self.note = Some("Preview cancelled");
                }
                changed = true;
            } else if d.review(
                trial,
                if automated.is_some() {
                    d.reviewed
                } else {
                    entered
                },
            ) {
                self.note = Some(
                    if direct()
                        .is_some_and(|api| (api.confirm)(d.item, d.actor, d.delta, d.sequence))
                    {
                        "Requested. Wait for inventory report"
                    } else {
                        cancel();
                        "Preview expired"
                    },
                );
                changed = true;
            } else {
                self.pending = Some(d);
                self.automated = automated;
            }
        } else if let Some(mut o) = self.offer.take() {
            let valid = f.filter(|f| {
                eligible(*f) && u32::from(f.actor) == o.actor && o.point.distance(f.position) <= 7.
            });
            let expired = o.at.elapsed() >= Duration::from_secs(8);
            let stay = valid.is_some()
                && !expired
                && !input.f10_menu_open
                && !input.nav_back
                && (!input.inspector_open || (active && !o.opened && !nav))
                && matches!(trial.status, ARMED | CHECKING | READY)
                && (trial.status != ARMED || (trial.item == o.item && trial.actor == o.actor));
            if let Some(frame) = valid.filter(|_| stay) {
                o.opened |= !input.inspector_open;
                o.distance = (o.point.distance(frame.position) * 10.).round() / 10.;
                let near =
                    o.opened && trial.status == ARMED && o.point.distance(frame.position) <= 2.5;
                let prompt = format!("~INPUT_LOOT~ Collect 1 {}", ITEMS[self.selected].1);
                let pressed = o.point.interact(api, frame.position, near, &prompt);
                if pressed && near && o.in_range {
                    o.point.clear(api);
                    self.note = Some(if confirm(o.item, o.actor, trial.sequence) {
                        "Pickup requested. Wait for confirmation"
                    } else {
                        cancel();
                        "Pickup expired"
                    });
                    changed = true;
                } else {
                    o.in_range = near;
                    self.offer = Some(o);
                }
            } else {
                o.point.clear(api);
                if matches!(trial.status, ARMED | CHECKING | READY) {
                    cancel();
                    self.note = Some("Pickup cancelled or expired");
                }
                changed = true;
            }
        } else if active && self.active {
            if input.nav_up != input.nav_down {
                self.navigate(input.nav_down);
                self.note = None;
                changed = true;
            } else if input.nav_left != input.nav_right && direct().is_some() {
                self.adjust(input.nav_right);
                self.note = None;
                changed = true;
            } else if entered {
                self.note = Some(self.start(f, trial));
                changed = true;
            }
        } else if entered {
            self.note = Some("Release Enter and press again on Loot Lab");
            changed = true;
        }
        self.active = active;
        if changed || active || trial.status == OFF {
            let mode = self
                .delta()
                .map_or_else(|| "Station +1".to_owned(), |d| format!("Direct {d:+}"));
            let mut rows = ITEMS
                .iter()
                .enumerate()
                .map(|(i, (_, name))| {
                    if let Some(d) = self.inventory {
                        let count = |b: usize| {
                            if d.containers[b] == 0 {
                                "-".into()
                            } else {
                                d.counts[b][i].to_string()
                            }
                        };
                        format!("{name}    A {}    B {}", count(0), count(1))
                    } else {
                        format!("{mode}   {name}")
                    }
                })
                .collect::<Vec<_>>();
            if let Some(d) = self.inventory {
                let route = if d.routed == 0
                    || !matches!(
                        trial.status,
                        ARMED | CONFIRMED | NO_ROUTE | PENDING | UNCERTAIN
                    ) {
                    "-"
                } else {
                    slot_name(d.routed)
                };
                let hint = if self.preset == PRESETS.len() {
                    "station uses Auto"
                } else {
                    "L/R"
                };
                rows.push(format!(
                    "Target  {}  ({hint})    Game  {route}      {mode}",
                    slot_name(self.requested())
                ));
            }
            rows.push(match trial.status {
                NEED_BAG | OFF => "Waiting for verified equipment".into(),
                ARMED if self.pending.is_some() => format!(
                    "Bag   {} -> {}    Enter to confirm",
                    trial.before,
                    trial.before + self.pending.map_or(0, |d| d.delta)
                ),
                ARMED => "8 seconds to collect at the marker".into(),
                CONFIRMED | UNCERTAIN | PENDING => label(trial.status).into(),
                _ if self.choosing => "Left / Right to select. Return to an item to preview".into(),
                _ => "Enter   Preview bag change".into(),
            });
            rows.push(
                if self.delta().is_some() {
                    "L/R amount or station. Removal leaves one unit"
                } else {
                    "Close F11, approach and press the loot control"
                }
                .into(),
            );
            if let Some(d) = self.inventory {
                let budget = |mask| {
                    if d.spent & mask != 0 {
                        "used"
                    } else {
                        "unused"
                    }
                };
                rows.push(format!(
                    "One per session    Add {}    Remove {}",
                    budget(1),
                    budget(2)
                ));
                if matches!(trial.status, CONFIRMED | UNCERTAIN | PENDING) {
                    let [a, b] = d.before.map(quantity);
                    let [x, y] = d.observed.map(quantity);
                    let name = ITEMS
                        .iter()
                        .find(|i| i.0 == trial.item)
                        .map_or("Item", |i| i.1);
                    rows.push(format!("{name}   A {a} -> {x}    B {b} -> {y}"))
                }
            } else {
                rows.push("One add and one removal per session".into());
                if trial.status == CONFIRMED {
                    rows.push(format!(
                        "Bag quantity   {} -> {}",
                        trial.before, trial.after
                    ));
                }
            }
            publish_tab(
                api,
                CHANNEL,
                "Loot Lab",
                self.note.unwrap_or(self.state()),
                &rows.join("\n"),
                if self.choosing {
                    ITEMS.len()
                } else {
                    self.selected
                },
            );
        }
        changed
    }
    pub(super) fn evidence(&self) -> Option<Value> {
        (self.last.status != OFF || self.offer.is_some()).then(|| {
            json!({
                "trial":self.last,"enter_count":self.enter_count,"state":self.state(),
                "equipment":self.inventory,"receipts":self.receipts,
                "positions":POSITIONS,"item_order":ITEMS.map(|(_,name)|name),
                "target":slot_name(self.requested()),"selecting_target":self.choosing,
                "reason":self.inventory.and_then(|d|reason(d.reason)),
                "selected_delta":self.delta(),
                "pending_delta":self.pending.map(|p|p.delta),
                "distance":self.offer.as_ref().map(|o|o.distance),
                "in_range":self.offer.as_ref().is_some_and(|o|o.in_range),
                "map":self.offer.as_ref().map(|o|&o.map),
                "station":self.offer.as_ref().map(|o|o.point.position),
                "selected":ITEMS[self.selected].1,"note":self.note
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unit_trials_bind_existing_stack_and_matching_return_route() {
        let mut d = BagView {
            trial: Trial {
                status: READY,
                actor: 1,
                ..Default::default()
            },
            containers: [123, 234],
            ..Default::default()
        };
        assert!(unit_change(d, 1, false, None).is_none());
        d.counts[1][0] = 1;
        assert!(unit_change(d, 0, false, None).is_none());
        assert!(unit_change(d, 1, true, None).is_none());
        let add = unit_change(d, 1, false, None).unwrap();
        assert_eq!((add.slot, add.item), (POSITIONS[1], ITEMS[0].0));
        d.requested = add.slot;
        d.before = [0, 1];
        d.delta = 1;
        d.trial.before = 1;
        d.trial.status = ARMED;
        d.trial.item = add.item;
        d.trial.sequence = 1;
        assert!(!add.matches_preview(&d, 1));
        d.routed = add.slot;
        assert!(add.matches_preview(&d, 1));
        d.trial.status = CONFIRMED;
        d.trial.item = add.item;
        d.observed = [0, 2];
        d.spent = 1;
        d.counts[1][0] = 2;
        let receipt = Some(d);
        assert!(unit_change(d, 1, false, None).is_none());
        assert_eq!(unit_change(d, 1, true, receipt).unwrap().slot, add.slot);
        d.counts[0][0] = 2;
        assert!(unit_change(d, 1, true, receipt).is_none());
    }
    #[test]
    fn slot_row_never_submits_and_legacy_navigation_stays_intact() {
        let mut c = Collection::default();
        c.navigate(false);
        assert_eq!(c.selected, ITEMS.len() - 1);
        c.navigate(true);
        c.inventory = Some(BagView::default());
        c.navigate(false);
        assert!(c.choosing);
        for slot in [POSITIONS[0], POSITIONS[1], 0] {
            c.adjust(true);
            assert_eq!(c.requested(), slot);
            assert_eq!(
                c.start(None, Trial::default()),
                "Select an item row to preview"
            );
            assert!(c.pending.is_none());
        }
        c.adjust(false);
        c.navigate(true);
        assert_eq!(c.selected, 0);
        assert_eq!(c.requested(), POSITIONS[1]);
        c.adjust(false);
        assert_eq!(c.requested(), 0);
    }
    #[test]
    fn direct_confirmation_requires_review_on_matching_armed_trial() {
        let mut d = Direct {
            actor: 1,
            item: ITEMS[0].0,
            delta: -5,
            sequence: 123,
            reviewed: false,
        };
        let mut t = Trial {
            actor: 1,
            item: d.item,
            sequence: 123,
            status: CHECKING,
            ..Default::default()
        };
        assert!(!d.review(t, false));
        t.status = ARMED;
        assert!(!d.review(t, true));
        assert!(!d.review(t, false));
        assert!(d.review(t, true));
        assert!(!d.review(Trial { sequence: 124, ..t }, true));
        assert!(!d.review(Trial { actor: 0, ..t }, true));
        assert!(!d.review(
            Trial {
                item: ITEMS[1].0,
                ..t
            },
            true
        ));
    }
}
