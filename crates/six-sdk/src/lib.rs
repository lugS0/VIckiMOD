//! Shared SDK for `six_core.dll` and modular `six-mods` `.asi` plugins.

pub mod abi;
pub mod catalog;
pub mod coop;
pub mod features;
pub mod hash;
pub mod math;
pub mod native_map;
pub mod save_events;
pub mod spatial;
pub mod state;

/// Local launchers may start the game without inheriting a shell's environment.
pub fn map_debug_enabled(mod_dir: &std::path::Path) -> bool {
    map_debug_setting(mod_dir, std::env::var("SIX_DEV_MAP").ok().as_deref())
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
        let root = std::env::temp_dir().join(format!("six-regions-{}", std::process::id()));
        let dir = root.join("six_mods");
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
