//! `six_interiors.asi` — Mod 01: Living Interiors plugin for `six_core.dll`.

#![cfg_attr(test, allow(dead_code))]

pub mod engine;
pub mod stealth;

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use six_sdk::abi::{
    GameClockSnapshot, PlayerKinematics, PluginVTableV1, SIX_CORE_ABI_VERSION, SixCoreApiV1,
    connect_core_from_plugin,
};
use six_sdk::catalog::InteriorCatalog;
use six_sdk::state::InteriorSaveRecord;

use crate::engine::InteriorsEngine;

struct PluginState {
    api: &'static SixCoreApiV1,
    engine: InteriorsEngine,
    save_records: HashMap<u32, InteriorSaveRecord>,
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
    let _ = st.engine.hot_reload_if_changed();
    let mut kin = PlayerKinematics::default();
    let _ = unsafe { (st.api.get_player_kinematics)(&mut kin) };
    let _plan = st.engine.tick_streaming(
        kin.pos,
        kin.vel,
        clock.on_mission,
        clock.frame_dt,
        clock.hour.clamp(0, 23) as u8,
        &st.save_records,
    );
}

unsafe extern "system" fn on_save_slot_changed(
    _user_data: *mut c_void,
    slot_ptr: *const c_char,
) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }.to_string_lossy();
    let msg = format!("six_interiors: switched active save slot to {slot}");
    let guard = STATE.lock();
    if let Some(st) = guard.as_ref()
        && let Ok(c) = CString::new(msg.as_str())
    {
        unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
    }
}

unsafe extern "system" fn on_shutdown(_user_data: *mut c_void) {
    let mut guard = STATE.lock();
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

    let mods_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("mods").join("six_mods")))
        .unwrap_or_else(|| PathBuf::from("mods/six_mods"));
    let cat_path = mods_dir.join("catalog/generated/interiors_catalog.json");
    let ov_dir = mods_dir.join("catalog/overrides");

    let mut engine = InteriorsEngine::new(InteriorCatalog::default());
    engine.set_watch_paths(cat_path, ov_dir);
    let _ = engine.hot_reload_if_changed();

    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            engine,
            save_records: HashMap::new(),
        });
    }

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
