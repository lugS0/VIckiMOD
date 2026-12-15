//! Linked `Import Docks -> Production Labs -> Retail Fronts` supply chain,
//! autonomous NPC runners (materializing within 250m), and Dirty Cash -> Clean `BuckMe` laundering.

use serde::{Deserialize, Serialize};
use six_sdk::math::Vec3;

use crate::catalog::{PropertyCatalog, PropertyKind};
use crate::market::PropertyMarket;

pub const RUNNER_MATERIALIZE_RADIUS_M: f32 = 250.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunnerCargo {
    RawImportSupply,
    ProcessedProduct,
    DirtyCashDuffel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActiveRunner {
    pub runner_id: u32,
    pub from_property: u32,
    pub to_property: u32,
    pub cargo: RunnerCargo,
    pub amount: i64,
    pub start_pos: Vec3,
    pub end_pos: Vec3,
    pub progress: f32,
    pub speed_per_sec: f32,
}

impl ActiveRunner {
    pub fn world_pos(&self) -> Vec3 {
        let t = self.progress.clamp(0.0, 1.0);
        Vec3::new(
            self.start_pos.x + (self.end_pos.x - self.start_pos.x) * t,
            self.start_pos.y + (self.end_pos.y - self.start_pos.y) * t,
            self.start_pos.z + (self.end_pos.z - self.start_pos.z) * t,
        )
    }

    pub fn is_materialized(&self, player_pos: Vec3) -> bool {
        self.world_pos().dist_sq_2d(player_pos)
            <= RUNNER_MATERIALIZE_RADIUS_M * RUNNER_MATERIALIZE_RADIUS_M
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EmpireLogistics {
    pub runners: Vec<ActiveRunner>,
    pub next_runner_id: u32,
    pub tick_accum_sec: f32,
}

impl EmpireLogistics {
    pub fn deposit_player_contraband(
        market: &mut PropertyMarket,
        property_id: u32,
        units: u32,
    ) -> bool {
        if let Some(st) = market.owned.get_mut(&property_id) {
            st.contraband_units = st.contraband_units.saturating_add(units);
            st.stock_units = st.stock_units.saturating_add(units);
            true
        } else {
            false
        }
    }

    pub fn dispatch_supply_chain(
        &mut self,
        market: &mut PropertyMarket,
        catalog: &PropertyCatalog,
    ) {
        let owned_ids: Vec<u32> = market.owned.keys().copied().collect();
        let docks: Vec<u32> = owned_ids
            .iter()
            .copied()
            .filter(|id| catalog.find(*id).is_some_and(|p| p.kind == PropertyKind::ImportDock))
            .collect();
        let labs: Vec<u32> = owned_ids
            .iter()
            .copied()
            .filter(|id| catalog.find(*id).is_some_and(|p| p.kind == PropertyKind::ProductionLab))
            .collect();
        let fronts: Vec<u32> = owned_ids
            .iter()
            .copied()
            .filter(|id| catalog.find(*id).is_some_and(|p| p.kind == PropertyKind::RetailFront))
            .collect();
        let laundries: Vec<u32> = owned_ids
            .iter()
            .copied()
            .filter(|id| {
                catalog
                    .find(*id)
                    .is_some_and(|p| p.kind == PropertyKind::LaunderingFront)
            })
            .collect();

        if let (Some(&dock), Some(&lab)) = (docks.first(), labs.first())
            && let (Some(dp), Some(lp)) = (catalog.find(dock), catalog.find(lab))
            && !self
                .runners
                .iter()
                .any(|r| r.from_property == dock && r.to_property == lab)
        {
            self.spawn_runner(dock, lab, RunnerCargo::RawImportSupply, 10, dp.pos, lp.pos);
        }
        if let (Some(&lab), Some(&front)) = (labs.first(), fronts.first())
            && market
                .owned
                .get(&lab)
                .is_some_and(|s| s.stock_units >= 5)
            && let (Some(lp), Some(fp)) = (catalog.find(lab), catalog.find(front))
            && !self
                .runners
                .iter()
                .any(|r| r.from_property == lab && r.to_property == front)
        {
            if let Some(st) = market.owned.get_mut(&lab) {
                st.stock_units -= 5;
            }
            self.spawn_runner(lab, front, RunnerCargo::ProcessedProduct, 5, lp.pos, fp.pos);
        }
        if let (Some(&front), Some(&laundry)) = (fronts.first(), laundries.first())
            && market
                .owned
                .get(&front)
                .is_some_and(|s| s.site_dirty_cash >= 25_000)
            && let (Some(fp), Some(lp)) = (catalog.find(front), catalog.find(laundry))
            && !self
                .runners
                .iter()
                .any(|r| r.from_property == front && r.to_property == laundry)
        {
            if let Some(st) = market.owned.get_mut(&front) {
                st.site_dirty_cash -= 25_000;
            }
            self.spawn_runner(
                front,
                laundry,
                RunnerCargo::DirtyCashDuffel,
                25_000,
                fp.pos,
                lp.pos,
            );
        }
    }

    fn spawn_runner(
        &mut self,
        from_property: u32,
        to_property: u32,
        cargo: RunnerCargo,
        amount: i64,
        start_pos: Vec3,
        end_pos: Vec3,
    ) {
        self.next_runner_id += 1;
        self.runners.push(ActiveRunner {
            runner_id: self.next_runner_id,
            from_property,
            to_property,
            cargo,
            amount,
            start_pos,
            end_pos,
            progress: 0.0,
            speed_per_sec: 0.015,
        });
    }

    /// Advances active runners and settles completed deliveries. Returns `(washed_dirty_amount, audit_risk)`.
    pub fn tick_runners(
        &mut self,
        dt: f32,
        market: &mut PropertyMarket,
        catalog: &PropertyCatalog,
    ) -> (i64, bool) {
        let mut completed = Vec::new();
        let mut remaining = Vec::with_capacity(self.runners.len());

        for mut r in self.runners.drain(..) {
            r.progress += r.speed_per_sec * dt.max(0.0);
            if r.progress >= 1.0 {
                completed.push(r);
            } else {
                remaining.push(r);
            }
        }
        self.runners = remaining;

        let mut wash_request = 0i64;
        let mut audit_risk = false;

        for r in completed {
            match r.cargo {
                RunnerCargo::RawImportSupply => {
                    if let Some(st) = market.owned.get_mut(&r.to_property) {
                        st.stock_units = st.stock_units.saturating_add(r.amount as u32);
                    }
                }
                RunnerCargo::ProcessedProduct => {
                    if let Some(st) = market.owned.get_mut(&r.to_property) {
                        st.site_dirty_cash = st.site_dirty_cash.saturating_add(r.amount * 8_000);
                    }
                }
                RunnerCargo::DirtyCashDuffel => {
                    wash_request = wash_request.saturating_add(r.amount);
                    if let Some(prop) = catalog.find(r.to_property)
                        && prop.daily_wash_cap > 0
                        && r.amount > prop.daily_wash_cap
                    {
                        audit_risk = true;
                    }
                }
            }
        }

        (wash_request, audit_risk)
    }
}
