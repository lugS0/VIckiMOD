//! Inspect optional services after connecting to Core.
//!
//! ```
//! use vickimod_sdk::capabilities::Capabilities;
//!
//! let caps = Capabilities::detect();
//! if caps.entities && caps.save_events {
//!     // Offer persistent placement setup. Check save registration and
//!     // the current entity receipt before enabling any interaction.
//! }
//! ```
//!
//! For a single feature, its typed resolver is usually sufficient. For
//! example, [`crate::native_objects::entities`] returns the actual table.
//! This snapshot is useful for diagnostics and menus with many features.

/// Optional services observed at the time of [`Self::detect`]. This Rust
/// structure is not part of the C ABI. Never save it across game sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Capabilities {
    /// The resident VIckiMOD Core provides ABI 7.
    pub core: bool,
    /// Save handoff was requested and [`crate::save_events::registration`] resolves.
    pub save_events: bool,
    /// [`crate::interactions::read`] is exported.
    pub interactions: bool,
    /// Native map area creation through [`crate::native_map::MapArea::submit`].
    pub map_areas: bool,
    /// Map area update and removal, separate from creation.
    pub map_updates: bool,
    /// VIcki exports [`crate::native_assets::status`]'s query. Check each model.
    pub native_assets: bool,
    /// Keyed [`crate::native_objects::Entities`], independent of the legacy slot.
    pub entities: bool,
    /// Account observations through [`crate::accounts`].
    pub accounts: bool,
    /// Cash quotes and requests through [`crate::cash`].
    pub cash: bool,
    /// BuckMe observations through [`crate::buckme`].
    pub buckme: bool,
    /// Native checking requests through [`crate::buckme::requests`].
    pub buckme_requests: bool,
    /// Local label registry through [`crate::buckme::transaction_types`].
    pub transaction_types: bool,
    /// Debit observations only, via [`crate::payments::resolve`].
    pub payments: bool,
    /// Item catalog, carried bag and settlement observations through [`crate::loot`].
    pub inventory: bool,
    /// [`crate::loot::discovery`] inventory rows.
    pub discovery: bool,
    /// Both the bag-specific trial and direct confirmation tables resolve.
    /// Independent of read-only discovery. Validation builds only.
    pub bag_trials: bool,
    /// [`crate::loot_spawn::content`] registry.
    pub content: bool,
    /// [`crate::loot_spawn::world::physical`] spawn and removal table.
    pub physical_loot: bool,
}

impl Capabilities {
    /// Probe a loaded Core without loading a DLL, registering anything,
    /// taking a game sample or requesting a write. Returns all false without
    /// a compatible Windows Core. Services can appear after startup.
    ///
    /// A true flag does not prove the current player, profile or world
    /// permits an operation. Resolve its service and check the actual result.
    #[must_use]
    pub fn detect() -> Self {
        #[cfg(not(windows))]
        return Self::default();
        #[cfg(windows)]
        {
            use crate::{
                abi, accounts, buckme, cash, extension, loot, loot_spawn, native_assets,
                native_objects, payments, save_events,
            };
            if !abi::resident() {
                return Self::default();
            }
            Self {
                core: true,
                save_events: save_events::registration().is_some(),
                interactions: crate::interactions::reader().is_some(),
                map_areas: extension::symbol(c"vickimod_core_map_area_v1").is_some(),
                map_updates: extension::symbol(c"vickimod_core_update_map_area_v1").is_some(),
                native_assets: native_assets::query().is_some(),
                entities: native_objects::entities().is_some(),
                accounts: accounts::resolve().is_some(),
                cash: cash::resolve().is_some(),
                buckme: buckme::resolve().is_some(),
                buckme_requests: buckme::requests().is_some(),
                transaction_types: buckme::transaction_types().is_some(),
                payments: payments::resolve().is_some(),
                inventory: loot::resolve().is_some(),
                discovery: loot::discovery::resolve().is_some(),
                bag_trials: loot_spawn::trial::bags().is_some()
                    && loot_spawn::trial::direct().is_some(),
                content: loot_spawn::content::registry().is_some(),
                physical_loot: loot_spawn::world::physical::resolve().is_some(),
            }
        }
    }
}
