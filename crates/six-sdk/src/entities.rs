//! Reusable, plugin-owned prop placements. Serialize only Placement via
//! the mod save component. Entity tracks one runtime incarnation at a time.
use crate::{math::Vec3, native_objects as obj};
use serde::{Deserialize, Serialize};
use std::time::Duration;
pub mod components;
mod stream;
pub use stream::WorldStream;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub key: u64,
    pub model: u64,
    pub point: Vec3,
    pub heading: f32,
    pub frozen: bool,
    /// Zero disables interactions. The plugin binds a key to its own action.
    pub radius: f32,
    /// None makes consumption permanent. Some(0) allows immediate respawn.
    pub respawn_ms: Option<u32>,
    pub consumed: bool,
    pub cooldown_ms: u32,
}

impl Placement {
    fn create(self) -> obj::Request {
        obj::Request {
            op: obj::CREATE,
            serial: 0,
            model: self.model,
            point: self.point,
            heading: self.heading,
            freeze: self.frozen.into(),
        }
    }
    pub fn valid(self) -> bool {
        self.key != 0
            && self.create().valid()
            && (0.0..=8.0).contains(&self.radius)
            && self.cooldown_ms <= self.respawn_ms.unwrap_or_default()
            && (self.consumed || self.cooldown_ms == 0)
    }
    pub fn available(self) -> bool {
        !self.consumed || (self.respawn_ms.is_some() && self.cooldown_ms == 0)
    }
    pub fn nearby(self, player: Vec3) -> bool {
        (4.0..=64.0).contains(&self.point.dist_sq_2d(player))
            && (self.point.z - player.z).abs() <= 2.
    }
}

/// The owner namespace is a stable plugin ID, not an authorization boundary.
/// Keep this value in memory. Reconstruct with new() after a load.
pub struct Entity {
    owner: u64,
    placement: Placement,
    state: obj::Snapshot,
    fraction: Duration,
    residency: stream::Residency,
}

impl Entity {
    pub fn new(owner: u64, placement: Placement) -> Option<Self> {
        if owner == 0 || !placement.valid() {
            return None;
        }
        Some(Self {
            owner,
            placement,
            state: obj::Snapshot {
                model: placement.model,
                position: placement.point,
                heading: placement.heading,
                stage: if placement.consumed {
                    obj::REMOVED
                } else {
                    obj::READY
                },
                ..Default::default()
            },
            fraction: Duration::ZERO,
            residency: Default::default(),
        })
    }
    pub fn placement(&self) -> Placement {
        self.placement
    }
    pub fn snapshot(&self) -> obj::Snapshot {
        self.state
    }
    pub fn inactive(&self) -> bool {
        matches!(self.state.stage, obj::READY | obj::REMOVED | obj::REFUSED)
    }
    pub fn can_interact(&self, player: Vec3) -> bool {
        self.state.live()
            && !self.placement.consumed
            && self.placement.radius > 0.
            && self.state.position.distance(player) <= self.placement.radius
    }
    /// Queue a new incarnation, including explicit respawns after cooldown.
    /// A nonzero receipt still requires polling before interactions.
    pub fn spawn(&mut self, api: &obj::Entities) -> bool {
        if !self.inactive() || !self.placement.available() {
            return false;
        }
        let serial = (api.submit)(self.owner, self.placement.key, self.placement.create());
        if serial == 0 {
            return false;
        }
        self.state = obj::Snapshot {
            serial,
            model: self.placement.model,
            stage: obj::REQUEST,
            position: self.placement.point,
            heading: self.placement.heading,
            ..Default::default()
        };
        true
    }
    pub fn transform(
        &mut self,
        api: &obj::Entities,
        point: Vec3,
        heading: f32,
        frozen: bool,
    ) -> bool {
        let q = obj::Request {
            op: obj::TRANSFORM,
            serial: self.state.serial,
            model: self.placement.model,
            point,
            heading,
            freeze: frozen.into(),
        };
        if !self.state.live()
            || !q.valid()
            || (api.submit)(self.owner, self.placement.key, q) != q.serial
        {
            return false;
        }
        self.state.stage = obj::UPDATING;
        self.state.verified = 0;
        true
    }
    /// Release a live prop without consuming its saved placement.
    pub fn remove(&mut self, api: &obj::Entities) -> bool {
        let q = obj::Request {
            op: obj::DELETE,
            serial: self.state.serial,
            ..Default::default()
        };
        if !self.state.live() || (api.submit)(self.owner, self.placement.key, q) != q.serial {
            return false;
        }
        self.state.stage = obj::REMOVING;
        self.state.verified = 0;
        true
    }
    /// Reserve consumption before the next save. This never grants loot.
    /// An ambiguous removal stays locked. Confirm removal before rewarding.
    pub fn consume(&mut self, api: &obj::Entities, player: Vec3) -> bool {
        if !self.can_interact(player) || !self.remove(api) {
            return false;
        }
        self.placement.consumed = true;
        self.placement.cooldown_ms = self.placement.respawn_ms.unwrap_or_default();
        self.fraction = Duration::ZERO;
        true
    }
    /// Pass only elapsed active gameplay time, once per tick. Neither an
    /// unloaded slot nor an unconfirmed deletion spends its cooldown.
    pub fn poll(&mut self, api: &obj::Entities, elapsed: Duration) {
        if !self.inactive() && self.state.stage != obj::UNCERTAIN {
            self.observe((api.read)(self.owner, self.placement.key));
            return;
        }
        if self.state.stage == obj::REMOVED && self.placement.cooldown_ms > 0 {
            let due = self.fraction.saturating_add(elapsed);
            self.fraction = Duration::from_nanos((due.subsec_nanos() % 1_000_000).into());
            self.placement.cooldown_ms = self
                .placement
                .cooldown_ms
                .saturating_sub(due.as_millis().min(u32::MAX.into()) as u32);
        }
    }
    fn observe(&mut self, s: obj::Snapshot) {
        if s.serial != self.state.serial || s.model != self.placement.model {
            self.state.stage = obj::UNCERTAIN;
            self.state.verified = 0;
            return;
        }
        if s.live() {
            // Persist only a verified pose. Never adopt a different key's data.
            self.placement.point = s.position;
            self.placement.heading = s.heading;
            self.placement.frozen = s.frozen == 1;
            self.placement.consumed = false;
            self.placement.cooldown_ms = 0;
        }
        self.state = s;
    }
}

/// Pick one action target, resolving distance ties by persistent key.
pub fn nearest<'a>(
    player: Vec3,
    entities: impl IntoIterator<Item = &'a Entity>,
) -> Option<&'a Entity> {
    entities
        .into_iter()
        .filter(|e| e.can_interact(player))
        .min_by(|a, b| {
            a.state
                .position
                .distance(player)
                .total_cmp(&b.state.position.distance(player))
                .then_with(|| a.placement.key.cmp(&b.placement.key))
        })
}
