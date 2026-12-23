//! Offsets used by existing x64 plugins. Add new services as separate exports.
#![cfg(all(windows, target_pointer_width = "64"))]

use six_sdk::abi::*;
use std::mem::{align_of, offset_of, size_of};

#[test]
fn v7_tables_keep_every_callback_in_its_original_slot() {
    assert_eq!(SIX_CORE_ABI_VERSION, 7);
    assert_eq!(offset_of!(PluginVTableV1, abi_version), 0);
    assert_eq!(offset_of!(SixCoreApiV1, abi_version), 0);
    macro_rules! slots {
        ($table:ty, $($field:ident),+ $(,)?) => {{
            let offsets = [$(offset_of!($table, $field)),+];
            assert_eq!(align_of::<$table>(), 8);
            assert_eq!(size_of::<$table>(), (offsets.len() + 1) * 8);
            for (index, offset) in offsets.into_iter().enumerate() {
                assert_eq!(offset, (index + 1) * 8, "slot {}", index + 1);
            }
        }};
    }
    slots!(
        PluginVTableV1,
        name_ptr,
        user_data,
        on_tick,
        on_save_slot_changed,
        on_shutdown,
    );
    slots!(
        SixCoreApiV1,
        register_plugin,
        log_message,
        get_clock_snapshot,
        get_player_kinematics,
        claim_personal_interior,
        claim_syndicate_interior,
        release_interior,
        query_interior_access,
        get_effective_entity_set_override,
        get_mods_root_utf8,
        get_relationship_mode,
        set_relationship_mode,
        get_wallet,
        credit_wallet,
        spend_wallet,
        launder_wallet,
        push_quiet_sms,
        teleport_player,
        get_wanted_level,
        set_wanted_level,
        set_time_of_day,
        probe_native_async,
        get_last_native_probe,
        persist_sidecar_now,
        set_player_pose,
        heal_player,
        set_active_actor,
        poll_input_actions,
        submit_world_ui,
        post_hud_notification,
        get_story_gate_override,
        set_story_gate_override,
        get_player_vehicle,
        request_vehicle_spawn,
        poll_vehicle_spawn_result,
        despawn_vehicle_by_id,
        poll_dev_inspector,
        publish_dev_inspector,
    );
}

#[test]
fn v7_callback_payloads_keep_their_x64_layout() {
    assert_eq!(size_of::<GameClockSnapshot>(), 32);
    assert_eq!(offset_of!(GameClockSnapshot, epoch_seconds), 16);
    assert_eq!(size_of::<PlayerKinematics>(), 40);
    assert_eq!(offset_of!(PlayerKinematics, active_actor), 28);
    assert_eq!(size_of::<PlayerVehicleSnapshot>(), 32);
    assert_eq!(offset_of!(PlayerVehicleSnapshot, model_key), 8);
    assert_eq!(size_of::<WatchedActionV1>(), 8);
    assert_eq!(size_of::<DoorIndicatorV1>(), 16);
    assert_eq!(size_of::<DevInspectorInputV1>(), 10);
}
