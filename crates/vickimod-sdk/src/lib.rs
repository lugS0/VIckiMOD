//! Shared SDK for `vickimod_core.dll` and modular VIckiMOD `.asi` plugins.
//!
//! Start with [`abi::connect_core_from_plugin`] on Windows x64, then use
//! [`capabilities::Capabilities::detect`] to inspect optional services.
//! Only the [`abi`] v7 tables are the stable baseline. Match your SDK and
//! Core revisions when using experimental services.
//!
//! - [`save_events`] hands plugin state to the host at game save and restore.
//! - [`world`], [`interactions`] and [`native_map`] expose player context,
//!   station input and map areas.
//! - [`entities`] manages keyed native objects. Use [`entities::WorldStream`]
//!   and [`entities::components`] for durable placements.
//! - [`native_assets`] describes additive native resources and queries status.
//! - [`accounts`] and [`loot`] provide observations. Use [`payments::Checkout`]
//!   for purchases and [`loot_spawn`] for world loot.

// Compile the examples consumers actually see, without embedding the guides in plugins.
#[cfg(doctest)]
mod guides {
    #[doc = include_str!("../../../docs/sdk-getting-started.md")]
    mod getting_started {}
    #[doc = include_str!("../../../docs/sdk-reference.md")]
    mod reference {}
    #[doc = include_str!("../../../docs/additive-assets.md")]
    mod assets {}
    #[doc = include_str!("../../../docs/inventory-api.md")]
    mod inventory {}
    #[doc = include_str!("../../../docs/native-economy.md")]
    mod economy {}
    #[doc = include_str!("../../../docs/entities.md")]
    mod entities {}
    #[doc = include_str!("../../../docs/native-map-areas.md")]
    mod map {}
    #[doc = include_str!("../../../docs/nearby.md")]
    mod nearby {}
    #[doc = include_str!("../../../docs/payment-api.md")]
    mod payment {}
    #[doc = include_str!("../../../docs/world-loot.md")]
    mod loot {}
}

pub mod abi;
pub mod accounts;
pub mod assets;
pub mod buckme;
pub mod capabilities;
pub mod cash;
pub mod catalog;
pub mod coop;
pub mod economy;
pub mod entities;
#[cfg(windows)]
mod extension;
pub mod features;
pub mod hash;
pub mod host_settings;
pub mod interactions;
pub mod loot;
pub mod loot_spawn;
pub mod math;
pub mod native_assets;
pub mod native_map;
pub mod native_objects;
pub mod payments;
pub mod save_events;
pub mod spatial;
pub mod state;
pub mod world;
pub use vicki_mod_api;

/// Resolve data beside the loaded plugin, even in an extra mods folder.
/// Fall back to the executable's mods folder for standalone tools.
#[cfg(windows)]
pub fn loaded_mods_root(filename: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let name: Vec<_> = filename.encode_utf16().chain([0]).collect();
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return std::env::current_exe()
            .ok()?
            .parent()
            .map(|p| p.join("mods"));
    }
    let mut path = vec![0; 32_768];
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..len]));
    path.parent().map(Path::to_path_buf)
}

/// Local launchers may start the game without inheriting a shell's environment.
pub fn map_debug_enabled(mod_dir: &std::path::Path) -> bool {
    map_debug_setting(mod_dir, std::env::var("VICKIMOD_DEV_MAP").ok().as_deref())
}

fn map_debug_setting(mod_dir: &std::path::Path, setting: Option<&str>) -> bool {
    match setting {
        Some(value) => value == "1",
        None => mod_dir.join("dev_map.enabled").is_file(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launcher_marker_is_local_and_environment_takes_precedence() {
        let root = std::env::temp_dir().join(format!("vickimod-regions-{}", std::process::id()));
        let dir = root.join("vickimod");
        let flag = dir.join("dev_map.enabled");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!map_debug_setting(&dir, None));
        assert!(map_debug_setting(&dir, Some("1")));
        std::fs::write(&flag, "").unwrap();
        assert!(map_debug_setting(&dir, None));
        assert!(!map_debug_setting(&dir, Some("0")));
        std::fs::remove_file(flag).unwrap();
        std::fs::remove_dir(dir).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
