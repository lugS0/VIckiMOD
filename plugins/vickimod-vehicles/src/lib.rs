//! The offline importer is shared by Windows and Linux. Only the Windows
//! game plugin registers callbacks with the host.
pub mod assets;
pub mod textures;

#[cfg(windows)]
mod host;
#[cfg(windows)]
mod plugin;
#[cfg(windows)]
pub use plugin::init;
#[cfg(windows)]
vickimod_sdk::feature_plugin!(c"vickimod_vehicles", init);
