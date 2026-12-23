//! `six_core.dll` — Standalone shared runtime for `six-mods` on VODKA (`v1.0.2.1`).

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
mod region_trace;
mod script_context;
pub mod title_v1021;
pub mod vodka_host;

#[cfg(not(test))]
use std::ffi::c_void;

use six_sdk::abi::SixCoreApiV1;
#[cfg(not(test))]
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;

#[unsafe(no_mangle)]
pub extern "system" fn six_core_api_v1() -> *const SixCoreApiV1 {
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
