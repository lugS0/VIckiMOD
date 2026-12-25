//! Central `CoreHost` state, plugin registry, ownership bus, and C-ABI callbacks.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};

use parking_lot::Mutex;
use vickimod_sdk::abi::{
    DevInspectorInputV1, DoorIndicatorV1, GameClockSnapshot, MAX_DOOR_INDICATORS,
    MAX_WATCHED_ACTIONS, PlayerKinematics, PlayerVehicleSnapshot, PluginVTableV1,
    VICKIMOD_CORE_ABI_VERSION, VickiModCoreApiV1, WatchedActionV1, owner_from_u8,
    story_gate_from_u8,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::{
    AccessDisposition, OwnerId, OwnershipClaim, RelationshipMode, SidecarSaveFile,
    StoryGateOverride, discover_latest_sarc_slot, evaluate_access,
};

use crate::bridge::{CommandBus, EngineCommand};
use crate::dev_overlay::{DevTabModel, poll_input_for_channel, publish_tab};
use crate::game_thread::{
    GameThreadRequest, ORIG_CHEATS_UPDATE, enqueue_request, hook_cheats_update,
    install_bridge_state, last_probe, live_player_vehicle, live_wanted_level,
    poll_vehicle_spawn_result, poll_watched_actions, request_vehicle_spawn, submit_world_ui,
};
use crate::memory::{DetourManager, DetourSpec};
use crate::title_v1021::{
    ENTRY_LOAD_CLOCK, ENTRY_SAVE_CLOCK, ENTRY_TICK_OVERTIME, RVA_LOAD_CLOCK, RVA_SAVE_CLOCK,
    RVA_TICK_OVERTIME, read_clock_snapshot, read_clock_snapshot_fast,
};

mod character;
mod clock;
mod save_events;

pub(crate) fn economy_current() -> bool {
    !save_events::requested() || save_events::current()
}

pub(crate) fn economy_revision() -> u64 {
    save_events::revision()
}

// Managed saves install a new sidecar only on restore, including a reload
// of the same slot. Transactions, slot deletions and actor changes keep
// the current world. Consumers must also check the save handoff gate.
static WORLD_GENERATION: AtomicU64 = AtomicU64::new(0);
pub(crate) fn world_generation() -> u64 {
    WORLD_GENERATION.load(Ordering::Acquire)
}

// Serialize the single native request with snapshot handoff. Never wait
// for the save worker on the title thread.
pub(crate) fn with_economy_permit<T>(revision: u64, send: impl FnOnce() -> T) -> Option<T> {
    let _permit = save_events::tick_permit()?;
    (revision == economy_revision()).then(send)
}

static ORIG_TICK_OVERTIME: AtomicUsize = AtomicUsize::new(0);
static ORIG_SAVE_CLOCK: AtomicUsize = AtomicUsize::new(0);
static ORIG_LOAD_CLOCK: AtomicUsize = AtomicUsize::new(0);
static FAST_TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static FAST_TITLE_SIZE: AtomicUsize = AtomicUsize::new(0);

pub fn fast_title_image() -> (usize, usize) {
    (
        FAST_TITLE_BASE.load(Ordering::Acquire),
        FAST_TITLE_SIZE.load(Ordering::Acquire),
    )
}

struct RegisteredPlugin {
    name: String,
    vtable: PluginVTableV1,
}

unsafe impl Send for RegisteredPlugin {}

pub struct CoreHost {
    title_base: usize,
    title_size: usize,
    mods_root: PathBuf,
    sidecar_dir: PathBuf,
    log_path: PathBuf,
    pub(crate) region_trace: Option<crate::region_trace::Trace>,
    pub(crate) map_areas: Option<crate::native_map::AreaPublisher>,
    detours: DetourManager,
    features: crate::features::InstallState,
    plugins: Vec<RegisteredPlugin>,
    participants: Vec<save_events::Participant>,
    validation_started: bool,
    claims: HashMap<u32, OwnershipClaim>,
    relationship: RelationshipMode,
    options_story_gate: Option<StoryGateOverride>,
    options_relationship: Option<RelationshipMode>,
    active_slot: String,
    sidecar: SidecarSaveFile,
    kinematics: PlayerKinematics,
    character: character::Tracker,
    kin_dt_accum: f32,
    command_bus: CommandBus,
}

impl CoreHost {
    pub fn new(mods_root: PathBuf) -> Self {
        let sidecar_dir = mods_root.join("vickimod").join("saves");
        let log_path = mods_root
            .join("vickimod")
            .join("logs")
            .join("vickimod_core.log");
        Self {
            title_base: 0,
            title_size: 0,
            mods_root,
            sidecar_dir,
            log_path,
            region_trace: None,
            map_areas: None,
            detours: DetourManager::new(),
            features: Default::default(),
            plugins: Vec::new(),
            participants: Vec::new(),
            validation_started: false,
            claims: HashMap::new(),
            relationship: RelationshipMode::SharedPortfolio,
            options_story_gate: crate::options::current().story_gate,
            options_relationship: crate::options::current().relationship,
            active_slot: "SARC0000".to_owned(),
            sidecar: SidecarSaveFile::new("SARC0000"),
            kinematics: PlayerKinematics::default(),
            character: Default::default(),
            kin_dt_accum: 0.0,
            command_bus: CommandBus::default(),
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
        if vtable.abi_version != VICKIMOD_CORE_ABI_VERSION || vtable.name_ptr.is_null() {
            return false;
        }
        let name = unsafe { CStr::from_ptr(vtable.name_ptr) }
            .to_string_lossy()
            .into_owned();
        if self.plugins.iter().any(|p| p.name == name) {
            return false;
        }
        self.log(2, &format!("registered plugin: {name}"));
        if name == "vickimod_coop" {
            crate::features::disable_story_for_coop();
        }
        self.plugins.push(RegisteredPlugin { name, vtable });
        true
    }

    pub fn claim_interior(&mut self, placement_id: u32, claim: OwnershipClaim) -> bool {
        if self.validation_started {
            self.log(
                2,
                &format!(
                    "deed slot={} placement={placement_id} claim={claim:?}",
                    self.active_slot
                ),
            );
        }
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
        if save_events::requested() {
            return;
        }
        if let Some(dir) = data_dir
            && let Some((slot, _)) = discover_latest_sarc_slot(dir)
            && slot != self.active_slot
        {
            self.switch_slot(&slot);
        }
    }

    pub fn switch_slot(&mut self, slot: &str) {
        let vtables = self.switch_slot_state(slot);
        if let Ok(cstr) = CString::new(slot) {
            for vt in vtables {
                if let Some(cb) = vt.on_save_slot_changed {
                    unsafe { cb(vt.user_data, cstr.as_ptr()) };
                }
            }
        }
    }

    pub fn switch_slot_state(&mut self, slot: &str) -> Vec<PluginVTableV1> {
        let path = self.sidecar_dir.join(format!("{slot}.vickimod.json"));
        self.install_sidecar(slot, SidecarSaveFile::load_or_default(&path, slot));
        self.plugins.iter().map(|p| p.vtable).collect()
    }

    fn install_sidecar(&mut self, slot: &str, sidecar: SidecarSaveFile) {
        self.pause_scripts();
        crate::economy::accounts::invalidate();
        self.character.reset();
        self.kinematics = PlayerKinematics::default();
        self.kin_dt_accum = 0.0;
        slot.clone_into(&mut self.active_slot);
        self.sidecar = sidecar;
        self.relationship = self.sidecar.relationship;
        self.claims = self.sidecar.claims.iter().map(|(&k, &v)| (k, v)).collect();
        WORLD_GENERATION.fetch_add(1, Ordering::Release);
    }

    pub fn persist_sidecar(&self) {
        if save_events::requested() {
            return;
        }
        let path = self
            .sidecar_dir
            .join(format!("{}.vickimod.json", self.active_slot));
        let _ = self.sidecar.save_atomic(&path);
    }

    pub fn attach_title(&mut self, base: usize, install_hooks: bool) {
        self.attach_title_with_size(base, 0, install_hooks);
    }

    pub fn attach_title_with_size(&mut self, base: usize, image_size: usize, install_hooks: bool) {
        if let Some(owner) = clock::CLOCK.claim(base, image_size) {
            let installed = self.attach(base, image_size, install_hooks, owner);
            clock::CLOCK.report_install(installed);
        }
    }

    // None means Core never attempted to install clock detours.
    fn attach(
        &mut self,
        base: usize,
        image_size: usize,
        install_hooks: bool,
        owner: clock::Owner,
    ) -> Option<bool> {
        self.title_base = base;
        self.title_size = image_size;
        FAST_TITLE_BASE.store(base, Ordering::Release);
        FAST_TITLE_SIZE.store(image_size, Ordering::Release);
        if cfg!(feature = "validation") {
            self.log(2, "VIckiMOD Core validation build. Native writes require an isolated validation profile.");
        } else if [
            "VICKIMOD_ECONOMY_CASH_TEST",
            "VICKIMOD_BUCKME_UNIT_TEST",
            "VICKIMOD_LOOT_UNIT_TEST",
            "VICKIMOD_PLAYGROUND_AUTOMATION",
        ]
        .iter()
        .any(|key| std::env::var(key).as_deref() == Ok("1"))
        {
            self.log(
                1,
                "VIckiMOD Core player build ignored validation write flags.",
            );
        }
        self.log(
            2,
            &format!("attached mapped title image at {base:#x} (size={image_size:#x})"),
        );
        if !install_hooks {
            return None;
        }
        let map_debug = vickimod_sdk::map_debug_enabled(&self.mods_root().join("vickimod"));
        crate::dev_overlay::enable_map_debug(map_debug);
        if map_debug {
            self.region_trace = crate::region_trace::Trace::start(self, base, image_size);
        }

        let mut cheats_hooked = false;
        if image_size >= 64 * 1024 * 1024 {
            let (sites, native_count) = unsafe { install_bridge_state(base, image_size) };
            self.log(
                2,
                &format!(
                    "resolved v1.0.2.1 bridge: natives={native_count}, cheats_update={:#x?}, defer={:#x?}",
                    sites.cheats_update, sites.defer_fn
                ),
            );
            if let Some(cu_rva) = sites.cheats_update {
                const ENTRY_CHEATS_UPDATE: &[u8] = &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30];
                let cu_spec = [DetourSpec {
                    name: "cheats_update",
                    target: base + cu_rva,
                    entry: ENTRY_CHEATS_UPDATE,
                    rip_relative: &[],
                    hook: hook_cheats_update as *const () as usize,
                    original: &ORIG_CHEATS_UPDATE,
                }];
                match self.detours.install_all_atomic(&cu_spec) {
                    Ok(_) => {
                        cheats_hooked = true;
                        self.log(2, "installed CheatsUpdate -> Defer(4) game-thread bridge");
                    }
                    Err(e) => self.log(1, &format!("CheatsUpdate detour skipped: {e}")),
                }
            }
        }

        if cheats_hooked {
            match crate::economy::events::install(&mut self.detours, base, image_size) {
                Ok((0, _)) => {}
                Ok((n, routes)) => self.log(2, &format!("installed {n} validation inventory observers and {routes} native route observers")),
                Err(e) => self.log(1, &format!("validation observer setup: {e}")),
            }
        }
        let installed = if owner == clock::Owner::Core {
            Some(self.install_clock_detours(base, cheats_hooked))
        } else {
            let tick = if cheats_hooked {
                "CheatsUpdate"
            } else {
                "overtime fallback"
            };
            self.log(2, &format!("VIcki owns clock detours, tick via {tick}"));
            clock::CLOCK.activate(cheats_hooked);
            None
        };
        let scripts = if cheats_hooked {
            crate::script_context::install(&mut self.detours, base, image_size)
        } else {
            Err("game-thread bridge unavailable".to_owned())
        };
        if cheats_hooked && image_size == 0x0B06_D000 {
            self.features.ready = true;
            self.features.scripts = scripts.is_ok();
            self.refresh_features();
        }
        match scripts.and_then(|()| crate::native_map::AreaPublisher::new(base, image_size)) {
            Ok(publisher) => self.map_areas = Some(publisher),
            Err(reason) => {
                crate::native_map::disable();
                self.log(1, &format!("native map areas unavailable: {reason}"));
            }
        }
        installed
    }

    fn install_clock_detours(&mut self, base: usize, cheats_hooked: bool) -> bool {
        let save_spec = DetourSpec {
            name: "weather_clock_save",
            target: base + RVA_SAVE_CLOCK,
            entry: ENTRY_SAVE_CLOCK,
            rip_relative: &[],
            hook: hook_save_clock as *const () as usize,
            original: &ORIG_SAVE_CLOCK,
        };
        let load_spec = DetourSpec {
            name: "weather_clock_load",
            target: base + RVA_LOAD_CLOCK,
            entry: ENTRY_LOAD_CLOCK,
            rip_relative: &[],
            hook: hook_load_clock as *const () as usize,
            original: &ORIG_LOAD_CLOCK,
        };
        let specs: Vec<DetourSpec<'_>> = if cheats_hooked {
            vec![save_spec, load_spec]
        } else {
            vec![
                DetourSpec {
                    name: "update_overtime",
                    target: base + RVA_TICK_OVERTIME,
                    entry: ENTRY_TICK_OVERTIME,
                    rip_relative: &[],
                    hook: hook_tick_overtime as *const () as usize,
                    original: &ORIG_TICK_OVERTIME,
                },
                save_spec,
                load_spec,
            ]
        };
        let total = specs.len();
        let result = self.detours.install_all_atomic(&specs);
        match &result {
            Ok(n) => self.log(
                2,
                &format!("installed {n}/{total} v1.0.2.1 clock detours atomically"),
            ),
            Err(e) => self.log(1, &format!("clock detours skipped (safe fallback): {e}")),
        }
        result.is_ok()
    }

    pub(crate) fn refresh_features(&mut self) {
        for (level, message) in self.features.install(&mut self.detours, self.title_base) {
            self.log(level, &message);
        }
    }

    pub fn title_base(&self) -> usize {
        self.title_base
    }

    pub fn consume_accum_dt_and_update_kinematics(&mut self, pos: Option<Vec3>, fallback_dt: f32) {
        self.consume_accum_dt_and_update_kinematics_ext(
            pos,
            self.kinematics.heading_deg,
            false,
            fallback_dt,
        );
    }

    pub fn consume_accum_dt_and_update_kinematics_ext(
        &mut self,
        pos: Option<Vec3>,
        heading_deg: f32,
        inside_interior_collision: bool,
        fallback_dt: f32,
    ) {
        let dt = if self.kin_dt_accum > 0.0 {
            std::mem::replace(&mut self.kin_dt_accum, 0.0)
        } else {
            fallback_dt
        };
        self.update_kinematics_ext(pos, heading_deg, inside_interior_collision, dt);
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

    pub fn update_kinematics(&mut self, pos: Option<Vec3>, dt: f32) {
        self.update_kinematics_ext(pos, self.kinematics.heading_deg, false, dt);
    }

    fn pause_scripts(&mut self) {
        crate::features::reset();
        crate::game_thread::prompts::pause();
        crate::script_context::pause();
        if let Some(map) = &mut self.map_areas {
            map.pause();
        }
    }

    pub fn invalidate_player_sample(&mut self) {
        crate::economy::accounts::invalidate();
        if self.kinematics.valid {
            self.pause_scripts();
        }
        self.character.reset();
        self.kinematics.valid = false;
        self.kinematics.inside_interior_collision = false;
    }

    // The game thread samples the player every six frames. Never substitute
    // a camera position, which can be indoors while the player is outside.
    fn advance_sample_age(&mut self, dt: f32) {
        self.kin_dt_accum = (self.kin_dt_accum + dt.clamp(0.0, 0.25)).min(2.0);
        if self.kin_dt_accum > 0.5 {
            self.invalidate_player_sample();
        }
    }

    pub fn update_kinematics_ext(
        &mut self,
        pos: Option<Vec3>,
        heading_deg: f32,
        inside_interior_collision: bool,
        dt: f32,
    ) {
        let Some(pos) = pos else {
            self.invalidate_player_sample();
            return;
        };
        let dt = dt.max(0.001);
        let vel = if self.kinematics.valid {
            let delta = pos - self.kinematics.pos;
            let raw = Vec3::new(delta.x / dt, delta.y / dt, delta.z / dt);
            if raw.length() > 250.0 {
                Vec3::ZERO
            } else {
                raw
            }
        } else {
            Vec3::ZERO
        };
        self.kinematics = PlayerKinematics {
            valid: true,
            pos,
            vel,
            active_actor: self.kinematics.active_actor,
            heading_deg,
            inside_interior_collision,
        };
    }

    pub fn set_active_actor(&mut self, actor: OwnerId) {
        // Retain the v7 callback for hosts without the live game bridge.
        if self.title_base == 0 {
            self.kinematics.active_actor = actor as u8;
        }
    }

    pub fn set_relationship_mode(&mut self, mode: RelationshipMode) {
        self.options_relationship = None;
        self.relationship = mode;
        self.sidecar.relationship = mode;
    }

    pub fn relationship_mode(&self) -> RelationshipMode {
        self.options_relationship.unwrap_or(self.relationship)
    }

    pub fn set_story_gate_override(&mut self, mode: StoryGateOverride) {
        self.options_story_gate = None;
        self.sidecar.story_gate_override = mode;
    }

    pub fn story_gate_override(&self) -> StoryGateOverride {
        self.options_story_gate
            .unwrap_or(self.sidecar.story_gate_override)
    }

    pub fn get_wallet(&self, actor: OwnerId) -> (i64, i64) {
        let w = self
            .sidecar
            .wallets
            .get(&actor)
            .copied()
            .unwrap_or_default();
        (w.dirty_cash, w.clean_buckme)
    }

    pub fn credit_wallet(&mut self, actor: OwnerId, dirty_delta: i64, buckme_delta: i64) -> bool {
        if save_events::synchronized() || dirty_delta < 0 || buckme_delta < 0 {
            return false;
        }
        let w = self.sidecar.wallets.entry(actor).or_default();
        w.dirty_cash = w.dirty_cash.saturating_add(dirty_delta);
        w.clean_buckme = w.clean_buckme.saturating_add(buckme_delta);
        self.trace_wallet("credit", actor);
        true
    }

    pub fn spend_wallet(&mut self, actor: OwnerId, use_buckme: bool, amount: i64) -> bool {
        if save_events::synchronized() {
            return false;
        }
        let w = self.sidecar.wallets.entry(actor).or_default();
        let paid = if use_buckme {
            w.spend_buckme(amount)
        } else {
            w.spend_dirty_cash(amount)
        };
        self.trace_wallet(if paid { "spent" } else { "declined" }, actor);
        paid
    }

    pub fn launder_wallet(&mut self, actor: OwnerId, amount: i64, daily_cap: i64) -> (i64, bool) {
        if save_events::synchronized() {
            return (0, false);
        }
        let w = self.sidecar.wallets.entry(actor).or_default();
        let out = w.launder_daily(amount, daily_cap);
        self.trace_wallet("laundered", actor);
        (out.washed, out.triggered_audit_risk)
    }

    pub fn push_quiet_sms(&mut self, sender: &str, body: &str) {
        self.log(2, &format!("[SMS:{sender}] {body}"));
        self.command_bus.push(EngineCommand::QuietSmsAlert {
            sender: sender.to_owned(),
            body: body.to_owned(),
        });
    }

    pub fn drain_commands(&mut self) -> Vec<EngineCommand> {
        self.command_bus.drain_all()
    }
}

static HOST: Mutex<Option<CoreHost>> = Mutex::new(None);
static WATCHER_STARTED: AtomicU8 = AtomicU8::new(0);

pub fn with_host<R>(f: impl FnOnce(&mut CoreHost) -> R) -> R {
    let mut guard = HOST.lock();
    let host = guard.get_or_insert_with(|| {
        let root = vickimod_sdk::loaded_mods_root("vickimod_core.dll")
            .unwrap_or_else(|| PathBuf::from("mods"));
        CoreHost::new(root)
    });
    f(host)
}

pub fn record_frame_and_dispatch_tick(snap: &GameClockSnapshot) {
    let _permit = if save_events::requested() {
        let Some(permit) = save_events::tick_permit() else {
            return;
        };
        Some(permit)
    } else {
        None
    };
    let mut vtables: [Option<PluginVTableV1>; 8] = [None; 8];
    let mut count = 0usize;
    with_host(|h| {
        h.advance_sample_age(snap.frame_dt);
        for p in &h.plugins {
            if count < vtables.len() {
                vtables[count] = Some(p.vtable);
                count += 1;
            }
        }
    });
    for vt in vtables.into_iter().take(count).flatten() {
        if let Some(cb) = vt.on_tick {
            unsafe { cb(vt.user_data, snap) };
        }
    }
}

pub fn sync_save_slot_background(data_dir: Option<&Path>) {
    if save_events::requested() {
        return;
    }
    let Some(dir) = data_dir else {
        return;
    };
    let Some((slot, _)) = discover_latest_sarc_slot(dir) else {
        return;
    };
    let vtables = with_host(|h| {
        if slot == h.active_slot {
            Vec::new()
        } else {
            h.switch_slot_state(&slot)
        }
    });
    if !vtables.is_empty()
        && let Ok(cstr) = CString::new(slot.as_str())
    {
        for vt in vtables {
            if let Some(cb) = vt.on_save_slot_changed {
                unsafe { cb(vt.user_data, cstr.as_ptr()) };
            }
        }
    }
}

fn resolve_data_dir() -> Option<PathBuf> {
    std::env::var_os("LARP_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("data")))
        })
}

pub fn start_watcher_thread() {
    if WATCHER_STARTED.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("vickimod-core-watcher".into())
        .spawn(|| {
            let _ = crate::options::wait_ready(std::time::Duration::from_millis(150));
            #[cfg(not(test))]
            crate::dev_overlay::start_overlay_thread();
            crate::economy::catalog::init();
            let no_hooks = std::env::var("VICKIMOD_CORE_NO_HOOKS").as_deref() == Ok("1");
            if no_hooks {
                crate::native_map::disable();
            }
            loop {
                if let Some((base, size)) = clock::CLOCK.title_image()
                    && read_clock_snapshot_fast(base, size).is_some()
                    && let Some(owner) = clock::CLOCK.claim(base, size)
                {
                    let installed = with_host(|h| h.attach(base, size, !no_hooks, owner));
                    clock::CLOCK.report_install(installed);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            if save_events::requested() {
                return;
            }
            let data_dir = resolve_data_dir();
            loop {
                sync_save_slot_background(data_dir.as_deref());
                std::thread::sleep(std::time::Duration::from_millis(2500));
            }
        });
}

extern "system" fn hook_tick_overtime(allow_complete: u8) -> u8 {
    let orig = ORIG_TICK_OVERTIME.load(Ordering::Acquire);
    if orig == 0 {
        return 0;
    }
    let f: extern "system" fn(u8) -> u8 = unsafe { std::mem::transmute(orig) };
    let ret = f(allow_complete);
    post_overtime();
    ret
}

fn post_overtime() {
    let (base, size) = fast_title_image();
    let snap = read_clock_snapshot_fast(base, size);
    if let Some(snap) = snap {
        record_frame_and_dispatch_tick(&snap);
    }
}

extern "system" fn hook_save_clock(save_buf: usize) -> i64 {
    let orig = ORIG_SAVE_CLOCK.load(Ordering::Acquire);
    let ret = if orig != 0 {
        let f: extern "system" fn(usize) -> i64 = unsafe { std::mem::transmute(orig) };
        clock::CLOCK.save(|| f(save_buf))
    } else {
        0
    };
    post_save();
    ret
}

fn post_save() {
    with_host(|h| h.persist_sidecar());
}

fn pre_load() {
    save_events::loading();
    with_host(CoreHost::pause_scripts);
}

extern "system" fn hook_load_clock(save_buf: usize) -> u64 {
    pre_load();
    let orig = ORIG_LOAD_CLOCK.load(Ordering::Acquire);
    let ret = if orig != 0 {
        let f: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(orig) };
        clock::CLOCK.load(|| f(save_buf))
    } else {
        0
    };
    post_load();
    ret
}

fn post_load() {
    if save_events::requested() {
        return;
    }
    let data_dir = resolve_data_dir();
    sync_save_slot_background(data_dir.as_deref());
}

/// # Safety
/// `vtable` must point to a valid static `PluginVTableV1` whose callbacks stay valid until `on_shutdown`.
pub unsafe extern "system" fn api_register_plugin(vtable: *const PluginVTableV1) -> bool {
    if vtable.is_null() {
        return false;
    }
    let vt = unsafe { *vtable };
    if save_events::requested()
        && !vt.name_ptr.is_null()
        && matches!(
            unsafe { CStr::from_ptr(vt.name_ptr) }.to_bytes(),
            b"vickimod_interiors" | b"vickimod_properties"
        )
    {
        // These older plugins manage their own live files on slot changes.
        save_events::reject_registration();
        return false;
    }
    let (ok, slot) = with_host(|h| (h.register_plugin(vt), h.active_slot.clone()));
    if ok
        && !save_events::requested()
        && let Some(cb) = vt.on_save_slot_changed
        && let Ok(cslot) = CString::new(slot.as_str())
    {
        unsafe { cb(vt.user_data, cslot.as_ptr()) };
    }
    ok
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
    let kin = with_host(|h| h.player_sample());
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

/// # Safety
/// `out` must be writable for `cap` bytes when `cap > 0`.
pub unsafe extern "system" fn api_get_mods_root_utf8(out: *mut u8, cap: usize) -> usize {
    with_host(|h| {
        let s = h.mods_root().to_string_lossy();
        let bytes = s.as_bytes();
        if !out.is_null() && cap > 0 {
            let n = bytes.len().min(cap);
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, n) };
        }
        bytes.len()
    })
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_get_relationship_mode() -> u8 {
    with_host(|h| h.relationship_mode() as u8)
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_relationship_mode(mode: u8) {
    let rel = if mode == 1 {
        RelationshipMode::EstrangedSplit
    } else {
        RelationshipMode::SharedPortfolio
    };
    with_host(|h| h.set_relationship_mode(rel));
}

/// # Safety
/// `out_dirty` and `out_buckme` must be valid writable pointers when non-null.
pub unsafe extern "system" fn api_get_wallet(
    actor: u8,
    out_dirty: *mut i64,
    out_buckme: *mut i64,
) -> bool {
    let (dirty, buckme) = with_host(|h| h.get_wallet(owner_from_u8(actor)));
    if !out_dirty.is_null() {
        unsafe { *out_dirty = dirty };
    }
    if !out_buckme.is_null() {
        unsafe { *out_buckme = buckme };
    }
    !save_events::synchronized()
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_credit_wallet(
    actor: u8,
    dirty_delta: i64,
    buckme_delta: i64,
) -> bool {
    with_host(|h| h.credit_wallet(owner_from_u8(actor), dirty_delta, buckme_delta))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_spend_wallet(actor: u8, currency: u8, amount: i64) -> bool {
    with_host(|h| h.spend_wallet(owner_from_u8(actor), currency != 0, amount))
}

/// # Safety
/// `out_washed` and `out_audit` must be valid writable pointers when non-null.
pub unsafe extern "system" fn api_launder_wallet(
    actor: u8,
    amount: i64,
    daily_cap: i64,
    out_washed: *mut i64,
    out_audit: *mut bool,
) -> bool {
    let (washed, audit) = with_host(|h| h.launder_wallet(owner_from_u8(actor), amount, daily_cap));
    if !out_washed.is_null() {
        unsafe { *out_washed = washed };
    }
    if !out_audit.is_null() {
        unsafe { *out_audit = audit };
    }
    !save_events::synchronized()
}

/// # Safety
/// `sender_ptr` and `body_ptr` must be readable for `sender_len` and `body_len` bytes respectively.
pub unsafe extern "system" fn api_push_quiet_sms(
    sender_ptr: *const c_char,
    sender_len: usize,
    body_ptr: *const c_char,
    body_len: usize,
) {
    if sender_ptr.is_null() || body_ptr.is_null() || sender_len == 0 || body_len == 0 {
        return;
    }
    let sender = String::from_utf8_lossy(unsafe {
        std::slice::from_raw_parts(sender_ptr.cast::<u8>(), sender_len)
    });
    let body = String::from_utf8_lossy(unsafe {
        std::slice::from_raw_parts(body_ptr.cast::<u8>(), body_len)
    });
    with_host(|h| h.push_quiet_sms(&sender, &body));
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_teleport_player(pos: Vec3) -> bool {
    enqueue_request(GameThreadRequest::Teleport(pos))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_get_wanted_level() -> u8 {
    live_wanted_level()
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_wanted_level(level: u8) -> bool {
    enqueue_request(GameThreadRequest::SetWanted(level))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_time_of_day(hour: i32, minute: i32, second: i32) -> bool {
    enqueue_request(GameThreadRequest::SetTime {
        hour,
        minute,
        second,
    })
}

/// # Safety
/// `args_ptr` must be readable for `args_len` `u64` entries when `args_len > 0`.
pub unsafe extern "system" fn api_probe_native_async(
    hash: u64,
    args_ptr: *const u64,
    args_len: usize,
) -> bool {
    let args = if !args_ptr.is_null() && args_len > 0 {
        unsafe { std::slice::from_raw_parts(args_ptr, args_len.min(32)) }.to_vec()
    } else {
        Vec::new()
    };
    enqueue_request(GameThreadRequest::ProbeNative { hash, args })
}

/// # Safety
/// `out_hash` and `out_ret` must be valid writable pointers when non-null.
pub unsafe extern "system" fn api_get_last_native_probe(
    out_hash: *mut u64,
    out_ret: *mut [u64; 4],
) -> bool {
    let Some((h, ret)) = last_probe() else {
        return false;
    };
    if !out_hash.is_null() {
        unsafe { *out_hash = h };
    }
    if !out_ret.is_null() {
        unsafe { *out_ret = ret };
    }
    true
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_persist_sidecar_now() {
    with_host(|h| h.persist_sidecar());
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_player_pose(pos: Vec3, heading_deg: f32) -> bool {
    enqueue_request(GameThreadRequest::SetPose { pos, heading_deg })
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_heal_player() -> bool {
    enqueue_request(GameThreadRequest::HealPlayer)
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_active_actor(actor: u8) {
    with_host(|h| h.set_active_actor(owner_from_u8(actor)));
}

/// # Safety
/// `actions_ptr` must be writable for `len` `WatchedActionV1` items when `len > 0`.
pub unsafe extern "system" fn api_poll_input_actions(
    channel_id: u32,
    actions_ptr: *mut WatchedActionV1,
    len: usize,
) -> usize {
    if actions_ptr.is_null() || len == 0 {
        return 0;
    }
    let slice =
        unsafe { std::slice::from_raw_parts_mut(actions_ptr, len.min(MAX_WATCHED_ACTIONS)) };
    poll_watched_actions(channel_id, slice)
}

/// # Safety
/// Pointer parameters must be readable for their respective lengths when non-zero.
pub unsafe extern "system" fn api_submit_world_ui(
    channel_id: u32,
    watched_ptr: *const WatchedActionV1,
    watched_len: usize,
    prompt_ptr: *const c_char,
    prompt_len: usize,
    indicators_ptr: *const DoorIndicatorV1,
    indicators_len: usize,
) -> bool {
    let watched = if !watched_ptr.is_null() && watched_len > 0 {
        unsafe { std::slice::from_raw_parts(watched_ptr, watched_len.min(MAX_WATCHED_ACTIONS)) }
    } else {
        &[]
    };
    let prompt = if !prompt_ptr.is_null() && prompt_len > 0 {
        let bytes =
            unsafe { std::slice::from_raw_parts(prompt_ptr.cast::<u8>(), prompt_len.min(512)) };
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        String::new()
    };
    let indicators = if !indicators_ptr.is_null() && indicators_len > 0 {
        unsafe {
            std::slice::from_raw_parts(indicators_ptr, indicators_len.min(MAX_DOOR_INDICATORS))
        }
    } else {
        &[]
    };
    submit_world_ui(channel_id, watched, &prompt, indicators)
}

/// # Safety
/// `utf8_ptr` must be readable for `utf8_len` bytes when `utf8_len > 0`.
pub unsafe extern "system" fn api_post_hud_notification(
    utf8_ptr: *const c_char,
    utf8_len: usize,
) -> bool {
    if utf8_ptr.is_null() || utf8_len == 0 {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(utf8_ptr.cast::<u8>(), utf8_len.min(512)) };
    let msg = String::from_utf8_lossy(bytes).into_owned();
    enqueue_request(GameThreadRequest::PostHudNotification(msg))
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_get_story_gate_override() -> u8 {
    with_host(|h| h.story_gate_override() as u8)
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_set_story_gate_override(mode: u8) {
    with_host(|h| {
        h.set_story_gate_override(story_gate_from_u8(mode));
        h.persist_sidecar();
    });
}

/// # Safety
/// `out` must be a valid writable pointer to `PlayerVehicleSnapshot`.
pub unsafe extern "system" fn api_get_player_vehicle(out: *mut PlayerVehicleSnapshot) -> bool {
    if out.is_null() {
        return false;
    }
    let snap = live_player_vehicle();
    unsafe { *out = snap };
    snap.in_vehicle
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_request_vehicle_spawn(
    tag: u64,
    model_key: u64,
    pos: Vec3,
    heading_deg: f32,
) -> bool {
    request_vehicle_spawn(tag, model_key, pos, heading_deg)
}

/// # Safety
/// `out_entity_id` must be a valid writable pointer when non-null.
pub unsafe extern "system" fn api_poll_vehicle_spawn_result(
    tag: u64,
    out_entity_id: *mut u32,
) -> i8 {
    match poll_vehicle_spawn_result(tag) {
        Some(Ok(eid)) => {
            if !out_entity_id.is_null() {
                unsafe { *out_entity_id = eid };
            }
            1
        }
        Some(Err(())) => -1,
        None => 0,
    }
}

/// # Safety
/// Safe to call from any registered plugin thread.
pub unsafe extern "system" fn api_despawn_vehicle_by_id(entity_id: u32) -> bool {
    enqueue_request(GameThreadRequest::DespawnVehicle(entity_id))
}

/// # Safety
/// `out` must be a valid writable pointer to `DevInspectorInputV1`.
pub unsafe extern "system" fn api_poll_dev_inspector(
    channel_id: u32,
    out: *mut DevInspectorInputV1,
) -> bool {
    if out.is_null() {
        return false;
    }
    let snap = poll_input_for_channel(channel_id);
    unsafe { *out = snap };
    true
}

/// # Safety
/// String pointer parameters must be readable for their respective byte lengths when non-zero.
pub unsafe extern "system" fn api_publish_dev_inspector(
    channel_id: u32,
    tab_name_ptr: *const c_char,
    tab_name_len: usize,
    status_ptr: *const c_char,
    status_len: usize,
    rows_nl_ptr: *const c_char,
    rows_nl_len: usize,
    selected_row: usize,
    radar_nl_ptr: *const c_char,
    radar_nl_len: usize,
) -> bool {
    let read_utf8 = |ptr: *const c_char, len: usize, cap: usize| -> String {
        if ptr.is_null() || len == 0 {
            return String::new();
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len.min(cap)) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    let tab_name = read_utf8(tab_name_ptr, tab_name_len, 64);
    let status_line = read_utf8(status_ptr, status_len, 256);
    let rows_raw = read_utf8(rows_nl_ptr, rows_nl_len, 4096);
    let radar_raw = read_utf8(radar_nl_ptr, radar_nl_len, 4096);
    let rows: Vec<String> = if rows_raw.is_empty() {
        Vec::new()
    } else {
        rows_raw.lines().map(ToOwned::to_owned).collect()
    };
    let radar_lines: Vec<String> = if radar_raw.is_empty() {
        Vec::new()
    } else {
        radar_raw.lines().map(ToOwned::to_owned).collect()
    };
    publish_tab(
        channel_id,
        DevTabModel {
            tab_name,
            status_line,
            rows,
            selected_row,
            radar_lines,
        },
    );
    true
}

pub static API_V1: VickiModCoreApiV1 = VickiModCoreApiV1 {
    abi_version: VICKIMOD_CORE_ABI_VERSION,
    register_plugin: api_register_plugin,
    log_message: api_log_message,
    get_clock_snapshot: api_get_clock_snapshot,
    get_player_kinematics: api_get_player_kinematics,
    claim_personal_interior: api_claim_personal_interior,
    claim_syndicate_interior: api_claim_syndicate_interior,
    release_interior: api_release_interior,
    query_interior_access: api_query_interior_access,
    get_effective_entity_set_override: api_get_effective_entity_set_override,
    get_mods_root_utf8: api_get_mods_root_utf8,
    get_relationship_mode: api_get_relationship_mode,
    set_relationship_mode: api_set_relationship_mode,
    get_wallet: api_get_wallet,
    credit_wallet: api_credit_wallet,
    spend_wallet: api_spend_wallet,
    launder_wallet: api_launder_wallet,
    push_quiet_sms: api_push_quiet_sms,
    teleport_player: api_teleport_player,
    get_wanted_level: api_get_wanted_level,
    set_wanted_level: api_set_wanted_level,
    set_time_of_day: api_set_time_of_day,
    probe_native_async: api_probe_native_async,
    get_last_native_probe: api_get_last_native_probe,
    persist_sidecar_now: api_persist_sidecar_now,
    set_player_pose: api_set_player_pose,
    heal_player: api_heal_player,
    set_active_actor: api_set_active_actor,
    poll_input_actions: api_poll_input_actions,
    submit_world_ui: api_submit_world_ui,
    post_hud_notification: api_post_hud_notification,
    get_story_gate_override: api_get_story_gate_override,
    set_story_gate_override: api_set_story_gate_override,
    get_player_vehicle: api_get_player_vehicle,
    request_vehicle_spawn: api_request_vehicle_spawn,
    poll_vehicle_spawn_result: api_poll_vehicle_spawn_result,
    despawn_vehicle_by_id: api_despawn_vehicle_by_id,
    poll_dev_inspector: api_poll_dev_inspector,
    publish_dev_inspector: api_publish_dev_inspector,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_registers_plugin_and_arbitrates_ownership() {
        let root = std::env::temp_dir().join("vickimod_core_host_test");
        let _ = fs::remove_dir_all(&root);
        let mut host = CoreHost::new(root.clone());

        let name = CString::new("test_interiors").unwrap();
        let vtable = PluginVTableV1 {
            abi_version: VICKIMOD_CORE_ABI_VERSION,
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

    #[test]
    fn player_sample_expires_with_its_collision() {
        let mut host = CoreHost::new(PathBuf::new());
        let ped = Vec3::new(10.0, 3.0, 2.0);
        host.update_kinematics_ext(Some(ped), 90.0, true, 0.1);
        host.advance_sample_age(0.05);
        assert_eq!(host.kinematics.pos, ped);
        assert!(host.kinematics.inside_interior_collision);
        host.kin_dt_accum = 0.6;
        host.advance_sample_age(0.05);
        assert!(!host.kinematics.valid);
        assert!(!host.kinematics.inside_interior_collision);
    }

    #[test]
    fn kinematics_velocity_and_teleport_clamp() {
        let root = std::env::temp_dir().join("vickimod_core_kin_test");
        let _ = fs::remove_dir_all(&root);
        let mut host = CoreHost::new(root.clone());

        host.update_kinematics(Some(Vec3::new(0.0, 0.0, 10.0)), 0.05);
        assert!(host.kinematics.valid);
        assert_eq!(host.kinematics.vel, Vec3::ZERO);

        host.update_kinematics(Some(Vec3::new(10.0, 0.0, 10.0)), 0.5);
        assert!((host.kinematics.vel.x - 20.0).abs() < 1e-4);

        // Teleport > 250 m/s clamps velocity to ZERO
        host.update_kinematics(Some(Vec3::new(5_000.0, 0.0, 10.0)), 0.5);
        assert_eq!(host.kinematics.vel, Vec3::ZERO);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn wallet_relationship_and_quiet_sms_bus() {
        let root = std::env::temp_dir().join("vickimod_core_wallet_test");
        let _ = fs::remove_dir_all(&root);
        let mut host = CoreHost::new(root.clone());

        assert!(host.credit_wallet(OwnerId::Lucia, 80_000, 15_000));
        assert!(!host.spend_wallet(OwnerId::Lucia, true, 50_000));
        let (washed, audit) = host.launder_wallet(OwnerId::Lucia, 50_000, 40_000);
        assert_eq!(washed, 50_000);
        assert!(audit);
        assert!(host.spend_wallet(OwnerId::Lucia, true, 50_000));
        assert_eq!(host.get_wallet(OwnerId::Lucia), (30_000, 15_000));

        host.set_relationship_mode(RelationshipMode::EstrangedSplit);
        assert_eq!(host.relationship_mode(), RelationshipMode::EstrangedSplit);

        host.push_quiet_sms("HQ Desk", "Runner reached Brooks Boatworks");
        let cmds = host.drain_commands();
        assert_eq!(cmds.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reentrant_plugin_callbacks_do_not_deadlock_host() {
        static TICKED: AtomicU8 = AtomicU8::new(0);
        static SLOT_CHANGED: AtomicU8 = AtomicU8::new(0);

        unsafe extern "system" fn reentrant_on_tick(
            _user_data: *mut std::ffi::c_void,
            _clock: *const GameClockSnapshot,
        ) {
            let mut kin = PlayerKinematics::default();
            let _ = unsafe { api_get_player_kinematics(&mut kin) };
            let mut dirty = 0i64;
            let mut buckme = 0i64;
            let _ = unsafe { api_get_wallet(OwnerId::Lucia as u8, &mut dirty, &mut buckme) };
            let msg = b"reentrant tick ok";
            unsafe { api_log_message(2, msg.as_ptr().cast(), msg.len()) };
            TICKED.store(1, Ordering::Release);
        }

        unsafe extern "system" fn reentrant_on_slot(
            _user_data: *mut std::ffi::c_void,
            _slot: *const c_char,
        ) {
            let msg = b"reentrant slot ok";
            unsafe { api_log_message(2, msg.as_ptr().cast(), msg.len()) };
            SLOT_CHANGED.store(1, Ordering::Release);
        }

        let name = CString::new("reentrant_test").unwrap();
        let vtable = PluginVTableV1 {
            abi_version: VICKIMOD_CORE_ABI_VERSION,
            name_ptr: name.as_ptr(),
            user_data: std::ptr::null_mut(),
            on_tick: Some(reentrant_on_tick),
            on_save_slot_changed: Some(reentrant_on_slot),
            on_shutdown: None,
        };
        assert!(unsafe { api_register_plugin(&vtable) });

        let snap = GameClockSnapshot {
            valid: true,
            hour: 12,
            frame_dt: 0.016,
            ..Default::default()
        };
        record_frame_and_dispatch_tick(&snap);
        assert_eq!(TICKED.load(Ordering::Acquire), 1);

        let vtables = with_host(|h| h.switch_slot_state("SARC0001"));
        let cslot = CString::new("SARC0001").unwrap();
        for vt in vtables {
            if let Some(cb) = vt.on_save_slot_changed {
                unsafe { cb(vt.user_data, cslot.as_ptr()) };
            }
        }
        assert_eq!(SLOT_CHANGED.load(Ordering::Acquire), 1);
    }
}
