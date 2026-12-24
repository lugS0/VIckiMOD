//! A validation-only, standalone native storefront with a single paid member.
mod host;
mod provider;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::time::Duration;
use vickimod_sdk::{
    buckme,
    entities::{
        WorldStream,
        components::{self, Access, Purchase, Site, State},
    },
    loot_spawn::{trial, world::physical},
    math::Vec3,
    native_objects,
    payments::{Checkout, Method, Status},
    world::Frame,
};

const NAMESPACE: u64 = 0x776f_726b_7368_6f70;
const ANCHOR: Vec3 = Vec3::new(-1286.9064, 212.80574, 1.09598);
const HEADING: f32 = 216.95683;

fn site(model: u64) -> Option<Site> {
    let mut rows = components::compile(
        include_bytes!("../workshop.json"),
        ANCHOR,
        HEADING,
        |name| (name == "vickimod_workshop_counter").then_some(model),
    )
    .ok()?;
    let row = rows.pop()?;
    (rows.is_empty() && row.price() == Some((Method::Checking, 1)) && row.manifest().is_some())
        .then_some(row)
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct Saved {
    workshop_v1: State,
}

/// Live handles, checkout receipts and pickup serials always stay in memory.
struct Shop {
    site: Site,
    world: WorldStream,
    state: State,
    checkout: Checkout,
    label: u32,
    next_key: u64,
    order: Option<Purchase>,
    inspect: extern "system" fn() -> trial::BagView,
    delivery: Option<Delivery>,
}
struct Delivery {
    id: u64,
    counter: u64,
    point: Vec3,
    waiting: bool,
}

impl Shop {
    fn new(
        site: Site,
        checkout: Checkout,
        label: u32,
        inspect: extern "system" fn() -> trial::BagView,
    ) -> Option<Self> {
        Some(Self {
            world: WorldStream::new(NAMESPACE, [site.placement])?,
            state: site.initial(),
            site,
            checkout,
            label,
            next_key: 0,
            order: None,
            inspect,
            delivery: None,
        })
    }

    fn restore(&mut self, saved: Option<Saved>) -> bool {
        self.checkout.invalidate();
        self.order = None;
        self.delivery = None;
        let state = saved.map_or_else(|| self.site.initial(), |s| s.workshop_v1);
        if !self.site.valid(&state) {
            return false;
        }
        let Some(world) = WorldStream::new(NAMESPACE, [self.site.placement]) else {
            return false;
        };
        self.state = state;
        self.world = world;
        true
    }

    fn saved(&self) -> Saved {
        Saved {
            workshop_v1: self.state,
        }
    }

    fn update(&mut self, api: &native_objects::Entities, player: Option<Vec3>, dt: Duration) {
        self.world.tick(api, player, dt);
        if let Some(order) = self.order {
            if matches!(self.checkout.poll(order.id()), Some(Status::Pending)) {
                return;
            }
            self.site.settle(&mut self.state, order, &mut self.checkout);
            self.order = None;
        }
    }

    fn prompt(&self, f: Frame) -> Option<&str> {
        let entity = self.world.entities().first()?;
        if !self.site.live(entity, f.position) {
            return None;
        }
        match self.site.access(&self.state, f.actor) {
            Access::Purchase => Some(&self.site.label),
            Access::Allowed
                if self.empty(f.actor)
                    && drop_point(f.position, entity.snapshot().position).is_some() =>
            {
                Some("Claim Workshop bag once")
            }
            _ => None,
        }
    }

    fn empty(&self, actor: u8) -> bool {
        let v = (self.inspect)();
        v.trial.actor == u32::from(actor)
            && v.trial.status == trial::NEED_BAG
            && v.reason == trial::NO_EQUIPMENT
            && v.containers == [0; 2]
            && v.counts == [[0; 6]; 2]
    }

    // Withdraw the offer permanently on lost contact. A later return to the
    // same spot, character or replacement model cannot resume this request.
    fn handoff(&mut self, current: Option<Frame>, bag: physical::Snapshot) -> Option<u64> {
        let d = self.delivery.as_ref().filter(|d| d.waiting)?;
        let entity = &self.world.entities()[0];
        let valid = bag.serial == d.id
            && Some(bag.manifest) == self.site.manifest()
            && entity.snapshot().serial == d.counter
            && current.is_some_and(|f| {
                Some(f.actor) == self.state.owner()
                    && self.site.live(entity, f.position)
                    && (1.0..=9.).contains(&f.position.dist_sq_2d(d.point))
                    && (f.position.z - d.point.z).abs() <= 2.
                    && self.empty(f.actor)
            });
        if valid && !(bag.present && bag.bound) {
            return None;
        }
        let d = self.delivery.as_mut()?;
        d.waiting = false;
        valid.then_some(d.id)
    }

    /// Called only for the active counter's physical Loot edge. Submission
    /// queues a request. Only Core can approve the debit in its review UI.
    fn interact(&mut self, f: Frame, bags: &physical::ApiV1) -> &'static str {
        let entity = &self.world.entities()[0];
        if !self.site.live(entity, f.position) {
            return "Workshop unavailable";
        }
        match self.site.access(&self.state, f.actor) {
            Access::Purchase => {
                let Some(key) = self.next_key.checked_add(1) else {
                    return "Order limit reached";
                };
                self.next_key = key;
                let Some(order) = buckme::Request::new(
                    key,
                    f.actor.into(),
                    -1,
                    self.label,
                    &self.site.label,
                    buckme::ICON_STOREFRONT,
                )
                .and_then(|q| {
                    self.site.prepare(
                        &mut self.state,
                        entity,
                        f.position,
                        f.actor,
                        &mut self.checkout,
                        q,
                    )
                }) else {
                    return "Workshop checkout unavailable";
                };
                self.order = Some(order);
                if self.checkout.submit(order.id()) == Some(Status::Pending) {
                    "Review $1 in F11 under Money > BuckMe"
                } else {
                    self.site.settle(&mut self.state, order, &mut self.checkout);
                    self.order = None;
                    "Workshop request unavailable"
                }
            }
            Access::Allowed => {
                if !self.empty(f.actor) {
                    return "Both bag slots must be empty";
                }
                let Some(point) = drop_point(f.position, entity.snapshot().position) else {
                    return "Stand 3.5 to 5 m from the counter";
                };
                let Some(loot) = self
                    .site
                    .reserve(&mut self.state, entity, f.position, f.actor)
                else {
                    return "Workshop bag unavailable";
                };
                let serial = (bags.spawn)(loot.manifest(), point);
                // The guarded state is locked before submission. Only zero
                // confirms synchronous refusal. Never replay accepted work.
                if !self.site.finish(&mut self.state, loot, serial != 0) || serial == 0 {
                    return "Workshop bag unavailable";
                }
                self.delivery = Some(Delivery {
                    id: serial,
                    point,
                    counter: entity.snapshot().serial,
                    waiting: true,
                });
                "Workshop bag requested. Stand still"
            }
            _ => "Workshop unavailable",
        }
    }
}

fn drop_point(player: Vec3, counter: Vec3) -> Option<Vec3> {
    let distance = counter.dist_sq_2d(player).sqrt();
    (3.5..=5.).contains(&distance).then(|| {
        let mut p = player + (counter - player).scale(2.4 / distance);
        p.z = counter.z + 0.10;
        p
    })
}
