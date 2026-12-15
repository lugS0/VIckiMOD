//! `six_interiors.asi` — Mod 01: Living Interiors plugin for `six_core.dll`.

#![cfg_attr(test, allow(dead_code))]

pub mod engine;
pub mod gameplay;
pub mod inspector;
pub mod overlay;
pub mod stealth;

use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use six_sdk::abi::{
    GameClockSnapshot, PlayerKinematics, PluginVTableV1, SIX_CORE_ABI_VERSION, SixCoreApiV1,
    connect_core_from_plugin, resolve_six_mods_dir,
};
use six_sdk::catalog::InteriorCatalog;
use six_sdk::state::OwnerId;

use crate::engine::InteriorsEngine;
use crate::gameplay::{GameplayController, GameplayEffect};
use crate::inspector::DevInspectorSnapshot;

struct PluginState {
    api: &'static SixCoreApiV1,
    engine: InteriorsEngine,
    gameplay: GameplayController,
    mods_dir: PathBuf,
    active_slot: String,
    inspector_path: PathBuf,
    last_inspector: Option<DevInspectorSnapshot>,
    tick_counter: u64,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"six_interiors\0";

unsafe extern "system" fn on_tick(
    _user_data: *mut c_void,
    clock_ptr: *const GameClockSnapshot,
) {
    if clock_ptr.is_null() {
        return;
    }
    let clock = unsafe { *clock_ptr };
    let mut guard = STATE.lock();
    let Some(st) = guard.as_mut() else {
        return;
    };
    st.tick_counter = st.tick_counter.wrapping_add(1);
    if st.tick_counter.is_multiple_of(60) {
        let _ = st.engine.hot_reload_if_changed();
    }

    let mut kin = PlayerKinematics::default();
    let _ = unsafe { (st.api.get_player_kinematics)(&mut kin) };
    let hour = clock.hour.clamp(0, 23) as u8;
    let plan = st.engine.tick_streaming(
        kin.pos,
        kin.vel,
        clock.on_mission,
        clock.frame_dt,
        hour,
        &st.gameplay.save_records,
    );

    let mut dirty_cash = 0i64;
    let mut clean_buckme = 0i64;
    let _ = unsafe {
        (st.api.get_wallet)(OwnerId::Lucia as u8, &mut dirty_cash, &mut clean_buckme)
    };

    let input = overlay::take_input_snapshot();
    let (hud, effects) = st.gameplay.tick(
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
    );
    overlay::publish_hud(hud);

    for eff in effects {
        match eff {
            GameplayEffect::TeleportPlayer(pos) => {
                unsafe { (st.api.teleport_player)(pos) };
            }
            GameplayEffect::SetWantedLevel(lvl) => {
                unsafe { (st.api.set_wanted_level)(lvl) };
            }
            GameplayEffect::SetTimeOfDay(h, m, s) => {
                unsafe { (st.api.set_time_of_day)(h, m, s) };
            }
            GameplayEffect::CreditDirtyCash(amt) => {
                unsafe { (st.api.credit_wallet)(OwnerId::Lucia as u8, amt, 0) };
            }
            GameplayEffect::PersistSaves => {
                let save_path = st
                    .mods_dir
                    .join("saves")
                    .join(format!("{}.interiors.json", st.active_slot));
                let _ = st.gameplay.save_sidecar(&save_path);
                unsafe { (st.api.persist_sidecar_now)() };
            }
            GameplayEffect::ProbeEntitySetNative(es_hash) => {
                let args = [u64::from(es_hash)];
                unsafe {
                    (st.api.probe_native_async)(
                        0xE224_B6D0_A7FB_E8EF,
                        args.as_ptr(),
                        args.len(),
                    )
                };
            }
            GameplayEffect::WriteDevOverride(ov) => {
                let _ = st.engine.save_dev_override(ov);
            }
        }
    }

    if st.tick_counter.is_multiple_of(30) {
        let snap = DevInspectorSnapshot::capture(
            &st.engine,
            &plan,
            kin.pos,
            st.gameplay.stealth.state,
            None,
        );
        if st.last_inspector.as_ref() != Some(&snap) {
            let _ = snap.write_atomic(&st.inspector_path);
            st.last_inspector = Some(snap);
        }
    }
}

unsafe extern "system" fn on_save_slot_changed(
    _user_data: *mut c_void,
    slot_ptr: *const c_char,
) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }
        .to_string_lossy()
        .into_owned();
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_mut() {
        st.active_slot = slot.clone();
        let path = st
            .mods_dir
            .join("saves")
            .join(format!("{slot}.interiors.json"));
        st.gameplay.save_records = GameplayController::load_sidecar(&path);
        let msg = format!("six_interiors: switched active save slot to {slot}");
        if let Ok(c) = CString::new(msg.as_str()) {
            unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
        }
    }
}

unsafe extern "system" fn on_shutdown(_user_data: *mut c_void) {
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_ref() {
        let path = st
            .mods_dir
            .join("saves")
            .join(format!("{}.interiors.json", st.active_slot));
        let _ = st.gameplay.save_sidecar(&path);
    }
    *guard = None;
}

fn init_plugin() {
    if INITIALIZED.swap(1, Ordering::AcqRel) != 0 {
        return;
    }
    let api = match unsafe { connect_core_from_plugin(init_plugin as *const () as *const c_void) } {
        Ok(api) => api,
        Err(_) => return,
    };

    let mods_dir = unsafe { resolve_six_mods_dir(api) };
    let cat_path = mods_dir.join("catalog/generated/interiors_catalog.json");
    let ov_dir = mods_dir.join("catalog/overrides");
    let inspector_path = mods_dir.join("logs/dev_inspector.json");

    let mut engine = InteriorsEngine::new(InteriorCatalog::default());
    engine.set_watch_paths(cat_path, ov_dir);
    let _ = engine.hot_reload_if_changed();

    let mut gameplay = GameplayController::default();
    let save_path = mods_dir.join("saves/SARC0000.interiors.json");
    gameplay.save_records = GameplayController::load_sidecar(&save_path);

    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            engine,
            gameplay,
            mods_dir,
            active_slot: "SARC0000".to_owned(),
            inspector_path,
            last_inspector: None,
            tick_counter: 0,
        });
    }

    overlay::start_overlay_thread();

    let vtable = PluginVTableV1 {
        abi_version: SIX_CORE_ABI_VERSION,
        name_ptr: PLUGIN_NAME.as_ptr().cast(),
        user_data: std::ptr::null_mut(),
        on_tick: Some(on_tick),
        on_save_slot_changed: Some(on_save_slot_changed),
        on_shutdown: Some(on_shutdown),
    };
    unsafe { (api.register_plugin)(&vtable) };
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
            .name("six-interiors-init".into())
            .spawn(init_plugin);
    }
    1
}
