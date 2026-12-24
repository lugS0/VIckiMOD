//! Stable logical addresses, process-unique callback tickets and one shared
//! model request per (script owner, world, model). Only Core sees game handles.
use super::*;

const LEGACY_MAX: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Legacy,
    Entity(u64, u64),
}
impl Route {
    pub(super) fn entity(owner: u64, key: u64) -> Option<Self> {
        (owner != 0 && key != 0).then_some(Self::Entity(owner, key))
    }
}

#[derive(Default)]
pub(super) struct Slot {
    pub(super) route: Option<Route>,
    pub(super) snap: Snapshot,
    pub(super) job: Option<Job>,
}
impl Slot {
    fn reusable(&self) -> bool {
        self.job.is_none() && matches!(self.snap.stage, OFF | REFUSED | REMOVED)
    }

    fn fresh(&self, epoch: u64) -> bool {
        self.job.as_ref().is_some_and(|j| {
            j.epoch == epoch
                && !j.cancel
                && j.deletion.is_none()
                && j.start.elapsed() < LEASE_DURATION
                && j.last.elapsed() <= Duration::from_millis(900)
        })
    }

    fn ready(&mut self) -> bool {
        let Some(j) = self.job.as_mut() else {
            return false;
        };
        if j.next > Instant::now() {
            return false;
        }
        match lease(j.start.elapsed(), j.owner.is_some(), self.snap.stage) {
            Lease::Active => true,
            Lease::Discard => {
                stop(&mut self.snap, REFUSED, 1);
                self.job = None;
                false
            }
            Lease::Quarantine => false,
            Lease::Cleanup => {
                j.cancel = true;
                self.snap.stage = REMOVING;
                self.snap.verified = 0;
                true
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Pool {
    pub(super) enabled: bool,
    world: u64,
    slots: [Slot; ENTITY_CAPACITY + 1],
    serial: usize,
    legacy_count: usize,
    cursor: usize,
    yield_turn: bool,
}

impl Pool {
    // A confirmed restore replaces script state. Abandon all references to
    // the previous world, including quarantined ones, without dereferencing
    // stale native handles or trying to release an old script's resources.
    // Ticket counters remain process-wide to reject delayed callbacks.
    pub(super) fn confirm_world(&mut self, generation: u64) {
        if self.world != generation {
            self.slots = Default::default();
            self.world = generation;
            self.cursor = 0;
            self.yield_turn = false;
        }
    }

    fn index(&self, route: Route) -> Option<usize> {
        if route == Route::Legacy {
            Some(0)
        } else {
            self.slots.iter().position(|s| s.route == Some(route))
        }
    }

    pub(super) fn snapshot(&self, route: Route, epoch: u64) -> Snapshot {
        if !self.enabled {
            return Snapshot::default();
        }
        if let Some(i) = self.index(route)
            && self.slots[i].route.is_some()
        {
            let s = &self.slots[i];
            let mut out = s.snap;
            if !s.fresh(epoch) {
                out.verified = 0;
            }
            return out;
        }
        Snapshot {
            stage: READY,
            ..Default::default()
        }
    }

    pub(super) fn submit(&mut self, route: Route, q: Request, epoch: u64, rev: u64) -> u64 {
        if !self.enabled {
            return 0;
        }
        let now = Instant::now();
        if q.op == CREATE {
            if !available(q.model) {
                return 0;
            }
            // Reuse the exact address, then an empty slot, then the oldest
            // terminal receipt. Never evict a pending job or uncertain result.
            let Some(i) = self.index(route).or_else(|| {
                (1..self.slots.len())
                    .filter(|&i| self.slots[i].reusable())
                    .min_by_key(|&i| self.slots[i].snap.serial)
            }) else {
                return 0;
            };
            if !self.slots[i].reusable() {
                return 0;
            }
            // Keep consecutive 1..=32 receipts for the original v1 service.
            let serial = if route == Route::Legacy {
                if self.legacy_count >= LEGACY_MAX {
                    return 0;
                }
                self.legacy_count += 1;
                self.legacy_count
            } else {
                let Some(next) = self.serial.max(LEGACY_MAX).checked_add(1) else {
                    return 0;
                };
                self.serial = next;
                next
            };
            self.slots[i] = Slot {
                route: Some(route),
                snap: Snapshot {
                    serial: serial as u64,
                    model: q.model,
                    stage: REQUEST,
                    ..Default::default()
                },
                job: Some(Job {
                    q,
                    epoch,
                    rev,
                    owner: None,
                    start: now,
                    next: now,
                    handle: None,
                    task: None,
                    pinned: false,
                    write: true,
                    cancel: false,
                    deletion: None,
                    missing: 0,
                    last: now,
                    submitted: now,
                }),
            };
            return serial as u64;
        }
        let Some(i) = self.index(route) else { return 0 };
        let s = &mut self.slots[i];
        if !s.snap.live()
            || s.snap.serial != q.serial
            || !s.fresh(epoch)
            || matches!(q.op, TRANSFORM | RENEW) && q.model != s.snap.model
        {
            return 0;
        }
        let Some(j) = s.job.as_mut() else { return 0 };
        if q.op == RENEW {
            if route == Route::Legacy
                || j.owner.is_none()
                || j.handle.is_none()
                || !j.pinned
                || j.task.is_some()
                || j.write
            {
                return 0;
            }
            // Retain the original request, last native readback and scheduler
            // deadline. A heartbeat can neither replay nor confirm a write.
            j.start = now;
            return s.snap.serial;
        }
        j.submitted = now;
        j.rev = rev;
        if q.op == DELETE {
            j.cancel = true;
            s.snap.stage = REMOVING;
        } else {
            j.q = q;
            j.write = true;
            s.snap.stage = UPDATING;
        }
        s.snap.verified = 0;
        s.snap.serial
    }

    pub(super) fn legacy_owner(&self, epoch: u64) -> Option<Owner> {
        let s = &self.slots[0];
        if s.snap.live() && s.fresh(epoch) {
            s.job.as_ref()?.owner
        } else {
            None
        }
    }

    pub(super) fn offer(&mut self, submit: impl FnOnce(Option<Owner>, usize) -> bool) {
        // Give pickup, navigation and prompt clients the next tick even at
        // low frame rates where every entity is already due for a callback.
        if std::mem::take(&mut self.yield_turn) {
            return;
        }
        let n = self.slots.len();
        for offset in 0..n {
            let i = (self.cursor + offset) % n;
            let s = &mut self.slots[i];
            if s.ready()
                && let Some(j) = &s.job
            {
                if submit(j.owner, s.snap.serial as usize) {
                    self.cursor = (i + 1) % n;
                    self.yield_turn = true;
                }
                return;
            }
        }
    }

    pub(super) fn lookup(&mut self, serial: usize, owner: Owner) -> Option<(&mut Slot, bool)> {
        let i = self
            .slots
            .iter()
            .position(|s| s.snap.serial == serial as u64)?;
        let current = self.slots[i].job.as_ref()?;
        let shared = self.slots.iter().enumerate().any(|(other, s)| {
            other != i
                && s.job.as_ref().is_some_and(|j| {
                    j.pinned
                        && j.epoch == current.epoch
                        && j.owner == Some(owner)
                        && j.q.model == current.q.model
                })
        });
        Some((&mut self.slots[i], shared))
    }
}

#[cfg(test)]
mod tests;
