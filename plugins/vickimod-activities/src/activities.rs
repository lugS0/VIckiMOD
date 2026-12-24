//! Mod 03 (`vickimod_activities.asi`) — Post-campaign diegetic world activities:
//! night racing + real pink slips, criminal contracts, VIP gambling (+ pot robbery), and couple hangouts.

use serde::{Deserialize, Serialize};
use vickimod_sdk::state::RelationshipMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    UndergroundNightRace,
    ChopShopBoostContract,
    WarehouseBareKnuckle,
    SmugglingRun,
    VipBackroomGambling,
    CoupleHangout,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinkSlipMatch {
    pub player_vehicle_id: u64,
    pub rival_vehicle_id: u64,
    pub rival_won: bool,
    pub welched_with_violence: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActivitiesState {
    pub campaign_complete: bool,
    pub banned_from_race_circuit: bool,
    pub circuit_buyout_fee: i64,
    pub faction_hit_squad_heat: u8,
    pub relationship: RelationshipMode,
    pub pink_slip_history: Vec<PinkSlipMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivityError {
    LockedUntilPostCampaign,
    BannedFromRaceCircuit(i64),
    InsufficientFunds,
}

impl ActivitiesState {
    pub fn ensure_unlocked(&self) -> Result<(), ActivityError> {
        if self.campaign_complete {
            Ok(())
        } else {
            Err(ActivityError::LockedUntilPostCampaign)
        }
    }

    /// Resolves a real pink-slip race. Welching/shooting after a loss bans the player
    /// from the circuit and triggers persistent hit-squad heat until bought out.
    pub fn resolve_pink_slip_race(
        &mut self,
        player_vehicle_id: u64,
        rival_vehicle_id: u64,
        player_won: bool,
        welched_after_loss: bool,
    ) -> Result<Option<u64>, ActivityError> {
        self.ensure_unlocked()?;
        if self.banned_from_race_circuit {
            return Err(ActivityError::BannedFromRaceCircuit(
                self.circuit_buyout_fee,
            ));
        }
        let mut transferred_to_player = None;
        if player_won {
            transferred_to_player = Some(rival_vehicle_id);
        } else if welched_after_loss {
            self.banned_from_race_circuit = true;
            self.circuit_buyout_fee = 75_000;
            self.faction_hit_squad_heat = self.faction_hit_squad_heat.saturating_add(2);
        }
        self.pink_slip_history.push(PinkSlipMatch {
            player_vehicle_id,
            rival_vehicle_id,
            rival_won: !player_won,
            welched_with_violence: !player_won && welched_after_loss,
        });
        Ok(transferred_to_player)
    }

    pub fn buyout_race_ban(
        &mut self,
        mut pay_fn: impl FnMut(i64) -> bool,
    ) -> Result<(), ActivityError> {
        if !self.banned_from_race_circuit {
            return Ok(());
        }
        if !pay_fn(self.circuit_buyout_fee) {
            return Err(ActivityError::InsufficientFunds);
        }
        self.banned_from_race_circuit = false;
        self.circuit_buyout_fee = 0;
        Ok(())
    }

    /// Drawing a weapon at a scheduled VIP poker/blackjack table robs the pot immediately
    /// but triggers room bodyguard combat and persistent faction hit-squad retaliation.
    pub fn rob_vip_gambling_pot(&mut self, pot_dirty_cash: i64) -> Result<i64, ActivityError> {
        self.ensure_unlocked()?;
        self.faction_hit_squad_heat = self.faction_hit_squad_heat.saturating_add(3);
        Ok(pot_dirty_cash.max(0))
    }

    /// Couple hangouts spend Clean `BuckMe` at Mod 01 venues and restore `SharedPortfolio`.
    pub fn complete_couple_hangout(
        &mut self,
        venue_cost_buckme: i64,
        mut pay_buckme_fn: impl FnMut(i64) -> bool,
    ) -> Result<RelationshipMode, ActivityError> {
        self.ensure_unlocked()?;
        if !pay_buckme_fn(venue_cost_buckme) {
            return Err(ActivityError::InsufficientFunds);
        }
        self.relationship = RelationshipMode::SharedPortfolio;
        Ok(self.relationship)
    }
}
