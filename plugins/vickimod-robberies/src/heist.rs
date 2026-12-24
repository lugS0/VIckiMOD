//! Mod 03 (`vickimod_robberies.asi`) — Dynamic mid-tier scores, planned multi-stage heists,
//! 2–4 Operator tactical crew commands, 100% stealth ghost route, and zero-fail loud *"Heat"* escalation.

use serde::{Deserialize, Serialize};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::OwnerId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScoreTier {
    DynamicMidTier,
    PlannedMultiStageHeist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayoutKind {
    MarkedDirtyCash,
    GoldBullion,
    BearerBonds,
    HighGradeContraband,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreDef {
    pub score_id: u32,
    pub name: String,
    pub tier: ScoreTier,
    pub pos: Vec3,
    pub max_operators: u8,
    pub base_payout_dirty: i64,
    pub payout_kind: PayoutKind,
    pub supports_100_stealth: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreCatalog {
    pub schema_version: u32,
    pub scores: Vec<ScoreDef>,
}

impl ScoreCatalog {
    pub fn available_scores(&self, campaign_complete: bool) -> Vec<&ScoreDef> {
        self.scores
            .iter()
            .filter(|s| campaign_complete || s.tier == ScoreTier::DynamicMidTier)
            .collect()
    }

    pub fn find(&self, score_id: u32) -> Option<&ScoreDef> {
        self.scores.iter().find(|s| s.score_id == score_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TacticalRole {
    CrowdControl,
    VaultBagging,
    GetawayDriver,
    Overwatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialistKind {
    AlarmTech,
    GetawayDriver,
    HeavyGunman,
}

impl SpecialistKind {
    pub const fn cut_percent(self) -> u8 {
        match self {
            Self::AlarmTech => 12,
            Self::GetawayDriver => 10,
            Self::HeavyGunman => 15,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperatorKind {
    PlayerOrPartner(OwnerId),
    HiredNpcSpecialist(SpecialistKind),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorSlot {
    pub slot_index: u8,
    pub operator: OperatorKind,
    pub role: TacticalRole,
    pub downed: bool,
    pub rescued: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeistPrepState {
    pub cased_camera_boxes: bool,
    pub mapped_guard_shifts: bool,
    pub stolen_vault_codes_from_burglary: bool,
    pub staged_clean_switch_vehicle: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationTier {
    StealthGhost,
    CrowdIntimidation,
    PatrolWave,
    SwatPerimeter,
    HelicopterOverwatch,
    SwitchCarEscape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeistRun {
    pub score_id: u32,
    pub prep: HeistPrepState,
    pub crew: Vec<OperatorSlot>,
    pub escalation: EscalationTier,
    pub loud_elapsed_sec: f32,
    pub haul_bag_weight_kg: f32,
    pub junction_boxes_cut: bool,
    pub staff_zip_tied: bool,
    pub shots_fired: u32,
    pub switched_to_clean_car: bool,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeistOutcome {
    pub ghost_stealth_completed: bool,
    pub gross_dirty_payout: i64,
    pub net_dirty_payout: i64,
    pub post_heist_heat: u8,
    pub arrest_warrant_heat: u8,
}

impl HeistRun {
    pub fn start(score_id: u32, prep: HeistPrepState, crew: Vec<OperatorSlot>) -> Self {
        Self {
            score_id,
            prep,
            crew,
            escalation: EscalationTier::StealthGhost,
            loud_elapsed_sec: 0.0,
            haul_bag_weight_kg: 0.0,
            junction_boxes_cut: false,
            staff_zip_tied: false,
            shots_fired: 0,
            switched_to_clean_car: false,
            completed: false,
        }
    }

    pub fn issue_role_command(&mut self, slot_index: u8, role: TacticalRole) -> bool {
        if let Some(op) = self.crew.iter_mut().find(|s| s.slot_index == slot_index) {
            op.role = role;
            true
        } else {
            false
        }
    }

    pub fn movement_speed_multiplier(&self) -> f32 {
        (1.0 - (self.haul_bag_weight_kg / 80.0)).clamp(0.60, 1.0)
    }

    /// Blown stealth never triggers `"Mission Failed"`; it escalates seamlessly into loud survival.
    pub fn trigger_loud_alarm(&mut self) {
        if self.escalation == EscalationTier::StealthGhost {
            self.escalation = EscalationTier::CrowdIntimidation;
        }
    }

    pub fn tick_loud(&mut self, dt: f32) {
        if self.escalation == EscalationTier::StealthGhost
            || self.escalation == EscalationTier::SwitchCarEscape
        {
            return;
        }
        self.loud_elapsed_sec += dt.max(0.0);
        self.escalation = if self.loud_elapsed_sec < 20.0 {
            EscalationTier::CrowdIntimidation
        } else if self.loud_elapsed_sec < 60.0 {
            EscalationTier::PatrolWave
        } else if self.loud_elapsed_sec < 120.0 {
            EscalationTier::SwatPerimeter
        } else {
            EscalationTier::HelicopterOverwatch
        };
    }

    pub fn switch_to_clean_getaway(&mut self) {
        self.switched_to_clean_car = true;
        self.escalation = EscalationTier::SwitchCarEscape;
    }

    pub fn finalize(&mut self, def: &ScoreDef) -> HeistOutcome {
        self.completed = true;
        let ghost = def.supports_100_stealth
            && self.escalation == EscalationTier::StealthGhost
            && self.shots_fired == 0
            && self.junction_boxes_cut
            && (self.prep.stolen_vault_codes_from_burglary || self.staff_zip_tied);

        let specialist_cut_pct: u8 = self
            .crew
            .iter()
            .filter_map(|s| match s.operator {
                OperatorKind::HiredNpcSpecialist(kind) => Some(kind.cut_percent()),
                OperatorKind::PlayerOrPartner(_) => None,
            })
            .sum();

        let abandoned_specialists = self
            .crew
            .iter()
            .filter(|s| {
                matches!(s.operator, OperatorKind::HiredNpcSpecialist(_)) && s.downed && !s.rescued
            })
            .count() as u8;

        let gross = def.base_payout_dirty;
        let net = (gross * i64::from(100u8.saturating_sub(specialist_cut_pct))) / 100;

        let mut heat: u8 = if ghost {
            1
        } else if self.switched_to_clean_car {
            3
        } else {
            5
        };
        heat = heat.saturating_add(abandoned_specialists * 2);

        HeistOutcome {
            ghost_stealth_completed: ghost,
            gross_dirty_payout: gross,
            net_dirty_payout: net,
            post_heist_heat: heat,
            arrest_warrant_heat: abandoned_specialists,
        }
    }
}
