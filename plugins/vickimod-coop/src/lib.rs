//! `vickimod_coop.asi` — Mod 04: Story Mode & Post-Campaign Co-Op plugin.

#![cfg_attr(test, allow(dead_code))]

pub mod session;

use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::net::UdpSocket;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

use parking_lot::Mutex;
use vickimod_sdk::abi::{
    GameClockSnapshot, PlayerKinematics, PluginVTableV1, VICKIMOD_CORE_ABI_VERSION,
    VickiModCoreApiV1, connect_core_from_plugin, resolve_vickimod_dir,
};
use vickimod_sdk::coop::{CoopMessage, MissionsCoopCatalog, seal_message};

use crate::session::CoopClientSession;

struct PluginState {
    api: &'static VickiModCoreApiV1,
    session: CoopClientSession,
    socket: Option<UdpSocket>,
    server_endpoint: Option<String>,
    session_key: [u8; 32],
}

static STATE: Mutex<Option<PluginState>> = Mutex::new(None);
static INITIALIZED: AtomicU8 = AtomicU8::new(0);
static PLUGIN_NAME: &[u8] = b"vickimod_coop\0";

fn load_missions(mods_dir: &Path) -> MissionsCoopCatalog {
    let path = mods_dir.join("catalog/coop/missions_coop.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<MissionsCoopCatalog>(&s).ok())
        .unwrap_or_default()
}

unsafe extern "system" fn on_tick(_user_data: *mut c_void, clock_ptr: *const GameClockSnapshot) {
    if clock_ptr.is_null() {
        return;
    }
    let clock = unsafe { *clock_ptr };
    let mut guard = STATE.lock();
    let Some(st) = guard.as_mut() else {
        return;
    };
    st.session.tick_pings(clock.frame_dt);

    if let (Some(sock), Some(ep)) = (&st.socket, &st.server_endpoint) {
        let mut kin = PlayerKinematics::default();
        if unsafe { (st.api.get_player_kinematics)(&mut kin) } && kin.valid {
            let msg = CoopMessage::KinematicsUpdate {
                peer_id: st.session.local_peer_id,
                actor: st.session.local_actor,
                pos: kin.pos,
                vel: kin.vel,
                wanted_stars: 0,
                downed: st.session.bleedout.active,
            };
            if let Ok(frame) = seal_message(&msg, &st.session_key) {
                let _ = sock.send_to(&frame, ep);
            }
        }
    }
}

unsafe extern "system" fn on_save_slot_changed(_user_data: *mut c_void, slot_ptr: *const c_char) {
    if slot_ptr.is_null() {
        return;
    }
    let slot = unsafe { std::ffi::CStr::from_ptr(slot_ptr) }.to_string_lossy();
    let msg = format!("vickimod_coop: active slot {slot}");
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
    let mods_dir = unsafe { resolve_vickimod_dir(api) };
    let missions = load_missions(&mods_dir);
    let endpoint = std::env::var("VICKIMOD_COOP_ENDPOINT").ok();
    let socket = endpoint.as_ref().and_then(|_| {
        let s = UdpSocket::bind("0.0.0.0:0").ok()?;
        let _ = s.set_nonblocking(true);
        Some(s)
    });

    {
        let mut guard = STATE.lock();
        *guard = Some(PluginState {
            api,
            session: CoopClientSession::new(missions),
            socket,
            server_endpoint: endpoint,
            session_key: [0x5Au8; 32],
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
            .name("vickimod-coop-init".into())
            .spawn(init_plugin);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use vickimod_sdk::coop::{FriendlyFireRule, MissionSyncProfile};
    use vickimod_sdk::state::OwnerId;

    fn sample_missions() -> MissionsCoopCatalog {
        serde_json::from_str(include_str!("../../../catalog/coop/missions_coop.json"))
            .expect("valid missions_coop.json")
    }

    #[test]
    fn post_intro_gate_character_bound_runner_and_clear_heat_first() {
        assert!(!CoopClientSession::can_host_session(false, false));
        assert!(CoopClientSession::can_host_session(true, false));
        assert!(CoopClientSession::can_host_session(false, true));

        let mut sess = CoopClientSession::new(sample_missions());
        // Host picked Jason (peer 1), Partner is Lucia (peer 2)
        sess.peer_actors.insert(1, OwnerId::Jason);
        sess.peer_actors.insert(2, OwnerId::Lucia);

        // Hospital Escape leads with Jason -> Peer 1 runs as Story Runner
        let (prof, _, runner) = sess.resolve_mission_runner("hospital_escape");
        assert_eq!(prof, MissionSyncProfile::TurnBasedSwitch);
        assert_eq!(runner, Some(1));

        // Raul Bank 01 leads with Lucia -> Peer 2 runs as Story Runner
        let (prof_b, _, runner_b) = sess.resolve_mission_runner("raul_bank_01");
        assert_eq!(prof_b, MissionSyncProfile::SimultaneousCoOp);
        assert_eq!(runner_b, Some(2));

        // Clear Heat First blocks launch when either peer has stars
        let hot_votes = vec![
            CoopMessage::MissionReadyVote {
                peer_id: 1,
                ready: true,
                wanted_stars: 2,
                busy_in_score: false,
            },
            CoopMessage::MissionReadyVote {
                peer_id: 2,
                ready: true,
                wanted_stars: 0,
                busy_in_score: false,
            },
        ];
        assert!(
            sess.evaluate_mission_launch("raul_bank_01", &hot_votes)
                .is_err()
        );

        let clean_votes = vec![
            CoopMessage::MissionReadyVote {
                peer_id: 1,
                ready: true,
                wanted_stars: 0,
                busy_in_score: false,
            },
            CoopMessage::MissionReadyVote {
                peer_id: 2,
                ready: true,
                wanted_stars: 0,
                busy_in_score: false,
            },
        ];
        let plan = sess
            .evaluate_mission_launch("raul_bank_01", &clean_votes)
            .unwrap();
        assert!(plan.auto_park_personal_vehicles);
        assert_eq!(plan.story_runner_peer_id, Some(2));
    }

    #[test]
    fn localized_wanted_bleedout_heist_removal_and_contextual_friendly_fire() {
        assert_eq!(
            CoopClientSession::propagate_accomplice_wanted(3, false, 0),
            0
        );
        assert_eq!(
            CoopClientSession::propagate_accomplice_wanted(3, true, 0),
            3
        );

        let mut sess = CoopClientSession::new(sample_missions());
        sess.enter_bleedout();
        assert!(sess.revive_by_partner());

        sess.enter_bleedout();
        sess.tick_bleedout(50.0, true);
        assert!(sess.bleedout.respawn_without_clock_skip);
        assert!(sess.bleedout.removed_from_active_heist);

        assert!(!CoopClientSession::effective_friendly_fire(
            FriendlyFireRule::DisabledCoOp,
            false,
            false
        ));
        assert!(CoopClientSession::effective_friendly_fire(
            FriendlyFireRule::DisabledCoOp,
            true,
            false
        ));
        assert!(CoopClientSession::effective_friendly_fire(
            FriendlyFireRule::DisabledCoOp,
            false,
            true
        ));
    }
}
