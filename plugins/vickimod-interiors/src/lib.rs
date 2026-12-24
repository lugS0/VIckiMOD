//! `vickimod_interiors.asi` — Mod 01: Living Interiors plugin for `vickimod_core.dll`.

#![cfg_attr(test, allow(dead_code))]

pub mod engine;
pub mod gameplay;
pub mod inspector;
mod map_areas;
pub mod stealth;
mod venue_map;

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::Thread;
use std::time::Duration;

use parking_lot::Mutex;
use vickimod_sdk::abi::{
    DevInspectorInputV1, GameClockSnapshot, PLUGIN_CHANNEL_INTERIORS, PerfMonitorState,
    PlayerKinematics, PluginVTableV1, VICKIMOD_CORE_ABI_VERSION, VickiModCoreApiV1,
    WatchedActionV1, connect_core_from_plugin, disposition_from_u8, owner_from_u8,
    resolve_vickimod_dir,
};
use vickimod_sdk::catalog::InteriorCatalog;
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::OwnerId;

use crate::engine::{FramePlan, InteriorsEngine};
use crate::gameplay::{
    ACTION_CYCLE_FLOOR, ACTION_DROP_BAG, ACTION_HOLD_BREACH, ACTION_INTERACT, ACTION_INTIMIDATE,
    ACTION_LOUD_KICK, GameplayController, GameplayEffect, WorldQueryCtx,
};
use crate::inspector::DevInspectorSnapshot;

struct PluginState {
    api: &'static VickiModCoreApiV1,
    engine: InteriorsEngine,
    gameplay: GameplayController,
    mods_dir: PathBuf,
    active_slot: String,
    validation: bool,
    inspector_path: PathBuf,
    last_plan: FramePlan,
    last_pos: Vec3,
    watched_actions: Vec<WatchedActionV1>,
    publish_map: Option<vickimod_sdk::abi::PublishVenueMapV1>,
    trace_regions: bool,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
// Order snapshots, slot changes and shutdown consistently. The worker can
// still release STATE while writing without overwriting a newer snapshot.
static SAVE_IO: Mutex<()> = Mutex::new(());
static SAVE_DIRTY: AtomicBool = AtomicBool::new(false);
static SHUTDOWN: AtomicBool = AtomicBool::new(false);
static MAINT_THREAD: OnceLock<Thread> = OnceLock::new();
static PLUGIN_NAME: &[u8] = b"vickimod_interiors\0";

unsafe extern "system" fn on_tick(_user_data: *mut c_void, clock_ptr: *const GameClockSnapshot) {
    if clock_ptr.is_null() {
        return;
    }
    let clock = unsafe { *clock_ptr };
    let mut guard = STATE.lock();
    let Some(st) = guard.as_mut() else {
        return;
    };

    let mut kin = PlayerKinematics::default();
    let valid = unsafe { (st.api.get_player_kinematics)(&mut kin) } && kin.valid;
    let hour = clock.hour.clamp(0, 23) as u8;
    let mut core_overrides = HashMap::new();
    for pid in st.engine.nearby_candidates(kin.pos, 220.0) {
        let mut ov_hash = 0u32;
        if unsafe { (st.api.get_effective_entity_set_override)(pid, &mut ov_hash) } {
            core_overrides.insert(pid, ov_hash);
        }
    }
    let plan = st.engine.tick_streaming_with_overrides(
        kin.pos,
        kin.vel,
        clock.on_mission || !valid,
        clock.frame_dt,
        hour,
        &st.gameplay.save_records,
        &core_overrides,
    );

    let tab_name = "MOD 01: INTERIORS";
    if !valid {
        st.watched_actions.clear();
        st.last_plan = plan;
        if let Some(publish) = st.publish_map {
            unsafe { publish(std::ptr::null(), 0, 0, false) };
        }
        unsafe {
            vickimod_sdk::abi::awaiting_character(st.api, PLUGIN_CHANNEL_INTERIORS, tab_name)
        };
        return;
    }
    let active_actor = owner_from_u8(kin.active_actor);
    st.gameplay.select_character(active_actor);
    let mut dirty_cash = 0i64;
    let mut clean_buckme = 0i64;
    let _ = unsafe { (st.api.get_wallet)(active_actor as u8, &mut dirty_cash, &mut clean_buckme) };

    let api_ref = st.api;
    let query_fn = |pid: u32, actor: OwnerId| {
        disposition_from_u8(unsafe { (api_ref.query_interior_access)(pid, actor as u8) })
    };
    let ctx = WorldQueryCtx {
        active_actor,
        inside_interior_collision: kin.inside_interior_collision,
        query_access: &query_fn,
        // The v1 bridge has no live NPC visibility feed. Leave ambient
        // witness reports to the game until one is available.
        witnesses: &[],
    };

    let mut dev_in = DevInspectorInputV1::default();
    let _ = unsafe { (st.api.poll_dev_inspector)(PLUGIN_CHANNEL_INTERIORS, &mut dev_in) };
    let mut input = gameplay::UiInputSnapshot {
        inspector_open_override: Some(dev_in.inspector_open),
        perf_monitor: PerfMonitorState::from_u8(dev_in.perf_monitor),
        f10_menu_open: dev_in.f10_menu_open,
        nav_up: dev_in.nav_up,
        nav_down: dev_in.nav_down,
        nav_left: dev_in.nav_left,
        nav_right: dev_in.nav_right,
        nav_confirm: dev_in.nav_confirm,
        nav_back: dev_in.nav_back,
        ..Default::default()
    };
    if !st.watched_actions.is_empty() {
        let _ = unsafe {
            (st.api.poll_input_actions)(
                PLUGIN_CHANNEL_INTERIORS,
                st.watched_actions.as_mut_ptr(),
                st.watched_actions.len(),
            )
        };
        for w in &st.watched_actions {
            match w.action_hash {
                ACTION_INTERACT => input.press_e |= w.just_pressed,
                ACTION_HOLD_BREACH => input.hold_f |= w.pressed,
                ACTION_LOUD_KICK => input.press_g |= w.just_pressed,
                ACTION_INTIMIDATE => input.press_r |= w.just_pressed,
                ACTION_DROP_BAG => input.press_x |= w.just_pressed,
                ACTION_CYCLE_FLOOR => input.cycle_floor |= w.just_pressed,
                _ => {}
            }
        }
    }

    let before = (
        st.gameplay.active_interior,
        std::mem::discriminant(&st.gameplay.stealth.state),
    );
    let (hud, effects) = st.gameplay.tick_with_ctx(
        &st.engine,
        &plan,
        kin.pos,
        kin.vel,
        clock.on_mission,
        hour,
        clock.epoch_seconds,
        clock.frame_dt,
        dirty_cash,
        &input,
        &ctx,
    );
    let state = st.gameplay.stealth.state;
    let occupied = st.gameplay.active_interior;
    let wanted = effects.iter().find_map(|effect| match effect {
        GameplayEffect::SetWantedLevel(level) => Some(*level),
        _ => None,
    });
    if st.trace_regions
        && (before != (occupied, std::mem::discriminant(&state)) || wanted.is_some())
    {
        let msg = format!(
            "vickimod_interiors: placement={occupied:?} xyz={:.2},{:.2},{:.2} state={state:?} wanted_request={wanted:?}",
            kin.pos.x, kin.pos.y, kin.pos.z
        );
        unsafe { (st.api.log_message)(2, msg.as_ptr().cast(), msg.len()) };
    }
    st.watched_actions = hud.watched_actions.clone();
    if let Some(publish) = st.publish_map {
        let active = st.gameplay.active_interior;
        let quads = if st.gameplay.venue_map_enabled
            && !plan.yielded_to_mission
            && !input.f10_menu_open
            && !hud.inspector_open
        {
            venue_map::project(&st.engine, kin.pos, active)
        } else {
            Vec::new()
        };
        unsafe {
            publish(
                quads.as_ptr(),
                quads.len(),
                kin.heading_deg.round() as i16,
                active.is_some(),
            )
        };
    }
    let prompt_bytes = hud.native_prompt.as_deref().unwrap_or("").as_bytes();
    let _ = unsafe {
        (st.api.submit_world_ui)(
            PLUGIN_CHANNEL_INTERIORS,
            st.watched_actions.as_ptr(),
            st.watched_actions.len(),
            prompt_bytes.as_ptr().cast(),
            prompt_bytes.len(),
            hud.door_indicators.as_ptr(),
            hud.door_indicators.len(),
        )
    };
    let status_line = if vickimod_sdk::save_events::synchronized() {
        format!("{:02}:00 | {}", hud.game_hour, hud.nearest_summary)
    } else {
        format!(
            "Bag: {}/8 (${}) | Dirty: ${} | {:02}:00 | {}",
            hud.carry_bag_items,
            hud.carry_bag_value,
            hud.dirty_cash,
            hud.game_hour,
            hud.nearest_summary
        )
    };
    let rows_nl = hud
        .inspector_lines
        .iter()
        .map(|(line, _)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let sel_row = hud
        .inspector_lines
        .iter()
        .position(|(_, sel)| *sel)
        .unwrap_or(0);
    let radar_nl = hud.discovery_radar_lines.join("\n");
    let _ = unsafe {
        (st.api.publish_dev_inspector)(
            PLUGIN_CHANNEL_INTERIORS,
            tab_name.as_ptr().cast(),
            tab_name.len(),
            status_line.as_ptr().cast(),
            status_line.len(),
            rows_nl.as_ptr().cast(),
            rows_nl.len(),
            sel_row,
            radar_nl.as_ptr().cast(),
            radar_nl.len(),
        )
    };
    st.last_plan = plan;
    st.last_pos = kin.pos;

    for eff in effects {
        match eff {
            GameplayEffect::TeleportPlayer(pos) => {
                unsafe { (st.api.teleport_player)(pos) };
            }
            GameplayEffect::SetPlayerPose(pos, heading_deg) => {
                unsafe { (st.api.set_player_pose)(pos, heading_deg) };
            }
            GameplayEffect::HealPlayer => {
                unsafe { (st.api.heal_player)() };
            }
            GameplayEffect::SetWantedLevel(lvl) => {
                unsafe { (st.api.set_wanted_level)(lvl) };
            }
            GameplayEffect::SetTimeOfDay(h, m, s) => {
                unsafe { (st.api.set_time_of_day)(h, m, s) };
            }
            GameplayEffect::CreditDirtyCash(amt) => {
                unsafe { (st.api.credit_wallet)(active_actor as u8, amt, 0) };
            }
            GameplayEffect::PersistSaves if st.validation => {}
            GameplayEffect::PersistSaves => {
                SAVE_DIRTY.store(true, Ordering::Release);
                if let Some(t) = MAINT_THREAD.get() {
                    t.unpark();
                }
            }
            GameplayEffect::ProbeEntitySetNative(es_hash) => {
                let args = [0u64, u64::from(es_hash)];
                unsafe {
                    (st.api.probe_native_async)(0x3207_5696_6C76_D04C, args.as_ptr(), args.len())
                };
            }
            GameplayEffect::WriteDevOverride(ov) => {
                let _ = st.engine.save_dev_override(ov);
            }
            GameplayEffect::PostHudNotification(msg) => {
                if !msg.is_empty() {
                    let _ =
                        unsafe { (st.api.post_hud_notification)(msg.as_ptr().cast(), msg.len()) };
                }
            }
        }
    }
}

fn save_path(st: &PluginState) -> PathBuf {
    st.mods_dir
        .join("saves")
        .join(format!("{}.interiors.json", st.active_slot))
}

fn log_save_error(api: &VickiModCoreApiV1, reason: &str) {
    let msg = format!("vickimod_interiors: save failed: {reason}");
    unsafe { (api.log_message)(1, msg.as_ptr().cast(), msg.len()) };
}

// Called only by the validation worker with gameplay ticks paused.
unsafe extern "system" fn restore_validation(
    slot: *const c_char,
    data: *const u8,
    len: usize,
) -> bool {
    let Some(value) = (unsafe { vickimod_sdk::save_events::decode(data, len) }) else {
        return false;
    };
    let mut guard = STATE.lock();
    let Some(st) = guard.as_mut() else {
        return false;
    };
    st.active_slot = unsafe { std::ffi::CStr::from_ptr(slot) }
        .to_string_lossy()
        .into_owned();
    st.gameplay.reset_for_save(value);
    st.watched_actions.clear();
    true
}

unsafe extern "system" fn snapshot_validation(
    emit: vickimod_sdk::save_events::Emit,
    ctx: *mut c_void,
) -> bool {
    let guard = STATE.lock();
    let Some(st) = guard.as_ref() else {
        return false;
    };
    unsafe { vickimod_sdk::save_events::encode(&st.gameplay.save_records, emit, ctx) }
}

unsafe extern "system" fn on_save_slot_changed(_user_data: *mut c_void, slot_ptr: *const c_char) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }
        .to_string_lossy()
        .into_owned();
    let _io = SAVE_IO.lock();
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_mut() {
        if st.active_slot == slot {
            return;
        }
        if SAVE_DIRTY.swap(false, Ordering::AcqRel)
            && let Err(reason) = st.gameplay.save_sidecar(&save_path(st))
        {
            log_save_error(st.api, &reason);
        }
        st.active_slot = slot.clone();
        let path = save_path(st);
        st.gameplay
            .reset_for_save(GameplayController::load_sidecar(&path));
        st.watched_actions.clear();
        let msg = format!("vickimod_interiors: switched active save slot to {slot}");
        if let Ok(c) = CString::new(msg.as_str()) {
            unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
        }
    }
}

unsafe extern "system" fn on_shutdown(_user_data: *mut c_void) {
    SHUTDOWN.store(true, Ordering::Release);
    if let Some(t) = MAINT_THREAD.get() {
        t.unpark();
    }
    let _io = SAVE_IO.lock();
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_ref() {
        if let Some(publish) = st.publish_map {
            unsafe { publish(std::ptr::null(), 0, 0, false) };
        }
        if !st.validation
            && let Err(reason) = st.gameplay.save_sidecar(&save_path(st))
        {
            log_save_error(st.api, &reason);
        }
    }
    *guard = None;
}

fn maintenance_thread_main() {
    let mut last_inspector: Option<DevInspectorSnapshot> = None;
    let mut highlights = map_areas::Watcher::default();
    loop {
        if SHUTDOWN.load(Ordering::Acquire) {
            break;
        }

        if SAVE_DIRTY.load(Ordering::Acquire) {
            let io = SAVE_IO.lock();
            let save_job = {
                let guard = STATE.lock();
                guard
                    .as_ref()
                    .filter(|st| !st.validation && SAVE_DIRTY.swap(false, Ordering::AcqRel))
                    .map(|st| (st.api, save_path(st), st.gameplay.save_records.clone()))
            };
            if let Some((api, path, records)) = save_job {
                let result = GameplayController::write_records_atomic(&records, &path);
                if result.is_err() {
                    SAVE_DIRTY.store(true, Ordering::Release);
                }
                drop(io);
                if let Err(reason) = result {
                    log_save_error(api, &reason);
                } else {
                    unsafe { (api.persist_sidecar_now)() };
                }
            }
        }

        let watch_job = {
            let guard = STATE.lock();
            guard.as_ref().and_then(|st| {
                let (cat, ov) = st.engine.watch_paths();
                Some((
                    cat?.to_path_buf(),
                    ov.map(PathBuf::from),
                    st.engine.last_reload_stamp(),
                ))
            })
        };
        if let Some((cat_path, ov_dir, prev_stamp)) = watch_job {
            let (latest, override_files) =
                InteriorsEngine::check_watch_mtime(&cat_path, ov_dir.as_deref());
            if !prev_stamp.is_some_and(|prev| latest <= prev)
                && let Ok(catalog) =
                    InteriorsEngine::load_merged_catalog(&cat_path, &override_files)
            {
                let mut guard = STATE.lock();
                if let Some(st) = guard.as_mut() {
                    st.engine.rebuild_index(catalog);
                    st.engine.set_last_reload_stamp(latest);
                }
            }
        }

        let source = STATE.lock().as_ref().map(|st| {
            (
                st.mods_dir.join("catalog/map_areas.json"),
                st.engine.last_reload_stamp(),
            )
        });
        if let Some((path, stamp)) = source
            && let Some(data) = highlights.read(&path, stamp)
            && let Some(st) = STATE.lock().as_ref()
        {
            highlights.refresh(&data, &st.engine, |message| {
                let message = format!("vickimod_interiors: {message}");
                unsafe { (st.api.log_message)(2, message.as_ptr().cast(), message.len()) };
            });
        }

        let insp_job = {
            let guard = STATE.lock();
            guard.as_ref().map(|st| {
                (
                    st.inspector_path.clone(),
                    DevInspectorSnapshot::capture(
                        &st.engine,
                        &st.last_plan,
                        st.last_pos,
                        st.gameplay.active_interior,
                        st.gameplay.stealth.state,
                        st.gameplay.active_policy.as_ref(),
                    ),
                )
            })
        };
        if let Some((path, snap)) = insp_job
            && last_inspector.as_ref() != Some(&snap)
        {
            let _ = snap.write_atomic(&path);
            last_inspector = Some(snap);
        }

        std::thread::park_timeout(Duration::from_millis(2500));
    }
}

fn init_plugin() {
    if INITIALIZED.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    let api = match unsafe { connect_core_from_plugin(init_plugin as *const () as *const c_void) } {
        Ok(api) => api,
        Err(_) => return,
    };

    let register_validation = vickimod_sdk::save_events::registration();
    let validation = vickimod_sdk::save_events::requested();
    if validation && register_validation.is_none() {
        let message = b"save validation requires a matching vickimod_core.dll";
        unsafe { (api.log_message)(0, message.as_ptr().cast(), message.len()) };
        return;
    }
    let mods_dir = unsafe { resolve_vickimod_dir(api) };
    let cat_path = mods_dir.join("catalog/generated/interiors_catalog.json");
    let ov_dir = mods_dir.join("catalog/overrides");
    let inspector_path = mods_dir.join("logs/dev_inspector.json");

    let mut engine = InteriorsEngine::new(InteriorCatalog::default());
    engine.set_watch_paths(cat_path, ov_dir);
    let log = |message: &str| {
        let message = format!("vickimod_interiors: {message}");
        unsafe { (api.log_message)(2, message.as_ptr().cast(), message.len()) };
    };
    if let Err(reason) = engine.hot_reload_if_changed() {
        log(&reason);
    }

    let map_debug = vickimod_sdk::map_debug_enabled(&mods_dir);
    let publish_map = map_debug
        .then(vickimod_sdk::abi::venue_map_publisher)
        .flatten();
    let mut gameplay = GameplayController::default();
    gameplay.map_debug = publish_map.is_some();
    let save_path = mods_dir.join("saves/SARC0000.interiors.json");
    if !validation {
        gameplay.save_records = GameplayController::load_sidecar(&save_path);
    }

    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            engine,
            gameplay,
            trace_regions: map_debug,
            mods_dir,
            active_slot: if validation {
                String::new()
            } else {
                "SARC0000".to_owned()
            },
            validation,
            inspector_path,
            last_plan: FramePlan::default(),
            last_pos: Vec3::ZERO,
            watched_actions: Vec::new(),
            publish_map,
        });
    }

    if let Ok(handle) = std::thread::Builder::new()
        .name("vickimod-interiors-maint".into())
        .spawn(maintenance_thread_main)
    {
        let _ = MAINT_THREAD.set(handle.thread().clone());
    }

    let vtable = PluginVTableV1 {
        abi_version: VICKIMOD_CORE_ABI_VERSION,
        name_ptr: PLUGIN_NAME.as_ptr().cast(),
        user_data: std::ptr::null_mut(),
        on_tick: Some(on_tick),
        on_save_slot_changed: Some(on_save_slot_changed),
        on_shutdown: Some(on_shutdown),
    };
    if let Some(register) = register_validation {
        if !unsafe { register(&vtable, restore_validation, snapshot_validation) } {
            let message = b"save validation registration failed";
            unsafe { (api.log_message)(0, message.as_ptr().cast(), message.len()) };
        }
    } else {
        unsafe { (api.register_plugin)(&vtable) };
    }
}

#[cfg(not(test))]
#[allow(clippy::not_unsafe_ptr_arg_deref)]
#[unsafe(no_mangle)]
pub extern "system" fn DllMain(
    hinst_dll: *mut c_void,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> i32 {
    const DLL_PROCESS_ATTACH: u32 = 1;
    if fdw_reason == DLL_PROCESS_ATTACH {
        unsafe {
            windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls(hinst_dll);
        }
        let _ = std::thread::Builder::new()
            .name("vickimod-interiors-init".into())
            .spawn(init_plugin);
    }
    1
}
