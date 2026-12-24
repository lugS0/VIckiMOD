//! Property acquisition, systemic gating, weekly rotating market, guest keys, and resale.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use vickimod_sdk::state::{OwnerId, StoryGateOverride};

use crate::catalog::{PropertyCatalog, PropertyDef, PropertyKind, SecurityUpgrade};

pub const SECONDS_PER_WEEK: i64 = 7 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseChannel {
    OnSiteYardSignOrClaim,
    ViceCityRealEstateApp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedPropertyState {
    pub property_id: u32,
    pub original_buyer: OwnerId,
    pub guest_keys_mask: u8,
    pub renovation_tier: u8,
    pub entity_set_override: Option<u32>,
    pub upgrades: BTreeSet<SecurityUpgrade>,
    pub site_dirty_cash: i64,
    pub hidden_safe_cash: i64,
    pub stock_units: u32,
    pub contraband_units: u32,
    pub heat_level: u8,
}

impl OwnedPropertyState {
    pub fn new(property_id: u32, original_buyer: OwnerId) -> Self {
        Self {
            property_id,
            original_buyer,
            guest_keys_mask: 0,
            renovation_tier: 0,
            entity_set_override: None,
            upgrades: BTreeSet::new(),
            site_dirty_cash: 0,
            hidden_safe_cash: 0,
            stock_units: 0,
            contraband_units: 0,
            heat_level: 0,
        }
    }

    pub fn guard_strength(&self) -> u8 {
        let mut score = 0u8;
        if self.upgrades.contains(&SecurityUpgrade::ReinforcedLocks) {
            score += 1;
        }
        if self.upgrades.contains(&SecurityUpgrade::AlarmCameraRig) {
            score += 2;
        }
        if self.upgrades.contains(&SecurityUpgrade::MansionGuards) {
            score += 3;
        }
        score
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProgressionFlags {
    pub buckme_unlocked: bool,
    pub cleared_story_flags: BTreeSet<String>,
    pub raided_compounds: BTreeSet<u32>,
}

impl ProgressionFlags {
    /// Live runtime default: `BuckMe` is available for standard garages by Chapter 2+,
    /// while story-protected safehouses/endgame estates remain gated unless `StoryGateOverride`
    /// is set to `PostStoryEndgame`.
    pub fn live_default() -> Self {
        Self {
            buckme_unlocked: true,
            cleared_story_flags: BTreeSet::new(),
            raided_compounds: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarketError {
    NotFound,
    AlreadyOwned,
    NotOwned,
    StoryProtected,
    NotOnMarketThisWeek,
    CriminalNotListedOnApp,
    CompoundNotRaided,
    BuckMeLocked,
    InsufficientFunds,
    UnauthorizedOwner,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PropertyMarket {
    pub owned: BTreeMap<u32, OwnedPropertyState>,
    pub flags: ProgressionFlags,
}

impl PropertyMarket {
    /// Weekly rotation: ~20% of rotating residential properties are on the market each week,
    /// leaving ~80% NPC-occupied for Mod 01 burglaries.
    pub fn is_for_sale(&self, prop: &PropertyDef, epoch_sec: i64) -> bool {
        self.is_for_sale_with_override(prop, epoch_sec, StoryGateOverride::AutoCampaign)
    }

    pub fn is_for_sale_with_override(
        &self,
        prop: &PropertyDef,
        epoch_sec: i64,
        gate: StoryGateOverride,
    ) -> bool {
        if self.owned.contains_key(&prop.property_id) {
            return false;
        }
        if gate == StoryGateOverride::PostStoryEndgame {
            return true;
        }
        if prop.kind.is_criminal_empire() {
            return self.flags.raided_compounds.contains(&prop.property_id);
        }
        if !prop.rotating_pool {
            return true;
        }
        let week = (epoch_sec.max(0) / SECONDS_PER_WEEK) as u32;
        prop.property_id.wrapping_add(week).is_multiple_of(5)
    }

    pub fn buy_property(
        &mut self,
        catalog: &PropertyCatalog,
        property_id: u32,
        buyer: OwnerId,
        channel: PurchaseChannel,
        epoch_sec: i64,
        pay_fn: impl FnMut(bool, i64) -> bool,
    ) -> Result<&OwnedPropertyState, MarketError> {
        self.buy_property_with_override(
            catalog,
            property_id,
            buyer,
            channel,
            epoch_sec,
            StoryGateOverride::AutoCampaign,
            pay_fn,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn buy_property_with_override(
        &mut self,
        catalog: &PropertyCatalog,
        property_id: u32,
        buyer: OwnerId,
        channel: PurchaseChannel,
        epoch_sec: i64,
        gate: StoryGateOverride,
        mut pay_fn: impl FnMut(bool, i64) -> bool,
    ) -> Result<&OwnedPropertyState, MarketError> {
        let prop = catalog.find(property_id).ok_or(MarketError::NotFound)?;
        if self.owned.contains_key(&property_id) {
            return Err(MarketError::AlreadyOwned);
        }
        if gate != StoryGateOverride::PostStoryEndgame
            && let Some(flag) = &prop.story_protect_flag
            && !self.flags.cleared_story_flags.contains(flag)
        {
            return Err(MarketError::StoryProtected);
        }

        if prop.kind.is_criminal_empire() {
            if channel == PurchaseChannel::ViceCityRealEstateApp {
                return Err(MarketError::CriminalNotListedOnApp);
            }
            if gate != StoryGateOverride::PostStoryEndgame
                && !self.flags.raided_compounds.contains(&property_id)
            {
                return Err(MarketError::CompoundNotRaided);
            }
            if !pay_fn(false, prop.price) && !pay_fn(true, prop.price) {
                return Err(MarketError::InsufficientFunds);
            }
        } else if prop.kind == PropertyKind::OffTheBooksHideout {
            if channel == PurchaseChannel::ViceCityRealEstateApp {
                return Err(MarketError::CriminalNotListedOnApp);
            }
            if !pay_fn(false, prop.price) {
                return Err(MarketError::InsufficientFunds);
            }
        } else {
            let buckme_ok = match gate {
                StoryGateOverride::PostStoryEndgame => true,
                StoryGateOverride::EarlyPreBuckMe => false,
                StoryGateOverride::AutoCampaign => self.flags.buckme_unlocked,
            };
            if !buckme_ok {
                return Err(MarketError::BuckMeLocked);
            }
            if !self.is_for_sale_with_override(prop, epoch_sec, gate) {
                return Err(MarketError::NotOnMarketThisWeek);
            }
            if !pay_fn(true, prop.price) {
                return Err(MarketError::InsufficientFunds);
            }
        }

        self.owned
            .insert(property_id, OwnedPropertyState::new(property_id, buyer));
        Ok(self.owned.get(&property_id).expect("inserted"))
    }

    pub fn sell_property(
        &mut self,
        catalog: &PropertyCatalog,
        property_id: u32,
        actor: OwnerId,
    ) -> Result<i64, MarketError> {
        let prop = catalog.find(property_id).ok_or(MarketError::NotFound)?;
        let st = self.owned.get(&property_id).ok_or(MarketError::NotOwned)?;
        if !prop.kind.is_criminal_empire() && st.original_buyer != actor {
            return Err(MarketError::UnauthorizedOwner);
        }
        self.owned.remove(&property_id);
        Ok((prop.price * 75) / 100)
    }

    pub fn set_guest_key(
        &mut self,
        property_id: u32,
        actor: OwnerId,
        guest: OwnerId,
        grant: bool,
    ) -> Result<u8, MarketError> {
        let st = self
            .owned
            .get_mut(&property_id)
            .ok_or(MarketError::NotOwned)?;
        if st.original_buyer != actor {
            return Err(MarketError::UnauthorizedOwner);
        }
        if grant {
            st.guest_keys_mask |= guest.bit();
        } else {
            st.guest_keys_mask &= !guest.bit();
        }
        Ok(st.guest_keys_mask)
    }

    pub fn install_upgrade(
        &mut self,
        property_id: u32,
        upgrade: SecurityUpgrade,
        mut pay_fn: impl FnMut(i64) -> bool,
    ) -> Result<(), MarketError> {
        let st = self
            .owned
            .get_mut(&property_id)
            .ok_or(MarketError::NotOwned)?;
        if st.upgrades.contains(&upgrade) {
            return Ok(());
        }
        if !pay_fn(upgrade.cost()) {
            return Err(MarketError::InsufficientFunds);
        }
        st.upgrades.insert(upgrade);
        Ok(())
    }

    pub fn owns_any_chop_shop(&self, catalog: &PropertyCatalog) -> bool {
        self.owned.keys().any(|id| {
            catalog
                .find(*id)
                .is_some_and(|p| p.kind == PropertyKind::ChopShop)
        })
    }
}
