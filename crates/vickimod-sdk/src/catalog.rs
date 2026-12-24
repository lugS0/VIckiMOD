//! Hot-reloadable interior catalog & override schemas (`levels.rpf` + JSON).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::math::{Aabb3, PlacementTransform, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VenueCategory {
    NativeBusiness,
    PublicCommercial,
    PrivateResidence,
    HighSecurityBank,
    GangCompound,
    IllegalShopFront,
    KeypadGarage,
    PenthouseHighRise,
    IndustrialWarehouse,
    UnknownUnlisted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevatorPriority {
    PhysicalStairsOrBalcony,
    NativeMovingCab,
    SyntheticFallback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElevatorFloorStop {
    pub floor_label: String,
    pub target_placement_id: u32,
    pub arrival_pos: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropInteractionKind {
    Sit,
    SleepBed,
    WardrobeMirror,
    RadioToggle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropAnchor {
    pub kind: PropInteractionKind,
    pub prop_hash: u32,
    pub pos: Vec3,
    pub heading_deg: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LootKind {
    LooseCash,
    Ammo,
    MedicalSnack,
    DrugBrick,
    Jewelry,
    Safe,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LootSpawn {
    pub slot_index: u8,
    pub kind: LootKind,
    pub prop_hash: u32,
    pub pos: Vec3,
    pub base_value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NpcRole {
    Clerk,
    Patron,
    Resident,
    Janitor,
    ArmedGuard,
    GangMember,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NpcSchedule {
    pub role: NpcRole,
    pub ped_model_hash: u32,
    pub start_hour: u8,
    pub end_hour: u8,
    pub spawn_pos: Vec3,
    pub scenario_hash: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomProfile {
    pub name_hash: u32,
    pub room_key_hash: u32,
    pub local_aabb: Aabb3,
    pub restricted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InteriorProfile {
    pub placement_id: u32,
    pub archetype_hash: u32,
    pub display_name: String,
    pub is_unlisted_mlo: bool,
    pub category: VenueCategory,
    pub transform: PlacementTransform,
    pub world_aabb: Aabb3,
    #[serde(default)]
    pub entry_pos: Option<Vec3>,
    #[serde(default)]
    pub is_fence_or_pawn: bool,
    pub open_hour: u8,
    pub close_hour: u8,
    pub preserve_native_keypad: bool,
    pub has_commercial_alarm: bool,
    pub has_balcony_or_roof_entry: bool,
    pub elevator_priority: ElevatorPriority,
    #[serde(default)]
    pub elevator_stops: Vec<ElevatorFloorStop>,
    #[serde(default)]
    pub entity_sets: Vec<u32>,
    #[serde(default)]
    pub conflicting_entity_sets: Vec<u32>,
    #[serde(default)]
    pub rooms: Vec<RoomProfile>,
    #[serde(default)]
    pub prop_anchors: Vec<PropAnchor>,
    #[serde(default)]
    pub loot_spawns: Vec<LootSpawn>,
    #[serde(default)]
    pub npc_schedules: Vec<NpcSchedule>,
}

impl InteriorProfile {
    /// Native businesses are reserved for a later phase of Properties.
    pub fn native_business(&self) -> bool {
        self.category == VenueCategory::NativeBusiness
    }

    pub fn effective_entry_pos(&self) -> Vec3 {
        self.entry_pos.unwrap_or(self.transform.pos)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InteriorOverride {
    pub archetype_hash: u32,
    #[serde(default)]
    pub placement_id: Option<u32>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub category: Option<VenueCategory>,
    #[serde(default)]
    pub open_hour: Option<u8>,
    #[serde(default)]
    pub close_hour: Option<u8>,
    #[serde(default)]
    pub preserve_native_keypad: Option<bool>,
    #[serde(default)]
    pub has_commercial_alarm: Option<bool>,
    #[serde(default)]
    pub has_balcony_or_roof_entry: Option<bool>,
    #[serde(default)]
    pub elevator_priority: Option<ElevatorPriority>,
    #[serde(default)]
    pub entity_sets: Option<Vec<u32>>,
    #[serde(default)]
    pub conflicting_entity_sets: Option<Vec<u32>>,
    #[serde(default)]
    pub extra_loot_spawns: Vec<LootSpawn>,
    #[serde(default)]
    pub extra_npc_schedules: Vec<NpcSchedule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InteriorCatalog {
    pub schema_version: u32,
    pub game_build: String,
    pub interiors: Vec<InteriorProfile>,
}

impl Default for InteriorCatalog {
    fn default() -> Self {
        Self {
            schema_version: 1,
            game_build: "1.0.2.1".to_owned(),
            interiors: Vec::new(),
        }
    }
}

impl InteriorCatalog {
    pub fn load_json(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read catalog {}: {e}", path.display()))?;
        serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse catalog {}: {e}", path.display()))
    }

    pub fn load_overrides_json(path: &Path) -> Result<Vec<InteriorOverride>, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read overrides {}: {e}", path.display()))?;
        serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse overrides {}: {e}", path.display()))
    }

    /// Layers bespoke/Dev-Inspector overrides onto baseline profiles and prunes
    /// any mutually-exclusive `conflicting_entity_sets` so broken shells never stack.
    pub fn apply_overrides(&mut self, overrides: &[InteriorOverride]) {
        let mut by_placement: HashMap<u32, usize> = HashMap::new();
        let mut by_archetype: HashMap<u32, Vec<usize>> = HashMap::new();

        for (idx, p) in self.interiors.iter().enumerate() {
            by_placement.insert(p.placement_id, idx);
            by_archetype.entry(p.archetype_hash).or_default().push(idx);
        }

        for ov in overrides {
            if let Some(pid) = ov.placement_id {
                if let Some(&idx) = by_placement.get(&pid)
                    && self.interiors[idx].archetype_hash == ov.archetype_hash
                {
                    apply_one(&mut self.interiors[idx], ov);
                }
            } else if let Some(indices) = by_archetype.get(&ov.archetype_hash) {
                for &idx in indices {
                    apply_one(&mut self.interiors[idx], ov);
                }
            }
        }
    }
}

fn apply_one(profile: &mut InteriorProfile, ov: &InteriorOverride) {
    // Preserve access and naming overrides without letting an older shop
    // preset opt a vanilla business back into generated gameplay.
    if let Some(name) = &ov.display_name {
        profile.display_name = name.clone();
    }
    if let Some(cat) = ov.category
        && !profile.native_business()
    {
        profile.category = cat;
    }
    if let Some(h) = ov.open_hour {
        profile.open_hour = h;
    }
    if let Some(h) = ov.close_hour {
        profile.close_hour = h;
    }
    if let Some(k) = ov.preserve_native_keypad {
        profile.preserve_native_keypad = k;
    }
    if let Some(a) = ov.has_commercial_alarm
        && !profile.native_business()
    {
        profile.has_commercial_alarm = a;
    }
    if let Some(b) = ov.has_balcony_or_roof_entry {
        profile.has_balcony_or_roof_entry = b;
    }
    if let Some(e) = ov.elevator_priority {
        profile.elevator_priority = e;
    }
    if let Some(conflicts) = &ov.conflicting_entity_sets {
        profile.conflicting_entity_sets = conflicts.clone();
    }
    if let Some(sets) = &ov.entity_sets {
        profile.entity_sets = sets
            .iter()
            .copied()
            .filter(|id| !profile.conflicting_entity_sets.contains(id))
            .collect();
    } else if !profile.conflicting_entity_sets.is_empty() {
        profile
            .entity_sets
            .retain(|id| !profile.conflicting_entity_sets.contains(id));
    }
    if !profile.native_business() {
        profile
            .loot_spawns
            .extend(ov.extra_loot_spawns.iter().cloned());
        profile
            .npc_schedules
            .extend(ov.extra_npc_schedules.iter().cloned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> InteriorProfile {
        InteriorProfile {
            placement_id: 42,
            archetype_hash: 0x1122_3344,
            display_name: "Unlisted Interior #42".to_owned(),
            is_unlisted_mlo: true,
            category: VenueCategory::UnknownUnlisted,
            transform: PlacementTransform::default(),
            world_aabb: Aabb3::default(),
            entry_pos: None,
            is_fence_or_pawn: false,
            open_hour: 8,
            close_hour: 21,
            preserve_native_keypad: false,
            has_commercial_alarm: false,
            has_balcony_or_roof_entry: false,
            elevator_priority: ElevatorPriority::PhysicalStairsOrBalcony,
            elevator_stops: Vec::new(),
            entity_sets: vec![0xAA, 0xBB],
            conflicting_entity_sets: Vec::new(),
            rooms: Vec::new(),
            prop_anchors: Vec::new(),
            loot_spawns: Vec::new(),
            npc_schedules: Vec::new(),
        }
    }

    #[test]
    fn override_prunes_conflicting_entity_sets() {
        let mut cat = InteriorCatalog {
            schema_version: 1,
            game_build: "1.0.2.1".to_owned(),
            interiors: vec![sample_profile()],
        };
        let ov = InteriorOverride {
            archetype_hash: 0x1122_3344,
            placement_id: None,
            display_name: Some("Giorgio's Penthouse".to_owned()),
            category: Some(VenueCategory::PenthouseHighRise),
            open_hour: None,
            close_hour: None,
            preserve_native_keypad: None,
            has_commercial_alarm: Some(true),
            has_balcony_or_roof_entry: Some(true),
            elevator_priority: Some(ElevatorPriority::NativeMovingCab),
            entity_sets: Some(vec![0xAA, 0xCC, 0xDD]),
            conflicting_entity_sets: Some(vec![0xCC]),
            extra_loot_spawns: Vec::new(),
            extra_npc_schedules: Vec::new(),
        };
        let mut stale = ov.clone();
        stale.placement_id = Some(42);
        stale.archetype_hash = 7;
        cat.apply_overrides(&[stale]);
        assert_eq!(cat.interiors[0], sample_profile());
        cat.apply_overrides(&[ov]);
        let p = &cat.interiors[0];
        assert_eq!(p.display_name, "Giorgio's Penthouse");
        assert_eq!(p.entity_sets, vec![0xAA, 0xDD]);
        assert!(p.has_balcony_or_roof_entry);
    }
}
