//! Physical fleet persistence, `_TRK_ADV` / `_TRK_INT` Chop Shop tracker stripping,
//! `Scooter Bros` delivery, and raw stolen-car opsec heat bleed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use vickimod_sdk::hash::murmur3_x64_64_ci;
use vickimod_sdk::state::OwnerId;

use crate::catalog::{PropertyCatalog, PropertyKind};
use crate::market::PropertyMarket;

/// Verified `v1.0.2.1` vehicle models (cheat table keys + `murmur3_x64_64_ci`).
pub fn known_vehicle_catalogue() -> Vec<(&'static str, u64)> {
    vec![
        ("Pfister Comet", 0xC39F_87F8_ECBD_A3FB),
        ("Enus Cognoscenti", 0x76E8_A9BA_E0C0_7D92),
        ("Maibatsu Sanchez", 0x10D3_23D5_55AC_74DB),
        ("FIB Buffalo", 0x4E86_41A5_68EE_2D15),
        ("Vice Cruiser", 0x3B9B_283A_5603_D341),
        ("Annihilator Heli", 0x1D27_91CE_E56C_976B),
        ("Airport Bus", murmur3_x64_64_ci("airbus")),
    ]
}

pub fn vehicle_label_for_key(model_key: u64) -> String {
    if let Some((name, _)) = known_vehicle_catalogue()
        .into_iter()
        .find(|(_, k)| *k == model_key)
    {
        return name.to_owned();
    }
    format!("Vehicle {:#010x}", (model_key & 0xFFFF_FFFF) as u32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackerState {
    LegalClean,
    RawStolenUntracked,
    StolenStandardTracker,
    StolenAdvancedTracker,
    ChopShopCleaned,
}

impl TrackerState {
    pub const fn is_insured_and_deliverable(self) -> bool {
        matches!(self, Self::LegalClean | Self::ChopShopCleaned)
    }

    pub const fn home_heat_bleed(self) -> u8 {
        match self {
            Self::LegalClean | Self::ChopShopCleaned => 0,
            Self::RawStolenUntracked => 1,
            Self::StolenStandardTracker => 2,
            Self::StolenAdvancedTracker => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedVehicleSpec {
    pub vehicle_id: u64,
    pub property_id: u32,
    pub bay_id: u8,
    pub original_owner: OwnerId,
    #[serde(alias = "model_hash")]
    pub model_key: u64,
    #[serde(default)]
    pub display_name: String,
    pub primary_color: u8,
    pub secondary_color: u8,
    pub livery_id: i16,
    pub plate: String,
    pub fuel_pct: u8,
    pub tracker: TrackerState,
    pub impounded: bool,
    pub destroyed: bool,
}

impl SavedVehicleSpec {
    pub fn presentation_name(&self) -> String {
        vickimod_sdk::features::vehicle_label(self.model_key)
            .unwrap_or_else(|| self.display_name.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FleetError {
    BayOccupied,
    VehicleNotFound,
    NoOwnedChopShop,
    UninsuredRawStolenVehicle,
    AlreadyCleaned,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FleetManager {
    pub vehicles: BTreeMap<u64, SavedVehicleSpec>,
    pub next_vehicle_id: u64,
}

impl FleetManager {
    pub fn park_in_bay(&mut self, mut spec: SavedVehicleSpec) -> Result<u64, FleetError> {
        let conflict = self.vehicles.values().any(|v| {
            v.property_id == spec.property_id
                && v.bay_id == spec.bay_id
                && v.vehicle_id != spec.vehicle_id
        });
        if conflict {
            return Err(FleetError::BayOccupied);
        }
        if spec.vehicle_id == 0 {
            self.next_vehicle_id = self.next_vehicle_id.max(1) + 1;
            spec.vehicle_id = self.next_vehicle_id;
        }
        if spec.display_name.is_empty() && spec.model_key != 0 {
            spec.display_name = vehicle_label_for_key(spec.model_key);
        }
        let id = spec.vehicle_id;
        self.vehicles.insert(id, spec);
        Ok(id)
    }

    pub fn park_or_replace_in_bay(
        &mut self,
        mut spec: SavedVehicleSpec,
    ) -> (u64, Option<SavedVehicleSpec>) {
        let displaced_id = self
            .vehicles
            .values()
            .find(|v| v.property_id == spec.property_id && v.bay_id == spec.bay_id)
            .map(|v| v.vehicle_id);
        let displaced = displaced_id.and_then(|id| self.vehicles.remove(&id));
        if spec.vehicle_id == 0 {
            self.next_vehicle_id = self.next_vehicle_id.max(1) + 1;
            spec.vehicle_id = self.next_vehicle_id;
        }
        if spec.display_name.is_empty() && spec.model_key != 0 {
            spec.display_name = vehicle_label_for_key(spec.model_key);
        }
        let id = spec.vehicle_id;
        self.vehicles.insert(id, spec);
        (id, displaced)
    }

    pub fn find_bay_vehicle(&self, property_id: u32, bay_id: u8) -> Option<&SavedVehicleSpec> {
        self.vehicles
            .values()
            .find(|v| v.property_id == property_id && v.bay_id == bay_id)
    }

    pub fn remove_bay_vehicle(&mut self, property_id: u32, bay_id: u8) -> Option<SavedVehicleSpec> {
        let id = self
            .find_bay_vehicle(property_id, bay_id)
            .map(|v| v.vehicle_id)?;
        self.vehicles.remove(&id)
    }

    pub fn vehicles_at_property(&self, property_id: u32) -> Vec<&SavedVehicleSpec> {
        self.vehicles
            .values()
            .filter(|v| v.property_id == property_id)
            .collect()
    }

    pub fn strip_tracker_at_chop_shop(
        &mut self,
        vehicle_id: u64,
        new_plate: &str,
        market: &PropertyMarket,
        catalog: &PropertyCatalog,
    ) -> Result<(), FleetError> {
        if !market.owns_any_chop_shop(catalog) {
            return Err(FleetError::NoOwnedChopShop);
        }
        let veh = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or(FleetError::VehicleNotFound)?;
        if veh.tracker.is_insured_and_deliverable() {
            return Err(FleetError::AlreadyCleaned);
        }
        veh.tracker = TrackerState::ChopShopCleaned;
        veh.plate = new_plate.to_owned();
        Ok(())
    }

    pub fn request_scooter_bros_delivery(
        &self,
        vehicle_id: u64,
    ) -> Result<&SavedVehicleSpec, FleetError> {
        let veh = self
            .vehicles
            .get(&vehicle_id)
            .ok_or(FleetError::VehicleNotFound)?;
        if !veh.tracker.is_insured_and_deliverable() {
            return Err(FleetError::UninsuredRawStolenVehicle);
        }
        Ok(veh)
    }

    pub fn recover_impound_or_insurance(&mut self, vehicle_id: u64) -> Result<(), FleetError> {
        let veh = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or(FleetError::VehicleNotFound)?;
        if !veh.tracker.is_insured_and_deliverable() {
            return Err(FleetError::UninsuredRawStolenVehicle);
        }
        veh.impounded = false;
        veh.destroyed = false;
        Ok(())
    }

    pub fn legal_home_heat_bleed(&self, property_id: u32, catalog: &PropertyCatalog) -> u8 {
        let is_legal = catalog.find(property_id).is_some_and(|p| {
            p.kind != PropertyKind::OffTheBooksHideout && !p.kind.is_criminal_empire()
        });
        if !is_legal {
            return 0;
        }
        self.vehicles
            .values()
            .filter(|v| v.property_id == property_id)
            .map(|v| v.tracker.home_heat_bleed())
            .sum()
    }
}
