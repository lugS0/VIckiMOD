//! Stable `#[repr(C)]` C ABI connecting `vickimod_core.dll` and modular `.asi` plugins.

use std::ffi::{c_char, c_void};
use std::path::PathBuf;

use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
};

use crate::math::Vec3;
use crate::state::{AccessDisposition, OwnerId, StoryGateOverride};

pub const VICKIMOD_CORE_ABI_VERSION: u32 = 7;
pub const MAX_WATCHED_ACTIONS: usize = 16;
pub const MAX_DOOR_INDICATORS: usize = 12;

/// Optional overlay extension. Coordinates are pixels relative to the map center, north up.
pub const VENUE_MAP_SIZE: i32 = 192;
pub const MAX_VENUE_QUADS: usize = 128;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VenueQuadV1 {
    pub points: [[i16; 2]; 4],
    pub rgb: [u8; 3],
}

pub type PublishVenueMapV1 = unsafe extern "system" fn(*const VenueQuadV1, usize, i16, bool);

/// Resolve separately so existing v7 plugins and cores stay compatible.
pub fn venue_map_publisher() -> Option<PublishVenueMapV1> {
    let name: Vec<u16> = "vickimod_core.dll\0".encode_utf16().collect();
    let core = unsafe { GetModuleHandleW(name.as_ptr()) };
    if core.is_null() {
        return None;
    }
    let sym = unsafe { GetProcAddress(core, c"vickimod_core_venue_map_v1".as_ptr().cast()) }?;
    // SAFETY: this versioned export has the PublishVenueMapV1 signature.
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, PublishVenueMapV1>(sym)
    })
}

pub const PLUGIN_CHANNEL_INTERIORS: u32 = 1;
pub const PLUGIN_CHANNEL_PROPERTIES: u32 = 2;
pub const PLUGIN_CHANNEL_ROBBERIES: u32 = 3;
pub const PLUGIN_CHANNEL_ACTIVITIES: u32 = 4;
pub const PLUGIN_CHANNEL_COOP: u32 = 5;

/// Matches `larp_gpu::overlay::perf::Size`: `Off = 0`, `Simple = 1`, `Full = 2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PerfMonitorState {
    #[default]
    Off = 0,
    Simple = 1,
    Full = 2,
}

impl PerfMonitorState {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Simple,
            2 => Self::Full,
            _ => Self::Off,
        }
    }

    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_full(self) -> bool {
        matches!(self, Self::Full)
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Off => Self::Simple,
            Self::Simple => Self::Full,
            Self::Full => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Simple => "Simple",
            Self::Full => "Full",
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WatchedActionV1 {
    pub action_hash: u32,
    pub suppress_vanilla: bool,
    pub pressed: bool,
    pub just_pressed: bool,
    pub just_released: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DoorIndicatorV1 {
    pub pos: Vec3,
    /// `0 = OpenUnlocked` (Green), `1 = LockedBreachable` (Amber),
    /// `2 = PropertyForSaleLegal` (Sky Cyan), `3 = PropertyForSaleDirty` (Gold),
    /// `4 = GarageBayEmpty` (Cool Blue), `5 = GarageBayOccupied` (Emerald Cyan).
    pub state: u8,
    pub alpha: u8, // 0..=255
    pub _pad: [u8; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlayerVehicleSnapshot {
    pub in_vehicle: bool,
    pub entity_id: u32,
    pub model_key: u64,
    pub pos: Vec3,
    pub heading_deg: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DevInspectorInputV1 {
    pub inspector_open: bool,
    pub is_active_tab: bool,
    pub perf_monitor: u8,
    pub f10_menu_open: bool,
    pub nav_up: bool,
    pub nav_down: bool,
    pub nav_left: bool,
    pub nav_right: bool,
    pub nav_confirm: bool,
    pub nav_back: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct GameClockSnapshot {
    pub valid: bool,
    pub on_mission: bool,
    pub clock_paused: bool,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub epoch_seconds: i64,
    pub frame_dt: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct PlayerKinematics {
    pub valid: bool,
    pub pos: Vec3,
    pub vel: Vec3,
    /// Only authoritative for a valid sample. Pause actor-dependent actions
    /// while Core is confirming the campaign character after a load or switch.
    pub active_actor: u8,
    pub heading_deg: f32,
    pub inside_interior_collision: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PluginVTableV1 {
    pub abi_version: u32,
    pub name_ptr: *const c_char,
    pub user_data: *mut c_void,
    pub on_tick: Option<unsafe extern "system" fn(*mut c_void, *const GameClockSnapshot)>,
    pub on_save_slot_changed: Option<unsafe extern "system" fn(*mut c_void, *const c_char)>,
    pub on_shutdown: Option<unsafe extern "system" fn(*mut c_void)>,
}

#[repr(C)]
pub struct VickiModCoreApiV1 {
    pub abi_version: u32,
    pub register_plugin: unsafe extern "system" fn(*const PluginVTableV1) -> bool,
    pub log_message: unsafe extern "system" fn(u8, *const c_char, usize),
    pub get_clock_snapshot: unsafe extern "system" fn(*mut GameClockSnapshot) -> bool,
    pub get_player_kinematics: unsafe extern "system" fn(*mut PlayerKinematics) -> bool,
    pub claim_personal_interior: unsafe extern "system" fn(u32, u8, u8, u8, u32) -> bool,
    pub claim_syndicate_interior: unsafe extern "system" fn(u32, u32, u8, u32) -> bool,
    pub release_interior: unsafe extern "system" fn(u32) -> bool,
    pub query_interior_access: unsafe extern "system" fn(u32, u8) -> u8,
    pub get_effective_entity_set_override: unsafe extern "system" fn(u32, *mut u32) -> bool,
    pub get_mods_root_utf8: unsafe extern "system" fn(*mut u8, usize) -> usize,
    pub get_relationship_mode: unsafe extern "system" fn() -> u8,
    pub set_relationship_mode: unsafe extern "system" fn(u8),
    pub get_wallet: unsafe extern "system" fn(u8, *mut i64, *mut i64) -> bool,
    pub credit_wallet: unsafe extern "system" fn(u8, i64, i64) -> bool,
    pub spend_wallet: unsafe extern "system" fn(u8, u8, i64) -> bool,
    pub launder_wallet: unsafe extern "system" fn(u8, i64, i64, *mut i64, *mut bool) -> bool,
    pub push_quiet_sms: unsafe extern "system" fn(*const c_char, usize, *const c_char, usize),
    pub teleport_player: unsafe extern "system" fn(Vec3) -> bool,
    pub get_wanted_level: unsafe extern "system" fn() -> u8,
    pub set_wanted_level: unsafe extern "system" fn(u8) -> bool,
    pub set_time_of_day: unsafe extern "system" fn(i32, i32, i32) -> bool,
    pub probe_native_async: unsafe extern "system" fn(u64, *const u64, usize) -> bool,
    pub get_last_native_probe: unsafe extern "system" fn(*mut u64, *mut [u64; 4]) -> bool,
    pub persist_sidecar_now: unsafe extern "system" fn(),
    pub set_player_pose: unsafe extern "system" fn(Vec3, f32) -> bool,
    pub heal_player: unsafe extern "system" fn() -> bool,
    /// Legacy v7 setter. Ignored when the live title supplies the character.
    pub set_active_actor: unsafe extern "system" fn(u8),
    pub poll_input_actions: unsafe extern "system" fn(u32, *mut WatchedActionV1, usize) -> usize,
    pub submit_world_ui: unsafe extern "system" fn(
        u32,
        *const WatchedActionV1,
        usize,
        *const c_char,
        usize,
        *const DoorIndicatorV1,
        usize,
    ) -> bool,
    pub post_hud_notification: unsafe extern "system" fn(*const c_char, usize) -> bool,
    pub get_story_gate_override: unsafe extern "system" fn() -> u8,
    pub set_story_gate_override: unsafe extern "system" fn(u8),
    pub get_player_vehicle: unsafe extern "system" fn(*mut PlayerVehicleSnapshot) -> bool,
    pub request_vehicle_spawn: unsafe extern "system" fn(u64, u64, Vec3, f32) -> bool,
    pub poll_vehicle_spawn_result: unsafe extern "system" fn(u64, *mut u32) -> i8,
    pub despawn_vehicle_by_id: unsafe extern "system" fn(u32) -> bool,
    pub poll_dev_inspector: unsafe extern "system" fn(u32, *mut DevInspectorInputV1) -> bool,
    pub publish_dev_inspector: unsafe extern "system" fn(
        u32,
        *const c_char,
        usize,
        *const c_char,
        usize,
        *const c_char,
        usize,
        usize,
        *const c_char,
        usize,
    ) -> bool,
}

/// Drop stale prompts, input bindings and wallet information during a transition.
///
/// # Safety
/// The API must be live and the caller must own this UI channel.
pub unsafe fn awaiting_character(api: &VickiModCoreApiV1, channel: u32, tab: &str) {
    let status = "Waiting for the active protagonist";
    let empty = c"".as_ptr();
    let mut discarded = DevInspectorInputV1::default();
    unsafe {
        // A confirm pressed during a switch must not buy or sell on resume.
        (api.poll_dev_inspector)(channel, &mut discarded);
        (api.submit_world_ui)(channel, std::ptr::null(), 0, empty, 0, std::ptr::null(), 0);
        (api.publish_dev_inspector)(
            channel,
            tab.as_ptr().cast(),
            tab.len(),
            status.as_ptr().cast(),
            status.len(),
            empty,
            0,
            0,
            empty,
            0,
        );
    }
}

/// Helper for plugins to resolve the shared `vickimod` root directory via `VickiModCoreApiV1::get_mods_root_utf8`.
///
/// # Safety
/// `api` must be a valid `VickiModCoreApiV1` reference returned by `connect_core_from_plugin`.
pub unsafe fn resolve_vickimod_dir(api: &VickiModCoreApiV1) -> PathBuf {
    let mut buf = vec![0u8; 512];
    let needed = unsafe { (api.get_mods_root_utf8)(buf.as_mut_ptr(), buf.len()) };
    if needed > buf.len() {
        buf.resize(needed, 0);
        let _ = unsafe { (api.get_mods_root_utf8)(buf.as_mut_ptr(), buf.len()) };
    }
    let len = needed.min(buf.len());
    let root = String::from_utf8_lossy(&buf[..len]).into_owned();
    PathBuf::from(root).join("vickimod")
}

pub fn disposition_from_u8(v: u8) -> AccessDisposition {
    match v {
        1 => AccessDisposition::OwnerFullAccess,
        2 => AccessDisposition::GuestKeyAccess,
        3 => AccessDisposition::EstrangedLockedTrespass,
        4 => AccessDisposition::PrivateLockedTrespass,
        _ => AccessDisposition::UnclaimedNpc,
    }
}

pub fn owner_from_u8(v: u8) -> OwnerId {
    match v {
        1 => OwnerId::Jason,
        2 => OwnerId::Associate3,
        3 => OwnerId::Associate4,
        _ => OwnerId::Lucia,
    }
}

pub fn story_gate_from_u8(v: u8) -> StoryGateOverride {
    StoryGateOverride::from_u8(v)
}

/// Locates and loads `vickimod_core.dll` beside the calling `.asi` plugin (or already
/// loaded in the process) and validates `VICKIMOD_CORE_ABI_VERSION`.
///
/// # Safety
/// `plugin_addr` must be a valid pointer inside the calling `.asi` module (e.g. a function pointer).
pub unsafe fn connect_core_from_plugin(
    plugin_addr: *const c_void,
) -> Result<&'static VickiModCoreApiV1, String> {
    let mut plugin_mod = std::ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            plugin_addr.cast(),
            &mut plugin_mod,
        )
    };

    let core_name: Vec<u16> = "vickimod_core.dll\0".encode_utf16().collect();
    let mut core_mod = unsafe { GetModuleHandleW(core_name.as_ptr()) };

    if core_mod.is_null() && ok != 0 && !plugin_mod.is_null() {
        let mut buf = vec![0u16; 1024];
        let len = unsafe { GetModuleFileNameW(plugin_mod, buf.as_mut_ptr(), buf.len() as u32) };
        if len > 0 {
            let path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
            if let Some(dir) = path.parent() {
                let candidate: Vec<u16> = dir
                    .join("vickimod_core.dll")
                    .as_os_str()
                    .to_string_lossy()
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                core_mod = unsafe { LoadLibraryW(candidate.as_ptr()) };
            }
        }
    }
    if core_mod.is_null() {
        core_mod = unsafe { LoadLibraryW(core_name.as_ptr()) };
    }
    if core_mod.is_null() {
        return Err("could not locate or load vickimod_core.dll".to_owned());
    }

    // SAFETY: Core was loaded above and stays resident for this process.
    unsafe { core_api(core_mod) }
}

/// Inspect the existing connection without loading a DLL.
#[cfg(windows)]
pub(crate) fn resident() -> bool {
    // SAFETY: only consult the already loaded, process-lifetime Core.
    unsafe {
        let core = GetModuleHandleW(windows_sys::w!("vickimod_core.dll"));
        !core.is_null() && core_api(core).is_ok()
    }
}

unsafe fn core_api(
    core_mod: windows_sys::Win32::Foundation::HMODULE,
) -> Result<&'static VickiModCoreApiV1, String> {
    let sym = unsafe { GetProcAddress(core_mod, c"vickimod_core_api_v1".as_ptr().cast()) };
    let Some(sym) = sym else {
        return Err("vickimod_core.dll does not export vickimod_core_api_v1".to_owned());
    };
    let getter: unsafe extern "system" fn() -> *const VickiModCoreApiV1 =
        unsafe { std::mem::transmute(sym) };
    let api_ptr = unsafe { getter() };
    if api_ptr.is_null() {
        return Err("vickimod_core_api_v1 returned null".to_owned());
    }
    if !api_ptr.is_aligned() {
        return Err("vickimod_core_api_v1 returned a misaligned table".to_owned());
    }
    // Older tables can be shorter than VickiModCoreApiV1. Read only the common
    // ABI version until the provider guarantees the complete v7 layout.
    let version = unsafe { api_ptr.cast::<u32>().read() };
    if version != VICKIMOD_CORE_ABI_VERSION {
        return Err(format!(
            "vickimod_core ABI mismatch: expected {}, got {}",
            VICKIMOD_CORE_ABI_VERSION, version
        ));
    }
    Ok(unsafe { &*api_ptr })
}
