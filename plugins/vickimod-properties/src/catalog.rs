//! Property catalog schemas for Mod 02 (`vickimod_properties.asi`).

use serde::{Deserialize, Serialize};
use vickimod_sdk::math::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyKind {
    OffTheBooksHideout,
    LegitimateGarage,
    FlagshipEstate,
    RotatingResidence,
    ImportDock,
    ProductionLab,
    RetailFront,
    ChopShop,
    LaunderingFront,
    ArmsWarehouse,
}

impl PropertyKind {
    pub const fn is_criminal_empire(self) -> bool {
        matches!(
            self,
            Self::ImportDock
                | Self::ProductionLab
                | Self::RetailFront
                | Self::ChopShop
                | Self::LaunderingFront
                | Self::ArmsWarehouse
        )
    }

    pub const fn is_legitimate_real_estate(self) -> bool {
        matches!(
            self,
            Self::LegitimateGarage | Self::FlagshipEstate | Self::RotatingResidence
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BayKind {
    Driveway,
    Garage,
    MarinaDock,
    HelipadHangar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaySlotDef {
    pub bay_id: u8,
    pub kind: BayKind,
    pub pos: Vec3,
    #[serde(default)]
    pub heading_deg: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityUpgrade {
    ReinforcedLocks,
    AlarmCameraRig,
    HiddenSafe,
    MansionGuards,
    StashVault,
    FenceCourier,
}

impl SecurityUpgrade {
    pub const fn cost(self) -> i64 {
        match self {
            Self::ReinforcedLocks => 15_000,
            Self::AlarmCameraRig => 35_000,
            Self::HiddenSafe => 60_000,
            Self::MansionGuards => 120_000,
            Self::StashVault => 75_000,
            Self::FenceCourier => 90_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropertyDef {
    pub property_id: u32,
    pub placement_id: u32,
    pub name: String,
    pub kind: PropertyKind,
    pub price: i64,
    pub pos: Vec3,
    pub rotating_pool: bool,
    pub story_protect_flag: Option<String>,
    pub enterprise_hash: u32,
    pub daily_wash_cap: i64,
    #[serde(default)]
    pub bays: Vec<BaySlotDef>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PropertyCatalog {
    pub schema_version: u32,
    pub properties: Vec<PropertyDef>,
}

impl PropertyCatalog {
    pub fn find(&self, property_id: u32) -> Option<&PropertyDef> {
        self.properties
            .iter()
            .find(|p| p.property_id == property_id)
    }
}
