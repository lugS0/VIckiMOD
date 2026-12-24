//! Player-only $1 checking demo. The first Loot press asks for review.
//! Only Core can observe the second press and approve a matching ticket.
use super::{Frame, experiments, permit, sites};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::{
    buckme::{self, Request},
    entities::{
        Entity,
        components::{Purchase, Site, State},
    },
    payments::{Checkout, Method, Status},
};

const NAME: &str = "playground.pass";
const REVIEW_TIMEOUT: Duration = Duration::from_secs(12);
const RECEIPT_TIMEOUT: Duration = Duration::from_secs(60);
// Permit orders use the same merchant label. Keep a separate range for
// these requests for the whole process, including same-slot reloads.
static NEXT: AtomicU64 = AtomicU64::new(0x5041_5353_0000_0000);

#[derive(Default, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Stage {
    #[default]
    Idle,
    Pending,
    Confirm,
    Cancelling,
    Cancelled,
    Rejected,
    Locked,
    Owned,
}

#[derive(Clone, Copy)]
struct Order {
    purchase: Purchase,
    // Includes the runtime-only ticket. A deserialized lock must never
    // refresh an approval prompt for the preceding world's request.
    reservation: State,
    actor: u8,
    since: Instant,
}

pub(super) struct Adapter {
    ledger: Option<Checkout>,
    order: Option<Order>,
    stage: Stage,
    review: fn(u32, u8, u64) -> u32,
}

impl Default for Adapter {
    fn default() -> Self {
        let enabled = sites::enabled()
            && std::env::var("VICKIMOD_PLAYGROUND_PERMIT").as_deref() == Ok("1")
            && buckme::playground().is_some()
            && permit::checkout(4, 0, 0) == 1;
        Self {
            ledger: if enabled { Checkout::resolve() } else { None },
            order: None,
            stage: Stage::Idle,
            review: permit::checkout,
        }
    }
}

impl Adapter {
    pub(super) fn active(&self) -> bool {
        matches!(
            self.stage,
            Stage::Pending | Stage::Confirm | Stage::Cancelling
        )
    }
    pub(super) fn prompt(&self) -> Option<&'static str> {
        match self.stage {
            Stage::Pending => Some("Checking $1 BuckMe pass"),
            Stage::Confirm => Some("Confirm $1 BuckMe pass | Back cancels"),
            Stage::Cancelling => Some("Checking payment status"),
            _ => None,
        }
    }
    pub(super) fn evidence(&self) -> Value {
        let proof = self.order.filter(|_| self.stage == Stage::Owned)
            .and_then(|o| self.ledger.as_ref()?.proof(o.purchase.id()))
            .map(|p| {
                json!({"transaction":p.transaction,"report":p.report,"before":p.before,"after":p.after})
            });
        json!({"enabled":self.ledger.is_some(),"stage":self.stage,"price":1,"method":"checking",
            "actor":self.order.map(|o|o.actor),"serial":self.order.map(|o|o.purchase.serial()),"receipt":proof})
    }
    /// Only on a confirmed component restore. Never unlock an order in
    /// the newly restored save on the strength of an old session receipt.
    pub(super) fn invalidate(&mut self) {
        if self.active() {
            (self.review)(3, 0, 0);
            (self.review)(0, 0, 0);
        }
        if let Some(ledger) = &mut self.ledger {
            ledger.invalidate()
        }
        self.order = None;
        self.stage = Stage::Idle;
    }
    /// Called under the save lock, only for the pass station's real Loot edge.
    pub(super) fn begin(
        &mut self,
        site: &Site,
        state: &mut State,
        entity: &Entity,
        f: Frame,
    ) -> &'static str {
        if self.active()
            || self.stage == Stage::Locked
            || !experiments::safe(f)
            || site.name != NAME
            || site.price() != Some((Method::Checking, 1))
        {
            return "Pass unavailable";
        }
        let Some(ledger) = &mut self.ledger else {
            return "Manual pass checkout disabled";
        };
        let Some(request) = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .ok()
            .and_then(|key| {
                Request::new(
                    key,
                    f.actor.into(),
                    -1,
                    buckme::VICKIMOD_PLAYGROUND,
                    &site.label,
                    buckme::ICON_GARAGE,
                )
            })
        else {
            return "Invalid pass request";
        };
        let Some(purchase) = site.prepare(state, entity, f.position, f.actor, ledger, request)
        else {
            return "Pass unavailable. Check access and balance";
        };
        // Save capture now sees the lock. Reserve Core's physical-input
        // review before publishing a request, with no automation fallback.
        let id = purchase.id();
        self.order = Some(Order {
            purchase,
            reservation: *state,
            actor: f.actor,
            since: Instant::now(),
        });
        if (self.review)(2, f.actor, 0) != 1 {
            (self.review)(0, 0, 0);
            ledger.cancel(id);
            site.settle(state, purchase, ledger);
            self.stage = if state.locked() {
                Stage::Locked
            } else {
                Stage::Rejected
            };
            return "Manual review unavailable";
        }
        let status = ledger.submit(id);
        if status == Some(Status::Pending) {
            self.stage = Stage::Pending;
            if let Some(ticket) = ledger.pending_ticket(id)
                && matches!((self.review)(2, f.actor, ticket), 1 | 2)
            {
                return "Review $1 BuckMe pass";
            }
            (self.review)(3, 0, 0);
            self.stage = Stage::Cancelling;
            return "Cancelling pass review";
        }
        self.finish(site, state, status)
    }
    /// Keep polling after requesting cancellation. A charge may have
    /// already gone through. Only a definitive rejection frees the pass.
    pub(super) fn tick(
        &mut self,
        site: &Site,
        state: &mut State,
        eligible: Option<Frame>,
        entity: &Entity,
    ) -> Option<&'static str> {
        if !self.active() {
            return None;
        }
        let order = self.order?;
        let elapsed = order.since.elapsed();
        let id = order.purchase.id();
        let ledger = self.ledger.as_mut()?;
        let status = ledger.poll(id);
        if status != Some(Status::Pending) || elapsed >= RECEIPT_TIMEOUT {
            return Some(self.finish(site, state, status));
        }
        if self.stage == Stage::Cancelling {
            return None;
        }
        let valid = elapsed < REVIEW_TIMEOUT
            && *state == order.reservation
            && site.name == NAME
            && site.valid(state)
            && eligible.is_some_and(|f| {
                f.actor == order.actor
                    && experiments::safe(f)
                    && entity.snapshot().serial == order.purchase.serial()
                    && site.live(entity, f.position)
            });
        let phase = if valid {
            ledger
                .pending_ticket(id)
                .map_or(0, |token| (self.review)(2, order.actor, token))
        } else {
            0
        };
        self.stage = match phase {
            1 => Stage::Pending,
            2 => Stage::Confirm,
            _ => {
                (self.review)(3, 0, 0);
                Stage::Cancelling
            }
        };
        None
    }
    fn finish(&mut self, site: &Site, state: &mut State, status: Option<Status>) -> &'static str {
        (self.review)(0, 0, 0);
        self.stage = Stage::Locked;
        if site.name == NAME
            && state.locked()
            && let (Some(o), Some(ledger)) = (self.order, &mut self.ledger)
        {
            let granted = site.settle(state, o.purchase, ledger);
            self.stage = match status {
                Some(Status::Matched) if granted && state.owner() == Some(o.actor) => Stage::Owned,
                Some(Status::Cancelled) if !state.locked() => Stage::Cancelled,
                Some(Status::Rejected) if !state.locked() => Stage::Rejected,
                _ => Stage::Locked,
            }
        }
        match self.stage {
            Stage::Owned => "Pass purchased",
            Stage::Cancelled => "Pass review cancelled",
            Stage::Rejected => "Pass payment rejected",
            _ => "Uncertain pass payment. Do not retry",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use vickimod_sdk::{
        accounts::{self, Account},
        entities::components::{Access, compile},
        math::Vec3,
        native_objects as obj,
    };
    thread_local! {
        static BANK:Cell<i64>=const{Cell::new(10)};
        static REQUESTS:Cell<u64>=const{Cell::new(0)};
        static RECEIPT:Cell<buckme::Receipt>=Cell::default();
        static CANCEL:Cell<bool>=const{Cell::new(false)};
    }
    extern "system" fn accounts() -> accounts::Snapshot {
        accounts::Snapshot {
            actor: 1,
            inventory: 2,
            chequing: Account::new(1, accounts::SHARED, Some(BANK.get()), Some(1000)),
            ..Default::default()
        }
    }
    extern "system" fn request(request: Request) -> u64 {
        let token = REQUESTS.get() + 1;
        REQUESTS.set(token);
        RECEIPT.set(buckme::Receipt {
            token,
            request,
            trial: buckme::Trial {
                actor: request.actor,
                sequence: 1,
                status: buckme::PREVIEW,
                before: BANK.get(),
                expected: BANK.get() + request.delta,
                delta: request.delta,
                slot: 1,
                ..Default::default()
            },
            ..Default::default()
        });
        token
    }
    extern "system" fn poll(_: u64) -> buckme::Receipt {
        RECEIPT.get()
    }
    extern "system" fn latest() -> buckme::Receipt {
        RECEIPT.get()
    }
    extern "system" fn read(_: u64, _: u64) -> obj::Snapshot {
        obj::Snapshot {
            serial: 4,
            model: obj::STOCK,
            position: Vec3::new(1., 5., 3.),
            verified: 1,
            frozen: 1,
            stage: obj::PRESENT,
            ..Default::default()
        }
    }
    extern "system" fn submit(_: u64, _: u64, _: obj::Request) -> u64 {
        4
    }
    fn setup() -> (Adapter, Site, State, Entity, Frame) {
        BANK.set(10);
        REQUESTS.set(0);
        CANCEL.set(false);
        RECEIPT.set(Default::default());
        let ledger = Checkout::from_services(
            &accounts::AccountsApiV1 {
                size: size_of::<accounts::AccountsApiV1>() as u32,
                version: 1,
                read: accounts,
            },
            Some(&buckme::RequestsV1 {
                size: size_of::<buckme::RequestsV1>() as u32,
                version: 1,
                request,
                poll,
                latest,
            }),
            None,
        );
        let a = Adapter {
            ledger,
            order: None,
            stage: Stage::Idle,
            review: |op, _, ticket| {
                if op == 3 {
                    CANCEL.set(true);
                }
                if op == 2 && ticket != 0 { 2 } else { 1 }
            },
        };
        let f = Frame {
            actor: 1,
            position: Vec3::new(1., 2., 3.),
            heading: 0.,
            velocity: Vec3::ZERO,
            mission: false,
            clock_paused: false,
            interior: false,
            vehicle: None,
            time: [0; 3],
            wanted: 0,
        };
        let site = compile(
            br#"{"version":1,"placements":[{"name":"playground.pass","model":"vickimod_playground_case",
          "offset":[0,3,0],"heading":0,"radius":5,"label":"Entry pass","access":"owner",
          "payment":{"method":"checking","amount":1}}]}"#,
            f.position,
            0.,
            |_| Some(obj::STOCK),
        )
        .unwrap()
        .remove(0);
        let api = obj::Entities {
            version: 1,
            size: size_of::<obj::Entities>() as u32,
            read,
            submit,
        };
        let mut e = Entity::new(11, site.placement).unwrap();
        assert!(e.spawn(&api));
        e.poll(&api, Duration::ZERO);
        let state = site.initial();
        (a, site, state, e, f)
    }
    fn matched(report: u32) {
        let mut r = RECEIPT.get();
        r.trial.status = buckme::MATCHED;
        r.trial.transaction = 0x220000;
        r.submitted = 1;
        r.report = report;
        RECEIPT.set(r);
        BANK.set(r.trial.expected);
    }
    #[test]
    fn only_a_matched_manual_debit_grants_the_original_actor_once() {
        let (mut a, site, mut state, e, f) = setup();
        a.tick(&site, &mut state, Some(f), &e);
        assert_eq!(REQUESTS.get(), 0);
        a.begin(&site, &mut state, &e, f);
        assert!(state.locked() && a.active());
        a.begin(&site, &mut state, &e, f);
        a.tick(&site, &mut state, Some(f), &e);
        assert_eq!(a.stage, Stage::Confirm);
        assert!(a.prompt().unwrap().starts_with("Confirm $1 "));
        assert_eq!(latest().request.delta, -1);
        assert_eq!(latest().request.memo(), Some("Entry pass"));
        assert_eq!(state.owner(), None);
        matched(0x220100);
        a.tick(&site, &mut state, Some(f), &e);
        assert_eq!(a.stage, Stage::Owned);
        assert_eq!(a.evidence()["receipt"]["transaction"], 0x220000);
        assert_eq!(site.access(&state, 1), Access::Allowed);
        assert_eq!(site.access(&state, 0), Access::Denied);
        a.begin(&site, &mut state, &e, f);
        assert_eq!(REQUESTS.get(), 1);
        assert!(!a.active());
    }
    #[test]
    fn actor_change_requests_cancellation_but_waits_for_a_receipt() {
        let (mut a, site, mut state, e, f) = setup();
        a.begin(&site, &mut state, &e, f);
        a.tick(&site, &mut state, Some(Frame { actor: 0, ..f }), &e);
        assert!(CANCEL.get() && state.locked() && a.active());
        let mut r = latest();
        r.trial.status = buckme::CANCELLED;
        RECEIPT.set(r);
        a.tick(&site, &mut state, None, &e);
        assert_eq!(a.stage, Stage::Cancelled);
        assert_eq!(state, site.initial());
        a.begin(&site, &mut state, &e, f);
        assert_ne!(latest().request.key, r.request.key);
    }
    #[test]
    fn restore_and_ambiguous_reports_do_not_reopen_the_pass() {
        for reload in [false, true] {
            let (mut a, site, mut state, e, f) = setup();
            a.begin(&site, &mut state, &e, f);
            if reload {
                state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
                a.invalidate();
            }
            matched(if reload { 0x220100 } else { 3 });
            a.tick(&site, &mut state, Some(f), &e);
            assert!(state.locked() && state.owner().is_none());
            assert!(a.evidence()["receipt"].is_null());
            a.begin(&site, &mut state, &e, f);
            assert_eq!(REQUESTS.get(), 1);
        }
    }
    #[test]
    fn replaced_lock_never_refreshes_a_previous_review() {
        let (mut a, site, mut state, e, f) = setup();
        a.begin(&site, &mut state, &e, f);
        state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        a.tick(&site, &mut state, Some(f), &e);
        assert!(CANCEL.get() && state.locked());
        matched(0x220100);
        a.tick(&site, &mut state, Some(f), &e);
        assert_eq!(a.stage, Stage::Locked);
        assert!(state.locked() && state.owner().is_none());
    }
    #[test]
    fn timeout_cancels_the_prompt_but_preserves_the_reservation() {
        let (mut a, site, mut state, e, f) = setup();
        a.begin(&site, &mut state, &e, f);
        a.order.as_mut().unwrap().since -= REVIEW_TIMEOUT;
        a.tick(&site, &mut state, Some(f), &e);
        assert!(CANCEL.get() && state.locked());
        a.order.as_mut().unwrap().since -= RECEIPT_TIMEOUT;
        a.tick(&site, &mut state, Some(f), &e);
        assert_eq!(a.stage, Stage::Locked);
        assert!(!a.active() && state.locked());
        a.begin(&site, &mut state, &e, f);
        assert_eq!(REQUESTS.get(), 1);
    }
    #[test]
    fn no_review_or_ineligible_actor_means_no_request() {
        let (mut a, site, mut state, e, f) = setup();
        a.begin(&site, &mut state, &e, Frame { mission: true, ..f });
        a.review = |_, _, _| 0;
        a.begin(&site, &mut state, &e, f);
        assert_eq!(REQUESTS.get(), 0);
        assert_eq!(state, site.initial());
    }
}
