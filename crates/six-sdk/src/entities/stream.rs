//! Automatic nearby residency for a plugin's saved prop placements.
use super::*;
use std::collections::HashSet;
use std::time::Instant;
#[cfg(test)]
mod tests;

const LEAVE: f32 = 12.;
const RENEW_INTERVAL: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(2);
const ADMIT: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(super) struct Residency {
    retry: Duration,
    renew_at: Option<Instant>,
    renewals: u32,
}

/// One world per plugin namespace. Drop it on confirmed load, then rebuild
/// from the new slot. Persist only placements, never the stream or receipts.
pub struct WorldStream {
    rows: Vec<Entity>,
    admission: Duration,
}

impl WorldStream {
    /// Each placement needs a unique nonzero key. Core caps simultaneous
    /// instances, so the authored list can exceed the number of live props.
    pub fn new(owner: u64, plans: impl IntoIterator<Item = Placement>) -> Option<Self> {
        let mut keys = HashSet::new();
        let mut rows = Vec::new();
        for p in plans {
            if !keys.insert(p.key) {
                return None;
            }
            rows.push(Entity::new(owner, p)?);
        }
        (owner != 0).then_some(Self {
            rows,
            admission: Duration::ZERO,
        })
    }
    pub fn entities(&self) -> &[Entity] {
        &self.rows
    }
    pub fn get_mut(&mut self, key: u64) -> Option<&mut Entity> {
        self.rows.iter_mut().find(|r| r.placement.key == key)
    }
    pub fn placements(&self) -> impl Iterator<Item = Placement> + '_ {
        self.rows.iter().map(Entity::placement)
    }
    /// For manual management or draining, advance receipts without creating
    /// or extending any instances. Call repeatedly until cleanup completes.
    pub fn poll(&mut self, api: &obj::Entities, elapsed: Duration, drain: bool) {
        for row in &mut self.rows {
            row.poll(api, elapsed);
            if drain && row.state.live() {
                row.remove(api);
            }
        }
    }
    /// Maintain the stream once per tick. Supply a valid world position only
    /// during free roam. None suspends residency changes and renewal. Elapsed
    /// counts active gameplay only, including time spent away from this site.
    pub fn tick(&mut self, api: &obj::Entities, player: Option<Vec3>, elapsed: Duration) {
        self.update(api, player, elapsed, Instant::now());
    }
    fn update(
        &mut self,
        api: &obj::Entities,
        player: Option<Vec3>,
        elapsed: Duration,
        now: Instant,
    ) {
        self.admission = self.admission.saturating_sub(elapsed);
        let player = player.filter(|p| p != &Vec3::ZERO && p.length_sq().is_finite());
        let mut active = 0;
        let mut candidate = None;
        let mut closest = (f32::INFINITY, u64::MAX);
        for (index, row) in self.rows.iter_mut().enumerate() {
            let previous = row.state.stage;
            row.poll(api, elapsed);
            let s = row.state;
            let p = row.placement;
            if !row.inactive() {
                active += 1
            }
            let rt = &mut row.residency;
            rt.retry = rt.retry.saturating_sub(elapsed);
            if previous != s.stage
                && (s.stage == obj::REFUSED || (s.stage == obj::REMOVED && !p.consumed))
            {
                rt.retry = RETRY;
            }
            let Some(player) = player else { continue };
            if s.live() {
                let delta = player - s.position;
                if delta.z.abs() > 4. || delta.length_sq() > LEAVE * LEAVE {
                    row.remove(api);
                    continue;
                }
                // Core expires leases on wall time, even across a pause.
                if rt.renew_at.is_none_or(|deadline| now >= deadline) {
                    let q = obj::Request {
                        op: obj::RENEW,
                        serial: s.serial,
                        model: s.model,
                        ..Default::default()
                    };
                    if (api.submit)(row.owner, p.key, q) == s.serial {
                        rt.renew_at = Some(now + RENEW_INTERVAL);
                        rt.renewals = rt.renewals.saturating_add(1);
                    } else {
                        rt.renew_at = Some(now + RETRY);
                    }
                }
            } else if row.inactive()
                // Leave one poll for the caller to observe a confirmed
                // removal, even for a zero-length respawn cooldown.
                && previous==s.stage
                && row.residency.retry.is_zero()
                && p.available()
                && p.nearby(player)
            {
                let rank = (player.dist_sq_2d(p.point), p.key);
                if rank < closest {
                    candidate = Some(index);
                    closest = rank
                }
            }
        }
        if self.admission.is_zero()
            && active < obj::ENTITY_CAPACITY
            && let Some(i) = candidate
        {
            self.admission = ADMIT;
            let row = &mut self.rows[i];
            if row.spawn(api) {
                row.residency.renew_at = Some(now + RENEW_INTERVAL);
                row.residency.renewals = 0;
            } else {
                row.residency.retry = RETRY;
            }
        }
    }
}
impl Entity {
    /// Accepted heartbeats for the current streamed instance.
    pub fn renewals(&self) -> u32 {
        self.residency.renewals
    }
}
