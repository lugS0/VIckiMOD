//! Frozen contract for existing x64 plugins. Add new services as separate exports.
#![cfg(all(windows, target_pointer_width = "64"))]

use std::ffi::{c_char, c_void};
use std::mem::{align_of, offset_of, size_of};
use vickimod_sdk::{abi::*, math::Vec3};

// A signature can change without moving a single byte. Check the field's
// declared type at compile time without constructing or calling a live table.
fn field_type<Record, Field>(_: fn(&Record) -> &Field) {}

#[test]
fn v7_tables_keep_every_callback_in_its_original_slot() {
    assert_eq!(VICKIMOD_CORE_ABI_VERSION, 7);
    macro_rules! slots {
        ($table:ty, $($field:ident: $ty:ty),+ $(,)?) => {{
            field_type::<$table, u32>(|t| &t.abi_version);
            assert_eq!(offset_of!($table, abi_version), 0);
            $(field_type::<$table, $ty>(|t| &t.$field);)+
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
        name_ptr: *const c_char,
        user_data: *mut c_void,
        on_tick: Option<unsafe extern "system" fn(*mut c_void, *const GameClockSnapshot)>,
        on_save_slot_changed: Option<unsafe extern "system" fn(*mut c_void, *const c_char)>,
        on_shutdown: Option<unsafe extern "system" fn(*mut c_void)>,
    );
    slots!(
        VickiModCoreApiV1,
        register_plugin: unsafe extern "system" fn(*const PluginVTableV1) -> bool,
        log_message: unsafe extern "system" fn(u8, *const c_char, usize),
        get_clock_snapshot: unsafe extern "system" fn(*mut GameClockSnapshot) -> bool,
        get_player_kinematics: unsafe extern "system" fn(*mut PlayerKinematics) -> bool,
        claim_personal_interior: unsafe extern "system" fn(u32, u8, u8, u8, u32) -> bool,
        claim_syndicate_interior: unsafe extern "system" fn(u32, u32, u8, u32) -> bool,
        release_interior: unsafe extern "system" fn(u32) -> bool,
        query_interior_access: unsafe extern "system" fn(u32, u8) -> u8,
        get_effective_entity_set_override: unsafe extern "system" fn(u32, *mut u32) -> bool,
        get_mods_root_utf8: unsafe extern "system" fn(*mut u8, usize) -> usize,
        get_relationship_mode: unsafe extern "system" fn() -> u8,
        set_relationship_mode: unsafe extern "system" fn(u8),
        get_wallet: unsafe extern "system" fn(u8, *mut i64, *mut i64) -> bool,
        credit_wallet: unsafe extern "system" fn(u8, i64, i64) -> bool,
        spend_wallet: unsafe extern "system" fn(u8, u8, i64) -> bool,
        launder_wallet: unsafe extern "system" fn(u8, i64, i64, *mut i64, *mut bool) -> bool,
        push_quiet_sms: unsafe extern "system" fn(*const c_char, usize, *const c_char, usize),
        teleport_player: unsafe extern "system" fn(Vec3) -> bool,
        get_wanted_level: unsafe extern "system" fn() -> u8,
        set_wanted_level: unsafe extern "system" fn(u8) -> bool,
        set_time_of_day: unsafe extern "system" fn(i32, i32, i32) -> bool,
        probe_native_async: unsafe extern "system" fn(u64, *const u64, usize) -> bool,
        get_last_native_probe: unsafe extern "system" fn(*mut u64, *mut [u64; 4]) -> bool,
        persist_sidecar_now: unsafe extern "system" fn(),
        set_player_pose: unsafe extern "system" fn(Vec3, f32) -> bool,
        heal_player: unsafe extern "system" fn() -> bool,
        set_active_actor: unsafe extern "system" fn(u8),
        poll_input_actions: unsafe extern "system" fn(u32, *mut WatchedActionV1, usize) -> usize,
        submit_world_ui: unsafe extern "system" fn(
            u32, *const WatchedActionV1, usize, *const c_char, usize, *const DoorIndicatorV1, usize,
        ) -> bool,
        post_hud_notification: unsafe extern "system" fn(*const c_char, usize) -> bool,
        get_story_gate_override: unsafe extern "system" fn() -> u8,
        set_story_gate_override: unsafe extern "system" fn(u8),
        get_player_vehicle: unsafe extern "system" fn(*mut PlayerVehicleSnapshot) -> bool,
        request_vehicle_spawn: unsafe extern "system" fn(u64, u64, Vec3, f32) -> bool,
        poll_vehicle_spawn_result: unsafe extern "system" fn(u64, *mut u32) -> i8,
        despawn_vehicle_by_id: unsafe extern "system" fn(u32) -> bool,
        poll_dev_inspector: unsafe extern "system" fn(u32, *mut DevInspectorInputV1) -> bool,
        publish_dev_inspector: unsafe extern "system" fn(
            u32, *const c_char, usize, *const c_char, usize, *const c_char, usize, usize,
            *const c_char, usize,
        ) -> bool,
    );
}

#[test]
fn v7_callback_payloads_keep_their_x64_layout() {
    macro_rules! record {
        ($record:ty, $size:literal, $align:literal, $($field:ident: $ty:ty => $offset:literal),+ $(,)?) => {{
            assert_eq!(size_of::<$record>(), $size, stringify!($record));
            assert_eq!(align_of::<$record>(), $align, stringify!($record));
            $(
                field_type::<$record, $ty>(|r| &r.$field);
                assert_eq!(offset_of!($record, $field), $offset, stringify!($record.$field));
            )+
        }};
    }
    record!(Vec3, 12, 4, x: f32 => 0, y: f32 => 4, z: f32 => 8);
    record!(GameClockSnapshot, 32, 8,
        valid: bool => 0, on_mission: bool => 1, clock_paused: bool => 2,
        hour: i32 => 4, minute: i32 => 8, second: i32 => 12,
        epoch_seconds: i64 => 16, frame_dt: f32 => 24,
    );
    record!(PlayerKinematics, 40, 4,
        valid: bool => 0, pos: Vec3 => 4, vel: Vec3 => 16,
        active_actor: u8 => 28, heading_deg: f32 => 32, inside_interior_collision: bool => 36,
    );
    record!(PlayerVehicleSnapshot, 32, 8,
        in_vehicle: bool => 0, entity_id: u32 => 4, model_key: u64 => 8,
        pos: Vec3 => 16, heading_deg: f32 => 28,
    );
    record!(WatchedActionV1, 8, 4,
        action_hash: u32 => 0, suppress_vanilla: bool => 4, pressed: bool => 5,
        just_pressed: bool => 6, just_released: bool => 7,
    );
    record!(DoorIndicatorV1, 16, 4,
        pos: Vec3 => 0, state: u8 => 12, alpha: u8 => 13, _pad: [u8; 2] => 14,
    );
    record!(DevInspectorInputV1, 10, 1,
        inspector_open: bool => 0, is_active_tab: bool => 1,
        perf_monitor: u8 => 2, f10_menu_open: bool => 3,
        nav_up: bool => 4, nav_down: bool => 5, nav_left: bool => 6,
        nav_right: bool => 7, nav_confirm: bool => 8, nav_back: bool => 9,
    );
}
