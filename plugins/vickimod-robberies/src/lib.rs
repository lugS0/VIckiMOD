//! `vickimod_robberies.asi` — Mod 03 Pillar 1: Custom Robberies & Planned Multi-Stage Heists.

#![cfg_attr(test, allow(dead_code))]

pub mod heist;

use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use vickimod_sdk::abi::{
    GameClockSnapshot, PluginVTableV1, VICKIMOD_CORE_ABI_VERSION, VickiModCoreApiV1,
    connect_core_from_plugin, resolve_vickimod_dir,
};

use crate::heist::{HeistRun, ScoreCatalog};

struct PluginState {
    api: &'static VickiModCoreApiV1,
    catalog: ScoreCatalog,
    active_run: Option<HeistRun>,
    campaign_complete: bool,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"vickimod_robberies\0";

fn load_catalog(mods_dir: &Path) -> ScoreCatalog {
    let path = mods_dir.join("catalog/robberies/leonida_scores.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<ScoreCatalog>(&s).ok())
        .unwrap_or_default()
}

unsafe extern "system" fn on_tick(_user_data: *mut c_void, clock_ptr: *const GameClockSnapshot) {
    if clock_ptr.is_null() {
        return;
    }
    let clock = unsafe { *clock_ptr };
    if clock.clock_paused {
        return;
    }
    let mut guard = STATE.lock();
    let Some(st) = guard.as_mut() else {
        return;
    };
    if let Some(run) = st.active_run.as_mut() {
        run.tick_loud(clock.frame_dt);
    }
}

unsafe extern "system" fn on_save_slot_changed(_user_data: *mut c_void, slot_ptr: *const c_char) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }.to_string_lossy();
    let guard = STATE.lock();
    if let Some(st) = guard.as_ref() {
        let count = st.catalog.available_scores(st.campaign_complete).len();
        let msg = format!("vickimod_robberies: save slot {slot} ({count} scores active)");
        if let Ok(c) = CString::new(msg.as_str()) {
            unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
        }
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
    let mods_dir = unsafe { resolve_vickimod_dir(api) };
    let catalog = load_catalog(&mods_dir);
    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            catalog,
            active_run: None,
            campaign_complete: false,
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
            .name("vickimod-robberies-init".into())
            .spawn(init_plugin);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heist::{
        EscalationTier, HeistPrepState, OperatorKind, OperatorSlot, SpecialistKind, TacticalRole,
    };
    use vickimod_sdk::state::OwnerId;

    fn sample_scores() -> ScoreCatalog {
        serde_json::from_str(include_str!(
            "../../../catalog/robberies/leonida_scores.json"
        ))
        .expect("valid leonida_scores.json")
    }

    #[test]
    fn campaign_pacing_gates_planned_heists_until_endgame() {
        let cat = sample_scores();
        assert_eq!(cat.available_scores(false).len(), 2);
        assert_eq!(cat.available_scores(true).len(), 4);
    }

    #[test]
    fn ghost_stealth_and_zero_fail_loud_escalation() {
        let cat = sample_scores();
        let bank = cat.find(4001).unwrap();
        let crew = vec![
            OperatorSlot {
                slot_index: 1,
                operator: OperatorKind::PlayerOrPartner(OwnerId::Lucia),
                role: TacticalRole::VaultBagging,
                downed: false,
                rescued: false,
            },
            OperatorSlot {
                slot_index: 2,
                operator: OperatorKind::PlayerOrPartner(OwnerId::Jason),
                role: TacticalRole::CrowdControl,
                downed: false,
                rescued: false,
            },
        ];

        // 100% stealth ghost run
        let mut ghost_run = HeistRun::start(
            4001,
            HeistPrepState {
                cased_camera_boxes: true,
                mapped_guard_shifts: true,
                stolen_vault_codes_from_burglary: true,
                staged_clean_switch_vehicle: true,
            },
            crew.clone(),
        );
        ghost_run.junction_boxes_cut = true;
        let out_ghost = ghost_run.finalize(bank);
        assert!(out_ghost.ghost_stealth_completed);
        assert_eq!(out_ghost.post_heist_heat, 1);

        // Blown stealth transitions into loud escalation (no Mission Failed!) + bag weight + abandoned specialist heat
        let mut loud_run = HeistRun::start(
            4001,
            HeistPrepState::default(),
            vec![
                crew[0].clone(),
                OperatorSlot {
                    slot_index: 2,
                    operator: OperatorKind::HiredNpcSpecialist(SpecialistKind::HeavyGunman),
                    role: TacticalRole::CrowdControl,
                    downed: true,
                    rescued: false,
                },
            ],
        );
        assert!(loud_run.issue_role_command(2, TacticalRole::GetawayDriver));
        loud_run.haul_bag_weight_kg = 24.0;
        assert!(loud_run.movement_speed_multiplier() < 1.0);
        loud_run.trigger_loud_alarm();
        loud_run.tick_loud(75.0);
        assert_eq!(loud_run.escalation, EscalationTier::SwatPerimeter);
        loud_run.switch_to_clean_getaway();
        let out_loud = loud_run.finalize(bank);
        assert!(!out_loud.ghost_stealth_completed);
        assert_eq!(out_loud.arrest_warrant_heat, 1);
        assert_eq!(out_loud.net_dirty_payout, (650_000 * 85) / 100);
    }
}
