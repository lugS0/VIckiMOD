use super::{
    Duration, Instant, Observation, OwnerId,
    native::{Balances, Change},
};
use crate::dev_overlay::{self, DevTabModel};
use std::path::{Path, PathBuf};

pub(super) mod bank;
mod service;
const AMOUNTS: [i64; 4] = [1, 5, 25, 100];
const CHANNEL: u32 = super::InspectorChannel::Economy as u32;
const TIMEOUT: Duration = Duration::from_secs(8);

fn isolated(root: &Path, loaded: &Path, env: impl Fn(&str) -> Option<PathBuf>) -> Option<()> {
    // root is a sibling of the canonical executable directory. Reject
    // links to the normal installation even if all variables agree.
    let mods = root.join("mods");
    let data = root.join("data");
    if mods.canonicalize().ok()? != mods
        || data.canonicalize().ok()? != data
        || loaded.canonicalize().ok()? != mods
    {
        return None;
    }
    for (key, dir) in [
        ("VICKI_VALIDATION_MODS_DIR", &mods),
        ("LARP_MODS_DIR", &mods),
        ("VICKI_VALIDATION_DATA_DIR", &data),
        ("LARP_DATA_DIR", &data),
    ] {
        if env(key)?.canonicalize().ok()? != *dir {
            return None;
        }
    }
    Some(())
}

pub(super) fn validation() -> Option<()> {
    if !cfg!(feature = "validation")
        || std::env::var("VICKIMOD_ECONOMY_CASH_TEST").as_deref() != Ok("1")
        || !vickimod_sdk::save_events::synchronized()
        || vickimod_sdk::save_events::profile() != Some("7d")
    {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let root = exe.parent()?.parent()?.join("validation-7d");
    isolated(
        &root,
        &vickimod_sdk::loaded_mods_root("vickimod_core.dll")?,
        |key| std::env::var_os(key).map(PathBuf::from),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    actor: OwnerId,
    slot: String,
    revision: u64,
    inventory: u32,
    held: Balances,
    caps: [Option<i64>; 5],
    paths: Vec<super::storage::Route>,
}

impl Target {
    fn from_sample(obs: &Observation, revision: u64) -> Option<Self> {
        let s = obs.result.as_ref().ok()?;
        let held = s.held?;
        if held.blocked.is_some()
            || !matches!(obs.actor, OwnerId::Jason | OwnerId::Lucia)
            || obs.slot.is_empty()
            || revision == 0
            || held.cash? < 0
            || held.cash? > s.wallet?
            || s.wallet? <= 0
        {
            return None;
        }
        Some(Self {
            actor: obs.actor,
            slot: obs.slot.clone(),
            revision,
            inventory: s.inventory,
            held,
            caps: [s.wallet, s.bank, s.secondary, s.savings, s.stash],
            paths: s.paths.clone(),
        })
    }
    fn after(&self, change: Change) -> Option<Self> {
        let mut result = self.clone();
        let next = self.held.cash?.checked_add(change.delta())?;
        if !(0..=self.caps[0]?).contains(&next) {
            return None;
        }
        result.held.cash = Some(next);
        Some(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Arm(Change),
    Confirm,
    Cancel,
    None,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Armed {
        initial: Target,
        epoch: u64,
        at: Instant,
        change: Change,
    },
    Pending {
        initial: Target,
        change: Change,
        at: Instant,
        tx: u32,
    },
    Locked,
}

#[derive(Default)]
pub(super) struct Inspector {
    stage: Stage,
    amount: usize,
    previous: Option<(u64, Instant)>,
    last: String,
    recent: std::collections::VecDeque<String>,
}

impl Inspector {
    fn step(
        &mut self,
        now: Instant,
        target: Option<Target>,
        active: Option<u64>,
        key: Key,
        send: impl FnOnce(&Target, Change) -> Option<u32>,
    ) -> Option<String> {
        let continuous = active.is_some_and(|epoch| {
            self.previous.is_some_and(|(last, t)| {
                epoch == last && now.duration_since(t) < Duration::from_secs(2)
            })
        });
        self.previous = active.map(|e| (e, now));
        match &self.stage {
            Stage::Locked => return None,
            Stage::Pending {
                initial,
                change,
                at,
                tx,
            } => {
                if now.duration_since(*at) < TIMEOUT {
                    if target.as_ref() == Some(initial) {
                        return None;
                    }
                    let expected = initial.after(*change)?;
                    if target.as_ref() == Some(&expected) {
                        let msg = format!(
                            "tx={tx} observed cash {} -> {}",
                            initial.held.cash?, expected.held.cash?
                        );
                        self.stage = Stage::Idle;
                        return Some(msg);
                    }
                }
                let msg = format!("tx={tx} uncertain outcome. Tests locked");
                self.stage = Stage::Locked;
                return Some(msg);
            }
            Stage::Armed {
                initial,
                epoch,
                at,
                change,
            } => {
                if !continuous
                    || active != Some(*epoch)
                    || target.as_ref() != Some(initial)
                    || now.duration_since(*at) >= TIMEOUT
                    || matches!(key, Key::Cancel | Key::Arm(_))
                {
                    self.stage = Stage::Idle;
                    return Some("Cancelled. Check HUD again".into());
                }
                if key != Key::Confirm {
                    return None;
                }
                initial.after(*change)?;
                let initial = initial.clone();
                let change = *change;
                // Consume the confirmation before calling into the title.
                self.stage = Stage::Locked;
                let Some(tx) = send(&initial, change) else {
                    return Some("Rejected or interrupted. Tests locked".into());
                };
                self.stage = Stage::Pending {
                    initial,
                    change,
                    at: now,
                    tx,
                };
                return Some(format!(
                    "tx={tx} requested {:+}. Checking cash",
                    change.delta()
                ));
            }
            Stage::Idle => {}
        }
        let Key::Arm(change) = key else {
            return None;
        };
        if !continuous {
            return None;
        }
        let initial = target?;
        if initial.after(change).is_none() {
            return Some("Blocked by zero or wallet limit".into());
        }
        let msg = format!("Armed {:+} at cash {}", change.delta(), initial.held.cash?);
        self.stage = Stage::Armed {
            initial,
            epoch: active?,
            at: now,
            change,
        };
        Some(msg)
    }

    pub(super) fn update(
        &mut self,
        now: Instant,
        obs: Option<&Observation>,
        revision: u64,
        send: impl FnOnce(u32, Balances, Change) -> Option<u32>,
    ) -> Option<String> {
        let epoch = dev_overlay::input_epoch();
        let input = dev_overlay::poll_input_for_channel(CHANNEL);
        let active = (input.inspector_open
            && input.is_active_tab
            && !input.f10_menu_open
            && epoch == dev_overlay::input_epoch())
        .then_some(epoch);
        if matches!(self.stage, Stage::Idle) && active.is_some() && input.nav_up != input.nav_down {
            let offset = if input.nav_up { 1 } else { AMOUNTS.len() - 1 };
            self.amount = (self.amount + offset) % AMOUNTS.len();
        }
        let amount = AMOUNTS[self.amount];
        let key = match (
            input.nav_left,
            input.nav_right,
            input.nav_confirm,
            input.nav_up || input.nav_down || input.nav_back,
        ) {
            (true, false, false, false) => Key::Arm(Change::new(-amount).unwrap()),
            (false, true, false, false) => Key::Arm(Change::new(amount).unwrap()),
            (false, false, true, false) => Key::Confirm,
            (false, false, false, false) => Key::None,
            _ => Key::Cancel,
        };
        let target = obs.and_then(|o| Target::from_sample(o, revision));
        let ready = target.is_some();
        use crate::game_thread::interaction::{Decision, decision};
        let (ticket, delta) = service::BROKER.lock().active_request().unwrap_or((0, -1));
        let (active, key) = match decision(
            1,
            target.as_ref().map(|t| t.actor as u32),
            ticket,
            delta,
            matches!(self.stage, Stage::Armed { .. }),
        ) {
            Some(Decision::Cancel) => (None, Key::Cancel),
            Some(Decision::Wait) => (Some(epoch), Key::None),
            Some(Decision::Confirm) => (Some(epoch), Key::Confirm),
            None => (active, key),
        };
        let key = service::BROKER
            .lock()
            .begin(now, target.as_ref(), active, key);
        let event = self.step(now, target.clone(), active, key, |t, c| {
            if epoch != dev_overlay::input_epoch() {
                return None;
            }
            send(t.inventory, t.held, c)
        });
        let source = service::BROKER
            .lock()
            .finish(now, target, active, &self.stage);
        if let Some(e) = &event {
            self.last.clone_from(e);
        }
        let mut tab = DevTabModel {
            tab_name: "Economy".into(),
            status_line: "Waiting for character and inventory".into(),
            ..Default::default()
        };
        if let Some(obs) = obs {
            tab.status_line = format!("{:?}  {}   Balance / cap   Free", obs.actor, obs.slot);
            match &obs.result {
                Err(e) => tab.rows.push(format!("Unavailable - {e}")),
                Ok(s) => {
                    if let Some(h) = s.held {
                        let value =
                            |v: Option<i64>| v.map_or_else(|| "?".into(), |n| n.to_string());
                        if let Some(view) = super::accounts::snapshot(obs) {
                            for (label, a) in [
                                ("Cash", view.cash),
                                ("BuckMe shared", view.chequing),
                                ("Savings", view.savings),
                            ] {
                                let show = |n: i64| value((n >= 0).then_some(n));
                                tab.rows.push(format!(
                                    "{label:<14} {} / {}   {}",
                                    show(a.balance),
                                    show(a.capacity),
                                    show(a.available_space)
                                ));
                            }
                        }
                        tab.selected_row = tab.rows.len();
                        tab.rows.push(match self.stage {
                            Stage::Locked => "Cash tests locked for this session".into(),
                            Stage::Pending { .. } => "Waiting for a fresh balance".into(),
                            Stage::Armed { change, .. } => {
                                format!(
                                    "{source}Enter {:+} if HUD agrees | Back cancels",
                                    change.delta()
                                )
                            }
                            Stage::Idle if ready => {
                                format!(
                                    "Up/Down {amount}   Left -{amount}   Right +{amount}  (arm)"
                                )
                            }
                            _ => format!(
                                "Locked - {}",
                                h.blocked.unwrap_or("check slot or cash limit")
                            ),
                        });
                        if !self.last.is_empty() {
                            tab.rows.push(self.last.clone());
                        }
                        let line = format!(
                            "{:?} cash {}   bank {}   savings {}",
                            obs.actor,
                            value(h.cash),
                            value(h.bank),
                            value(h.savings)
                        );
                        if self.recent.front() != Some(&line) {
                            self.recent.push_front(line);
                            self.recent.truncate(3);
                        }
                        tab.rows.push(format!(
                            "Carry slots {}   inventories {}",
                            s.filled_slots,
                            s.contents.len()
                        ));
                        for c in s.contents.iter().take(3) {
                            tab.rows.push(format!(
                                "{:08X} tree {} / index {}{}",
                                c.id,
                                c.items.len(),
                                c.index.visited,
                                if c.partial { " (partial)" } else { "" }
                            ));
                        }
                        tab.rows
                            .push("See Evidence for stacks and comparisons".into());
                        tab.rows
                            .extend(self.recent.iter().skip(1).map(|r| format!("Was {r}")));
                    } else {
                        tab.rows.push("Inventory not ready".into());
                    }
                }
            }
        }
        dev_overlay::publish_tab(CHANNEL, tab);
        event
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{Carried, Snapshot};
    use super::*;

    pub(in crate::economy) fn sample(cash: i64) -> Observation {
        Observation {
            slot: "SARC0004".into(),
            actor: OwnerId::Lucia,
            result: Ok(Snapshot {
                inventory: 0xc0000002,
                wallet: Some(20_000),
                bank: Some(2_000_000),
                secondary: None,
                savings: Some(1_000_000),
                stash: Some(100_000),
                held: Some(Balances {
                    cash: Some(cash),
                    bank: Some(489814),
                    secondary: None,
                    savings: Some(1_000_000),
                    stash: Some(0),
                    blocked: None,
                }),
                filled_slots: 0,
                carried: Carried::None,
                contents: vec![],
                index: Default::default(),
                record: None,
                paths: vec![],
            }),
        }
    }
    pub(super) fn target(cash: i64) -> Target {
        Target::from_sample(&sample(cash), 4).unwrap()
    }
    fn never(_: &Target, _: Change) -> Option<u32> {
        panic!("unexpected native request")
    }
    fn armed(now: Instant, change: Change, cash: i64) -> Inspector {
        let mut i = Inspector::default();
        i.step(now, Some(target(cash)), Some(1), Key::Confirm, never);
        i.step(now, Some(target(cash)), Some(1), Key::Arm(change), never);
        i
    }
    #[test]
    fn credit_from_zero_and_debit_to_zero_require_separate_confirmations() {
        let now = Instant::now();
        for (change, n) in [(Change::new(1).unwrap(), 0), (Change::new(-1).unwrap(), 1)] {
            let mut i = armed(now, change, n);
            assert!(matches!(i.stage, Stage::Armed { .. }));
            let t = now + Duration::from_secs(1);
            let msg = i.step(t, Some(target(n)), Some(1), Key::Confirm, |actual, op| {
                assert_eq!(*actual, target(n));
                assert_eq!(change, op);
                Some(123)
            });
            assert!(msg.unwrap().contains("tx=123"));
            i.step(t, Some(target(n)), Some(1), Key::Confirm, never);
            assert!(matches!(i.stage, Stage::Pending { .. }));
            let msg = i.step(
                t,
                Some(target(n + change.delta())),
                None,
                Key::Confirm,
                never,
            );
            assert!(msg.unwrap().contains("observed cash"));
            assert!(matches!(i.stage, Stage::Idle));
            i.step(t, Some(target(n)), Some(1), Key::Confirm, never);
        }
    }
    #[test]
    fn bounds_missing_values_and_failed_route_checks_block_requests() {
        for v in [-1, 20_001] {
            assert!(Target::from_sample(&sample(v), 5).is_none());
        }
        assert!(Target::from_sample(&sample(0), 0).is_none());
        let mut obs = sample(2);
        obs.result.as_mut().unwrap().held.as_mut().unwrap().blocked = Some("wrong wallet");
        assert!(Target::from_sample(&obs, 3).is_none());
        obs.result.as_mut().unwrap().held = Some(Balances {
            cash: None,
            ..target(2).held
        });
        assert!(Target::from_sample(&obs, 3).is_none());
        obs = sample(2);
        obs.result.as_mut().unwrap().wallet = None;
        assert!(Target::from_sample(&obs, 3).is_none());
        let now = Instant::now();
        for (change, n) in [
            (Change::new(1).unwrap(), 20_000),
            (Change::new(-1).unwrap(), 0),
        ] {
            let mut i = armed(now, change, n);
            assert!(matches!(i.stage, Stage::Idle));
            i.step(now, Some(target(n)), Some(1), Key::Confirm, never);
        }
    }
    #[test]
    fn changes_to_identity_balances_or_ui_cancel_an_arm() {
        let now = Instant::now();
        for new in [
            None,
            Some(target(2)),
            Some(Target {
                actor: OwnerId::Jason,
                ..target(1)
            }),
            Some(Target {
                slot: "B".into(),
                ..target(1)
            }),
            Some(Target {
                revision: 5,
                ..target(1)
            }),
            Some(Target {
                paths: vec![crate::economy::storage::Route {
                    key: 123,
                    held: Some(10),
                    cap: None,
                }],
                ..target(1)
            }),
            Some(Target {
                inventory: 42,
                ..target(1)
            }),
            Some(Target {
                held: Balances {
                    bank: Some(400),
                    ..target(1).held
                },
                ..target(1)
            }),
        ] {
            let mut i = armed(now, Change::new(1).unwrap(), 1);
            i.step(now, new, Some(1), Key::Confirm, never);
            assert!(matches!(i.stage, Stage::Idle));
        }
        for (epoch, key, delay) in [
            (None, Key::Confirm, 0),
            (Some(2), Key::Confirm, 0),
            (Some(1), Key::Cancel, 0),
            (Some(1), Key::Confirm, 9),
        ] {
            let mut i = armed(now, Change::new(1).unwrap(), 1);
            i.step(
                now + Duration::from_secs(delay),
                Some(target(1)),
                epoch,
                key,
                never,
            );
            assert!(matches!(i.stage, Stage::Idle));
        }
    }
    #[test]
    fn ambiguous_outcomes_and_rejections_lock_the_session_without_retry() {
        let now = Instant::now();
        for (tx, new, delay) in [
            (None, Some(target(1)), 0),
            (Some(1), Some(target(1)), 8),
            (Some(1), Some(target(3)), 0),
            (Some(1), None, 0),
            (
                Some(1),
                Some(Target {
                    held: Balances {
                        bank: Some(0),
                        ..target(2).held
                    },
                    ..target(2)
                }),
                0,
            ),
        ] {
            let mut i = armed(now, Change::new(1).unwrap(), 1);
            i.step(now, Some(target(1)), Some(1), Key::Confirm, |_, _| tx);
            i.step(
                now + Duration::from_secs(delay),
                new,
                Some(1),
                Key::Confirm,
                never,
            );
            assert!(matches!(i.stage, Stage::Locked));
            for key in [Key::Arm(Change::new(1).unwrap()), Key::Confirm] {
                i.step(now, Some(target(1)), Some(1), key, never);
            }
        }
    }
    #[test]
    fn validation_requires_all_directories_and_actual_module_to_match() {
        let root = std::env::temp_dir().join(format!("vickimod-wallet-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let mods = root.join("mods");
        let data = root.join("data");
        std::fs::create_dir(&mods).unwrap();
        std::fs::create_dir(&data).unwrap();
        let env = |k: &str| {
            Some(if k.contains("MODS") {
                mods.clone()
            } else {
                data.clone()
            })
        };
        assert!(isolated(&root, &mods, env).is_some());
        assert!(isolated(&root, &data, env).is_none());
        for key in [
            "VICKI_VALIDATION_MODS_DIR",
            "LARP_MODS_DIR",
            "VICKI_VALIDATION_DATA_DIR",
            "LARP_DATA_DIR",
        ] {
            assert!(
                isolated(&root, &mods, |k| if key == k {
                    Some(root.clone())
                } else {
                    env(k)
                })
                .is_none()
            );
        }
        std::fs::remove_dir(&mods).unwrap();
        std::fs::remove_dir(&data).unwrap();
        std::fs::remove_dir(&root).unwrap();
    }
}
