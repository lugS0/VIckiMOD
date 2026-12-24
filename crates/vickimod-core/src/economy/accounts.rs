//! A mod requests observations by reading the optional ABI. Only the
//! title thread samples. Reading never opens the diagnostic or write path.
use super::{BANK, Observation, SAVINGS, WALLET};
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering::*},
    time::{Duration, Instant},
};
use vickimod_sdk::accounts::{Account, AccountsApiV1, CHARACTER, SHARED, Snapshot, UNVERIFIED};

static REQUESTED: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicU64 = AtomicU64::new(1);
static CACHE: Mutex<Option<Sample>> = Mutex::new(None);
pub(super) fn requested() -> bool {
    REQUESTED.load(Relaxed)
}
pub(super) fn epoch() -> u64 {
    EPOCH.load(Acquire)
}
pub(crate) fn invalidate() {
    EPOCH.fetch_add(1, Release);
}

pub(super) fn snapshot(o: &Observation) -> Option<Snapshot> {
    let s = o.result.as_ref().ok()?;
    let h = s.held?;
    if !o.actor.is_campaign_protagonist() || s.inventory >> 24 != 0xC0 {
        return None;
    }
    Some(Snapshot {
        inventory: s.inventory,
        actor: o.actor as u32,
        cash: Account::new(WALLET, CHARACTER, h.cash, s.wallet),
        chequing: Account::new(BANK, SHARED, h.bank, s.bank),
        savings: Account::new(SAVINGS, UNVERIFIED, h.savings, s.savings),
    })
}

struct Sample {
    epoch: u64,
    revision: u64,
    at: Instant,
    data: Snapshot,
}
impl Sample {
    fn fresh(&self, epoch: u64, revision: u64, now: Instant) -> bool {
        self.epoch == epoch
            && self.revision == revision
            && now.duration_since(self.at) < Duration::from_secs(2)
    }
}
pub(super) fn publish(epoch: u64, revision: u64, at: Instant, o: Option<&Observation>) {
    *CACHE.lock() = o.and_then(snapshot).map(|data| Sample {
        epoch,
        revision,
        at,
        data,
    });
}
extern "system" fn read() -> Snapshot {
    REQUESTED.store(true, Relaxed);
    let guard = CACHE.lock();
    if let Some(sample) = guard.as_ref()
        && sample.fresh(epoch(), crate::host::economy_revision(), Instant::now())
        && crate::host::economy_current()
    {
        sample.data
    } else {
        Snapshot::default()
    }
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_accounts_v1() -> *const AccountsApiV1 {
    static API: AccountsApiV1 = AccountsApiV1 {
        size: size_of::<AccountsApiV1>() as u32,
        version: 1,
        read,
    };
    &API
}

#[cfg(test)]
mod tests {
    use super::super::inspector::tests::sample;
    use super::*;
    use vickimod_sdk::state::OwnerId;
    #[test]
    fn exposes_named_balances_and_invalidation() {
        let mut o = sample(100);
        let data = snapshot(&o).unwrap();
        assert_eq!(data.cash.available_space, 19900);
        assert_eq!(data.chequing.ownership, SHARED);
        assert_eq!(data.savings.ownership, UNVERIFIED);
        assert_eq!(data.savings.available_space, 0);
        assert_eq!(data.savings.path, 0x54A4FBDB);
        let at = Instant::now();
        let cache = Sample {
            at,
            epoch: 2,
            revision: 4,
            data,
        };
        assert!(cache.fresh(2, 4, at));
        assert!(!cache.fresh(3, 4, at));
        assert!(!cache.fresh(2, 5, at));
        assert!(!cache.fresh(2, 4, at + Duration::from_secs(2)));
        o.result.as_mut().unwrap().held.as_mut().unwrap().savings = None;
        assert_eq!(snapshot(&o).unwrap().savings.available_space, -1);
        o.actor = OwnerId::Associate3;
        assert!(snapshot(&o).is_none());
    }
}
