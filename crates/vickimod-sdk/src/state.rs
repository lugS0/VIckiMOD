//! Save-slot (`JSAV` / `SARC`) sidecar persistence, dual-currency ledger,
//! relationship-driven ownership deeds, and multi-day interior cooldowns.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerId {
    Lucia = 0,
    Jason = 1,
    Associate3 = 2,
    Associate4 = 3,
}

impl OwnerId {
    pub const fn bit(self) -> u8 {
        1u8 << (self as u8)
    }

    pub const fn is_campaign_protagonist(self) -> bool {
        matches!(self, Self::Lucia | Self::Jason)
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipMode {
    #[default]
    SharedPortfolio = 0,
    EstrangedSplit = 1,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoryGateOverride {
    #[default]
    AutoCampaign = 0,
    PostStoryEndgame = 1,
    EarlyPreBuckMe = 2,
}

impl StoryGateOverride {
    pub const ALL: [Self; 3] = [
        Self::AutoCampaign,
        Self::PostStoryEndgame,
        Self::EarlyPreBuckMe,
    ];

    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::PostStoryEndgame,
            2 => Self::EarlyPreBuckMe,
            _ => Self::AutoCampaign,
        }
    }

    pub fn from_env_val(val: Option<&str>) -> Option<Self> {
        let raw = val?.trim();
        if raw.eq_ignore_ascii_case("post_story")
            || raw.eq_ignore_ascii_case("endgame")
            || raw.eq_ignore_ascii_case("unlock_all")
            || raw == "1"
        {
            Some(Self::PostStoryEndgame)
        } else if raw.eq_ignore_ascii_case("pre_buckme")
            || raw.eq_ignore_ascii_case("early")
            || raw == "2"
        {
            Some(Self::EarlyPreBuckMe)
        } else if raw.eq_ignore_ascii_case("auto") || raw == "0" {
            Some(Self::AutoCampaign)
        } else {
            None
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AutoCampaign => "Auto (Campaign)",
            Self::PostStoryEndgame => "Post-Story (All Unlocked)",
            Self::EarlyPreBuckMe => "Ch.1 Pre-BuckMe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WalletLedger {
    pub dirty_cash: i64,
    pub clean_buckme: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunderOutcome {
    pub washed: i64,
    pub triggered_audit_risk: bool,
}

impl WalletLedger {
    pub fn can_afford_buckme(&self, amount: i64) -> bool {
        amount >= 0 && self.clean_buckme >= amount
    }

    /// Legitimate real estate (`Vice City Real Estate` / `BuckMe`) strictly rejects Dirty Cash.
    pub fn spend_buckme(&mut self, amount: i64) -> bool {
        if !self.can_afford_buckme(amount) {
            return false;
        }
        self.clean_buckme -= amount;
        true
    }

    pub fn spend_dirty_cash(&mut self, amount: i64) -> bool {
        if amount < 0 || self.dirty_cash < amount {
            return false;
        }
        self.dirty_cash -= amount;
        true
    }

    /// Washes `amount` of Dirty Cash into Clean `BuckMe`. Exceeding `daily_cap`
    /// flags over-laundering audit risk.
    pub fn launder_daily(&mut self, amount: i64, daily_cap: i64) -> LaunderOutcome {
        let actual = amount.max(0).min(self.dirty_cash);
        self.dirty_cash -= actual;
        self.clean_buckme += actual;
        LaunderOutcome {
            washed: actual,
            triggered_audit_risk: daily_cap >= 0 && actual > daily_cap,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OwnershipClaim {
    Personal {
        original_buyer: OwnerId,
        guest_keys_mask: u8,
        entity_set_override: Option<u32>,
    },
    /// Criminal Empire holdings (39 compounds, docks, labs, fronts) always remain shared.
    SyndicateEmpire {
        enterprise_hash: u32,
        entity_set_override: Option<u32>,
    },
}

impl OwnershipClaim {
    pub fn entity_set_override(&self) -> Option<u32> {
        match *self {
            Self::Personal {
                entity_set_override,
                ..
            }
            | Self::SyndicateEmpire {
                entity_set_override,
                ..
            } => entity_set_override,
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessDisposition {
    UnclaimedNpc = 0,
    OwnerFullAccess = 1,
    GuestKeyAccess = 2,
    EstrangedLockedTrespass = 3,
    PrivateLockedTrespass = 4,
}

pub fn evaluate_access(
    claim: Option<&OwnershipClaim>,
    actor: OwnerId,
    rel: RelationshipMode,
) -> AccessDisposition {
    let Some(claim) = claim else {
        return AccessDisposition::UnclaimedNpc;
    };
    match *claim {
        OwnershipClaim::SyndicateEmpire { .. } => AccessDisposition::OwnerFullAccess,
        OwnershipClaim::Personal {
            original_buyer,
            guest_keys_mask,
            ..
        } => {
            if actor == original_buyer {
                return AccessDisposition::OwnerFullAccess;
            }
            if rel == RelationshipMode::SharedPortfolio
                && actor.is_campaign_protagonist()
                && original_buyer.is_campaign_protagonist()
            {
                return AccessDisposition::OwnerFullAccess;
            }
            if (guest_keys_mask & actor.bit()) != 0 {
                return AccessDisposition::GuestKeyAccess;
            }
            if rel == RelationshipMode::EstrangedSplit
                && actor.is_campaign_protagonist()
                && original_buyer.is_campaign_protagonist()
            {
                AccessDisposition::EstrangedLockedTrespass
            } else {
                AccessDisposition::PrivateLockedTrespass
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteriorSaveRecord {
    pub discovered: bool,
    pub looted_mask: u64,
    pub cracked_safes_mask: u32,
    pub forced_doors_mask: u32,
    pub restock_at_epoch_sec: i64,
    pub security_heat_tier: u8,
    pub heat_decays_at_epoch_sec: i64,
}

impl InteriorSaveRecord {
    pub const SECONDS_PER_DAY: i64 = 86_400;

    pub fn record_burglary_hit(&mut self, now_epoch: i64, restock_days: i64, heat_days: i64) {
        self.discovered = true;
        self.restock_at_epoch_sec = now_epoch + restock_days.max(1) * Self::SECONDS_PER_DAY;
        self.security_heat_tier = self.security_heat_tier.saturating_add(1).min(3);
        self.heat_decays_at_epoch_sec = now_epoch + heat_days.max(1) * Self::SECONDS_PER_DAY;
    }

    /// Refreshes expired restock & heat timers. Returns `true` if state changed.
    pub fn refresh_timers(&mut self, now_epoch: i64) -> bool {
        let mut changed = false;
        if self.restock_at_epoch_sec > 0 && now_epoch >= self.restock_at_epoch_sec {
            self.looted_mask = 0;
            self.cracked_safes_mask = 0;
            self.forced_doors_mask = 0;
            self.restock_at_epoch_sec = 0;
            changed = true;
        }
        if self.security_heat_tier > 0
            && self.heat_decays_at_epoch_sec > 0
            && now_epoch >= self.heat_decays_at_epoch_sec
        {
            self.security_heat_tier = 0;
            self.heat_decays_at_epoch_sec = 0;
            changed = true;
        }
        changed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarSaveFile {
    pub schema_version: u32,
    pub slot_name: String,
    pub relationship: RelationshipMode,
    #[serde(default)]
    pub story_gate_override: StoryGateOverride,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wallets: BTreeMap<OwnerId, WalletLedger>,
    pub interiors: BTreeMap<u32, InteriorSaveRecord>,
    pub claims: BTreeMap<u32, OwnershipClaim>,
}

impl SidecarSaveFile {
    pub fn new(slot_name: impl Into<String>) -> Self {
        let mut wallets = BTreeMap::new();
        wallets.insert(OwnerId::Lucia, WalletLedger::default());
        wallets.insert(OwnerId::Jason, WalletLedger::default());
        let story_gate_override = StoryGateOverride::from_env_val(
            std::env::var("VICKIMOD_STORY_GATE_OVERRIDE")
                .ok()
                .as_deref(),
        )
        .unwrap_or_default();
        Self {
            schema_version: 1,
            slot_name: slot_name.into(),
            relationship: RelationshipMode::SharedPortfolio,
            story_gate_override,
            wallets,
            interiors: BTreeMap::new(),
            claims: BTreeMap::new(),
        }
    }

    pub fn load_or_default(path: &Path, slot_name: &str) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_else(|| Self::new(slot_name))
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), String> {
        write_json_atomic(path, self)
    }
}

/// Serialize before touching disk and replace the destination in one rename.
/// Callers serialize writes to a given path, including at shutdown.
pub fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("serialize {}: {e}", path.display()))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
    }
    let tmp = path.with_added_extension("tmp");
    fs::write(&tmp, json).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path)
        .map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), path.display()))
}

/// Scans VIcki's `data/7952987A/saves/<user>/<title>/SARC*` containers and returns
/// the most recently modified `(slot_name, container_dir)` pair.
pub fn discover_latest_sarc_slot(data_dir: &Path) -> Option<(String, PathBuf)> {
    let saves_root = data_dir.join("7952987A").join("saves");
    let mut best: Option<(SystemTime, String, PathBuf)> = None;
    let mut stack = vec![saves_root];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("SARC") {
                let slot = name.split('~').next().unwrap_or(&name).to_owned();
                let mtime = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(t, _, _)| mtime > *t) {
                    best = Some((mtime, slot, path));
                }
            } else {
                stack.push(path);
            }
        }
    }

    best.map(|(_, slot, path)| (slot, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_cash_rejected_for_buckme_and_overlaundering_flags_audit() {
        let mut w = WalletLedger {
            dirty_cash: 250_000,
            clean_buckme: 5_000,
        };
        assert!(!w.spend_buckme(10_000));
        let out = w.launder_daily(100_000, 75_000);
        assert_eq!(out.washed, 100_000);
        assert!(out.triggered_audit_risk);
        assert!(w.spend_buckme(50_000));
        assert_eq!(w.clean_buckme, 55_000);
        assert_eq!(w.dirty_cash, 150_000);
    }

    #[test]
    fn ownership_split_and_syndicate_empire_rules() {
        let home = OwnershipClaim::Personal {
            original_buyer: OwnerId::Lucia,
            guest_keys_mask: OwnerId::Associate3.bit(),
            entity_set_override: Some(0x1234),
        };
        assert_eq!(
            evaluate_access(
                Some(&home),
                OwnerId::Jason,
                RelationshipMode::SharedPortfolio
            ),
            AccessDisposition::OwnerFullAccess
        );
        assert_eq!(
            evaluate_access(
                Some(&home),
                OwnerId::Jason,
                RelationshipMode::EstrangedSplit
            ),
            AccessDisposition::EstrangedLockedTrespass
        );
        assert_eq!(
            evaluate_access(
                Some(&home),
                OwnerId::Associate3,
                RelationshipMode::EstrangedSplit
            ),
            AccessDisposition::GuestKeyAccess
        );
        assert_eq!(
            evaluate_access(
                Some(&home),
                OwnerId::Associate4,
                RelationshipMode::SharedPortfolio
            ),
            AccessDisposition::PrivateLockedTrespass
        );

        let compound = OwnershipClaim::SyndicateEmpire {
            enterprise_hash: 0xDEAD_BEEF,
            entity_set_override: None,
        };
        assert_eq!(
            evaluate_access(
                Some(&compound),
                OwnerId::Jason,
                RelationshipMode::EstrangedSplit
            ),
            AccessDisposition::OwnerFullAccess
        );
        assert_eq!(
            evaluate_access(
                Some(&compound),
                OwnerId::Associate4,
                RelationshipMode::EstrangedSplit
            ),
            AccessDisposition::OwnerFullAccess
        );
    }

    #[test]
    fn burglary_restock_and_heat_decay_over_days() {
        let mut rec = InteriorSaveRecord {
            looted_mask: 0b1011,
            ..Default::default()
        };
        rec.record_burglary_hit(1_000_000, 3, 2);
        assert_eq!(rec.security_heat_tier, 1);
        assert!(!rec.refresh_timers(1_000_000 + 86_400));
        assert!(rec.refresh_timers(1_000_000 + 2 * 86_400));
        assert_eq!(rec.security_heat_tier, 0);
        assert_eq!(rec.looted_mask, 0b1011);
        assert!(rec.refresh_timers(1_000_000 + 3 * 86_400));
        assert_eq!(rec.looted_mask, 0);
    }

    #[test]
    fn sidecar_atomic_save_and_sarc_discovery() {
        let root = std::env::temp_dir().join("vickimod_sdk_sarc_test");
        let _ = fs::remove_dir_all(&root);
        let sarc = root.join("7952987A/saves/0009000000000001/0000/SARC0002~abc");
        fs::create_dir_all(&sarc).unwrap();
        let found = discover_latest_sarc_slot(&root).unwrap();
        assert_eq!(found.0, "SARC0002");

        let sidecar_path = root.join("SARC0002.vickimod.json");
        let mut file = SidecarSaveFile::new("SARC0002");
        file.save_atomic(&sidecar_path).unwrap();
        file.wallets.get_mut(&OwnerId::Lucia).unwrap().clean_buckme = 99_000;
        file.save_atomic(&sidecar_path).unwrap();

        // Block the next temporary write. The last good save must survive.
        fs::create_dir(sidecar_path.with_added_extension("tmp")).unwrap();
        assert!(file.save_atomic(&sidecar_path).is_err());
        let loaded = SidecarSaveFile::load_or_default(&sidecar_path, "SARC0002");
        assert_eq!(loaded.wallets[&OwnerId::Lucia].clean_buckme, 99_000);
        let _ = fs::remove_dir_all(&root);
    }
}
