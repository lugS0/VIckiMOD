//! Central `CoreHost` state, plugin registry, ownership bus, and C-ABI callbacks.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use parking_lot::Mutex;
use six_sdk::abi::{
    GameClockSnapshot, PlayerKinematics, PluginVTableV1, SIX_CORE_ABI_VERSION, SixCoreApiV1,
    owner_from_u8,
};
use six_sdk::state::{
    AccessDisposition, OwnerId, OwnershipClaim, RelationshipMode, SidecarSaveFile,
    discover_latest_sarc_slot, evaluate_access,
};

use crate::memory::{DetourManager, DetourSpec, find_mapped_title_image};
use crate::title_v1021::{
    ENTRY_LOAD_CLOCK, ENTRY_SAVE_CLOCK, ENTRY_TICK_OVERTIME, RVA_LOAD_CLOCK, RVA_SAVE_CLOCK,
    RVA_TICK_OVERTIME, read_clock_snapshot,
};

static ORIG_TICK_OVERTIME: AtomicUsize = AtomicUsize::new(0);
static ORIG_SAVE_CLOCK: AtomicUsize = AtomicUsize::new(0);
static ORIG_LOAD_CLOCK: AtomicUsize = AtomicUsize::new(0);

struct RegisteredPlugin {
    name: String,
    vtable: PluginVTableV1,
}

unsafe impl Send for RegisteredPlugin {}

pub struct CoreHost {
    title_base: usize,
    mods_root: PathBuf,
    sidecar_dir: PathBuf,
    log_path: PathBuf,
    detours: DetourManager,
    plugins: Vec<RegisteredPlugin>,
    claims: HashMap<u32, OwnershipClaim>,
    relationship: RelationshipMode,
    active_slot: String,
    sidecar: SidecarSaveFile,
    kinematics: PlayerKinematics,
}

impl CoreHost {
    pub fn new(mods_root: PathBuf) -> Self {
        let sidecar_dir = mods_root.join("six_mods").join("saves");
        let log_path = mods_root.join("six_mods").join("logs").join("six_core.log");
        Self {
            title_base: 0,
            mods_root,
            sidecar_dir,
            log_path,
            detours: DetourManager::new(),
            plugins: Vec::new(),
            claims: HashMap::new(),
            relationship: RelationshipMode::SharedPortfolio,
            active_slot: "SARC0000".to_owned(),
            sidecar: SidecarSaveFile::new("SARC0000"),
            kinematics: PlayerKinematics::default(),
        }
    }

    pub fn log(&self, level: u8, msg: &str) {
        if let Some(parent) = self.log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tag = match level {
            0 => "ERR",
            1 => "WRN",
            _ => "INF",
        };
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
        {
            let _ = writeln!(f, "[{tag}] {msg}");
        }
    }

    pub fn register_plugin(&mut self, vtable: PluginVTableV1) -> bool {
        if vtable.abi_version != SIX_CORE_ABI_VERSION || vtable.name_ptr.is_null() {
            return false;
        }
        let name = unsafe { CStr::from_ptr(vtable.name_ptr) }
            .to_string_lossy()
            .into_owned();
        if self.plugins.iter().any(|p| p.name == name) {
            return false;
        }
        self.log(2, &format!("registered plugin: {name}"));
        self.plugins.push(RegisteredPlugin { name, vtable });
        true
    }

    pub fn claim_interior(&mut self, placement_id: u32, claim: OwnershipClaim) -> bool {
        self.claims.insert(placement_id, claim);
        self.sidecar.claims.insert(placement_id, claim);
        true
    }

    pub fn release_interior(&mut self, placement_id: u32) -> bool {
        self.sidecar.claims.remove(&placement_id);
        self.claims.remove(&placement_id).is_some()
    }

    pub fn query_access(&self, placement_id: u32, actor: OwnerId) -> AccessDisposition {
        evaluate_access(self.claims.get(&placement_id), actor, self.relationship)
    }

    pub fn effective_entity_set_override(&self, placement_id: u32) -> Option<u32> {
        self.claims
            .get(&placement_id)
            .and_then(OwnershipClaim::entity_set_override)
    }

    pub fn sync_save_slot(&mut self, data_dir: Option<&Path>) {
        if let Some(dir) = data_dir
            && let Some((slot, _)) = discover_latest_sarc_slot(dir)
            && slot != self.active_slot
        {
            self.switch_slot(&slot);
        }
    }

    pub fn switch_slot(&mut self, slot: &str) {
        self.active_slot = slot.to_owned();
        let path = self.sidecar_dir.join(format!("{slot}.six-mods.json"));
        self.sidecar = SidecarSaveFile::load_or_default(&path, slot);
        self.relationship = self.sidecar.relationship;
        self.claims = self
            .sidecar
            .claims
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();

        if let Ok(cstr) = CString::new(slot) {
            for p in &self.plugins {
                if let Some(cb) = p.vtable.on_save_slot_changed {
                    unsafe { cb(p.vtable.user_data, cstr.as_ptr()) };
                }
            }
        }
    }

    pub fn persist_sidecar(&self) {
        let path = self
            .sidecar_dir
            .join(format!("{}.six-mods.json", self.active_slot));
        let _ = self.sidecar.save_atomic(&path);
    }

    pub fn attach_title(&mut self, base: usize, install_hooks: bool) {
        self.title_base = base;
        self.log(2, &format!("attached mapped title image at {base:#x}"));
        if !install_hooks {
            return;
        }
        let specs = [
            DetourSpec {
                name: "update_overtime",
                target: base + RVA_TICK_OVERTIME,
                entry: ENTRY_TICK_OVERTIME,
                rip_relative: &[],
                hook: hook_tick_overtime as *const () as usize,
                original: &ORIG_TICK_OVERTIME,
            },
            DetourSpec {
                name: "weather_clock_save",
                target: base + RVA_SAVE_CLOCK,
                entry: ENTRY_SAVE_CLOCK,
                rip_relative: &[],
                hook: hook_save_clock as *const () as usize,
                original: &ORIG_SAVE_CLOCK,
            },
            DetourSpec {
                name: "weather_clock_load",
                target: base + RVA_LOAD_CLOCK,
                entry: ENTRY_LOAD_CLOCK,
                rip_relative: &[],
                hook: hook_load_clock as *const () as usize,
                original: &ORIG_LOAD_CLOCK,
            },
        ];
        match self.detours.install_all_atomic(&specs) {
            Ok(n) => self.log(2, &format!("installed {n}/3 v1.0.2.1 detours atomically")),
            Err(e) => self.log(1, &format!("detours skipped (safe fallback): {e}")),
        }
    }

    pub fn dispatch_tick(&self, snap: &GameClockSnapshot) {
        for p in &self.plugins {
            if let Some(cb) = p.vtable.on_tick {
                unsafe { cb(p.vtable.user_data, snap) };
            }
        }
    }

    pub fn mods_root(&self) -> &Path {
        &self.mods_root
    }
}

static HOST: Mutex<Option<CoreHost>> = Mutex::new(None);
static WATCHER_STARTED: AtomicU8 = AtomicU8::new(0);

pub fn with_host<R>(f: impl FnOnce(&mut CoreHost) -> R) -> R {
    let mut guard = HOST.lock();
    let host = guard.get_or_insert_with(|| {
        let root = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.join("mods")))
            .unwrap_or_else(|| PathBuf::from("mods"));
        CoreHost::new(root)
    });
    f(host)
}

pub fn start_watcher_thread() {
    if WATCHER_STARTED.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("six-core-watcher".into())
        .spawn(|| {
            let no_hooks = std::env::var("SIX_CORE_NO_HOOKS").as_deref() == Ok("1");
            for _ in 0..300 {
                if let Some((base, _size)) = find_mapped_title_image() {
                    with_host(|h| h.attach_title(base, !no_hooks));
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        });
}

extern "system" fn hook_tick_overtime(type_idx: u32, dur_sec: f32, persist_after: u8) {
    let orig = ORIG_TICK_OVERTIME.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "system" fn(u32, f32, u8) = unsafe { std::mem::transmute(orig) };
        f(type_idx, dur_sec, persist_after);
    }
    let snap = with_host(|h| read_clock_snapshot(h.title_base));
    if let Some(snap) = snap {
        with_host(|h| h.dispatch_tick(&snap));
    }
}

extern "system" fn hook_save_clock(save_buf: usize) -> i64 {
    let orig = ORIG_SAVE_CLOCK.load(Ordering::Acquire);
    let ret = if orig != 0 {
        let f: extern "system" fn(usize) -> i64 = unsafe { std::mem::transmute(orig) };
        f(save_buf)
    } else {
        0
    };
    with_host(|h| h.persist_sidecar());
    ret
}

extern "system" fn hook_load_clock(save_buf: usize) -> u64 {
    let orig = ORIG_LOAD_CLOCK.load(Ordering::Acquire);
    let ret = if orig != 0 {
        let f: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(orig) };
        f(save_buf)
    } else {
        0
    };
    let data_dir = std::env::var_os("LARP_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("data")))
        });
    with_host(|h| h.sync_save_slot(data_dir.as_deref()));
    ret
}

/// # Safety
/// `vtable` must point to a valid static `PluginVTableV1` whose callbacks stay valid until `on_shutdown`.
pub unsafe extern "system" fn api_register_plugin(vtable: *const PluginVTableV1) -> bool {
    if vtable.is_null() {
        return false;
    }
    with_host(|h| h.register_plugin(unsafe { *vtable }))
}

/// # Safety
/// `ptr` must be readable for `len` bytes.
pub unsafe extern "system" fn api_log_message(level: u8, ptr: *const c_char, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
    let msg = String::from_utf8_lossy(slice);
    with_host(|h| h.log(level, &msg));
}

/// # Safety
/// `out` must be a valid writable pointer to `GameClockSnapshot`.
pub unsafe extern "system" fn api_get_clock_snapshot(out: *mut GameClockSnapshot) -> bool {
    if out.is_null() {
        return false;
    }
    let base = with_host(|h| h.title_base);
    if let Some(snap) = read_clock_snapshot(base) {
        unsafe { *out = snap };
        true
    } else {
        false
    }
}

/// # Safety
/// `out` must be a valid writable pointer to `PlayerKinematics`.
pub unsafe extern "system" fn api_get_player_kinematics(out: *mut PlayerKinematics) -> bool {
    if out.is_null() {
        return false;
    }
    let kin = with_host(|h| h.kinematics);
    unsafe { *out = kin };
    kin.valid
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_claim_personal_interior(
    placement_id: u32,
    original_buyer: u8,
    guest_keys_mask: u8,
    has_override: u8,
    entity_set_override: u32,
) -> bool {
    let claim = OwnershipClaim::Personal {
        original_buyer: owner_from_u8(original_buyer),
        guest_keys_mask,
        entity_set_override: (has_override != 0).then_some(entity_set_override),
    };
    with_host(|h| h.claim_interior(placement_id, claim))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_claim_syndicate_interior(
    placement_id: u32,
    enterprise_hash: u32,
    has_override: u8,
    entity_set_override: u32,
) -> bool {
    let claim = OwnershipClaim::SyndicateEmpire {
        enterprise_hash,
        entity_set_override: (has_override != 0).then_some(entity_set_override),
    };
    with_host(|h| h.claim_interior(placement_id, claim))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_release_interior(placement_id: u32) -> bool {
    with_host(|h| h.release_interior(placement_id))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_query_interior_access(placement_id: u32, actor: u8) -> u8 {
    with_host(|h| h.query_access(placement_id, owner_from_u8(actor)) as u8)
}

/// # Safety
/// `out` must be a valid writable pointer to `u32` when non-null.
pub unsafe extern "system" fn api_get_effective_entity_set_override(
    placement_id: u32,
    out: *mut u32,
) -> bool {
    if out.is_null() {
        return false;
    }
    if let Some(v) = with_host(|h| h.effective_entity_set_override(placement_id)) {
        unsafe { *out = v };
        true
    } else {
        false
    }
}

pub static API_V1: SixCoreApiV1 = SixCoreApiV1 {
    abi_version: SIX_CORE_ABI_VERSION,
    register_plugin: api_register_plugin,
    log_message: api_log_message,
    get_clock_snapshot: api_get_clock_snapshot,
    get_player_kinematics: api_get_player_kinematics,
    claim_personal_interior: api_claim_personal_interior,
    claim_syndicate_interior: api_claim_syndicate_interior,
    release_interior: api_release_interior,
    query_interior_access: api_query_interior_access,
    get_effective_entity_set_override: api_get_effective_entity_set_override,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_registers_plugin_and_arbitrates_ownership() {
        let root = std::env::temp_dir().join("six_core_host_test");
        let _ = fs::remove_dir_all(&root);
        let mut host = CoreHost::new(root.clone());

        let name = CString::new("test_interiors").unwrap();
        let vtable = PluginVTableV1 {
            abi_version: SIX_CORE_ABI_VERSION,
            name_ptr: name.as_ptr(),
            user_data: std::ptr::null_mut(),
            on_tick: None,
            on_save_slot_changed: None,
            on_shutdown: None,
        };
        assert!(host.register_plugin(vtable));
        assert!(!host.register_plugin(vtable));

        assert!(host.claim_interior(
            101,
            OwnershipClaim::Personal {
                original_buyer: OwnerId::Lucia,
                guest_keys_mask: 0,
                entity_set_override: Some(0xBEEF),
            }
        ));
        assert_eq!(
            host.query_access(101, OwnerId::Jason),
            AccessDisposition::OwnerFullAccess
        );
        assert_eq!(host.effective_entity_set_override(101), Some(0xBEEF));
        assert!(host.release_interior(101));
        assert_eq!(
            host.query_access(101, OwnerId::Jason),
            AccessDisposition::UnclaimedNpc
        );

        let _ = fs::remove_dir_all(&root);
    }
}
