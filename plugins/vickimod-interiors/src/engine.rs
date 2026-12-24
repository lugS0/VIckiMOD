//! Mod 01 (`vickimod_interiors.asi`) streaming, doors, entity sets, elevators,
//! schedules, burglary loot filtering, and Dev Inspector hot-reload engine.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use vickimod_sdk::catalog::{
    ElevatorPriority, InteriorCatalog, InteriorOverride, InteriorProfile, LootSpawn, NpcRole,
    NpcSchedule, VenueCategory,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::spatial::{RingQueryResult, SpatialGrid2D};
use vickimod_sdk::state::{AccessDisposition, InteriorSaveRecord};

pub const OUTER_PRESTREAM_RADIUS_M: f32 = 160.0;
pub const INNER_ROOM_LIFE_RADIUS_M: f32 = 45.0;
pub const LOOKAHEAD_SECS: f32 = 2.5;
pub const MAX_LOOKAHEAD_SHIFT_M: f32 = 160.0;
pub const POST_MISSION_GRACE_SEC: f32 = 5.0;
pub const MAX_ACTIVE_MOD_NPCS: usize = 20;
pub const MAX_ACTIVE_MOD_PROPS: usize = 32;
pub const LIMBO_JOAAT: u32 = 0xE69E_4C84;

/// Room boxes are in model space. The world AABB includes rotated corners,
/// empty gaps, and the exterior "limbo" room, so use it only for broad phase.
pub fn in_room(
    profile: &InteriorProfile,
    pos: Vec3,
    room: &vickimod_sdk::catalog::RoomProfile,
) -> bool {
    let tr = profile.transform;
    if room.name_hash == LIMBO_JOAAT
        || room.name_hash == 0
        || !(tr.scale_xy > 0.0 && tr.scale_z > 0.0)
    {
        return false;
    }
    let p = tr.rot.rotate_vec3(pos - tr.pos);
    let b = room.local_aabb;
    // Leave a small strip at walls and thresholds. Never pad through floors.
    const INSET: f32 = 0.35;
    p.x > b.min.x * tr.scale_xy + INSET
        && p.x < b.max.x * tr.scale_xy - INSET
        && p.y > b.min.y * tr.scale_xy + INSET
        && p.y < b.max.y * tr.scale_xy - INSET
        && p.z > b.min.z * tr.scale_z
        && p.z < b.max.z * tr.scale_z
}

pub fn native_only(p: &InteriorProfile) -> bool {
    p.preserve_native_keypad
        || matches!(
            p.category,
            VenueCategory::KeypadGarage | VenueCategory::UnknownUnlisted
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoorPolicy {
    YieldedToMission,
    Unmanaged,
    PreservedNativeKeypad,
    OwnerUnlocked,
    OpenSilent,
    LockedBreachable {
        difficulty_tier: u8,
        balcony_bypass_open: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ElevatorResolution<'a> {
    PhysicalStairsOrBalcony,
    NativeMovingCab,
    SyntheticFloorPicker(&'a [vickimod_sdk::catalog::ElevatorFloorStop]),
}

#[derive(Debug, Clone, Default)]
pub struct FramePlan {
    pub yielded_to_mission: bool,
    pub prestream_placements: Vec<u32>,
    pub active_room_placements: Vec<u32>,
    pub resolved_entity_sets: Vec<(u32, u32)>,
    pub active_npc_budget_used: usize,
    pub active_prop_budget_used: usize,
}

pub struct InteriorsEngine {
    catalog: InteriorCatalog,
    by_placement: HashMap<u32, usize>,
    grid: SpatialGrid2D,
    catalog_path: Option<PathBuf>,
    overrides_dir: Option<PathBuf>,
    last_reload_stamp: Option<SystemTime>,
    prev_on_mission: bool,
    mission_grace_remaining: f32,
    active_prestream: BTreeSet<u32>,
    active_rooms: BTreeSet<u32>,
    dev_entity_set_overrides: HashMap<u32, u32>,
    cached_rings: Option<(Vec3, Vec3, RingQueryResult)>,
}

impl InteriorsEngine {
    pub fn new(catalog: InteriorCatalog) -> Self {
        let mut engine = Self {
            catalog: InteriorCatalog::default(),
            by_placement: HashMap::new(),
            grid: SpatialGrid2D::new(128.0),
            catalog_path: None,
            overrides_dir: None,
            last_reload_stamp: None,
            prev_on_mission: false,
            mission_grace_remaining: 0.0,
            active_prestream: BTreeSet::new(),
            active_rooms: BTreeSet::new(),
            dev_entity_set_overrides: HashMap::new(),
            cached_rings: None,
        };
        engine.rebuild_index(catalog);
        engine
    }

    pub fn set_watch_paths(&mut self, catalog_path: PathBuf, overrides_dir: PathBuf) {
        self.catalog_path = Some(catalog_path);
        self.overrides_dir = Some(overrides_dir);
    }

    pub fn watch_paths(&self) -> (Option<&Path>, Option<&Path>) {
        (self.catalog_path.as_deref(), self.overrides_dir.as_deref())
    }

    pub fn last_reload_stamp(&self) -> Option<SystemTime> {
        self.last_reload_stamp
    }

    pub fn set_last_reload_stamp(&mut self, stamp: SystemTime) {
        self.last_reload_stamp = Some(stamp);
    }

    pub fn rebuild_index(&mut self, mut catalog: InteriorCatalog) {
        // Also protect legacy catalogs and elevators targeting native-only doors.
        let unmanaged: BTreeSet<_> = catalog
            .interiors
            .iter()
            .filter(|p| native_only(p))
            .map(|p| p.placement_id)
            .collect();
        for p in &mut catalog.interiors {
            if p.native_business() || native_only(p) {
                p.has_commercial_alarm = false;
                p.npc_schedules.clear();
                p.prop_anchors.clear();
                p.loot_spawns.clear();
            }
            if native_only(p) {
                p.entity_sets.clear();
                p.elevator_stops.clear();
            } else {
                p.elevator_stops
                    .retain(|s| !unmanaged.contains(&s.target_placement_id));
            }
        }
        let mut grid = SpatialGrid2D::new(128.0);
        let mut by_placement = HashMap::with_capacity(catalog.interiors.len());
        for (idx, p) in catalog.interiors.iter().enumerate() {
            by_placement.insert(p.placement_id, idx);
            grid.insert(p.placement_id, p.world_aabb);
        }
        self.catalog = catalog;
        self.by_placement = by_placement;
        self.grid = grid;
        self.cached_rings = None;
    }

    pub fn profile(&self, placement_id: u32) -> Option<&InteriorProfile> {
        self.by_placement
            .get(&placement_id)
            .map(|&idx| &self.catalog.interiors[idx])
    }

    pub fn catalog(&self) -> &InteriorCatalog {
        &self.catalog
    }

    /// A global collision flag cannot tell two overlapping placements apart.
    /// Ambiguous positions grant neither placement permission to report a crime.
    pub fn occupied_interior(&self, pos: Vec3) -> Option<u32> {
        let mut hits = self.nearby_candidates(pos, 0.0).into_iter().filter(|&pid| {
            self.profile(pid)
                .is_some_and(|p| p.rooms.iter().any(|r| in_room(p, pos, r)))
        });
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    }

    pub fn nearby_candidates(&self, pos: Vec3, radius_m: f32) -> Vec<u32> {
        self.grid
            .query_two_rings(pos, Vec3::ZERO, radius_m, radius_m, 0.0, 0.0)
            .outer_prestream
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    pub fn check_watch_mtime(cat_path: &Path, ov_dir: Option<&Path>) -> (SystemTime, Vec<PathBuf>) {
        let mut latest = fs::metadata(cat_path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);

        let mut override_files = Vec::new();
        if let Some(dir) = ov_dir
            && let Ok(entries) = fs::read_dir(dir)
        {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                {
                    if let Ok(m) = entry.metadata().and_then(|md| md.modified())
                        && m > latest
                    {
                        latest = m;
                    }
                    override_files.push(p);
                }
            }
        }
        override_files.sort();
        (latest, override_files)
    }

    pub fn load_merged_catalog(
        cat_path: &Path,
        override_files: &[PathBuf],
    ) -> Result<InteriorCatalog, String> {
        let mut catalog = InteriorCatalog::load_json(cat_path)?;
        for ov_path in override_files {
            let ovs = InteriorCatalog::load_overrides_json(ov_path)?;
            catalog.apply_overrides(&ovs);
        }
        Ok(catalog)
    }

    /// Hot-reloads the baseline catalog and all `*.json` files in `overrides_dir`
    /// if any file's modification timestamp advanced.
    pub fn hot_reload_if_changed(&mut self) -> Result<bool, String> {
        let Some(cat_path) = self.catalog_path.clone() else {
            return Ok(false);
        };
        let (latest, override_files) =
            Self::check_watch_mtime(&cat_path, self.overrides_dir.as_deref());

        if self.last_reload_stamp.is_some_and(|prev| latest <= prev) {
            return Ok(false);
        }

        let catalog = Self::load_merged_catalog(&cat_path, &override_files)?;
        self.rebuild_index(catalog);
        self.last_reload_stamp = Some(latest);
        Ok(true)
    }

    /// Saves a live Dev Inspector tweak directly to `overrides_dir/dev_inspector.json`
    /// and applies it immediately.
    pub fn save_dev_override(&mut self, ov: InteriorOverride) -> Result<(), String> {
        if let Some(pid) = ov.placement_id
            && let Some(sets) = &ov.entity_sets
            && let Some(&first) = sets.first()
        {
            self.dev_entity_set_overrides.insert(pid, first);
        }
        if let Some(dir) = &self.overrides_dir {
            fs::create_dir_all(dir)
                .map_err(|e| format!("create_dir_all {}: {e}", dir.display()))?;
            let path = dir.join("dev_inspector.json");
            let mut list = if path.exists() {
                InteriorCatalog::load_overrides_json(&path).unwrap_or_default()
            } else {
                Vec::new()
            };
            list.push(ov.clone());
            let json = serde_json::to_string_pretty(&list)
                .map_err(|e| format!("serialize dev override: {e}"))?;
            fs::write(&path, json).map_err(|e| format!("write {}: {e}", path.display()))?;
        }
        self.catalog.apply_overrides(&[ov]);
        Ok(())
    }

    pub fn is_mission_yielding(&mut self, on_mission: bool, dt: f32) -> bool {
        if on_mission {
            self.prev_on_mission = true;
            self.mission_grace_remaining = POST_MISSION_GRACE_SEC;
            return true;
        }
        if self.prev_on_mission {
            self.prev_on_mission = false;
            self.mission_grace_remaining = POST_MISSION_GRACE_SEC;
        }
        if self.mission_grace_remaining > 0.0 {
            self.mission_grace_remaining = (self.mission_grace_remaining - dt.max(0.0)).max(0.0);
            return true;
        }
        false
    }

    pub fn tick_streaming(
        &mut self,
        pos: Vec3,
        vel: Vec3,
        on_mission: bool,
        dt: f32,
        hour: u8,
        save_records: &HashMap<u32, InteriorSaveRecord>,
    ) -> FramePlan {
        self.tick_streaming_with_overrides(
            pos,
            vel,
            on_mission,
            dt,
            hour,
            save_records,
            &HashMap::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick_streaming_with_overrides(
        &mut self,
        pos: Vec3,
        vel: Vec3,
        on_mission: bool,
        dt: f32,
        hour: u8,
        save_records: &HashMap<u32, InteriorSaveRecord>,
        core_overrides: &HashMap<u32, u32>,
    ) -> FramePlan {
        if self.is_mission_yielding(on_mission, dt) {
            self.active_prestream.clear();
            self.active_rooms.clear();
            return FramePlan {
                yielded_to_mission: true,
                ..Default::default()
            };
        }

        let cache_hit = self
            .cached_rings
            .as_ref()
            .is_some_and(|(last_pos, last_vel, _)| {
                (pos - *last_pos).length_sq() < 1.0 && (vel - *last_vel).length_sq() < 4.0
            });
        if !cache_hit {
            let res = self.grid.query_two_rings(
                pos,
                vel,
                OUTER_PRESTREAM_RADIUS_M,
                INNER_ROOM_LIFE_RADIUS_M,
                LOOKAHEAD_SECS,
                MAX_LOOKAHEAD_SHIFT_M,
            );
            self.cached_rings = Some((pos, vel, res));
        }
        let q = &self
            .cached_rings
            .as_ref()
            .expect("cached_rings populated")
            .2;

        let mut plan = FramePlan::default();
        self.active_prestream.clear();
        for &(pid, _) in &q.outer_prestream {
            self.active_prestream.insert(pid);
            plan.prestream_placements.push(pid);
            if let Some(profile) = self.profile(pid)
                && let Some(es_hash) =
                    self.resolve_entity_set(profile, core_overrides.get(&pid).copied())
            {
                plan.resolved_entity_sets.push((pid, es_hash));
            }
        }

        self.active_rooms.clear();
        for &(pid, _) in &q.inner_room_life {
            let Some(profile) = self.profile(pid) else {
                continue;
            };
            let rec = save_records.get(&pid);
            let npcs = active_schedule_count(profile, hour, rec);
            let props = profile.prop_anchors.len() + active_loot_spawns(profile, rec).len();

            if plan.active_npc_budget_used + npcs <= MAX_ACTIVE_MOD_NPCS
                && plan.active_prop_budget_used + props <= MAX_ACTIVE_MOD_PROPS
            {
                plan.active_npc_budget_used += npcs;
                plan.active_prop_budget_used += props;
                self.active_rooms.insert(pid);
                plan.active_room_placements.push(pid);
            }
        }
        plan
    }

    pub fn resolve_entity_set(
        &self,
        profile: &InteriorProfile,
        core_override: Option<u32>,
    ) -> Option<u32> {
        if let Some(id) = core_override {
            return Some(id);
        }
        if let Some(&id) = self.dev_entity_set_overrides.get(&profile.placement_id) {
            return Some(id);
        }
        profile
            .entity_sets
            .iter()
            .copied()
            .find(|id| !profile.conflicting_entity_sets.contains(id))
    }

    pub fn resolve_elevator_mode<'a>(
        &self,
        profile: &'a InteriorProfile,
    ) -> ElevatorResolution<'a> {
        match profile.elevator_priority {
            ElevatorPriority::PhysicalStairsOrBalcony => {
                ElevatorResolution::PhysicalStairsOrBalcony
            }
            ElevatorPriority::NativeMovingCab => ElevatorResolution::NativeMovingCab,
            ElevatorPriority::SyntheticFallback if !profile.elevator_stops.is_empty() => {
                ElevatorResolution::SyntheticFloorPicker(&profile.elevator_stops)
            }
            ElevatorPriority::SyntheticFallback => ElevatorResolution::PhysicalStairsOrBalcony,
        }
    }
}

pub fn is_open_hour(open_hour: u8, close_hour: u8, hour: u8) -> bool {
    if open_hour == close_hour {
        return true;
    }
    if open_hour < close_hour {
        hour >= open_hour && hour < close_hour
    } else {
        hour >= open_hour || hour < close_hour
    }
}

pub fn evaluate_door_policy(
    profile: &InteriorProfile,
    hour: u8,
    save_rec: Option<&InteriorSaveRecord>,
    access: AccessDisposition,
    mission_yielding: bool,
) -> DoorPolicy {
    if mission_yielding {
        return DoorPolicy::YieldedToMission;
    }
    if profile.preserve_native_keypad || profile.category == VenueCategory::KeypadGarage {
        return DoorPolicy::PreservedNativeKeypad;
    }
    if profile.native_business() {
        return DoorPolicy::OpenSilent;
    }
    if profile.category == VenueCategory::UnknownUnlisted {
        return DoorPolicy::Unmanaged;
    }
    match access {
        AccessDisposition::OwnerFullAccess | AccessDisposition::GuestKeyAccess => {
            return DoorPolicy::OwnerUnlocked;
        }
        AccessDisposition::EstrangedLockedTrespass | AccessDisposition::PrivateLockedTrespass => {
            return DoorPolicy::LockedBreachable {
                difficulty_tier: 2,
                balcony_bypass_open: profile.has_balcony_or_roof_entry,
            };
        }
        AccessDisposition::UnclaimedNpc => {}
    }

    let heat = save_rec.map_or(0, |r| r.security_heat_tier);
    match profile.category {
        VenueCategory::PublicCommercial
            if profile.open_hour == profile.close_hour && !profile.has_commercial_alarm =>
        {
            DoorPolicy::OpenSilent
        }
        VenueCategory::PublicCommercial | VenueCategory::HighSecurityBank
            if heat == 0 && is_open_hour(profile.open_hour, profile.close_hour, hour) =>
        {
            DoorPolicy::OpenSilent
        }
        VenueCategory::HighSecurityBank | VenueCategory::GangCompound => {
            DoorPolicy::LockedBreachable {
                difficulty_tier: 2u8.saturating_add(heat).min(3),
                balcony_bypass_open: profile.has_balcony_or_roof_entry,
            }
        }
        _ => DoorPolicy::LockedBreachable {
            difficulty_tier: 1u8.saturating_add(heat).min(3),
            balcony_bypass_open: profile.has_balcony_or_roof_entry,
        },
    }
}

/// Computes a safe interior step-in point just inside the first non-`limbo` room
/// (or 2.2 m inside the shell AABB center) for sealed/static door threshold traversal.
pub fn interior_step_in_pos(profile: &InteriorProfile) -> Vec3 {
    if let Some(room) = profile.rooms.iter().find(|r| r.name_hash != LIMBO_JOAAT) {
        let local = Vec3::new(
            0.5 * (room.local_aabb.min.x + room.local_aabb.max.x) * profile.transform.scale_xy,
            0.5 * (room.local_aabb.min.y + room.local_aabb.max.y) * profile.transform.scale_xy,
            (room.local_aabb.min.z + 1.0) * profile.transform.scale_z,
        );
        return profile.transform.pos + profile.transform.rot.conjugate().rotate_vec3(local);
    }
    let entry = profile.effective_entry_pos();
    let center = Vec3::new(
        0.5 * (profile.world_aabb.min.x + profile.world_aabb.max.x),
        0.5 * (profile.world_aabb.min.y + profile.world_aabb.max.y),
        entry.z,
    );
    let delta = Vec3::new(center.x - entry.x, center.y - entry.y, 0.0);
    let len = delta.length();
    if len > 0.25 {
        let step = 2.2f32.min(len);
        Vec3::new(
            entry.x + (delta.x / len) * step,
            entry.y + (delta.y / len) * step,
            entry.z,
        )
    } else {
        entry
    }
}

pub fn active_loot_spawns<'a>(
    profile: &'a InteriorProfile,
    save_rec: Option<&InteriorSaveRecord>,
) -> Vec<&'a LootSpawn> {
    if profile.native_business() {
        return Vec::new();
    }
    let looted_mask = save_rec.map_or(0, |r| r.looted_mask);
    profile
        .loot_spawns
        .iter()
        .filter(|s| s.slot_index >= 64 || (looted_mask & (1u64 << s.slot_index)) == 0)
        .collect()
}

pub fn active_schedule_count(
    profile: &InteriorProfile,
    hour: u8,
    save_rec: Option<&InteriorSaveRecord>,
) -> usize {
    if native_only(profile) || profile.native_business() {
        return 0;
    }
    let base = profile
        .npc_schedules
        .iter()
        .filter(|s| is_open_hour(s.start_hour, s.end_hour, hour))
        .count();
    let extra_heat = save_rec.map_or(0, |r| usize::from(r.security_heat_tier));
    base + extra_heat
}

pub fn active_schedules_for_hour(
    profile: &InteriorProfile,
    hour: u8,
    has_heat: bool,
) -> Vec<&NpcSchedule> {
    profile
        .npc_schedules
        .iter()
        .filter(|s| {
            is_open_hour(s.start_hour, s.end_hour, hour)
                || (has_heat && s.role == NpcRole::ArmedGuard)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vickimod_sdk::catalog::{ElevatorFloorStop, LootKind, PropAnchor, PropInteractionKind};
    use vickimod_sdk::math::{Aabb3, PlacementTransform};

    fn make_venue(
        id: u32,
        cat: VenueCategory,
        center: Vec3,
        keypad: bool,
        balcony: bool,
    ) -> InteriorProfile {
        InteriorProfile {
            placement_id: id,
            archetype_hash: 0x1000 + id,
            display_name: format!("Venue #{id}"),
            is_unlisted_mlo: false,
            category: cat,
            transform: PlacementTransform::default(),
            world_aabb: Aabb3 {
                min: Vec3::new(center.x - 10.0, center.y - 10.0, center.z - 4.0),
                max: Vec3::new(center.x + 10.0, center.y + 10.0, center.z + 6.0),
            },
            entry_pos: None,
            is_fence_or_pawn: false,
            open_hour: 9,
            close_hour: 21,
            preserve_native_keypad: keypad,
            has_commercial_alarm: cat == VenueCategory::PublicCommercial,
            has_balcony_or_roof_entry: balcony,
            elevator_priority: ElevatorPriority::PhysicalStairsOrBalcony,
            elevator_stops: Vec::new(),
            entity_sets: vec![0xABCD_0001],
            conflicting_entity_sets: Vec::new(),
            rooms: Vec::new(),
            prop_anchors: vec![PropAnchor {
                kind: PropInteractionKind::Sit,
                prop_hash: 1,
                pos: center,
                heading_deg: 0.0,
            }],
            loot_spawns: vec![LootSpawn {
                slot_index: 0,
                kind: LootKind::Jewelry,
                prop_hash: 2,
                pos: center,
                base_value: 2500,
            }],
            npc_schedules: vec![NpcSchedule {
                role: NpcRole::Clerk,
                ped_model_hash: 3,
                start_hour: 9,
                end_hour: 21,
                spawn_pos: center,
                scenario_hash: 4,
            }],
        }
    }

    #[test]
    fn mission_safety_yields_and_recovers_after_grace() {
        let mut eng = InteriorsEngine::new(InteriorCatalog {
            schema_version: 1,
            game_build: "1.0.2.1".to_owned(),
            interiors: vec![make_venue(
                1,
                VenueCategory::PublicCommercial,
                Vec3::new(0.0, 0.0, 5.0),
                false,
                false,
            )],
        });
        let saves = HashMap::new();
        let p1 = eng.tick_streaming(Vec3::default(), Vec3::default(), true, 0.016, 12, &saves);
        assert!(p1.yielded_to_mission);

        let p2 = eng.tick_streaming(Vec3::default(), Vec3::default(), false, 1.0, 12, &saves);
        assert!(p2.yielded_to_mission);

        let p3 = eng.tick_streaming(Vec3::default(), Vec3::default(), false, 4.5, 12, &saves);
        assert!(p3.yielded_to_mission);

        let p4 = eng.tick_streaming(Vec3::default(), Vec3::default(), false, 1.0, 12, &saves);
        assert!(!p4.yielded_to_mission);
        assert_eq!(p4.active_room_placements, vec![1]);
    }

    #[test]
    fn door_policy_respects_hours_keypad_ownership_and_heat() {
        let shop = make_venue(
            1,
            VenueCategory::PublicCommercial,
            Vec3::default(),
            false,
            true,
        );
        assert_eq!(
            evaluate_door_policy(&shop, 14, None, AccessDisposition::UnclaimedNpc, false),
            DoorPolicy::OpenSilent
        );
        assert_eq!(
            evaluate_door_policy(&shop, 2, None, AccessDisposition::UnclaimedNpc, false),
            DoorPolicy::LockedBreachable {
                difficulty_tier: 1,
                balcony_bypass_open: true
            }
        );

        let keypad = make_venue(2, VenueCategory::KeypadGarage, Vec3::default(), true, false);
        assert_eq!(
            evaluate_door_policy(&keypad, 2, None, AccessDisposition::UnclaimedNpc, false),
            DoorPolicy::PreservedNativeKeypad
        );

        assert_eq!(
            evaluate_door_policy(&shop, 2, None, AccessDisposition::OwnerFullAccess, false),
            DoorPolicy::OwnerUnlocked
        );
    }

    #[test]
    fn elevator_hierarchy_and_loot_cooldown_filtering() {
        let mut p = make_venue(
            10,
            VenueCategory::PenthouseHighRise,
            Vec3::default(),
            false,
            true,
        );
        p.elevator_priority = ElevatorPriority::SyntheticFallback;
        p.elevator_stops.push(ElevatorFloorStop {
            floor_label: "Penthouse".to_owned(),
            target_placement_id: 11,
            arrival_pos: Vec3::new(0.0, 0.0, 165.0),
        });
        let eng = InteriorsEngine::new(InteriorCatalog::default());
        assert!(matches!(
            eng.resolve_elevator_mode(&p),
            ElevatorResolution::SyntheticFloorPicker(stops) if stops.len() == 1
        ));

        let mut rec = InteriorSaveRecord {
            looted_mask: 1 << 0,
            ..Default::default()
        };
        assert!(active_loot_spawns(&p, Some(&rec)).is_empty());
        rec.record_burglary_hit(1000, 2, 1);
        assert!(rec.refresh_timers(1000 + 2 * 86_400));
        assert_eq!(active_loot_spawns(&p, Some(&rec)).len(), 1);
    }
}
