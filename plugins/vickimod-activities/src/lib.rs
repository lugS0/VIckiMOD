//! `vickimod_activities.asi` — Mod 03 Pillar 2: Post-Campaign World Activities.

#![cfg_attr(test, allow(dead_code))]

pub mod activities;

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use vickimod_sdk::abi::{
    GameClockSnapshot, PluginVTableV1, VICKIMOD_CORE_ABI_VERSION, VickiModCoreApiV1,
    connect_core_from_plugin,
};

use crate::activities::ActivitiesState;

struct PluginState {
    api: &'static VickiModCoreApiV1,
    state: ActivitiesState,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"vickimod_activities\0";

unsafe extern "system" fn on_tick(_user_data: *mut c_void, _clock_ptr: *const GameClockSnapshot) {
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_mut() {
        let mode = unsafe { (st.api.get_relationship_mode)() };
        st.state.relationship = if mode == 1 {
            vickimod_sdk::state::RelationshipMode::EstrangedSplit
        } else {
            vickimod_sdk::state::RelationshipMode::SharedPortfolio
        };
    }
}

unsafe extern "system" fn on_save_slot_changed(_user_data: *mut c_void, slot_ptr: *const c_char) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }.to_string_lossy();
    let msg = format!("vickimod_activities: save slot {slot}");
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
    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            state: ActivitiesState::default(),
        });
    }
    let vtable = PluginVTableV1 {
        abi_version: VICKIMOD_CORE_ABI_VERSION,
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
            .name("vickimod-activities-init".into())
            .spawn(init_plugin);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activities::ActivityError;
    use vickimod_sdk::state::RelationshipMode;

    #[test]
    fn post_campaign_pink_slip_welch_vip_robbery_and_hangout() {
        let mut st = ActivitiesState::default();
        assert_eq!(
            st.resolve_pink_slip_race(1, 2, true, false).unwrap_err(),
            ActivityError::LockedUntilPostCampaign
        );

        st.campaign_complete = true;
        st.relationship = RelationshipMode::EstrangedSplit;

        // Win rival pink slip -> transfers rival vehicle ID
        assert_eq!(
            st.resolve_pink_slip_race(10, 99, true, false).unwrap(),
            Some(99)
        );

        // Lose & welch -> banned until bought out
        assert_eq!(
            st.resolve_pink_slip_race(10, 88, false, true).unwrap(),
            None
        );
        assert!(st.banned_from_race_circuit);
        assert_eq!(
            st.resolve_pink_slip_race(10, 77, true, false).unwrap_err(),
            ActivityError::BannedFromRaceCircuit(75_000)
        );
        st.buyout_race_ban(|amt| amt == 75_000).unwrap();
        assert!(!st.banned_from_race_circuit);

        // Rob VIP gambling pot -> faction hit squad heat increases
        let pot = st.rob_vip_gambling_pot(120_000).unwrap();
        assert_eq!(pot, 120_000);
        assert!(st.faction_hit_squad_heat >= 5);

        // Couple hangout repairs Mod 02 relationship state back to SharedPortfolio
        let rel = st.complete_couple_hangout(2_500, |_| true).unwrap();
        assert_eq!(rel, RelationshipMode::SharedPortfolio);
    }
}
