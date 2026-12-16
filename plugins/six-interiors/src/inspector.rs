//! Mod 01 In-Game Dev Inspector snapshot & live override helper.

use std::fs;
use std::path::Path;

use serde::Serialize;
use six_sdk::catalog::VenueCategory;
use six_sdk::math::Vec3;

use crate::engine::{DoorPolicy, FramePlan, InteriorsEngine};
use crate::stealth::StealthState;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DevInspectorSnapshot {
    pub nearest_placement_id: Option<u32>,
    pub display_name: String,
    pub category: Option<VenueCategory>,
    pub door_policy: String,
    pub entity_sets: Vec<u32>,
    pub conflicting_entity_sets: Vec<u32>,
    pub stealth_state: String,
    pub yielded_to_mission: bool,
    pub active_prestream_count: usize,
    pub active_room_count: usize,
    pub npc_budget_used: usize,
    pub prop_budget_used: usize,
}

impl DevInspectorSnapshot {
    pub fn capture(
        engine: &InteriorsEngine,
        plan: &FramePlan,
        player_pos: Vec3,
        stealth_state: StealthState,
        door_policy: Option<&DoorPolicy>,
    ) -> Self {
        let mut best: Option<(f32, u32)> = None;
        for &pid in plan
            .active_room_placements
            .iter()
            .chain(plan.prestream_placements.iter())
        {
            if let Some(profile) = engine.profile(pid) {
                let d2 = profile.transform.pos.dist_sq_2d(player_pos);
                if best.is_none_or(|(b_d2, _)| d2 < b_d2) {
                    best = Some((d2, pid));
                }
            }
        }

        if let Some((_, pid)) = best
            && let Some(profile) = engine.profile(pid)
        {
            return Self {
                nearest_placement_id: Some(pid),
                display_name: profile.display_name.clone(),
                category: Some(profile.category),
                door_policy: format!("{:?}", door_policy.unwrap_or(&DoorPolicy::OpenSilent)),
                entity_sets: profile.entity_sets.clone(),
                conflicting_entity_sets: profile.conflicting_entity_sets.clone(),
                stealth_state: format!("{stealth_state:?}"),
                yielded_to_mission: plan.yielded_to_mission,
                active_prestream_count: plan.prestream_placements.len(),
                active_room_count: plan.active_room_placements.len(),
                npc_budget_used: plan.active_npc_budget_used,
                prop_budget_used: plan.active_prop_budget_used,
            };
        }

        Self {
            nearest_placement_id: None,
            display_name: "None".to_owned(),
            category: None,
            door_policy: "None".to_owned(),
            entity_sets: Vec::new(),
            conflicting_entity_sets: Vec::new(),
            stealth_state: format!("{stealth_state:?}"),
            yielded_to_mission: plan.yielded_to_mission,
            active_prestream_count: plan.prestream_placements.len(),
            active_room_count: plan.active_room_placements.len(),
            npc_budget_used: plan.active_npc_budget_used,
            prop_budget_used: plan.active_prop_budget_used,
        }
    }

    pub fn write_atomic(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("create_dir_all {}: {e}", parent.display()))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("serialize inspector: {e}"))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use six_sdk::catalog::{ElevatorPriority, InteriorCatalog, InteriorProfile};
    use six_sdk::math::{Aabb3, PlacementTransform, Quat};

    #[test]
    fn inspector_captures_nearest_interior_and_persists() {
        let p = InteriorProfile {
            placement_id: 42,
            archetype_hash: 0x1234,
            display_name: "Test Club".to_owned(),
            is_unlisted_mlo: false,
            category: VenueCategory::PublicCommercial,
            transform: PlacementTransform {
                pos: Vec3::new(10.0, 20.0, 5.0),
                rot: Quat::default(),
                scale_xy: 1.0,
                scale_z: 1.0,
            },
            world_aabb: Aabb3 {
                min: Vec3::new(5.0, 15.0, 2.0),
                max: Vec3::new(15.0, 25.0, 8.0),
            },
            entry_pos: None,
            is_fence_or_pawn: false,
            open_hour: 8,
            close_hour: 22,
            preserve_native_keypad: false,
            has_commercial_alarm: true,
            has_balcony_or_roof_entry: false,
            elevator_priority: ElevatorPriority::PhysicalStairsOrBalcony,
            elevator_stops: Vec::new(),
            entity_sets: Vec::new(),
            conflicting_entity_sets: Vec::new(),
            rooms: Vec::new(),
            prop_anchors: Vec::new(),
            loot_spawns: Vec::new(),
            npc_schedules: Vec::new(),
        };
        let engine = InteriorsEngine::new(InteriorCatalog {
            schema_version: 1,
            game_build: "1.0.2.1".to_owned(),
            interiors: vec![p],
        });
        let plan = FramePlan {
            yielded_to_mission: false,
            prestream_placements: vec![42],
            active_room_placements: vec![42],
            resolved_entity_sets: Vec::new(),
            active_npc_budget_used: 3,
            active_prop_budget_used: 5,
        };
        let snap = DevInspectorSnapshot::capture(
            &engine,
            &plan,
            Vec3::new(11.0, 20.0, 5.0),
            StealthState::Clear,
            Some(&DoorPolicy::OpenSilent),
        );
        assert_eq!(snap.nearest_placement_id, Some(42));
        assert_eq!(snap.display_name, "Test Club");

        let out = std::env::temp_dir().join("six_interiors_inspector_test.json");
        let _ = fs::remove_file(&out);
        snap.write_atomic(&out).unwrap();
        assert!(out.exists());
        let _ = fs::remove_file(&out);
    }
}
