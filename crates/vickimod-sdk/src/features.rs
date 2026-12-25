//! Optional extension to ABI v7. All callbacks are process-lifetime, synchronous
//! and receive borrowed data only. Never keep a pointer into another module.
use crate::abi::{VickiModCoreApiV1, connect_core_from_plugin, resolve_vickimod_dir};
use crate::math::Vec3;
use std::{ffi::CStr, path::Path, sync::OnceLock};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct Standing {
    pub score: [f32; 2], // Jason, Lucia
    pub breaks: [u32; 2],
    pub relationship: i32,
    pub locked: bool,
    pub generation: u64,
}
pub type StoryPolicy = extern "system" fn(Standing) -> Standing;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RouteRules {
    pub wrong_way: bool,
    pub shortest: bool,
    pub avoid_highways: bool,
    pub zoom_foot: u32,
    pub zoom_vehicle: u32,
}
pub const POINTS: usize = 384;
pub const ARROWS: usize = 32;
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Arrow {
    pub at: Vec3,
    pub direction: Vec3,
}
#[repr(C)]
pub struct RouteLine {
    pub player: Vec3,
    pub count: u32,
    pub points: [Vec3; POINTS],
}
impl Default for RouteLine {
    fn default() -> Self {
        Self {
            player: Vec3::ZERO,
            count: 0,
            points: [Vec3::ZERO; POINTS],
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct RouteResult {
    pub length: f32,
    pub end: Vec3,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Trial {
    pub generation: u64,
    pub pin: Vec3,
    pub baseline: RouteResult,
    pub candidate: Vec3,
    pub result: RouteResult,
    pub completed: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Plan {
    pub probe: bool,
    pub accept: bool,
    pub point: Vec3,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Navigation {
    pub rules: RouteRules,
    pub plan: extern "system" fn(Trial) -> Plan,
    pub guidance: extern "system" fn(&RouteLine, &mut [Arrow; ARROWS]) -> u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct VehicleLabel {
    pub len: u32,
    pub utf8: [u8; 128],
}
impl Default for VehicleLabel {
    fn default() -> Self {
        Self {
            len: 0,
            utf8: [0; 128],
        }
    }
}
pub type VehicleLookup = extern "system" fn(u64, &mut VehicleLabel) -> bool;
#[repr(C)]
pub struct Services {
    pub navigation: extern "system" fn(Navigation) -> bool,
    pub route_line: extern "system" fn(&mut RouteLine) -> bool,
    pub story: extern "system" fn(StoryPolicy) -> bool,
    pub districts: extern "system" fn(&[u32; 48]) -> bool,
    pub vehicles: extern "system" fn(VehicleLookup) -> bool,
    pub label: VehicleLookup,
}
pub fn services() -> Option<&'static Services> {
    static API: OnceLock<&Services> = OnceLock::new();
    if let Some(s) = API.get() {
        return Some(*s);
    }
    let module = unsafe { GetModuleHandleW(windows_sys::w!("vickimod_core.dll")) };
    if module.is_null() {
        return None;
    }
    let f = unsafe { GetProcAddress(module, c"vickimod_core_features_v1".as_ptr().cast()) }?;
    let get: extern "system" fn() -> *const Services = unsafe { std::mem::transmute(f) };
    let api = unsafe { get().as_ref() }?;
    Some(*API.get_or_init(|| api))
}
pub fn vehicle_label(model: u64) -> Option<String> {
    let mut label = VehicleLabel::default();
    if !(services()?.label)(model, &mut label) {
        return None;
    }
    let name = std::str::from_utf8(label.utf8.get(..label.len as usize)?).ok()?;
    (!name.is_empty()).then(|| name.to_owned())
}
pub fn config<T: serde::de::DeserializeOwned + Default>(
    dir: &Path,
    name: &str,
) -> Result<T, String> {
    let file = dir.join(format!("{name}.json"));
    match std::fs::read(file) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.to_string()),
    }
}

pub type Init = fn(&Services, &Path) -> Result<bool, String>;
pub fn start(name: &'static CStr, init: Init) {
    // init lives in the calling ASI, which remains loaded for the whole game.
    let Ok(api) = (unsafe { connect_core_from_plugin(init as *const () as _) }) else {
        return;
    };
    let dir = unsafe { resolve_vickimod_dir(api) };
    let result = services()
        .ok_or_else(|| "feature extension unavailable".to_string())
        .and_then(|s| init(s, &dir));
    let (level, detail) = match result {
        Ok(true) => (2, "registered".to_string()),
        Ok(false) => (1, "inactive or already registered".to_string()),
        Err(e) => (1, e),
    };
    log(api, level, &format!("{}: {detail}", name.to_string_lossy()));
}
fn log(api: &VickiModCoreApiV1, level: u8, msg: &str) {
    unsafe { (api.log_message)(level, msg.as_ptr().cast(), msg.len()) }
}
#[macro_export]
macro_rules! feature_plugin {
    ($name:expr,$init:path) => {
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        /// # Safety
        /// Called only by the Windows loader for this module.
        pub unsafe extern "system" fn DllMain(
            module: *mut std::ffi::c_void,
            reason: u32,
            _: *mut std::ffi::c_void,
        ) -> i32 {
            if reason == 1 {
                unsafe {
                    windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls(module)
                };
                let _ = std::thread::Builder::new()
                    .name($name.to_string_lossy().into_owned())
                    .spawn(|| $crate::features::start($name, $init));
            }
            1
        }
    };
}

/// Like [`feature_plugin!`], plus exports `vicki_plugin_init_v1` so the plugin
/// receives VIcki Host v1 `SettingsV1` before `init` runs.
#[macro_export]
macro_rules! feature_plugin_host {
    ($name:expr,$init:path) => {
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        /// # Safety
        /// Called once by VIcki with its process-lifetime host table.
        pub unsafe extern "system" fn vicki_plugin_init_v1(
            raw: *const $crate::vicki_mod_api::HostV1,
        ) -> bool {
            unsafe { $crate::host_settings::register_from_host(raw) }
        }
        $crate::feature_plugin!($name, $init);
    };
}
