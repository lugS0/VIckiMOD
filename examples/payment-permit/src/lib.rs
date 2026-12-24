//! Developer-only example. Buy a personal parking marker on a copied save.
mod host;

use serde::{Deserialize, Serialize};
use vickimod_sdk::{
    buckme::{ICON_GARAGE, Request},
    math::Vec3,
    payments::{Checkout, Method, OrderId, Status},
    world::Station,
};

const CHANNEL: u32 = 0x5045524d;

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Permit {
    #[default]
    Available,
    // If the game saved during checkout, never replay a possible debit.
    Unresolved,
    Reserved(Vec3),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    parking_v1: [Permit; 2],
}

struct Booth {
    checkout: Checkout,
    label: u32,
    next: u64,
    saved: Option<Saved>,
    pending: Option<(OrderId, usize, Vec3)>,
}

impl Booth {
    fn new(checkout: Checkout, label: u32) -> Self {
        Self {
            checkout,
            label,
            next: 0,
            saved: None,
            pending: None,
        }
    }

    fn restore(&mut self, data: Option<Saved>) -> bool {
        self.checkout.invalidate();
        self.pending = None;
        self.saved = data.filter(|s| {
            s.parking_v1.iter().all(|p| {
            !matches!(p, Permit::Reserved(point) if Station::new(CHANNEL, 1, *point).is_none())
        })
        });
        self.saved.is_some()
    }

    fn permit(&self, actor: usize) -> Option<Permit> {
        self.saved.as_ref()?.parking_v1.get(actor).copied()
    }

    fn buy(&mut self, actor: usize, point: Vec3) -> Option<OrderId> {
        if self.pending.is_some() || self.permit(actor) != Some(Permit::Available) {
            return None;
        }
        Station::new(CHANNEL, 1, point)?;
        self.next = self.next.checked_add(1)?;
        let request = Request::new(
            self.next,
            actor as u32,
            -1,
            self.label,
            "Parking permit",
            ICON_GARAGE,
        )?;
        let order = self.checkout.prepare(Method::Checking, request)?;
        if self.checkout.submit(order) != Some(Status::Pending) {
            return None;
        }
        self.saved.as_mut()?.parking_v1[actor] = Permit::Unresolved;
        self.pending = Some((order, actor, point));
        Some(order)
    }

    fn advance(&mut self) {
        let Some((order, actor, point)) = self.pending else {
            return;
        };
        let result = match self.checkout.poll(order) {
            Some(Status::Pending) => return,
            Some(Status::Cancelled | Status::Rejected) => Permit::Available,
            Some(Status::Matched) if self.checkout.take_settlement(order).is_some() => {
                Permit::Reserved(point)
            }
            _ => Permit::Unresolved,
        };
        if let Some(saved) = self.saved.as_mut() {
            saved.parking_v1[actor] = result;
        }
        self.pending = None;
    }
}

#[cfg(test)]
mod tests;
