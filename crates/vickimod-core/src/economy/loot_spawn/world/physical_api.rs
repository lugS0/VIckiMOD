//! A mod-managed manifest can only be retrieved for the original serial.
//! No script handle or native inventory pointer leaves this module.
use super::*;
use physical::{Manifest, Snapshot};
use vickimod_sdk::loot::FILLABLE_BAG;

impl State {
    pub(super) fn invalidate_bag(&mut self) {
        self.initialized_inventory = None;
        self.physical.bound = false;
        if self.fill.attempted() {
            self.logs
                .push_back("physical_bag lost binding after fill".into());
        }
        self.fill.invalidate();
    }
    pub(super) fn physical_read(&self, now: Instant, epoch: u64, revision: u64) -> Snapshot {
        let mut out = self.physical;
        out.status = self.stage;
        out.present = out.serial != 0
            && self.stage == VISIBLE
            && self
                .request
                .is_some_and(|q| q.epoch == epoch && q.revision == revision)
            && self.observed.is_some_and(|(at, _)| {
                now.checked_duration_since(at)
                    .is_some_and(|d| d < Duration::from_millis(500))
            });
        out.bound &= out.present || self.stage == REMOVED;
        out.consumed &= self.stage == REMOVED;
        out
    }
    pub(super) fn remove_physical(
        &mut self,
        serial: u64,
        collect: bool,
        now: Instant,
        epoch: u64,
        revision: u64,
    ) -> bool {
        let snap = self.physical_read(now, epoch, revision);
        if serial == 0
            || self.handoff.released()
            || snap.serial != serial
            || !matches!(self.stage, WAITING | PLACED | VISIBLE)
            || collect && (!snap.present || snap.manifest.model_item == FILLABLE_BAG)
        {
            return false;
        }
        self.physical.consumed = collect;
        self.cancel();
        true
    }
}
extern "system" fn read() -> Snapshot {
    STATE
        .lock()
        .physical_read(Instant::now(), accounts::epoch(), host::economy_revision())
}
extern "system" fn spawn(m: Manifest, p: Vec3) -> u64 {
    if !m.valid() || !host::economy_current() {
        return 0;
    }
    let mut s = STATE.lock();
    if !s.resolution.model_previews || !s.begin(m.model_item, p, Instant::now()) {
        return 0;
    }
    s.physical = Snapshot {
        serial: s.resolution.serial,
        manifest: m,
        ..Default::default()
    };
    s.physical.serial
}
extern "system" fn remove(serial: u64, collect: bool) -> bool {
    if collect && !host::economy_current() {
        return false;
    }
    STATE.lock().remove_physical(
        serial,
        collect,
        Instant::now(),
        accounts::epoch(),
        host::economy_revision(),
    )
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_physical_loot_v1() -> *const physical::ApiV1 {
    static API: physical::ApiV1 = physical::ApiV1 {
        size: size_of::<physical::ApiV1>() as u32,
        version: 1,
        read,
        spawn,
        remove,
    };
    if crate::economy::managed_playground()
        && std::env::var("VICKIMOD_SITE_COLLECTION_TEST").as_deref() == Ok("1")
        && std::env::var("VICKIMOD_LOOT_MODEL_PREVIEWS").as_deref() == Ok("1")
    {
        &API
    } else {
        std::ptr::null()
    }
}
