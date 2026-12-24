//! Isolated validation experiment. Manual F11 requests and agent requests
//! have separate approvals, but share all native checks and submission limits.
mod service;
mod types;
use super::*;
use crate::economy::BANK_CHANNEL as TAB;
use parking_lot::Mutex;
use std::sync::LazyLock;
use vickimod_sdk::buckme::*;
static STATE: LazyLock<Mutex<Test>> = LazyLock::new(Default::default);
#[derive(Default)]
struct Test {
    queue: service::Queue,
    serial: u64,
    trial: Trial,
    target: Option<Target>,
    at: Option<Instant>,
    input: u64,
    epoch: u64,
    previous: Option<Instant>,
    receipt: super::super::events::BankReceipt,
    locked: bool,
    used: [bool; 2],
    blocked_reason: &'static str,
}
pub(crate) extern "system" fn read() -> Trial {
    let s = STATE.lock();
    if s.epoch == super::super::accounts::epoch()
        && s.target
            .as_ref()
            .is_some_and(|t| t.revision == crate::host::economy_revision())
        && crate::host::economy_current()
    {
        s.trial
    } else {
        Trial::default()
    }
}

pub(in crate::economy) fn reports(
    revision: u64,
    epoch: u64,
    events: &[super::super::events::Event],
    submissions: impl Iterator<Item = (Instant, u32)>,
    lost: bool,
) {
    let mut s = STATE.lock();
    if s.trial.status != PENDING {
        return;
    }
    let (Some(since), Some(t)) = (s.at, s.target.as_ref()) else {
        s.at = None;
        return;
    };
    let side = [t.held.cash, t.held.stash];
    let trial = s.trial;
    if lost
        || s.epoch != epoch
        || t.revision != revision
        || !s.receipt.collect(trial, since, side, submissions, events)
    {
        s.at = None;
    }
}
#[derive(Clone, Copy)]
enum Input {
    Arm(i64),
    Confirm,
    Cancel,
    Wait,
}
#[derive(Clone, Copy)]
struct Context {
    at: Instant,
    epoch: u64,
    focus: Option<u64>,
}
impl Test {
    fn status(&mut self, status: u32) {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.trial.status = status;
        self.trial.sequence = self.serial;
    }
    fn fail(&mut self) {
        self.status(UNCERTAIN);
        self.locked = true;
    }
    fn expected(&self) -> Option<Target> {
        let mut t = self.target.clone()?;
        t.held.bank = Some(self.trial.expected);
        Some(t)
    }
    fn advance(
        &mut self,
        ctx: Context,
        target: Option<Target>,
        key: Input,
        call: impl FnOnce(&Target, i64, Option<u32>) -> Option<u32>,
    ) {
        let continuous = self
            .previous
            .is_some_and(|p| ctx.at.saturating_duration_since(p) < Duration::from_secs(2));
        self.previous = ctx.focus.map(|_| ctx.at);
        if self.locked {
            return;
        }
        let key = if self.trial.status == QUEUED {
            let Some(input) = self.queued(ctx, target.as_ref(), key, continuous) else {
                return;
            };
            input
        } else {
            key
        };
        let expired = self
            .at
            .is_none_or(|at| ctx.at.saturating_duration_since(at) >= TIMEOUT);
        if self.trial.status == PENDING {
            if ctx.epoch != self.epoch || expired || target.is_none() {
                self.fail();
            } else if self.expected() == target {
                if self.receipt.complete() {
                    self.status(MATCHED);
                }
            } else if target != self.target {
                self.fail();
            }
            return;
        }
        if self.trial.status == PREVIEW {
            if expired
                || !continuous
                || ctx.epoch != self.epoch
                || ctx.focus != Some(self.input)
                || self.target != target
                || matches!(key, Input::Cancel | Input::Arm(_))
            {
                self.status(CANCELLED);
            } else if let (Some(t), Input::Confirm) = (target, key) {
                // Consume confirmation first. Never submit again after an ambiguous outcome.
                self.used[usize::from(self.trial.delta > 0)] = true;
                self.locked = true;
                if let Some(tx) = call(&t, self.trial.delta, Some(self.trial.slot))
                    .filter(|&id| id != 0 && id != u32::MAX)
                {
                    self.locked = false;
                    self.trial.transaction = tx;
                    self.receipt = Default::default();
                    self.at = Some(ctx.at);
                    self.status(PENDING);
                } else {
                    self.fail();
                }
            }
            return;
        }
        let (Some(t), Some(input), Input::Arm(d)) = (target, ctx.focus, key) else {
            return;
        };
        if !continuous
            || (!matches!(d, 1 | -1) && self.trial.status != QUEUED)
            || self.used[usize::from(d > 0)]
        {
            return;
        }
        let Some(before) = t.held.bank else { return };
        self.receipt = Default::default();
        self.trial = Trial {
            actor: t.actor as u32,
            before,
            delta: d,
            ..Default::default()
        };
        self.input = input;
        self.epoch = ctx.epoch;
        self.at = Some(ctx.at);
        self.target = Some(t.clone());
        self.status(BLOCKED);
        self.blocked_reason = "Checking balance out of range";
        let Some(next) = before.checked_add(d) else {
            return;
        };
        if before < 0 || next < 0 {
            self.blocked_reason = "Insufficient checking balance";
            return;
        }
        if t.held.secondary != Some(0)
            || t.held.savings.is_none()
            || t.held.stash.is_none()
            || t.caps[1].is_none_or(|cap| cap <= 0)
        {
            self.blocked_reason = "Account details could not be verified";
            return;
        }
        if t.caps[1].is_some_and(|cap| before > cap || next > cap) {
            self.blocked_reason = "Checking limit exceeded";
            return;
        }
        self.blocked_reason = "Could not verify one checking route";
        self.trial.expected = next;
        if let Some(slot) = call(&t, d, None).filter(|&n| n != 0) {
            self.trial.slot = slot;
            self.status(PREVIEW);
        }
    }
}

pub(in crate::economy) fn update(
    now: Instant,
    obs: Option<&Observation>,
    revision: u64,
    epoch: u64,
    base: usize,
) -> Option<String> {
    let input = dev_overlay::input_epoch();
    let keys = dev_overlay::poll_input_for_channel(TAB);
    let mut s = STATE.lock();
    let was = s.serial;
    let active = s.queue.active();
    let ctx = Context {
        at: now,
        epoch,
        focus: (keys.inspector_open
            && keys.is_active_tab
            && !keys.f10_menu_open
            && input == dev_overlay::input_epoch())
        .then_some(input),
    };
    let key = match (
        keys.nav_left,
        keys.nav_right,
        keys.nav_confirm,
        keys.nav_back || keys.nav_up || keys.nav_down,
    ) {
        (true, false, false, false) => Input::Arm(-1),
        (false, true, false, false) => Input::Arm(1),
        (false, false, true, false) => Input::Confirm,
        (false, false, false, false) => Input::Wait,
        _ => Input::Cancel,
    };
    let free = crate::title_v1021::read_clock_snapshot(base)
        .is_some_and(|c| c.valid && !c.on_mission && !c.clock_paused);
    let target = obs.and_then(|o| Target::from_sample(o, revision));
    let current = target.as_ref().and_then(|t| t.held.bank);
    let ready = super::super::events::bank_ready();
    let usable = free && ready;
    let target = if usable || s.trial.status == PENDING {
        target
    } else {
        None
    };
    let mut diagnostic = None;
    let (mut ctx, mut key) =
        s.review_input(ctx, key, input, keys.inspector_open || keys.f10_menu_open);
    use crate::game_thread::interaction::{Decision, decision};
    if let Some(r) = active
        && s.queue.manual_review()
        && let Some(d) = decision(
            2,
            target.as_ref().map(|t| t.actor as u32),
            r.token,
            r.request.delta,
            s.trial.status == PREVIEW,
        )
    {
        ctx.focus = Some(input);
        key = match d {
            Decision::Wait => Input::Wait,
            Decision::Confirm => Input::Confirm,
            Decision::Cancel => Input::Cancel,
        };
    }
    s.step(ctx, target, key, |t, d, slot| {
        crate::host::with_economy_permit(revision, || {
            if !usable
                || epoch != super::super::accounts::epoch()
                || input != dev_overlay::input_epoch()
            {
                return None;
            }
            // SAFETY: gated startup, verified image, on title thread under save permit.
            unsafe {
                match slot {
                    None => super::super::native::bank::preview(
                        base,
                        t.inventory,
                        t.held,
                        d,
                        &mut diagnostic,
                    ),
                    Some(slot) => {
                        super::super::native::bank::send(base, t.inventory, t.held, d, slot)
                    }
                }
            }
        })?
    });
    let r = s.trial;
    let result = match r.status {
        QUEUED => format!("Request {:+}   Waiting for BuckMe tab", r.delta),
        PREVIEW => format!(
            "Enter confirms {:+}   {} -> {}   Back cancels",
            r.delta, r.before, r.expected
        ),
        PENDING => format!("Checking native tx {}", r.transaction),
        MATCHED => format!("Matched tx {}   Check phone history", r.transaction),
        CANCELLED => "Cancelled".into(),
        BLOCKED => s.blocked_reason.into(),
        UNCERTAIN => "Uncertain result. Both directions locked".into(),
        _ => "Validation only. Check the phone after each test.".into(),
    };
    let status_line = if !ready {
        "Waiting for verified inventory hooks".into()
    } else if !free {
        "Waiting for unpaused free roam".into()
    } else if let Some(balance) = current {
        format!("Checking {balance}   Validation only")
    } else {
        "Waiting for a valid checking account".into()
    };
    let label = |used| {
        if used || s.locked {
            "locked"
        } else {
            "available"
        }
    };
    dev_overlay::publish_tab(
        TAB,
        DevTabModel {
            tab_name: "BuckMe".into(),
            status_line,
            rows: vec![
                match active {
                    Some(a) => format!(
                        "{}   {:+}   {}",
                        a.request.display_name().unwrap_or_default(),
                        a.request.delta,
                        a.request.memo().unwrap_or_default()
                    ),
                    None => format!(
                        "Left -1 ({})   Right +1 ({})",
                        label(s.used[0]),
                        label(s.used[1])
                    ),
                },
                result,
                "A confirmed native report does not prove a phone entry.".into(),
            ],
            selected_row: usize::from(r.status == PREVIEW),
            ..Default::default()
        },
    );
    if was != s.serial {
        return Some(format!(
            "actor={} delta={:+} before={} expected={} status={} slot={:08X} tx={} submitted={} report={:?} history=unverified {}",
            r.actor,
            r.delta,
            r.before,
            r.expected,
            r.status,
            r.slot,
            r.transaction,
            s.receipt.submitted,
            s.receipt.report,
            diagnostic.unwrap_or_default()
        ));
    }
    // A rejected arm must be distinguishable from a key lost by the overlay.
    if let Input::Arm(delta) = key {
        return Some(format!(
            "ignored_arm={delta:+} focused={} free={free} hooks={ready} account={} locked={} used={} status={}",
            ctx.focus.is_some(),
            current.is_some(),
            s.locked,
            s.used[usize::from(delta > 0)],
            r.status
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    const SLOT: u32 = 0x006854CF;
    fn never(_: &Target, _: i64, _: Option<u32>) -> Option<u32> {
        panic!("unexpected native call")
    }
    fn setup() -> (Test, Context, Target) {
        let mut s = Test::default();
        let mut t = super::super::tests::target(100);
        t.held.secondary = Some(0);
        let c = Context {
            at: Instant::now(),
            epoch: 4,
            focus: Some(1),
        };
        s.step(c, Some(t.clone()), Input::Wait, never);
        (s, c, t)
    }
    fn arm(s: &mut Test, c: Context, t: &Target, d: i64) {
        s.step(c, Some(t.clone()), Input::Arm(d), |_, delta, slot| {
            assert_eq!((delta, slot), (d, None));
            Some(SLOT)
        });
        assert_eq!(s.trial.status, PREVIEW);
    }
    #[test]
    fn credit_matches_before_autosave_and_leaves_debit_available() {
        let (mut s, mut c, mut t) = setup();
        t.held.cash = Some(11496);
        t.held.bank = Some(468899);
        arm(&mut s, c, &t, 1);
        s.step(c, Some(t.clone()), Input::Confirm, |_, _, _| Some(1310720));
        let report = super::super::super::events::unit_report(c.at + Duration::from_millis(26));
        assert!(s.receipt.collect(
            s.trial,
            c.at,
            [t.held.cash, t.held.stash],
            std::iter::once((c.at, 1310720)),
            &[report]
        ));
        c.at += Duration::from_millis(535);
        t.held.bank = Some(468900);
        s.step(c, Some(t.clone()), Input::Wait, never);
        assert_eq!(s.trial.status, MATCHED);
        assert_eq!(s.receipt.report, Some(1310976));
        t.revision += 1;
        s.step(c, Some(t.clone()), Input::Wait, never);
        assert_eq!(s.trial.status, MATCHED);
        s.step(c, Some(t.clone()), Input::Arm(1), never);
        arm(&mut s, c, &t, -1);
        assert!(!s.receipt.complete());
    }

    #[test]
    fn separate_confirmation_each_way_requires_report_and_exact_balances() {
        let (mut s, c, mut t) = setup();
        for d in [1, -1] {
            arm(&mut s, c, &t, d);
            s.step(c, Some(t.clone()), Input::Confirm, |_, delta, slot| {
                assert_eq!((delta, slot), (d, Some(SLOT)));
                Some(512)
            });
            assert_eq!(s.trial.status, PENDING);
            t.held.bank = Some(t.held.bank.unwrap() + d);
            s.step(c, Some(t.clone()), Input::Confirm, never);
            assert_eq!(s.trial.status, PENDING);
            s.receipt.submitted = true;
            s.receipt.report = Some(512);
            s.step(c, Some(t.clone()), Input::Wait, never);
            assert_eq!(s.trial.status, MATCHED);
            s.step(c, Some(t.clone()), Input::Arm(d), never);
        }
        assert_eq!(t.held.bank, Some(489814));
    }
    #[test]
    fn cancel_on_focus_world_or_target_change_and_stale_confirmation() {
        for i in 0..7 {
            let (mut s, mut c, mut t) = setup();
            arm(&mut s, c, &t, 1);
            match i {
                0 => c.focus = None,
                1 => c.focus = Some(2),
                2 => c.epoch += 1,
                3 => c.at += TIMEOUT,
                4 => t.actor = OwnerId::Jason,
                5 => t.revision += 1,
                _ => t.held.cash = Some(1),
            }
            s.step(c, Some(t), Input::Confirm, never);
            assert_eq!(s.trial.status, CANCELLED);
        }
    }
    #[test]
    fn no_retry_on_ambiguity_or_changes_to_other_accounts() {
        for i in 0..4 {
            let (mut s, mut c, t) = setup();
            arm(&mut s, c, &t, -1);
            s.step(c, Some(t.clone()), Input::Confirm, |_, _, _| {
                (i != 0).then_some(52)
            });
            let mut after = s.expected().unwrap();
            match i {
                1 => c.at += TIMEOUT,
                2 => after.held.savings = Some(0),
                3 => c.epoch += 1,
                _ => (),
            }
            s.step(c, Some(after), Input::Wait, never);
            assert_eq!(s.trial.status, UNCERTAIN);
            s.step(c, Some(t), Input::Arm(1), never);
            assert!(s.locked);
        }
    }
    #[test]
    fn distinguish_route_failure_from_account_limit() {
        let (mut s, c, mut t) = setup();
        s.step(c, Some(t.clone()), Input::Arm(1), |_, _, _| None);
        assert_eq!(s.trial.status, BLOCKED);
        assert!(s.blocked_reason.contains("route"));
        s.step(c, Some(t.clone()), Input::Confirm, never);
        t.held.bank = t.caps[1];
        s.step(c, Some(t), Input::Arm(1), never);
        assert_eq!(s.trial.status, BLOCKED);
        assert!(s.blocked_reason.contains("limit"));
        assert_eq!(s.used, [false, false]);
    }

    #[test]
    fn no_planner_for_unknown_routes_over_limit_or_non_unit_amounts() {
        for i in 0..6 {
            let (mut s, c, mut t) = setup();
            let d = match i {
                0 => {
                    t.held.secondary = None;
                    1
                }
                1 => {
                    t.held.bank = Some(0);
                    -1
                }
                2 => {
                    t.held.bank = t.caps[1];
                    1
                }
                3 => {
                    t.caps[1] = None;
                    1
                }
                4 => 2,
                _ => 0,
            };
            s.step(c, Some(t), Input::Arm(d), never);
            assert_ne!(s.trial.status, PREVIEW);
        }
    }
}
