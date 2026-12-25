//! `vickimod_properties.asi` — Mod 02: Property & Criminal Empire System.

#![cfg_attr(test, allow(dead_code))]

pub mod catalog;
pub mod empire;
pub mod fleet;
pub mod gameplay;
pub mod market;
pub mod risk;

use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

vickimod_sdk::vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD Properties",
  "description": "Property and criminal empire system options.",
  "options": [
    {
      "key": "garage_radar_mode",
      "type": "select",
      "label": "Garage Radar Mode",
      "default": "sync_f9",
      "choices": [
        { "value": "sync_f9", "label": "Sync [F9]" },
        { "value": "f9_full", "label": "[F9] Full Only" },
        { "value": "always_on", "label": "Always On" },
        { "value": "off", "label": "Off" }
      ]
    }
  ]
}"#
);

fn configured_radar_mode() -> crate::gameplay::GarageRadarMode {
    use crate::gameplay::GarageRadarMode;
    let Some(hs) = vickimod_sdk::host_settings::wait_for_settings(Duration::from_millis(150)) else {
        return GarageRadarMode::SyncF9Monitor;
    };
    match hs.get_str("garage_radar_mode").as_deref() {
        Some("f9_full") => GarageRadarMode::F9FullOnly,
        Some("always_on") => GarageRadarMode::AlwaysOn,
        Some("off") => GarageRadarMode::Off,
        _ => GarageRadarMode::SyncF9Monitor,
    }
}

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use vickimod_sdk::abi::{
    DevInspectorInputV1, GameClockSnapshot, PLUGIN_CHANNEL_PROPERTIES, PerfMonitorState,
    PlayerKinematics, PlayerVehicleSnapshot, PluginVTableV1, VICKIMOD_CORE_ABI_VERSION,
    VickiModCoreApiV1, WatchedActionV1, connect_core_from_plugin, owner_from_u8,
    resolve_vickimod_dir, story_gate_from_u8,
};
#[cfg(test)]
use vickimod_sdk::state::OwnerId;

use crate::catalog::PropertyCatalog;
use crate::empire::EmpireLogistics;
use crate::fleet::FleetManager;
use crate::gameplay::{
    ACTION_CYCLE_BAY, ACTION_ONFOOT_INTERACT, ACTION_SECONDARY, ACTION_VEH_STORE, PropUiInput,
    PropertyEffect, PropertyGameplay,
};
use crate::market::{ProgressionFlags, PropertyMarket};

#[derive(Debug, Default, Serialize, Deserialize)]
struct PropertiesSidecar {
    market: PropertyMarket,
    fleet: FleetManager,
    empire: EmpireLogistics,
}

struct PluginState {
    api: &'static VickiModCoreApiV1,
    catalog: PropertyCatalog,
    sidecar: PropertiesSidecar,
    gameplay: PropertyGameplay,
    watched_actions: Vec<WatchedActionV1>,
    sidecar_dir: PathBuf,
    active_slot: String,
    validation: bool,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"vickimod_properties\0";

fn load_catalog(mods_dir: &Path) -> PropertyCatalog {
    let path = mods_dir.join("catalog/properties/leonida_properties.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PropertyCatalog>(&s).ok())
        .unwrap_or_default()
}

fn load_sidecar(dir: &Path, slot: &str) -> PropertiesSidecar {
    let path = dir.join(format!("{slot}.properties.json"));
    let mut sc = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PropertiesSidecar>(&s).ok())
        .unwrap_or_default();
    if !sc.market.flags.buckme_unlocked {
        sc.market.flags.buckme_unlocked = ProgressionFlags::live_default().buckme_unlocked;
    }
    sc
}

fn save_sidecar_atomic(dir: &Path, slot: &str, sidecar: &PropertiesSidecar) {
    let _ = fs::create_dir_all(dir);
    let path = dir.join(format!("{slot}.properties.json"));
    let tmp = dir.join(format!("{slot}.properties.tmp"));
    if let Ok(json) = serde_json::to_string_pretty(sidecar)
        && fs::write(&tmp, json).is_ok()
    {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        let _ = fs::rename(&tmp, &path);
    }
}

fn sync_owned_claims_to_core(
    api: &'static VickiModCoreApiV1,
    catalog: &PropertyCatalog,
    market: &PropertyMarket,
) {
    for (pid, owned) in &market.owned {
        let Some(prop) = catalog.find(*pid) else {
            continue;
        };
        if prop.kind.is_criminal_empire() {
            unsafe {
                (api.claim_syndicate_interior)(prop.placement_id, prop.enterprise_hash, 0, 0)
            };
        } else {
            unsafe {
                (api.claim_personal_interior)(
                    prop.placement_id,
                    owned.original_buyer as u8,
                    owned.guest_keys_mask,
                    0,
                    0,
                )
            };
        }
    }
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
    let mut kin = PlayerKinematics::default();
    let tab_name = "MOD 02: PROPERTIES";
    if !unsafe { (st.api.get_player_kinematics)(&mut kin) } || !kin.valid {
        st.gameplay.pause_interactions();
        st.watched_actions.clear();
        unsafe {
            vickimod_sdk::abi::awaiting_character(st.api, PLUGIN_CHANNEL_PROPERTIES, tab_name)
        };
        return;
    }
    let mut pveh = PlayerVehicleSnapshot::default();
    let _ = unsafe { (st.api.get_player_vehicle)(&mut pveh) };
    let active_actor = owner_from_u8(kin.active_actor);
    let mut dirty_cash = 0i64;
    let mut clean_buckme = 0i64;
    let _ = unsafe { (st.api.get_wallet)(active_actor as u8, &mut dirty_cash, &mut clean_buckme) };
    let mut story_gate = story_gate_from_u8(unsafe { (st.api.get_story_gate_override)() });

    for tag in st.gameplay.active_spawn_tags() {
        let mut eid = 0u32;
        let res = unsafe { (st.api.poll_vehicle_spawn_result)(tag, &mut eid) };
        if res > 0 {
            st.gameplay.on_spawn_completed(tag, Ok(eid));
        } else if res < 0 {
            st.gameplay.on_spawn_completed(tag, Err(()));
        }
    }

    let mut dev_in = DevInspectorInputV1::default();
    let _ = unsafe { (st.api.poll_dev_inspector)(PLUGIN_CHANNEL_PROPERTIES, &mut dev_in) };
    let mut ui_in = PropUiInput {
        inspector_open: dev_in.inspector_open,
        is_active_tab: dev_in.is_active_tab,
        perf_monitor: PerfMonitorState::from_u8(dev_in.perf_monitor),
        f10_menu_open: dev_in.f10_menu_open,
        nav_up: dev_in.nav_up,
        nav_down: dev_in.nav_down,
        nav_left: dev_in.nav_left,
        nav_right: dev_in.nav_right,
        nav_confirm: dev_in.nav_confirm,
        ..Default::default()
    };
    if !st.watched_actions.is_empty() {
        let _ = unsafe {
            (st.api.poll_input_actions)(
                PLUGIN_CHANNEL_PROPERTIES,
                st.watched_actions.as_mut_ptr(),
                st.watched_actions.len(),
            )
        };
        for w in &st.watched_actions {
            match w.action_hash {
                ACTION_ONFOOT_INTERACT => ui_in.press_interact |= w.just_pressed,
                ACTION_VEH_STORE => ui_in.press_veh_store |= w.just_pressed,
                ACTION_SECONDARY => ui_in.press_secondary |= w.just_pressed,
                ACTION_CYCLE_BAY => ui_in.press_cycle_bay |= w.just_pressed,
                _ => {}
            }
        }
    }

    let api = st.api;
    let (ui_out, effects) = {
        let (market, fleet) = (&mut st.sidecar.market, &mut st.sidecar.fleet);
        st.gameplay.tick(
            &st.catalog,
            market,
            fleet,
            &mut story_gate,
            active_actor,
            kin.pos,
            kin.heading_deg,
            &pveh,
            dirty_cash,
            clean_buckme,
            clock.on_mission,
            clock.epoch_seconds,
            clock.frame_dt,
            &ui_in,
        )
    };

    st.watched_actions = ui_out.watched_actions;
    let prompt_bytes = ui_out.native_prompt.as_deref().unwrap_or("").as_bytes();
    let _ = unsafe {
        (api.submit_world_ui)(
            PLUGIN_CHANNEL_PROPERTIES,
            st.watched_actions.as_ptr(),
            st.watched_actions.len(),
            prompt_bytes.as_ptr().cast(),
            prompt_bytes.len(),
            ui_out.markers.as_ptr(),
            ui_out.markers.len(),
        )
    };

    let rows_nl = ui_out.inspector_rows.join("\n");
    let radar_nl = ui_out.radar_lines.join("\n");
    let _ = unsafe {
        (api.publish_dev_inspector)(
            PLUGIN_CHANNEL_PROPERTIES,
            tab_name.as_ptr().cast(),
            tab_name.len(),
            ui_out.inspector_status.as_ptr().cast(),
            ui_out.inspector_status.len(),
            rows_nl.as_ptr().cast(),
            rows_nl.len(),
            ui_out.selected_row,
            radar_nl.as_ptr().cast(),
            radar_nl.len(),
        )
    };

    let mut persist_needed = false;
    for eff in effects {
        match eff {
            PropertyEffect::ClaimPersonalInterior {
                placement_id,
                owner,
            } => {
                unsafe { (api.claim_personal_interior)(placement_id, owner as u8, 0, 0, 0) };
            }
            PropertyEffect::ClaimSyndicateInterior {
                placement_id,
                enterprise_hash,
            } => {
                unsafe { (api.claim_syndicate_interior)(placement_id, enterprise_hash, 0, 0) };
            }
            PropertyEffect::ReleaseInterior(placement_id) => {
                unsafe { (api.release_interior)(placement_id) };
            }
            PropertyEffect::TeleportPlayer(pos) => {
                unsafe { (api.teleport_player)(pos) };
            }
            PropertyEffect::RequestVehicleSpawn {
                tag,
                model_key,
                pos,
                heading_deg,
            } => {
                unsafe { (api.request_vehicle_spawn)(tag, model_key, pos, heading_deg) };
            }
            PropertyEffect::DespawnVehicle(eid) => {
                unsafe { (api.despawn_vehicle_by_id)(eid) };
            }
            PropertyEffect::SetStoryGateOverride(mode) => {
                unsafe { (api.set_story_gate_override)(mode as u8) };
            }
            PropertyEffect::CreditDevFunds {
                actor: target,
                dirty_delta,
                buckme_delta,
            } => {
                unsafe { (api.credit_wallet)(target as u8, dirty_delta, buckme_delta) };
            }
            PropertyEffect::SpendWallet {
                actor: target,
                use_buckme,
                amount,
            } => {
                unsafe { (api.spend_wallet)(target as u8, u8::from(use_buckme), amount) };
            }
            PropertyEffect::CreditResale {
                actor: target,
                use_buckme,
                amount,
            } => {
                let (d, b) = if use_buckme { (0, amount) } else { (amount, 0) };
                unsafe { (api.credit_wallet)(target as u8, d, b) };
            }
            PropertyEffect::PostHudNotification(msg) => {
                if !msg.is_empty() {
                    let _ = unsafe { (api.post_hud_notification)(msg.as_ptr().cast(), msg.len()) };
                }
            }
            PropertyEffect::PersistSidecar => {
                persist_needed = true;
            }
        }
    }
    if persist_needed && st.validation {
        let msg = format!(
            "properties slot={} actor={active_actor:?} deeds={} vehicles={}",
            st.active_slot,
            st.sidecar.market.owned.len(),
            st.sidecar.fleet.vehicles.len()
        );
        unsafe { (api.log_message)(2, msg.as_ptr().cast(), msg.len()) };
    }
    if persist_needed && !st.validation {
        save_sidecar_atomic(&st.sidecar_dir, &st.active_slot, &st.sidecar);
        unsafe { (api.persist_sidecar_now)() };
    }

    // A runner must not consume stock while its wallet payout is unavailable.
    if vickimod_sdk::save_events::synchronized() {
        return;
    }
    let (market, empire) = (&mut st.sidecar.market, &mut st.sidecar.empire);
    empire.tick_accum_sec += clock.frame_dt.max(0.0);
    if empire.tick_accum_sec >= 2.0 {
        empire.tick_accum_sec = 0.0;
        empire.dispatch_supply_chain(market, &st.catalog);
    }
    for (owner, (wash_amount, audit_risk)) in
        empire.tick_runners(clock.frame_dt, market, &st.catalog)
    {
        let mut washed = 0i64;
        let mut risk_flag = false;
        if wash_amount <= 0 || !unsafe { (st.api.credit_wallet)(owner as u8, wash_amount, 0) } {
            continue;
        }
        let _ = unsafe {
            (st.api.launder_wallet)(
                owner as u8,
                wash_amount,
                100_000,
                &mut washed,
                &mut risk_flag,
            )
        };
        if audit_risk || risk_flag {
            let sender = "BuckMe Compliance";
            let body = "Laundering runner exceeded daily front wash cap.";
            unsafe {
                (st.api.push_quiet_sms)(
                    sender.as_ptr().cast(),
                    sender.len(),
                    body.as_ptr().cast(),
                    body.len(),
                )
            };
        }
    }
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
    st.sidecar = value;
    if !st.sidecar.market.flags.buckme_unlocked {
        st.sidecar.market.flags.buckme_unlocked = ProgressionFlags::live_default().buckme_unlocked;
    }
    let mut gameplay = PropertyGameplay::default();
    gameplay.radar_mode = configured_radar_mode();
    st.gameplay = gameplay;
    st.watched_actions.clear();
    sync_owned_claims_to_core(st.api, &st.catalog, &st.sidecar.market);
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
    unsafe { vickimod_sdk::save_events::encode(&st.sidecar, emit, ctx) }
}

unsafe extern "system" fn on_save_slot_changed(_user_data: *mut c_void, slot_ptr: *const c_char) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }
        .to_string_lossy()
        .into_owned();
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_mut() {
        st.active_slot = slot.clone();
        st.sidecar = load_sidecar(&st.sidecar_dir, &slot);
        st.gameplay.bay_runtime.clear();
        sync_owned_claims_to_core(st.api, &st.catalog, &st.sidecar.market);
        let msg = format!("vickimod_properties: loaded sidecar for {slot}");
        if let Ok(c) = CString::new(msg.as_str()) {
            unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
        }
    }
}

unsafe extern "system" fn on_shutdown(_user_data: *mut c_void) {
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_ref()
        && !st.validation
    {
        save_sidecar_atomic(&st.sidecar_dir, &st.active_slot, &st.sidecar);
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
    let register_validation = vickimod_sdk::save_events::registration();
    let validation = vickimod_sdk::save_events::requested();
    if validation && register_validation.is_none() {
        let message = b"save validation requires a matching vickimod_core.dll";
        unsafe { (api.log_message)(0, message.as_ptr().cast(), message.len()) };
        return;
    }
    let mods_dir = unsafe { resolve_vickimod_dir(api) };
    let catalog = load_catalog(&mods_dir);
    let sidecar_dir = mods_dir.join("saves");
    let sidecar = if validation {
        PropertiesSidecar::default()
    } else {
        let sidecar = load_sidecar(&sidecar_dir, "SARC0000");
        sync_owned_claims_to_core(api, &catalog, &sidecar.market);
        sidecar
    };

    let mut gameplay = PropertyGameplay::default();
    gameplay.radar_mode = configured_radar_mode();
    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            catalog,
            sidecar,
            gameplay,
            watched_actions: Vec::new(),
            sidecar_dir,
            active_slot: if validation {
                String::new()
            } else {
                "SARC0000".to_owned()
            },
            validation,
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
#[unsafe(no_mangle)]
/// # Safety
/// Called once by VIcki with its process-lifetime host table.
pub unsafe extern "system" fn vicki_plugin_init_v1(
    raw: *const vickimod_sdk::vicki_mod_api::HostV1,
) -> bool {
    unsafe { vickimod_sdk::host_settings::register_from_host(raw) }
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
            .name("vickimod-properties-init".into())
            .spawn(init_plugin);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::SecurityUpgrade;
    use crate::fleet::{SavedVehicleSpec, TrackerState};
    use crate::market::{MarketError, PurchaseChannel, SECONDS_PER_WEEK};
    use crate::risk::{RiskEvent, evaluate_home_warrant, resolve_opportunistic_burglary};
    use vickimod_sdk::state::WalletLedger;

    fn sample_catalog() -> PropertyCatalog {
        let json = include_str!("../../../catalog/properties/leonida_properties.json");
        serde_json::from_str(json).expect("valid leonida_properties.json")
    }

    #[test]
    fn pre_buckme_hideout_and_story_protection_and_weekly_rotation() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        let mut wallet = WalletLedger {
            dirty_cash: 50_000,
            clean_buckme: 2_500_000,
        };

        // Pre-BuckMe: off-the-books shack accepts Dirty Cash on site, legal garage is locked.
        let res_legal = market.buy_property(
            &cat,
            1002,
            OwnerId::Lucia,
            PurchaseChannel::ViceCityRealEstateApp,
            0,
            |buckme, amt| {
                if buckme {
                    wallet.spend_buckme(amt)
                } else {
                    wallet.spend_dirty_cash(amt)
                }
            },
        );
        assert_eq!(res_legal.unwrap_err(), MarketError::BuckMeLocked);

        assert!(
            market
                .buy_property(
                    &cat,
                    1001,
                    OwnerId::Lucia,
                    PurchaseChannel::OnSiteYardSignOrClaim,
                    0,
                    |buckme, amt| if buckme {
                        wallet.spend_buckme(amt)
                    } else {
                        wallet.spend_dirty_cash(amt)
                    },
                )
                .is_ok()
        );

        // Unlock BuckMe: Giorgio's Penthouse stays story-protected until flag clears.
        market.flags.buckme_unlocked = true;
        let res_pent = market.buy_property(
            &cat,
            1004,
            OwnerId::Jason,
            PurchaseChannel::ViceCityRealEstateApp,
            0,
            |buckme, amt| {
                if buckme {
                    wallet.spend_buckme(amt)
                } else {
                    wallet.spend_dirty_cash(amt)
                }
            },
        );
        assert_eq!(res_pent.unwrap_err(), MarketError::StoryProtected);

        // Rotating residence (id=1006) only lists ~20% of weeks (when (1006 + week) % 5 == 0 -> week 4).
        let rot = cat.find(1006).unwrap();
        assert!(!market.is_for_sale(rot, 0));
        assert!(market.is_for_sale(rot, 4 * SECONDS_PER_WEEK));

        // Criminal compound requires raid clear & cannot be bought via civilian phone app.
        let res_app = market.buy_property(
            &cat,
            2006,
            OwnerId::Jason,
            PurchaseChannel::ViceCityRealEstateApp,
            0,
            |buckme, amt| {
                if buckme {
                    wallet.spend_buckme(amt)
                } else {
                    wallet.spend_dirty_cash(amt)
                }
            },
        );
        assert_eq!(res_app.unwrap_err(), MarketError::CriminalNotListedOnApp);

        market.flags.raided_compounds.insert(2006);
        assert!(
            market
                .buy_property(
                    &cat,
                    2006,
                    OwnerId::Jason,
                    PurchaseChannel::OnSiteYardSignOrClaim,
                    0,
                    |buckme, amt| if buckme {
                        wallet.spend_buckme(amt)
                    } else {
                        wallet.spend_dirty_cash(amt)
                    },
                )
                .is_ok()
        );

        // 75% resale on 1001 -> 9000
        assert_eq!(
            market.sell_property(&cat, 1001, OwnerId::Lucia).unwrap(),
            9_000
        );
    }

    #[test]
    fn chop_shop_strips_trk_adv_and_unlocks_scooter_bros() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        market.flags.buckme_unlocked = true;
        market.flags.raided_compounds.insert(2006);
        market
            .buy_property(
                &cat,
                1002,
                OwnerId::Lucia,
                PurchaseChannel::ViceCityRealEstateApp,
                0,
                |_, _| true,
            )
            .unwrap();
        market
            .buy_property(
                &cat,
                2006,
                OwnerId::Lucia,
                PurchaseChannel::OnSiteYardSignOrClaim,
                0,
                |_, _| true,
            )
            .unwrap();

        let mut fleet = FleetManager::default();
        let vid = fleet
            .park_in_bay(SavedVehicleSpec {
                vehicle_id: 0,
                property_id: 1002,
                bay_id: 1,
                original_owner: OwnerId::Lucia,
                model_key: 0x1122_3344,
                display_name: String::new(),
                primary_color: 12,
                secondary_color: 0,
                livery_id: -1,
                plate: "HOT123".to_owned(),
                fuel_pct: 90,
                tracker: TrackerState::StolenAdvancedTracker,
                impounded: true,
                destroyed: false,
            })
            .unwrap();

        assert_eq!(fleet.legal_home_heat_bleed(1002, &cat), 3);
        assert_eq!(
            fleet.request_scooter_bros_delivery(vid).unwrap_err(),
            fleet::FleetError::UninsuredRawStolenVehicle
        );

        fleet
            .strip_tracker_at_chop_shop(vid, "CLEAN9", &market, &cat)
            .unwrap();
        assert_eq!(fleet.legal_home_heat_bleed(1002, &cat), 0);
        assert!(fleet.request_scooter_bros_delivery(vid).is_ok());
        assert!(fleet.recover_impound_or_insurance(vid).is_ok());
    }

    #[test]
    fn supply_chain_laundering_and_hidden_safe_warrant_protection() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        market.flags.buckme_unlocked = true;
        for id in [1002u32, 2001, 2003, 2005, 2008] {
            market.flags.raided_compounds.insert(id);
            market
                .buy_property(
                    &cat,
                    id,
                    OwnerId::Lucia,
                    PurchaseChannel::OnSiteYardSignOrClaim,
                    0,
                    |_, _| true,
                )
                .unwrap();
        }

        // Supply chain: Dock -> Lab -> Front -> Laundering Front
        assert!(EmpireLogistics::deposit_player_contraband(
            &mut market,
            2003,
            6
        ));
        let mut empire = EmpireLogistics::default();
        empire.dispatch_supply_chain(&mut market, &cat);
        assert!(!empire.runners.is_empty());
        assert!(empire.runners[0].is_materialized(cat.find(2001).unwrap().pos));

        let _ = empire.tick_runners(100.0, &mut market, &cat);
        assert!(market.owned[&2005].site_dirty_cash >= 40_000);
        empire.dispatch_supply_chain(&mut market, &cat);
        // The dispatching business determines the beneficiary, even if
        // ownership changes before the runner arrives.
        market.owned.get_mut(&2005).unwrap().original_buyer = OwnerId::Jason;
        let payouts = empire.tick_runners(100.0, &mut market, &cat);
        assert_eq!(payouts[&OwnerId::Lucia], (25_000, false));
        assert_eq!(payouts.len(), 1);
        market.owned.get_mut(&2005).unwrap().site_dirty_cash = 25_000;
        empire.dispatch_supply_chain(&mut market, &cat);
        let payouts = empire.tick_runners(100.0, &mut market, &cat);
        assert_eq!(payouts[&OwnerId::Jason], (25_000, false));
        assert_eq!(payouts.len(), 1);

        // Legal home warrant spares HiddenSafe cash while seizing unhidden stash.
        market
            .install_upgrade(1002, SecurityUpgrade::HiddenSafe, |_| true)
            .unwrap();
        market
            .install_upgrade(1002, SecurityUpgrade::MansionGuards, |_| true)
            .unwrap();
        {
            let home = market.owned.get_mut(&1002).unwrap();
            home.site_dirty_cash = 120_000;
            home.hidden_safe_cash = 400_000;
        }
        let fleet = FleetManager::default();
        let burg = resolve_opportunistic_burglary(1002, &mut market).unwrap();
        assert!(matches!(
            burg,
            RiskEvent::OpportunisticBurglary {
                auto_repelled: true,
                ..
            }
        ));
        let warrant = evaluate_home_warrant(1002, &mut market, &fleet, &cat).unwrap();
        assert_eq!(
            warrant,
            RiskEvent::SearchWarrant {
                property_id: 1002,
                seized_unhidden_cash: 120_000,
                spared_hidden_safe_cash: 400_000,
            }
        );
    }
}
