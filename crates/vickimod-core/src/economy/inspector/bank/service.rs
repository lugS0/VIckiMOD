//! Only a validated, live sampler publishes offers. Approval for the
//! validation agent is scoped to a new request and one preview sequence.
use super::*;

const SWITCH_WINDOW: Duration = Duration::from_secs(30);
const MAX_REQUESTS: usize = 256;

struct Automation {
    input_epoch: u64,
    approved: Option<Instant>,
    cancelled: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    offer: Option<(Instant, u64, Target)>,
    // Keep every accepted key for the session, including cancellations.
    receipts: Vec<Receipt>,
    active: bool,
    automation: Option<Automation>,
}

impl Queue {
    pub(super) fn manual_review(&self) -> bool {
        self.automation.is_none()
    }
    pub(super) fn active(&self) -> Option<Receipt> {
        self.receipts.last().filter(|_| self.active).copied()
    }
    pub(super) fn poll(&self, token: u64) -> Option<Receipt> {
        self.receipts
            .get(usize::try_from(token.checked_sub(1)?).ok()?)
            .copied()
    }
}

impl Test {
    fn agent_request(
        &mut self,
        at: Instant,
        request: Request,
        presets: bool,
        input_epoch: u64,
    ) -> u64 {
        let previous = self.queue.receipts.len();
        let token = self.enqueue(at, request, presets);
        // A replay must never convert a manual request into an automated one.
        if self.queue.receipts.len() == previous {
            return 0;
        }
        self.queue.automation = Some(Automation {
            input_epoch,
            approved: None,
            cancelled: false,
        });
        token
    }
    fn review(&mut self, token: u64, sequence: u64, at: Instant) -> bool {
        if self.queue.active().is_none_or(|r| r.token != token) {
            return false;
        }
        let Some(a) = self.queue.automation.as_mut() else {
            return false;
        };
        if a.cancelled || !matches!(self.trial.status, QUEUED | PREVIEW) {
            return false;
        }
        if sequence == 0 {
            a.cancelled = true;
        } else if self.trial.status == PREVIEW
            && sequence == self.trial.sequence
            && a.approved.is_none()
        {
            a.approved = Some(at);
        } else {
            return false;
        }
        true
    }
    pub(super) fn review_input(
        &self,
        mut ctx: Context,
        key: Input,
        epoch: u64,
        menu: bool,
    ) -> (Context, Input) {
        let Some(a) = self.queue.automation.as_ref() else {
            return (ctx, key);
        };
        if a.cancelled || menu || epoch != a.input_epoch || !matches!(key, Input::Wait) {
            return (ctx, Input::Cancel);
        }
        // An automated request cannot consume a manual key or be confirmed
        // by another token. Core still rechecks the full target and route.
        ctx.focus = Some(epoch);
        let key = match a.approved {
            Some(t) if ctx.at.saturating_duration_since(t) < Duration::from_millis(750) => {
                Input::Confirm
            }
            Some(_) => Input::Cancel,
            None => Input::Wait,
        };
        (ctx, key)
    }
    fn enqueue(&mut self, at: Instant, request: Request, presets: bool) -> u64 {
        if !types::accepts(&request) {
            return 0;
        }
        if let Some(r) = self
            .queue
            .receipts
            .iter()
            .find(|r| r.request.label == request.label && r.request.key == request.key)
        {
            return if r.request == request { r.token } else { 0 };
        }
        let Some((sample, epoch, t)) = self.queue.offer.as_ref() else {
            return 0;
        };
        let d = request.delta;
        if self.queue.active
            || self.locked
            || self.queue.receipts.len() >= MAX_REQUESTS
            || self.used[usize::from(d > 0)]
            || t.actor as u32 != request.actor
            || at.saturating_duration_since(*sample) >= Duration::from_secs(2)
            || !(matches!(d, -1 | 1) || presets && matches!(d, -25 | -5 | 5 | 25))
        {
            return 0;
        }
        let Some(before) = t.held.bank else { return 0 };
        let Some(expected) = before.checked_add(d) else {
            return 0;
        };
        if before < 0
            || expected < 0
            || t.caps[1].is_none_or(|cap| cap <= 0 || before > cap || expected > cap)
        {
            return 0;
        }
        self.trial = Trial {
            actor: request.actor,
            delta: d,
            before,
            expected,
            ..Default::default()
        };
        self.epoch = *epoch;
        self.target = Some(t.clone());
        self.queue.offer = None;
        self.receipt = Default::default();
        self.at = Some(at);
        self.previous = None;
        self.status(QUEUED);
        let token = self.queue.receipts.len() as u64 + 1;
        self.queue.receipts.push(Receipt {
            token,
            request,
            trial: self.trial,
            ..Default::default()
        });
        self.queue.active = true;
        token
    }

    pub(super) fn step(
        &mut self,
        ctx: Context,
        target: Option<Target>,
        key: Input,
        call: impl FnOnce(&Target, i64, Option<u32>) -> Option<u32>,
    ) {
        self.queue.offer = None;
        self.advance(ctx, target.clone(), key, call);
        if let Some(r) = self.queue.receipts.last_mut().filter(|_| self.queue.active) {
            r.trial = self.trial;
            r.report = self.receipt.report.unwrap_or_default();
            r.submitted = u32::from(self.receipt.submitted);
            self.queue.active = matches!(self.trial.status, QUEUED | PREVIEW | PENDING);
            if !matches!(self.trial.status, QUEUED | PREVIEW) {
                self.queue.automation = None;
            }
        }
        if !self.locked && !matches!(self.trial.status, QUEUED | PREVIEW | PENDING) {
            self.queue.offer = target.map(|t| (ctx.at, ctx.epoch, t));
        }
    }

    // Require two neutral samples after switching tabs. A buffered Enter
    // cannot serve as confirmation, even on the tick that starts the preview.
    pub(super) fn queued(
        &mut self,
        ctx: Context,
        target: Option<&Target>,
        key: Input,
        continuous: bool,
    ) -> Option<Input> {
        if self
            .at
            .is_none_or(|at| ctx.at.saturating_duration_since(at) >= SWITCH_WINDOW)
            || self.epoch != ctx.epoch
            || self.target.as_ref() != target
            || matches!(key, Input::Cancel | Input::Arm(_))
        {
            self.status(CANCELLED);
            return None;
        }
        let focus = ctx.focus?;
        if !matches!(key, Input::Wait) {
            self.previous = None;
            return None;
        }
        if !continuous || focus != self.input {
            self.input = focus;
            return None;
        }
        Some(Input::Arm(self.trial.delta))
    }
}

extern "system" fn request(r: Request) -> u64 {
    static PRESETS: LazyLock<bool> =
        LazyLock::new(|| std::env::var("VICKIMOD_BUCKME_PRESETS").as_deref() == Ok("1"));
    let presets = *PRESETS;
    STATE
        .try_lock()
        .map_or(0, |mut s| s.enqueue(Instant::now(), r, presets))
}
extern "system" fn poll(token: u64) -> Receipt {
    STATE
        .try_lock()
        .and_then(|s| s.queue.poll(token))
        .unwrap_or_default()
}
extern "system" fn latest() -> Receipt {
    STATE
        .try_lock()
        .and_then(|s| s.queue.receipts.last().copied())
        .unwrap_or_default()
}

extern "system" fn agent_request(request: Request) -> u64 {
    let presets = std::env::var("VICKIMOD_BUCKME_PRESETS").as_deref() == Ok("1");
    STATE.try_lock().map_or(0, |mut s| {
        s.agent_request(Instant::now(), request, presets, dev_overlay::input_epoch())
    })
}
extern "system" fn review(token: u64, sequence: u64) -> bool {
    STATE
        .try_lock()
        .is_some_and(|mut s| s.review(token, sequence, Instant::now()))
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_playground_payment_v1() -> *const PlaygroundV1 {
    static API: PlaygroundV1 = PlaygroundV1 {
        size: size_of::<PlaygroundV1>() as u32,
        version: 1,
        request: agent_request,
        review,
    };
    static VALID: LazyLock<bool> = LazyLock::new(|| {
        [
            "VICKIMOD_PLAYGROUND_AUTOMATION",
            "VICKIMOD_BUCKME_UNIT_TEST",
            "VICKIMOD_ECONOMY_TRACE",
        ]
        .into_iter()
        .all(|k| std::env::var(k).as_deref() == Ok("1"))
            && std::env::var("VICKIMOD_PLAYGROUND_SESSION")
                .is_ok_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && super::super::validation().is_some()
    });
    if *VALID { &API } else { std::ptr::null() }
}

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_buckme_requests_v1() -> *const RequestsV1 {
    static API: RequestsV1 = RequestsV1 {
        size: size_of::<RequestsV1>() as u32,
        version: 1,
        request,
        poll,
        latest,
    };
    crate::validation_api(&API)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn never(_: &Target, _: i64, _: Option<u32>) -> Option<u32> {
        panic!("unexpected native call")
    }
    fn setup() -> (Test, Context, Target) {
        let mut s = Test::default();
        let mut t = super::super::super::tests::target(100);
        t.held.secondary = Some(0);
        let c = Context {
            at: Instant::now(),
            epoch: 3,
            focus: None,
        };
        s.step(c, Some(t.clone()), Input::Wait, never);
        (s, c, t)
    }
    fn payment(key: u64, delta: i64) -> Request {
        Request::new(
            key,
            OwnerId::Lucia as u32,
            delta,
            VICKIMOD_PLAYGROUND,
            "Buy",
            ICON_GARAGE,
        )
        .unwrap()
    }

    #[test]
    fn sdk_callbacks_are_nonblocking_under_contention() {
        let _held = STATE.lock();
        let raw = vickimod_core_buckme_requests_v1();
        if !cfg!(feature = "validation") {
            assert!(raw.is_null());
            return;
        }
        assert!(!raw.is_null());
        // SAFETY: the getter returns the static service table.
        let api = unsafe { &*raw };
        assert_eq!((api.size, api.version), (size_of::<RequestsV1>() as u32, 1));
        assert_eq!((api.request)(payment(1, 5)), 0);
        assert_eq!((api.poll)(1), Receipt::default());
        assert_eq!((api.latest)(), Receipt::default());
    }

    #[test]
    fn automation_requires_its_own_token_and_fresh_review() {
        let (mut s, c, t) = setup();
        let manual = payment(1, -5);
        assert_eq!(s.enqueue(c.at, manual, true), 1);
        assert_eq!(s.agent_request(c.at, manual, true, 3), 0);
        assert!(!s.review(1, 0, c.at));
        assert!(s.queue.automation.is_none());
        s.step(c, Some(t.clone()), Input::Cancel, never);
        assert_eq!(s.queue.poll(1).unwrap().trial.status, CANCELLED);
        let agent = payment(2, -5);
        assert_eq!(s.agent_request(c.at, agent, true, 3), 2);
        assert!(!s.review(2, s.trial.sequence, c.at));
        let (ctx, key) = s.review_input(c, Input::Wait, 3, false);
        s.step(ctx, Some(t.clone()), key, never);
        s.step(ctx, Some(t.clone()), key, |_, amount, slot| {
            assert_eq!((amount, slot), (-5, None));
            Some(1)
        });
        let seq = s.trial.sequence;
        assert_eq!(s.trial.status, PREVIEW);
        s.step(ctx, Some(t.clone()), key, never);
        assert!(!s.review(1, seq, c.at));
        assert!(!s.review(2, seq + 1, c.at));
        assert!(s.review(2, seq, c.at));
        assert!(!s.review(2, seq, c.at));
        let (ctx, key) = s.review_input(c, Input::Wait, 3, false);
        s.step(ctx, Some(t.clone()), key, |_, amount, slot| {
            assert_eq!((amount, slot), (-5, Some(1)));
            Some(100)
        });
        assert_eq!(s.trial.status, PENDING);
        assert!(s.queue.automation.is_none());
        assert_eq!(s.agent_request(c.at, agent, true, 3), 0);
        assert!(!s.review(2, seq, c.at));
        let mut after = t;
        after.held.bank = Some(s.trial.expected);
        s.step(c, Some(after.clone()), Input::Wait, never);
        assert_eq!(s.trial.status, PENDING);
        s.receipt.submitted = true;
        s.receipt.report = Some(101);
        s.step(c, Some(after), Input::Wait, never);
        let r = s.queue.poll(2).unwrap();
        assert_eq!(
            (r.trial.status, r.trial.transaction, r.report, r.submitted),
            (MATCHED, 100, 101, 1)
        );
        assert_eq!(s.agent_request(c.at, payment(3, -1), true, 3), 0);
    }

    #[test]
    fn stale_or_interrupted_agent_preview_cannot_be_submitted() {
        for cause in 0..7 {
            let (mut s, mut c, mut t) = setup();
            assert_eq!(s.agent_request(c.at, payment(1, 25), true, 3), 1);
            let (ctx, key) = s.review_input(c, Input::Wait, 3, false);
            s.step(ctx, Some(t.clone()), key, never);
            s.step(ctx, Some(t.clone()), key, |_, _, _| Some(1));
            assert_eq!(s.trial.status, PREVIEW);
            assert!(s.review(1, s.trial.sequence, c.at));
            match cause {
                0 => c.at += Duration::from_millis(750),
                1 => t.revision += 1,
                2 => c.epoch += 1,
                3 => assert!(s.review(1, 0, c.at)),
                _ => {}
            }
            let (ctx, key) = s.review_input(
                c,
                if cause == 4 {
                    Input::Confirm
                } else {
                    Input::Wait
                },
                if cause == 5 { 4 } else { 3 },
                cause == 6,
            );
            s.step(ctx, Some(t), key, never);
            assert_eq!(s.trial.status, CANCELLED);
            assert_eq!(s.used, [false, false]);
            assert!(s.queue.automation.is_none());
        }
    }

    #[test]
    fn preview_and_confirmation_cannot_share_an_input() {
        let (mut s, mut c, mut t) = setup();
        for (key, d) in [(1, 5), (2, -5)] {
            c.focus = None;
            let request = payment(key, d);
            assert_eq!(s.enqueue(c.at, request, true), key);
            assert_eq!(s.enqueue(c.at, request, true), key);
            assert_eq!(s.enqueue(c.at, payment(key, -d), true), 0);
            assert_eq!(s.enqueue(c.at, payment(42, -d), true), 0);
            c.at += Duration::from_secs(10);
            s.step(c, Some(t.clone()), Input::Wait, never);
            c.focus = Some(key);
            for input in [Input::Wait, Input::Confirm, Input::Wait] {
                s.step(c, Some(t.clone()), input, never);
                assert_eq!(s.queue.poll(key).unwrap().trial.status, QUEUED);
            }
            s.step(c, Some(t.clone()), Input::Wait, |_, amount, slot| {
                assert_eq!((amount, slot), (d, None));
                Some(0x006854CF)
            });
            assert_eq!(s.queue.poll(key).unwrap().trial.status, PREVIEW);
            s.step(c, Some(t.clone()), Input::Wait, never);
            s.step(c, Some(t.clone()), Input::Confirm, |_, amount, slot| {
                assert_eq!((amount, slot), (d, Some(0x006854CF)));
                Some(0x00140000)
            });
            t.held.bank = Some(t.held.bank.unwrap() + d);
            s.step(c, Some(t.clone()), Input::Confirm, never);
            assert_eq!(s.queue.poll(key).unwrap().trial.status, PENDING);
            s.receipt.submitted = true;
            s.receipt.report = Some(0x00140100);
            s.step(c, Some(t.clone()), Input::Wait, never);
            let r = s.queue.poll(key).unwrap();
            assert_eq!(r.request, request);
            assert_eq!(
                (r.trial.status, r.report, r.submitted),
                (MATCHED, 0x00140100, 1)
            );
            assert_eq!(s.enqueue(c.at, request, true), key);
            assert_eq!(s.enqueue(c.at, payment(42, d), true), 0);
            s.step(c, Some(t.clone()), Input::Arm(d.signum()), never);
            assert!(s.queue.active().is_none());
        }
        assert_eq!(s.used, [true, true]);
        assert_eq!(t.held.bank, Some(489814));
        assert_eq!(s.queue.poll(1).unwrap().trial.delta, 5);
        assert_eq!(s.queue.poll(2).unwrap().trial.delta, -5);
        assert!(s.queue.poll(0).is_none());
        assert!(s.queue.poll(u64::MAX).is_none());
    }

    #[test]
    fn queued_request_expires_or_cancels_before_native_preview() {
        for i in 0..6 {
            let (mut s, mut c, mut t) = setup();
            let request = payment(22, -25);
            assert_eq!(s.enqueue(c.at, request, true), 1);
            let mut key = Input::Wait;
            match i {
                0 => c.at += SWITCH_WINDOW,
                1 => c.epoch += 1,
                2 => t.revision += 1,
                3 => t.held.cash = Some(41),
                4 => key = Input::Cancel,
                _ => key = Input::Arm(1),
            }
            s.step(c, Some(t), key, never);
            assert_eq!(s.queue.poll(1).unwrap().trial.status, CANCELLED);
            assert_eq!(s.enqueue(c.at, request, true), 1);
            assert!(s.queue.active().is_none());
            assert_eq!(s.used, [false, false]);
        }
    }

    #[test]
    fn raw_requests_must_match_an_immutable_type_and_icon() {
        let (mut s, c, _) = setup();
        let mut q = payment(1, 5);
        q.label = 0x8000_0000;
        assert_eq!(s.enqueue(c.at, q, true), 0);
        // SAFETY: the getter returns a resident static registration table.
        let api = unsafe { &*types::vickimod_core_buckme_types_v1() };
        let t = TransactionType::new(
            "vickimod_playground.delivery",
            "VIckiMOD Delivery",
            ICON_PAYMENT,
        )
        .unwrap();
        q.label = (api.register)(t);
        assert_eq!((api.lookup)(q.label), t);
        assert_eq!(s.enqueue(c.at, q, true), 0);
        q.icon = ICON_PAYMENT;
        assert_eq!(s.enqueue(c.at, q, true), 1);
        assert_eq!(s.queue.poll(1).unwrap().trial.status, QUEUED);
    }
    #[test]
    fn fresh_offer_and_preset_opt_in_required() {
        let (mut s, c, mut t) = setup();
        assert_eq!(Test::default().enqueue(c.at, payment(1, 1), true), 0);
        assert_eq!(
            s.enqueue(c.at + Duration::from_secs(2), payment(1, 1), true),
            0
        );
        let mut wrong = payment(1, 1);
        wrong.actor = OwnerId::Jason as u32;
        assert_eq!(s.enqueue(c.at, wrong, true), 0);
        for d in [-25, -5, 5, 25] {
            assert_eq!(s.enqueue(c.at, payment(1, d), false), 0);
        }
        for d in [i64::MAX, -100, -2, 2, 100] {
            assert_eq!(s.enqueue(c.at, payment(1, d), true), 0);
        }
        t.held.bank = t.caps[1];
        s.step(c, Some(t.clone()), Input::Wait, never);
        assert_eq!(s.enqueue(c.at, payment(1, 1), true), 0);
        t.held.bank = Some(0);
        s.step(c, Some(t), Input::Wait, never);
        assert_eq!(s.enqueue(c.at, payment(1, -1), true), 0);
        assert_eq!(s.enqueue(c.at, payment(1, 1), false), 1);
    }

    #[test]
    fn no_retry_after_uncertain_native_submission() {
        let (mut s, mut c, t) = setup();
        c.focus = Some(1);
        let request = payment(9, 25);
        assert_eq!(s.enqueue(c.at, request, true), 1);
        s.step(c, Some(t.clone()), Input::Wait, never);
        s.step(c, Some(t.clone()), Input::Wait, |_, _, _| Some(1));
        s.step(c, Some(t), Input::Confirm, |_, _, _| None);
        assert_eq!(s.queue.poll(1).unwrap().trial.status, UNCERTAIN);
        assert_eq!(s.enqueue(c.at, request, true), 1);
        assert_eq!(s.enqueue(c.at, payment(10, -25), true), 0);
        assert!(s.locked);
    }
}
