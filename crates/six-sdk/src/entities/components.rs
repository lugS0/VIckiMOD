//! Data-driven native prop sites. Compile trusted model names into placements,
//! then store one [State] per site in the plugin's synchronized save component.
//! An unresolved delivery stays locked across restores. Only [Site::settle]
//! can turn a paid site into an owned one.
use super::{Entity, Placement, Vec3};
use crate::buckme;
use crate::loot_spawn::world::physical::Manifest;
use crate::payments::{Checkout, Method, Operation, OrderId, Status};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

mod schema;
pub use schema::compile;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Denied,
    Purchase,
    Locked,
    Consumed,
}

#[derive(Debug, Clone, Copy)]
enum Policy {
    Anyone,
    Actor(u8),
    Owner(u8),
    Paid(Method, i64),
    Grant(u8),
}

#[derive(Clone, Debug)]
pub struct Site {
    pub name: String,
    pub label: String,
    pub placement: Placement,
    policy: Policy,
    bag: Option<Manifest>,
    fingerprint: [u8; 16],
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Activity {
    Ready,
    Paying,
    Delivering,
    Consumed,
}

/// Persistent state. Pending work restores locked, with no usable runtime
/// token. Always validate against the corresponding compiled site on load.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    fingerprint: [u8; 16],
    // A damaged record missing this field must not make a purchased
    // placement available for a second debit. Explicit null means unowned.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    owner: Option<u8>,
    grants: u8,
    activity: Activity,
    #[serde(skip)]
    ticket: u64,
}
impl State {
    pub fn owner(&self) -> Option<u8> {
        self.owner
    }
    pub fn locked(&self) -> bool {
        matches!(self.activity, Activity::Paying | Activity::Delivering)
    }
    pub fn consumed(&self) -> bool {
        self.activity == Activity::Consumed
    }
    fn lock(&mut self, activity: Activity) -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ticket = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        self.ticket = ticket;
        self.activity = activity;
        Some(ticket)
    }
    fn resolve(&mut self, activity: Activity) {
        self.ticket = 0;
        self.activity = activity;
    }
}

/// Runtime-only association between the exact order and the originating prop.
#[derive(Debug, Clone, Copy)]
pub struct Purchase {
    id: OrderId,
    request: buckme::Request,
    serial: u64,
    ticket: u64,
}
impl Purchase {
    pub fn id(self) -> OrderId {
        self.id
    }
    pub fn serial(self) -> u64 {
        self.serial
    }
}

/// Single-use reservation. Keep out of saves, including its native serial.
#[derive(Debug)]
pub struct Loot {
    manifest: Manifest,
    serial: u64,
    ticket: u64,
}
impl Loot {
    pub fn manifest(&self) -> Manifest {
        self.manifest
    }
    pub fn serial(&self) -> u64 {
        self.serial
    }
}

impl Site {
    pub fn initial(&self) -> State {
        State {
            fingerprint: self.fingerprint,
            owner: if let Policy::Owner(actor) = self.policy {
                Some(actor)
            } else {
                None
            },
            grants: if let Policy::Grant(mask) = self.policy {
                mask
            } else {
                0
            },
            activity: Activity::Ready,
            ticket: 0,
        }
    }
    pub fn price(&self) -> Option<(Method, i64)> {
        if let Policy::Paid(method, amount) = self.policy {
            Some((method, amount))
        } else {
            None
        }
    }
    pub fn manifest(&self) -> Option<Manifest> {
        self.bag
    }
    pub fn valid(&self, state: &State) -> bool {
        if state.fingerprint != self.fingerprint
            || state.grants > 3
            || (!matches!(self.policy, Policy::Grant(_)) && state.grants != 0)
            || state.owner.is_some_and(|n| n > 1)
            || (!matches!(self.policy, Policy::Paid(..)) && self.initial().owner != state.owner)
        {
            return false;
        }
        match state.activity {
            Activity::Ready => true,
            Activity::Paying => self.price().is_some() && state.owner.is_none(),
            Activity::Delivering | Activity::Consumed => {
                self.bag.is_some() && (self.price().is_none() || state.owner.is_some())
            }
        }
    }
    /// Set a per-actor permission only for sites explicitly using grants.
    pub fn set_grant(&self, state: &mut State, actor: u8, allow: bool) -> bool {
        if actor > 1
            || !self.valid(state)
            || !matches!(self.policy, Policy::Grant(_))
            || state.locked()
        {
            return false;
        }
        if allow {
            state.grants |= 1 << actor;
        } else {
            state.grants &= !(1 << actor);
        }
        true
    }
    pub fn access(&self, state: &State, actor: u8) -> Access {
        if actor > 1 || !self.valid(state) {
            return Access::Denied;
        }
        if state.locked() {
            return Access::Locked;
        }
        if state.consumed() {
            return Access::Consumed;
        }
        match self.policy {
            Policy::Anyone => Access::Allowed,
            Policy::Actor(n) if actor == n => Access::Allowed,
            Policy::Grant(_) if state.grants & (1 << actor) != 0 => Access::Allowed,
            Policy::Paid(..) if state.owner.is_none() => Access::Purchase,
            Policy::Owner(_) | Policy::Paid(..) if state.owner == Some(actor) => Access::Allowed,
            _ => Access::Denied,
        }
    }
    /// Require a verified nearby binding at this authored site. During a
    /// pending interaction, also compare the serial to the original token.
    pub fn live(&self, entity: &Entity, player: Vec3) -> bool {
        let e = entity.snapshot();
        let p = self.placement;
        entity.can_interact(player)
            && entity.placement().key == p.key
            && e.model == p.model
            && e.frozen == 1
            && e.position.distance(player) <= p.radius
            && e.position.dist_sq_2d(p.point) <= 0.25
            && (e.position.z - p.point.z).abs() <= 1.6
    }
    /// Prepare a quote only. The caller must separately request confirmation
    /// and poll this same ledger. Use a unique order key for each new quote.
    pub fn prepare(
        &self,
        state: &mut State,
        entity: &Entity,
        player: Vec3,
        actor: u8,
        checkout: &mut Checkout,
        request: buckme::Request,
    ) -> Option<Purchase> {
        let (method, amount) = self.price()?;
        if self.access(state, actor) != Access::Purchase
            || !self.live(entity, player)
            || request.actor != u32::from(actor)
            || request.delta != -amount
            || request.memo() != Some(self.label.as_str())
        {
            return None;
        }
        let id = checkout.purchase(method, request)?;
        if checkout.status(id) != Some(Status::Prepared) {
            return None;
        }
        let ticket = state.lock(Activity::Paying)?;
        Some(Purchase {
            id,
            request,
            serial: entity.snapshot().serial,
            ticket,
        })
    }
    /// Claim once from the original checkout. Only confirmed rejection or
    /// cancellation permits another attempt. A false return never grants access.
    pub fn settle(&self, state: &mut State, purchase: Purchase, checkout: &mut Checkout) -> bool {
        if !self.valid(state)
            || state.activity != Activity::Paying
            || state.ticket != purchase.ticket
        {
            return false;
        }
        let id = purchase.id;
        match checkout.status(id) {
            Some(Status::Cancelled | Status::Rejected) => {
                state.resolve(Activity::Ready);
                return false;
            }
            Some(Status::Matched) => {}
            _ => return false,
        }
        let Some(receipt) = checkout.receipt(id) else {
            return false;
        };
        if receipt.operation != Operation::Purchase
            || receipt.proof.request != purchase.request
            || Some((receipt.proof.method, -purchase.request.delta)) != self.price()
            || checkout.take_settlement(id) != Some(receipt.proof)
        {
            return false;
        }
        state.owner = Some(purchase.request.actor as u8);
        state.resolve(Activity::Ready);
        true
    }
    /// Lock the saved state before submitting the physical bag exactly once.
    pub fn reserve(
        &self,
        state: &mut State,
        entity: &Entity,
        player: Vec3,
        actor: u8,
    ) -> Option<Loot> {
        if self.access(state, actor) != Access::Allowed || !self.live(entity, player) {
            return None;
        }
        Some(Loot {
            manifest: self.bag?,
            serial: entity.snapshot().serial,
            ticket: state.lock(Activity::Delivering)?,
        })
    }
    /// Pass false only for a synchronous refusal before submission. Any
    /// accepted submission consumes this site's one drop, even on timeout.
    pub fn finish(&self, state: &mut State, loot: Loot, submitted: bool) -> bool {
        if !self.valid(state)
            || state.activity != Activity::Delivering
            || state.ticket != loot.ticket
        {
            return false;
        }
        state.resolve(if submitted {
            Activity::Consumed
        } else {
            Activity::Ready
        });
        true
    }
}
