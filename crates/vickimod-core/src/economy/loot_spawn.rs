//! Recent, independent observations for loot preparation. The title can
//! register an object without creating it and can collect items without
//! spawning a prop. Never map models to items by proximity or timing.
use vickimod_sdk::loot_spawn::Observation;
mod content;
mod trial;
pub(crate) mod world;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
pub(super) use trial::{configure, reports, sample};

struct Pending {
    at: Instant,
    tag: u64,
    config: Option<(u32, u32)>,
}

pub(super) enum Request {
    Object(u64),
    Config(u32),
    Pickup(u32),
    // Opaque per-process equality signal. None means accepted registration.
    Entity {
        at: Instant,
        tag: u64,
        config: Option<(u32, u32)>,
    },
    Rejected(u64),
    Registration {
        flags: [u32; 3],
        accepted: bool,
    },
}

#[derive(Default)]
pub(super) struct Series {
    pub latest: Observation,
    seen: VecDeque<u32>,
    pending: VecDeque<Pending>,
}
impl Series {
    pub fn discard_links(&mut self) {
        self.pending.clear();
    }

    pub fn expire(&mut self, now: Instant) {
        self.pending
            .retain(|p| now.saturating_duration_since(p.at) < Duration::from_secs(2));
    }

    pub fn request(&mut self, q: Request) {
        let s = &mut self.latest;
        match q {
            Request::Rejected(tag) => {
                self.pending.retain(|p| p.tag != tag);
                return;
            }
            Request::Entity { at, tag, config } => {
                // Match at most once, in either order. Registration success
                // and config are observed on independent script calls.
                if let Some(i) = self.pending.iter().position(|p| p.tag == tag)
                    && let Some(prior) = self.pending.remove(i)
                    && prior.config.is_some() != config.is_some()
                    && at.max(prior.at).duration_since(at.min(prior.at)) < Duration::from_secs(2)
                    && let Some((kind, config)) = config.or(prior.config)
                {
                    s.same_entity_links = s.same_entity_links.saturating_add(1);
                    s.last_linked_config = config;
                    s.last_linked_kind = kind;
                } else {
                    if self.pending.len() >= 32 {
                        self.pending.pop_front();
                    }
                    self.pending.push_back(Pending { at, tag, config });
                    return;
                }
            }
            Request::Object(model) if model != 0 => {
                s.object_requests = s.object_requests.saturating_add(1);
                s.last_model = model;
            }
            Request::Config(c) if c != 0 => s.last_config = c,
            Request::Pickup(id) if id != 0 => s.last_pickup = id,
            Request::Registration { flags, accepted } => {
                s.registrations = s.registrations.saturating_add(1);
                s.last_flags = flags;
                s.accepted = s.accepted.saturating_add(u32::from(accepted));
            }
            _ => return,
        }
        s.sequence = s.sequence.saturating_add(1);
    }

    fn remember(&mut self, tx: u32) -> bool {
        if matches!(tx, 0 | u32::MAX) || self.seen.contains(&tx) {
            return false;
        }
        if self.seen.len() >= 64 {
            self.seen.pop_front();
        }
        self.seen.push_back(tx);
        true
    }

    pub fn created(&mut self, tx: u32) {
        if !self.remember(tx) {
            return;
        }
        let s = &mut self.latest;
        s.bag_creations = s.bag_creations.saturating_add(1);
        s.last_container = vickimod_sdk::loot::FILLABLE_BAG;
        s.last_transaction = tx;
        s.last_item = 0;
        s.last_delta = 0;
        s.last_total = 0;
        s.sequence = s.sequence.saturating_add(1);
    }

    pub fn collected(&mut self, tx: u32, container: u32, item: u32, delta: i64, quantity: i64) {
        if !super::bag_item(container)
            || item == 0
            || super::bag_item(item)
            || item == super::CASH
            || delta <= 0
            || quantity < delta
            || quantity > i64::from(i32::MAX)
            || !self.remember(tx)
        {
            return;
        }
        let s = &mut self.latest;
        s.collections = s.collections.saturating_add(1);
        s.last_transaction = tx;
        s.last_container = container;
        s.last_item = item;
        s.last_delta = delta;
        s.last_total = quantity;
        s.sequence = s.sequence.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vickimod_sdk::loot::{FILLABLE_BAG, WEED};
    #[test]
    fn only_fresh_matching_script_entities_link_once_in_either_order() {
        let mut history = Series::default();
        let start = Instant::now();
        let signal = |tag, sec, config| Request::Entity {
            tag,
            at: start + Duration::from_secs(sec),
            config,
        };
        history.request(signal(1, 0, Some((3, 36))));
        history.request(signal(2, 0, None));
        assert_eq!(history.latest.same_entity_links, 0);
        history.request(signal(1, 1, None));
        history.request(signal(2, 1, Some((1, 42))));
        assert_eq!(
            (
                history.latest.same_entity_links,
                history.latest.last_linked_config
            ),
            (2, 42)
        );
        history.request(signal(1, 1, None));
        history.request(signal(1, 3, Some((1, 999))));
        history.request(Request::Rejected(1));
        history.request(signal(1, 3, None));
        assert_eq!(history.latest.same_entity_links, 2);
        for tag in 2..100 {
            history.request(signal(tag, 4, None));
        }
        assert_eq!(history.pending.len(), 32);
        history.expire(start + Duration::from_secs(6));
        assert!(history.pending.is_empty());
        history.request(signal(1, 6, None));
        history.discard_links();
        assert!(history.pending.is_empty());
    }

    #[test]
    fn registration_is_independent_of_observed_item_and_object_requests() {
        let mut history = Series::default();
        history.request(Request::Object(0));
        assert_eq!(history.latest.sequence, 0);
        history.request(Request::Object(42));
        history.request(Request::Pickup(99));
        history.request(Request::Config(123));
        for accepted in [true, false] {
            history.request(Request::Registration {
                flags: [1, 1, 0],
                accepted,
            });
        }
        let sample = history.latest;
        assert_eq!(sample.last_item, 0);
        assert_eq!(
            (
                sample.object_requests,
                sample.registrations,
                sample.accepted
            ),
            (1, 2, 1)
        );
        assert_eq!(
            (sample.last_model, sample.last_pickup, sample.last_config),
            (42, 99, 123)
        );
        assert_eq!(sample.sequence, 5);
    }
    #[test]
    fn reports_are_idempotent_bounded_and_distinguish_stack_totals() {
        let mut history = Series::default();
        history.created(7);
        history.created(7);
        history.collected(7, FILLABLE_BAG, WEED, 1, 2);
        for (quantity, delta) in [(0, 1), (1, -1), (5, 6), (i64::MAX, 1)] {
            history.collected(9, FILLABLE_BAG, WEED, delta, quantity);
        }
        history.collected(9, FILLABLE_BAG, super::super::CASH, 1, 1);
        assert_eq!(
            (history.latest.bag_creations, history.latest.collections),
            (1, 0)
        );
        history.collected(9, FILLABLE_BAG, WEED, 1, 5);
        history.collected(9, FILLABLE_BAG, WEED, 1, 5);
        assert_eq!(
            (history.latest.last_delta, history.latest.last_total),
            (1, 5)
        );
        assert_eq!(history.latest.collections, 1);
        for tx in 10..=120 {
            history.created(tx);
        }
        assert_eq!(history.latest.last_item, 0);
        assert_eq!(history.seen.len(), 64);
    }
}
