//! Physical fleet persistence, `_TRK_ADV` / `_TRK_INT` Chop Shop tracker stripping,
//! `Scooter Bros` delivery, and raw stolen-car opsec heat bleed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use six_sdk::state::OwnerId;

use crate::catalog::{PropertyCatalog, PropertyKind};
use crate::market::PropertyMarket;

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
    pub model_hash: u32,
    pub primary_color: u8,
    pub secondary_color: u8,
    pub livery_id: i16,
    pub plate: String,
    pub fuel_pct: u8,
    pub tracker: TrackerState,
    pub impounded: bool,
    pub destroyed: bool,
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
        let id = spec.vehicle_id;
        self.vehicles.insert(id, spec);
        Ok(id)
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

    pub fn request_scooter_bros_delivery(&self, vehicle_id: u64) -> Result<&SavedVehicleSpec, FleetError> {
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
        let is_legal = catalog
            .find(property_id)
            .is_some_and(|p| p.kind != PropertyKind::OffTheBooksHideout && !p.kind.is_criminal_empire());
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
