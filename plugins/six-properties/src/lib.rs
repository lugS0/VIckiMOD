//! `six_properties.asi` — Mod 02: Property & Criminal Empire System.

#![cfg_attr(test, allow(dead_code))]

pub mod catalog;
pub mod empire;
pub mod fleet;
pub mod market;
pub mod risk;

use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use six_sdk::abi::{
    GameClockSnapshot, PlayerKinematics, PluginVTableV1, SIX_CORE_ABI_VERSION, SixCoreApiV1,
    connect_core_from_plugin, resolve_six_mods_dir,
};
use six_sdk::state::OwnerId;

use crate::catalog::PropertyCatalog;
use crate::empire::EmpireLogistics;
use crate::fleet::FleetManager;
use crate::market::PropertyMarket;

#[derive(Debug, Default, Serialize, Deserialize)]
struct PropertiesSidecar {
    market: PropertyMarket,
    fleet: FleetManager,
    empire: EmpireLogistics,
}

struct PluginState {
    api: &'static SixCoreApiV1,
    catalog: PropertyCatalog,
    sidecar: PropertiesSidecar,
    sidecar_dir: PathBuf,
    active_slot: String,
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"six_properties\0";

fn load_catalog(mods_dir: &Path) -> PropertyCatalog {
    let path = mods_dir.join("catalog/properties/leonida_properties.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PropertyCatalog>(&s).ok())
        .unwrap_or_default()
}

fn load_sidecar(dir: &Path, slot: &str) -> PropertiesSidecar {
    let path = dir.join(format!("{slot}.properties.json"));
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PropertiesSidecar>(&s).ok())
        .unwrap_or_default()
}

unsafe extern "system" fn on_tick(
    _user_data: *mut c_void,
    clock_ptr: *const GameClockSnapshot,
) {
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
    let _ = unsafe { (st.api.get_player_kinematics)(&mut kin) };
    let (market, empire) = (&mut st.sidecar.market, &mut st.sidecar.empire);
    empire.tick_accum_sec += clock.frame_dt.max(0.0);
    if empire.tick_accum_sec >= 2.0 {
        empire.tick_accum_sec = 0.0;
        empire.dispatch_supply_chain(market, &st.catalog);
    }
    let (wash_amount, audit_risk) = empire.tick_runners(clock.frame_dt, market, &st.catalog);
    if wash_amount > 0 {
        let mut washed = 0i64;
        let mut risk_flag = false;
        let _ = unsafe {
            (st.api.credit_wallet)(OwnerId::Lucia as u8, wash_amount, 0)
        };
        let _ = unsafe {
            (st.api.launder_wallet)(
                OwnerId::Lucia as u8,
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
        st.sidecar = load_sidecar(&st.sidecar_dir, &slot);
        let msg = format!("six_properties: loaded sidecar for {slot}");
        if let Ok(c) = CString::new(msg.as_str()) {
            unsafe { (st.api.log_message)(2, c.as_ptr(), msg.len()) };
        }
    }
}

unsafe extern "system" fn on_shutdown(_user_data: *mut c_void) {
    let mut guard = STATE.lock();
    if let Some(st) = guard.as_ref() {
        let _ = fs::create_dir_all(&st.sidecar_dir);
        let path = st.sidecar_dir.join(format!("{}.properties.json", st.active_slot));
        if let Ok(json) = serde_json::to_string_pretty(&st.sidecar) {
            let _ = fs::write(path, json);
        }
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
    let catalog = load_catalog(&mods_dir);
    let sidecar_dir = mods_dir.join("saves");
    let sidecar = load_sidecar(&sidecar_dir, "SARC0000");

    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            catalog,
            sidecar,
            sidecar_dir,
            active_slot: "SARC0000".to_owned(),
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
            .name("six-properties-init".into())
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
    use six_sdk::state::WalletLedger;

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
            |buckme, amt| if buckme { wallet.spend_buckme(amt) } else { wallet.spend_dirty_cash(amt) },
        );
        assert_eq!(res_legal.unwrap_err(), MarketError::BuckMeLocked);

        assert!(market
            .buy_property(
                &cat,
                1001,
                OwnerId::Lucia,
                PurchaseChannel::OnSiteYardSignOrClaim,
                0,
                |buckme, amt| if buckme { wallet.spend_buckme(amt) } else { wallet.spend_dirty_cash(amt) },
            )
            .is_ok());

        // Unlock BuckMe: Giorgio's Penthouse stays story-protected until flag clears.
        market.flags.buckme_unlocked = true;
        let res_pent = market.buy_property(
            &cat,
            1004,
            OwnerId::Jason,
            PurchaseChannel::ViceCityRealEstateApp,
            0,
            |buckme, amt| if buckme { wallet.spend_buckme(amt) } else { wallet.spend_dirty_cash(amt) },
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
            |buckme, amt| if buckme { wallet.spend_buckme(amt) } else { wallet.spend_dirty_cash(amt) },
        );
        assert_eq!(res_app.unwrap_err(), MarketError::CriminalNotListedOnApp);

        market.flags.raided_compounds.insert(2006);
        assert!(market
            .buy_property(
                &cat,
                2006,
                OwnerId::Jason,
                PurchaseChannel::OnSiteYardSignOrClaim,
                0,
                |buckme, amt| if buckme { wallet.spend_buckme(amt) } else { wallet.spend_dirty_cash(amt) },
            )
            .is_ok());

        // 75% resale on 1001 -> 9000
        assert_eq!(market.sell_property(&cat, 1001, OwnerId::Lucia).unwrap(), 9_000);
    }

    #[test]
    fn chop_shop_strips_trk_adv_and_unlocks_scooter_bros() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        market.flags.buckme_unlocked = true;
        market.flags.raided_compounds.insert(2006);
        market
            .buy_property(&cat, 1002, OwnerId::Lucia, PurchaseChannel::ViceCityRealEstateApp, 0, |_, _| true)
            .unwrap();
        market
            .buy_property(&cat, 2006, OwnerId::Lucia, PurchaseChannel::OnSiteYardSignOrClaim, 0, |_, _| true)
            .unwrap();

        let mut fleet = FleetManager::default();
        let vid = fleet
            .park_in_bay(SavedVehicleSpec {
                vehicle_id: 0,
                property_id: 1002,
                bay_id: 1,
                original_owner: OwnerId::Lucia,
                model_hash: 0x1122_3344,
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
                .buy_property(&cat, id, OwnerId::Lucia, PurchaseChannel::OnSiteYardSignOrClaim, 0, |_, _| true)
                .unwrap();
        }

        // Supply chain: Dock -> Lab -> Front -> Laundering Front
        assert!(EmpireLogistics::deposit_player_contraband(&mut market, 2003, 6));
        let mut empire = EmpireLogistics::default();
        empire.dispatch_supply_chain(&mut market, &cat);
        assert!(!empire.runners.is_empty());
        assert!(empire.runners[0].is_materialized(cat.find(2001).unwrap().pos));

        let _ = empire.tick_runners(100.0, &mut market, &cat);
        assert!(market.owned[&2005].site_dirty_cash >= 40_000);
        empire.dispatch_supply_chain(&mut market, &cat);
        let (washed, audit) = empire.tick_runners(100.0, &mut market, &cat);
        assert_eq!(washed, 25_000);
        assert!(!audit);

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
