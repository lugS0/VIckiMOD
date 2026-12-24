//! Managed validation only. A world action asks for a $1 quote. Core still
//! requires a separate manual confirmation for either payment method.
use super::{Frame, Station, Vec3, VickiModCoreApiV1, experiments, sites};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use vickimod_sdk::{
    buckme::{self, Request},
    cash,
    payments::{Checkout, Method, OrderId, Status},
    world::Interaction,
};

const CHANNEL: u32 = 0xec00_0011;
const PRICE: i64 = 1;

#[cfg(windows)]
pub(super) fn checkout(method: u32, actor: u8, token: u64) -> u32 {
    use std::sync::LazyLock;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    type Review = unsafe extern "system" fn(u32, u32, u64) -> u32;
    static SERVICE: LazyLock<Option<Review>> = LazyLock::new(|| {
        let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
        // SAFETY: Core stays resident for all callbacks. The extension only
        // refreshes a ticket. It cannot generate physical input.
        unsafe {
            let module = GetModuleHandleW(name.as_ptr());
            if module.is_null() {
                return None;
            }
            let sym = GetProcAddress(
                module,
                c"vickimod_core_playground_checkout_v1".as_ptr().cast(),
            )?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Review,
            >(sym))
        }
    });
    // SAFETY: versioned extension above, all inputs passed by value.
    SERVICE.map_or(0, |f| unsafe { f(method, actor.into(), token) })
}
#[cfg(not(windows))]
pub(super) fn checkout(_: u32, _: u8, _: u64) -> u32 {
    0
}

#[cfg(windows)]
fn review_tab(page: u32) -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "vickimod_core.dll\0".encode_utf16().collect();
    // SAFETY: Core is resident for this callback. The versioned entry
    // point takes one page selector and returns a boolean, never input.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return false;
        }
        let Some(sym) = GetProcAddress(
            module,
            c"vickimod_core_playground_review_tab_v1".as_ptr().cast(),
        ) else {
            return false;
        };
        std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(u32) -> bool,
        >(sym)(page)
    }
}

#[cfg(not(windows))]
fn review_tab(_: u32) -> bool {
    false
}

#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
enum Permit {
    #[default]
    Available,
    Locked,
    Owned(Vec3),
}

impl Permit {
    fn state(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Locked => "locked",
            Self::Owned(_) => "owned",
        }
    }
}

// Per protagonist, one curbside (cash) and one garage (checking) permit.
// The generation is local to this process and changes even on same-slot loads.
#[derive(Default, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Saved {
    holders: [[Permit; 2]; 2],
    #[serde(skip)]
    generation: u64,
}

impl Saved {
    pub(super) fn empty(&self) -> bool {
        self.holders
            .iter()
            .flatten()
            .all(|p| *p == Permit::Available)
    }
    pub(super) fn valid(&self) -> bool {
        self.holders.iter().flatten().all(|p| match p {
            Permit::Owned(v) => station(*v).is_some(),
            _ => true,
        })
    }
    pub(super) fn restored(&mut self) {
        static GENERATION: AtomicU64 = AtomicU64::new(0);
        self.generation = GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    }
    pub(super) fn destination(
        &self,
        actor: u8,
        origin: Vec3,
        index: Option<usize>,
    ) -> Option<Vec3> {
        self.holders
            .get(actor as usize)?
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                Permit::Owned(v) if index.is_none_or(|n| n == i) => Some(*v),
                _ => None,
            })
            .min_by(|a, b| a.dist_sq_2d(origin).total_cmp(&b.dist_sq_2d(origin)))
    }
    fn marker(&self, actor: u8, player: Vec3) -> Option<(Vec3, &'static str)> {
        let permits = self.holders.get(actor as usize)?;
        let mut nearby = permits
            .iter()
            .zip(["Curb permit valid", "Garage permit valid"])
            .filter_map(|(p, name)| match p {
                Permit::Owned(v) if v.distance(player) <= 20. => Some((*v, name)),
                _ => None,
            });
        let first = nearby.next()?;
        let Some(second) = nearby.next() else {
            return Some(first);
        };
        let (a, b) = (first.0.distance(player), second.0.distance(player));
        let mut marker = if a <= b { first } else { second };
        if a <= 2.5 && b <= 2.5 {
            marker.1 = "Curb and garage permits valid";
        }
        Some(marker)
    }
}

fn station(position: Vec3) -> Option<Station> {
    (position != Vec3::ZERO
        && position.x.abs() < 50_000.
        && position.y.abs() < 50_000.
        && position.z.abs() < 5_000.)
        .then(|| Station::new(CHANNEL, 1, position))?
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Default)]
#[serde(rename_all = "lowercase")]
enum Stage {
    #[default]
    Unavailable,
    Idle,
    Offered,
    Review,
    Waiting,
    Pending,
    Cancelled,
    Rejected,
    Locked,
    Delivered,
}

#[derive(Clone, Copy)]
struct Order {
    id: OrderId,
    actor: u8,
    method: Method,
    point: Vec3,
    since: Instant,
    entry: bool,
}

impl Order {
    fn slot(self, saved: &mut Saved) -> &mut Permit {
        &mut saved.holders[self.actor as usize][usize::from(self.method == Method::Checking)]
    }
    fn name(self) -> &'static str {
        match self.method {
            Method::Cash => "cash",
            Method::Checking => "checking",
        }
    }
    fn prompt(self) -> &'static str {
        match self.method {
            Method::Cash => "Review curb permit $1 cash",
            Method::Checking if self.entry => "Review entry fee $1 BuckMe",
            Method::Checking => "Review garage permit $1 BuckMe",
        }
    }
}

#[derive(Default)]
pub(super) struct Booth {
    ledger: Option<Checkout>,
    cash: Option<&'static cash::CashApiV1>,
    next: u64,
    generation: u64,
    stage: Stage,
    order: Option<Order>,
    marker: Option<Station>,
    direct: bool,
    confirm: bool,
    // A disposable checking debit, independent of the saved permits.
    entry_slot: Permit,
}

impl Booth {
    pub(super) fn new() -> Self {
        // The managed service additionally verifies the host session, isolated
        // profile, save registration and write flags. Never use its approval API.
        if !sites::enabled()
            || std::env::var("VICKIMOD_PLAYGROUND_PERMIT").as_deref() != Ok("1")
            || buckme::playground().is_none()
        {
            return Self::default();
        }
        Self {
            ledger: Checkout::resolve(),
            cash: cash::resolve(),
            ..Self::default()
        }
    }
    pub(super) fn active(&self) -> bool {
        matches!(
            self.stage,
            Stage::Offered | Stage::Review | Stage::Waiting | Stage::Pending
        )
    }
    fn reset(&mut self, generation: u64) {
        if let Some(ledger) = &mut self.ledger {
            ledger.invalidate();
        }
        self.generation = generation;
        self.stage = if generation > 0 && self.ledger.is_some() {
            Stage::Idle
        } else {
            Stage::Unavailable
        };
        self.order = None;
        self.end_direct();
    }

    pub(super) fn place(&mut self, f: Frame, cash: bool) -> &'static str {
        let method = if cash { Method::Cash } else { Method::Checking };
        if experiments::safe(f)
            && sites::with_permits(|saved| self.prepare(saved, f.actor, method, f.ahead(1.5)))
                == Some(true)
        {
            "Permit offer placed"
        } else {
            "Permit unavailable. Check holder, balance and save"
        }
    }

    pub(super) fn entry(&mut self, f: Frame) -> &'static str {
        if experiments::safe(f)
            && sites::with_permits(|s| {
                self.prepare_order(s, f.actor, Method::Checking, f.ahead(1.5), true)
            }) == Some(true)
        {
            "Permit offer placed"
        } else {
            "Permit unavailable. Check holder, balance and save"
        }
    }
    pub(super) fn review(&mut self, f: Frame, cash: bool) -> &'static str {
        let method = if cash { Method::Cash } else { Method::Checking };
        if experiments::safe(f)
            && review_tab(0)
            && sites::with_permits(|s| self.prepare_review(s, f.actor, method, f.ahead(1.5)))
                == Some(true)
        {
            "Open F11 to review permit"
        } else {
            "Review unavailable. Check Core, menus, holder and save"
        }
    }

    fn prepare_review(&mut self, saved: &Saved, actor: u8, method: Method, point: Vec3) -> bool {
        if !self.prepare(saved, actor, method, point) {
            return false;
        }
        self.stage = Stage::Review;
        true
    }

    // Only the next player-opened inspector can consume this request.
    // Navigate once, then use the exact same checkout path as Loot.
    fn handoff(&mut self, now: Instant, open: bool, select: impl FnOnce(u32) -> bool) -> bool {
        let Some(o) = self.order.filter(|_| self.stage == Stage::Review) else {
            return false;
        };
        if now.saturating_duration_since(o.since) >= Duration::from_secs(60) {
            self.abandon();
        } else if open {
            if select(if o.method == Method::Cash { 1 } else { 2 }) {
                self.stage = Stage::Offered;
                return true;
            }
            self.abandon();
        }
        false
    }

    fn prepare(&mut self, saved: &Saved, actor: u8, method: Method, point: Vec3) -> bool {
        self.prepare_order(saved, actor, method, point, false)
    }

    fn prepare_order(
        &mut self,
        saved: &Saved,
        actor: u8,
        method: Method,
        point: Vec3,
        entry: bool,
    ) -> bool {
        if self.active()
            || self.generation == 0
            || self.generation != saved.generation
            || actor > 1
            || if entry {
                method != Method::Checking || self.entry_slot != Permit::Available
            } else {
                saved.holders[actor as usize][usize::from(method == Method::Checking)]
                    != Permit::Available
            }
            || station(point).is_none()
        {
            return false;
        }
        self.next = self.next.saturating_add(1);
        let memo = if entry {
            "Entry fee"
        } else if method == Method::Cash {
            "Curb permit"
        } else {
            "Garage permit"
        };
        let Some(id) = Request::new(
            self.next,
            actor.into(),
            -PRICE,
            buckme::VICKIMOD_PLAYGROUND,
            memo,
            buckme::ICON_GARAGE,
        )
        .and_then(|request| self.ledger.as_mut()?.prepare(method, request)) else {
            return false;
        };
        self.order = Some(Order {
            id,
            actor,
            method,
            point,
            since: Instant::now(),
            entry,
        });
        self.stage = Stage::Offered;
        true
    }

    fn withdraw(&mut self, api: &VickiModCoreApiV1) {
        if let Some(marker) = self.marker.take() {
            marker.clear(api);
        }
    }

    fn abandon(&mut self) -> bool {
        if matches!(self.stage, Stage::Offered | Stage::Review | Stage::Waiting)
            && let (Some(o), Some(ledger)) = (self.order, &mut self.ledger)
            && ledger.cancel(o.id)
        {
            self.stage = Stage::Cancelled;
            return true;
        }
        false
    }
    pub(super) fn cancel(&mut self, api: &VickiModCoreApiV1) -> &'static str {
        if self.abandon() {
            self.withdraw(api);
            "Permit offer cancelled"
        } else {
            "No cancellable offer. Use Core for a queued request"
        }
    }

    // Advance under the save component lock. Before Core can see an order
    // every save must capture a lock. Only a definite refusal releases it.
    fn advance(&mut self, saved: &mut Saved, now: Instant, pressed: bool) {
        let (Some(mut order), Some(ledger)) = (self.order, &mut self.ledger) else {
            return;
        };
        if saved.generation != self.generation {
            self.reset(saved.generation);
            return;
        }
        let slot = if order.entry {
            &mut self.entry_slot
        } else {
            order.slot(saved)
        };
        let elapsed = now.saturating_duration_since(order.since);
        match self.stage {
            Stage::Offered if elapsed >= Duration::from_secs(60) => {
                self.abandon();
                return;
            }
            Stage::Offered if pressed => {
                order.since = now;
                self.order = Some(order);
                if order.method == Method::Cash {
                    // Core publishes fresh quotes during manual review.
                    self.stage = Stage::Waiting;
                    return;
                }
            }
            Stage::Waiting => {
                if elapsed >= Duration::from_secs(30) {
                    self.abandon();
                    return;
                }
                if self.cash.is_none_or(|api| {
                    let q = (api.quote)();
                    q.token == 0 || q.actor != u32::from(order.actor)
                }) {
                    return;
                }
            }
            Stage::Pending => {
                if *slot != Permit::Locked {
                    self.stage = Stage::Locked;
                    return;
                }
                self.stage = match ledger.poll(order.id) {
                    Some(Status::Pending) if elapsed < Duration::from_secs(60) => return,
                    Some(Status::Cancelled) => {
                        *slot = Permit::Available;
                        Stage::Cancelled
                    }
                    Some(Status::Rejected) => {
                        *slot = Permit::Available;
                        Stage::Rejected
                    }
                    Some(Status::Matched) if ledger.take_settlement(order.id).is_some() => {
                        *slot = Permit::Owned(order.point);
                        Stage::Delivered
                    }
                    _ => Stage::Locked,
                };
                return;
            }
            _ => return,
        }
        if *slot != Permit::Available {
            self.abandon();
            return;
        }
        *slot = Permit::Locked;
        order.since = now;
        self.order = Some(order);
        self.stage = match ledger.submit(order.id) {
            Some(Status::Pending) => Stage::Pending,
            Some(Status::Rejected) => {
                *slot = Permit::Available;
                Stage::Rejected
            }
            _ => Stage::Locked,
        };
    }

    fn prompt(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        point: Vec3,
        offer: bool,
        label: &str,
    ) -> bool {
        if self.marker.as_ref().is_none_or(|m| m.position != point) {
            self.withdraw(api);
            self.marker = station(point);
        }
        self.marker.as_ref().is_some_and(|m| {
            let control = if offer {
                Interaction::Loot
            } else {
                Interaction::Context
            };
            m.interact_with(api, f.position, true, control, label)
        })
    }

    fn end_direct(&mut self) {
        if self.direct {
            checkout(0, 0, 0);
        }
        self.direct = false;
        self.confirm = false;
    }

    fn direct_review(&mut self, api: &VickiModCoreApiV1, frame: Option<Frame>, blocked: bool) {
        let Some(o) = self.order else { return };
        let ticket = self
            .ledger
            .as_ref()
            .and_then(|l| l.pending_ticket(o.id))
            .unwrap_or(0);
        let Some(f) = frame.filter(|f| {
            !blocked
                && f.actor == o.actor
                && experiments::safe(*f)
                && f.position.distance(o.point) <= 2.5
                && o.since.elapsed() < Duration::from_secs(12)
        }) else {
            checkout(3, 0, 0);
            self.abandon();
            self.withdraw(api);
            return;
        };
        let method = if o.method == Method::Cash { 1 } else { 2 };
        let state = checkout(method, o.actor, ticket);
        if !matches!(state, 1 | 2) {
            self.abandon();
            self.withdraw(api);
            return;
        }
        self.confirm = state == 2;
        let label = match (self.confirm, method, o.entry) {
            (false, _, _) => "Checking $1 payment",
            (true, 1, _) => "Confirm $1 cash curb | Back cancels",
            (true, _, true) => "Confirm $1 BuckMe entry | Back cancels",
            _ => "Confirm $1 BuckMe garage | Back cancels",
        };
        self.prompt(api, f, o.point, true, label);
    }

    pub(super) fn tick(
        &mut self,
        api: &VickiModCoreApiV1,
        frame: Option<Frame>,
        switched: bool,
        inspector: bool,
        blocked: bool,
    ) -> bool {
        if self.ledger.is_none() {
            return false;
        }
        let previous = self.stage;
        let saved = sites::with_permits(|s| *s).unwrap_or_default();
        if switched || self.generation != saved.generation {
            self.withdraw(api);
            self.reset(saved.generation);
            return true;
        }
        let actor_changed = self
            .order
            .is_some_and(|o| frame.is_some_and(|f| f.actor != o.actor));
        if self.active() && actor_changed && !self.abandon() {
            self.ledger.as_mut().unwrap().invalidate();
            self.stage = Stage::Locked;
        }
        let mut pressed = false;
        if self.stage == Stage::Review {
            if blocked
                || frame.is_none_or(|f| {
                    f.vehicle.is_some()
                        || f.interior
                        || f.mission
                        || f.wanted != 0
                        || self
                            .order
                            .is_none_or(|o| (f.position - o.point).length() > 2.5)
                })
            {
                self.abandon();
            } else {
                pressed = self.handoff(Instant::now(), inspector, review_tab);
            }
        } else if self.stage == Stage::Offered {
            if let (Some(f), Some(order)) = (
                frame.filter(|f| {
                    !blocked
                        && !inspector
                        && !f.interior
                        && !f.mission
                        && !f.clock_paused
                        && f.wanted == 0
                        && f.vehicle.is_none()
                }),
                self.order,
            ) && (f.position - order.point).length() <= 2.5
            {
                pressed = self.prompt(api, f, order.point, true, order.prompt());
                self.direct = pressed && checkout(4, 0, 0) == 1;
                // Own the review before a checking request can enter Core.
                // A moving player or lost focus must never queue a debit.
                if self.direct {
                    let method = if order.method == Method::Cash { 1 } else { 2 };
                    if !experiments::safe(f) || checkout(method, order.actor, 0) != 1 {
                        self.abandon();
                        pressed = false;
                    }
                }
            } else {
                self.abandon();
            }
        }
        if self.stage == Stage::Waiting
            && frame.is_none_or(|f| {
                f.vehicle.is_some()
                    || f.interior
                    || f.mission
                    || f.wanted != 0
                    || self
                        .order
                        .is_none_or(|o| (f.position - o.point).length() > 2.5)
            })
        {
            self.abandon();
        }
        if self.active() {
            sites::with_permits(|s| self.advance(s, Instant::now(), pressed));
        }
        if self.direct && self.active() {
            self.direct_review(api, frame, blocked || inspector);
            return self.stage != previous;
        }
        if self.direct {
            self.end_direct();
            let result = match self.stage {
                Stage::Delivered => "Payment verified",
                Stage::Cancelled => "Payment cancelled",
                Stage::Locked => "Uncertain payment. Do not retry",
                _ => "Payment refused",
            };
            // SAFETY: Core synchronously copies this fixed status.
            unsafe { (api.post_hud_notification)(result.as_ptr().cast(), result.len()) };
        }
        if self.stage != Stage::Offered {
            if !self.active()
                && !blocked
                && !inspector
                && let Some(f) = frame.filter(|f| experiments::safe(*f))
                && let Some((point, label)) = saved.marker(f.actor, f.position)
            {
                if self.prompt(api, f, point, false, label) {
                    // SAFETY: Core copies the static label during this call.
                    unsafe { (api.post_hud_notification)(label.as_ptr().cast(), label.len()) };
                }
            } else {
                self.withdraw(api);
            }
        }
        self.stage != previous
    }

    pub(super) fn evidence(&self) -> Value {
        let saved = sites::with_permits(|s| *s).unwrap_or_default();
        let ready =
            self.ledger.is_some() && self.generation != 0 && self.generation == saved.generation;
        let order = self.order.filter(|_| ready);
        let stage = if ready {
            self.stage
        } else {
            Stage::Unavailable
        };
        let message = match stage {
            Stage::Unavailable => "Waiting for validation services and a loaded save",
            Stage::Idle => "Place a permit offer",
            Stage::Offered => "Use Loot at the marker to review or move away to cancel",
            Stage::Review => {
                "Open F11 to review the $1 permit. Enter confirms only the displayed debit"
            }
            Stage::Waiting => "Open F11 Economy and wait for the Mod debit",
            Stage::Pending if order.is_some_and(|o| o.method == Method::Cash) => {
                "Review the $1 cash debit on Economy"
            }
            Stage::Pending => "Review the $1 garage debit on F11 BuckMe",
            Stage::Delivered if order.is_some_and(|o| o.entry) => {
                "Entry fee paid. Permits unchanged"
            }
            Stage::Delivered => "Permit granted. Save in game to keep it",
            Stage::Cancelled => "Offer cancelled",
            Stage::Rejected => "Payment rejected",
            Stage::Locked => "Unresolved payment. Do not retry",
        };
        let proof = order.filter(|_| stage == Stage::Delivered)
            .and_then(|o| self.ledger.as_ref()?.proof(o.id))
            .map(|p| json!({"transaction":p.transaction,"report":p.report,"before":p.before,"after":p.after}));
        let holders = saved
            .holders
            .map(|[cash, checking]| json!({"cash":cash.state(),"checking":checking.state()}));
        let stage = if ready && self.direct && self.confirm {
            json!("confirm")
        } else {
            json!(stage)
        };
        let message = if self.direct {
            if self.confirm {
                "Use Loot again to confirm $1 or Backspace / B to cancel"
            } else {
                "Checking $1 payment"
            }
        } else {
            message
        };
        json!({"enabled":self.ledger.is_some(),"ready":ready,"stage":stage,"message":message,
            "entry":order.is_some_and(|o|o.entry),"direct":self.direct,
            "actor":order.map(|o|o.actor),"method":order.map(Order::name),"position":order.map(|o|o.point),
            "price":PRICE,"holders":holders,"receipt":proof})
    }
}

#[cfg(test)]
mod tests;
