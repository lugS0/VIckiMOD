//! `vickimod_core.dll` — Standalone shared runtime for VIckiMOD on VIcki (`v1.0.2.1`).

mod blip_trace;
pub mod bridge;
pub mod dev_overlay;
mod economy;
mod features;
pub mod game_thread;
pub mod host;
pub mod memory;
mod native_map;
pub mod natives;
pub mod options;
mod region_trace;
mod script_context;
pub mod title_v1021;
pub mod vicki_host;

#[cfg(not(test))]
use std::ffi::c_void;

use vickimod_sdk::abi::VickiModCoreApiV1;

// Export a recognizable marker so distribution tooling can reject a
// validation DLL even when it is renamed or copied from another build.
#[cfg(feature = "validation")]
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_validation_build_v1() -> u32 {
    1
}

// Preserve discovery symbols across builds. Optional write tables are
// unavailable in the player build even if test variables are inherited.
fn validation_api<T>(table: &'static T) -> *const T {
    if cfg!(feature = "validation") {
        table
    } else {
        std::ptr::null()
    }
}

#[cfg(not(test))]
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;

#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_api_v1() -> *const VickiModCoreApiV1 {
    &host::API_V1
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
        unsafe { DisableThreadLibraryCalls(hinst_dll) };
        host::start_watcher_thread();
    }
    1
}
