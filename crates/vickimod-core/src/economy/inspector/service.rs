//! One-use quotes. Only the sampling thread drives the shared inspector
//! state machine. SDK callbacks copy data and never call into the title.
use super::{Change, Duration, Instant, Key, Stage, Target};
use parking_lot::Mutex;
use std::{collections::VecDeque, sync::LazyLock};
use vickimod_sdk::cash::*;

pub(super) static BROKER: LazyLock<Mutex<Broker>> = LazyLock::new(Default::default);
const FRESH: Duration = Duration::from_secs(2);

struct Offer {
    token: u64,
    at: Instant,
    target: Target,
    epoch: u64,
}
#[derive(Default)]
pub(super) struct Broker {
    serial: u64,
    offer: Option<Offer>,
    active: Option<Receipt>,
    history: VecDeque<Receipt>,
}
impl Broker {
    pub(super) fn active_request(&self) -> Option<(u64, i64)> {
        self.active.map(|r| (r.ticket, r.delta))
    }
    fn quote(&self, now: Instant) -> Quote {
        let Some(o) = &self.offer else {
            return Quote::default();
        };
        if self.active.is_some() || now.duration_since(o.at) >= FRESH {
            return Quote::default();
        }
        Quote {
            token: o.token,
            cash: o.target.held.cash.unwrap_or_default(),
            limit: o.target.caps[0].unwrap_or_default(),
            actor: o.target.actor as u32,
            inventory: o.target.inventory,
            max_change: super::super::native::MAX_CHANGE,
        }
    }
    fn request(&mut self, now: Instant, token: u64, delta: i64) -> u64 {
        let q = self.quote(now);
        if token == 0 || token != q.token || q.resulting_cash(delta).is_none() {
            return 0;
        }
        self.active = Some(Receipt {
            ticket: token,
            delta,
            status: QUEUED,
            native_id: 0,
        });
        token
    }
    pub(super) fn begin(
        &mut self,
        now: Instant,
        target: Option<&Target>,
        epoch: Option<u64>,
        key: Key,
    ) -> Key {
        // Remove the offer even for manual input. No requests can slip
        // between validation and the call into the game.
        let offer = self.offer.take();
        if let Some(r) = self.active
            && r.status == QUEUED
        {
            if let Some(o) = offer
                && o.token == r.ticket
                && Some(&o.target) == target
                && Some(o.epoch) == epoch
                && now.duration_since(o.at) < FRESH
                && key == Key::None
                && let Some(change) = Change::new(r.delta)
            {
                return Key::Arm(change);
            }
            return Key::Cancel;
        }
        key
    }
    pub(super) fn finish(
        &mut self,
        now: Instant,
        target: Option<Target>,
        epoch: Option<u64>,
        stage: &Stage,
    ) -> &'static str {
        if let Some(mut r) = self.active.take() {
            r.status = match stage {
                Stage::Armed { .. } => CONFIRMING,
                Stage::Pending { tx, .. } => {
                    r.native_id = *tx;
                    SUBMITTED
                }
                Stage::Locked => UNCERTAIN,
                Stage::Idle if r.status == SUBMITTED => OBSERVED,
                Stage::Idle => CANCELLED,
            };
            if matches!(r.status, CONFIRMING | SUBMITTED) {
                self.active = Some(r);
                return "Mod | ";
            }
            self.history.push_front(r);
            self.history.truncate(32);
        }
        if matches!(stage, Stage::Idle)
            && let (Some(target), Some(epoch)) = (target, epoch)
        {
            self.serial = self.serial.wrapping_add(1).max(1);
            self.offer = Some(Offer {
                token: self.serial,
                at: now,
                target,
                epoch,
            });
        }
        ""
    }
    fn poll(&self, id: u64) -> Receipt {
        self.active
            .iter()
            .chain(self.history.iter())
            .find(|r| r.ticket == id)
            .copied()
            .unwrap_or_default()
    }
}
extern "system" fn quote() -> Quote {
    BROKER.lock().quote(Instant::now())
}
extern "system" fn request(token: u64, delta: i64) -> u64 {
    BROKER.lock().request(Instant::now(), token, delta)
}
extern "system" fn poll(ticket: u64) -> Receipt {
    BROKER.lock().poll(ticket)
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_cash_v1() -> *const CashApiV1 {
    static API: CashApiV1 = CashApiV1 {
        size: size_of::<CashApiV1>() as u32,
        version: 1,
        quote,
        request,
        poll,
    };
    crate::validation_api(&API)
}

#[cfg(test)]
mod tests {
    use super::super::{Inspector, tests::target};
    use super::*;
    #[test]
    fn single_use_request_requires_later_enter_then_observation() {
        for delta in [-25, 5, 100] {
            let mut b = Broker::default();
            let mut i = Inspector::default();
            let now = Instant::now();
            let active = Some(9);
            let mut frame = |broker: &mut Broker, n, key| {
                let t = Some(target(n));
                let k = broker.begin(now, t.as_ref(), active, key);
                i.step(now, t.clone(), active, k, |_, c| {
                    assert_eq!(key, Key::Confirm);
                    assert_eq!(c.delta(), delta);
                    Some(17)
                });
                broker.finish(now, t, active, &i.stage);
            };
            frame(&mut b, 25, Key::None);
            let id = b.quote(now).token;
            assert_ne!(id, 0);
            for invalid in [0, 101, -26, i64::MIN] {
                assert_eq!(b.request(now, id, invalid), 0);
            }
            assert_eq!(b.request(now, id, delta), id);
            assert_eq!(b.request(now, id, delta), 0);
            frame(&mut b, 25, Key::None);
            assert_eq!(b.poll(id).status, CONFIRMING);
            frame(&mut b, 25, Key::Confirm);
            assert_eq!(b.poll(id).status, SUBMITTED);
            frame(&mut b, 25 + delta, Key::None);
            assert_eq!(
                b.poll(id),
                Receipt {
                    ticket: id,
                    delta,
                    status: OBSERVED,
                    native_id: 17
                }
            );
            assert_eq!(b.request(now, id, delta), 0);
        }
    }
    #[test]
    fn stale_wrong_or_conflicting_requests_do_not_arm() {
        let mut b = Broker::default();
        let now = Instant::now();
        for (n, epoch, key) in [
            (2, Some(1), Key::None),
            (1, None, Key::None),
            (1, Some(1), Key::Confirm),
            (1, Some(2), Key::None),
        ] {
            b.finish(now, Some(target(1)), Some(1), &Stage::Idle);
            let id = b.quote(now).token;
            assert_eq!(b.request(now + FRESH, id, 1), 0);
            assert_eq!(b.request(now, id, 1), id);
            assert_eq!(b.begin(now, Some(&target(n)), epoch, key), Key::Cancel);
            b.finish(now, None, None, &Stage::Idle);
            assert_eq!(b.poll(id).status, CANCELLED);
        }
    }
}
