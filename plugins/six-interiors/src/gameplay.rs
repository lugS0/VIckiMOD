//! End-to-end Mod 01 interactive gameplay loop:
//! - Automatic location entry banners & multi-day restock/heat refresh
//! - `[E]` Elevator floor picker, room looting, and Pawn/Fence cash-out
//! - `Hold [F]` Door lockpicking & Safe cracking
//! - `[R]` Interruptible 911 witness intimidation + live GTA VI Wanted dispatch
//! - `[F8]` Dev Inspector & 2,590-Interior Teleport Browser

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use six_sdk::catalog::{InteriorOverride, InteriorProfile, LootKind, VenueCategory};
use six_sdk::math::Vec3;
use six_sdk::state::InteriorSaveRecord;

use crate::engine::{
    DoorPolicy, ElevatorResolution, FramePlan, InteriorsEngine, active_loot_spawns,
    evaluate_door_policy,
};
use crate::stealth::{StealthEvent, StealthMachine, StealthState};

pub const ENTRY_INTERACT_RADIUS_M: f32 = 8.0;
pub const ELEVATOR_RADIUS_M: f32 = 14.0;
pub const LOOT_RADIUS_M: f32 = 4.5;
pub const FENCE_RADIUS_M: f32 = 12.0;
pub const VENUE_EXIT_RADIUS_M: f32 = 35.0;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiInputSnapshot {
    pub toggle_f8: bool,
    pub press_e: bool,
    pub press_r: bool,
    pub hold_f: bool,
    pub nav_up: bool,
    pub nav_down: bool,
    pub nav_left: bool,
    pub nav_right: bool,
    pub nav_confirm: bool,
    pub nav_back: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFilter {
    All,
    Unlisted,
    Penthouses,
    PawnAndFence,
    BanksAndCompounds,
    Commercial,
    Residences,
}

impl BrowserFilter {
    pub const ALL: [Self; 7] = [
        Self::All,
        Self::Unlisted,
        Self::Penthouses,
        Self::PawnAndFence,
        Self::BanksAndCompounds,
        Self::Commercial,
        Self::Residences,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All (2,590+)",
            Self::Unlisted => "Unlisted MLOs",
            Self::Penthouses => "Penthouses & High-Rises",
            Self::PawnAndFence => "Pawn & Fence Shops",
            Self::BanksAndCompounds => "Banks & Compounds",
            Self::Commercial => "Commercial Venues",
            Self::Residences => "Residences",
        }
    }

    pub fn matches(self, p: &InteriorProfile) -> bool {
        match self {
            Self::All => true,
            Self::Unlisted => p.is_unlisted_mlo,
            Self::Penthouses => p.category == VenueCategory::PenthouseHighRise,
            Self::PawnAndFence => p.is_fence_or_pawn,
            Self::BanksAndCompounds => matches!(
                p.category,
                VenueCategory::HighSecurityBank
                    | VenueCategory::GangCompound
                    | VenueCategory::IllegalShopFront
            ),
            Self::Commercial => p.category == VenueCategory::PublicCommercial,
            Self::Residences => p.category == VenueCategory::PrivateResidence,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimePreset {
    NightBurglary,
    NoonOpen,
    PlusOneHour,
    MinusOneHour,
}

impl TimePreset {
    pub const ALL: [Self; 4] = [
        Self::NightBurglary,
        Self::NoonOpen,
        Self::PlusOneHour,
        Self::MinusOneHour,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NightBurglary => "02:00 Night (Burglary)",
            Self::NoonOpen => "12:00 Noon (Open Hours)",
            Self::PlusOneHour => "+1 Hour",
            Self::MinusOneHour => "-1 Hour",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FloorPickerMenu {
    pub placement_id: u32,
    pub selected_idx: usize,
}

#[derive(Debug, Clone, Default)]
pub struct InspectorMenuState {
    pub open: bool,
    pub selected_row: usize,
    pub filter_idx: usize,
    pub browser_idx: usize,
    pub time_preset_idx: usize,
    pub entity_set_idx: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GameplayEffect {
    TeleportPlayer(Vec3),
    SetWantedLevel(u8),
    SetTimeOfDay(i32, i32, i32),
    CreditDirtyCash(i64),
    PersistSaves,
    ProbeEntitySetNative(u32),
    WriteDevOverride(InteriorOverride),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HudRenderModel {
    pub visible: bool,
    pub banner_text: Option<String>,
    pub prompt_text: Option<String>,
    pub progress_pct: Option<u8>,
    pub stealth_alert: Option<String>,
    pub carry_bag_items: usize,
    pub carry_bag_value: i64,
    pub dirty_cash: i64,
    pub game_hour: u8,
    pub floor_picker_lines: Vec<(String, bool)>,
    pub inspector_open: bool,
    pub inspector_lines: Vec<(String, bool)>,
    pub nearest_summary: String,
}

pub struct GameplayController {
    pub save_records: HashMap<u32, InteriorSaveRecord>,
    pub stealth: StealthMachine,
    pub carry_bag_items: usize,
    pub carry_bag_value: i64,
    pub active_interior: Option<u32>,
    pub banner: Option<(String, f32)>,
    pub lockpick_progress: f32,
    pub safe_crack_progress: f32,
    pub floor_picker: Option<FloorPickerMenu>,
    pub inspector: InspectorMenuState,
    prev_police_dispatched: bool,
    cached_nearest_pos: Vec3,
    cached_nearest_valid: bool,
    cached_nearest_cat_len: usize,
    cached_nearest_id: Option<u32>,
}

impl Default for GameplayController {
    fn default() -> Self {
        Self {
            save_records: HashMap::new(),
            stealth: StealthMachine::default(),
            carry_bag_items: 0,
            carry_bag_value: 0,
            active_interior: None,
            banner: None,
            lockpick_progress: 0.0,
            safe_crack_progress: 0.0,
            floor_picker: None,
            inspector: InspectorMenuState::default(),
            prev_police_dispatched: false,
            cached_nearest_pos: Vec3::ZERO,
            cached_nearest_valid: false,
            cached_nearest_cat_len: 0,
            cached_nearest_id: None,
        }
    }
}

impl GameplayController {
    pub fn load_sidecar(path: &Path) -> HashMap<u32, InteriorSaveRecord> {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<HashMap<u32, InteriorSaveRecord>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn write_records_atomic(
        records: &HashMap<u32, InteriorSaveRecord>,
        path: &Path,
    ) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }
        let json = serde_json::to_string_pretty(records)
            .map_err(|e| format!("serialize interiors sidecar: {e}"))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|e| format!("write tmp: {e}"))?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path).map_err(|e| format!("rename sidecar: {e}"))
    }

    pub fn save_sidecar(&self, path: &Path) -> Result<(), String> {
        Self::write_records_atomic(&self.save_records, path)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        engine: &InteriorsEngine,
        _plan: &FramePlan,
        player_pos: Vec3,
        player_vel: Vec3,
        on_mission: bool,
        hour: u8,
        epoch_seconds: i64,
        dt: f32,
        dirty_cash: i64,
        input: &UiInputSnapshot,
    ) -> (HudRenderModel, Vec<GameplayEffect>) {
        let mut effects = Vec::new();
        let dt = dt.clamp(0.0, 0.25);

        if let Some((_, ttl)) = &mut self.banner {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.banner = None;
            }
        }

        if input.toggle_f8 {
            self.inspector.open = !self.inspector.open;
            if self.inspector.open {
                self.floor_picker = None;
            }
        }

        // Advance stealth timers (interruptible 911 / commercial alarm).
        let stealth_state = self.stealth.on_event(StealthEvent::Tick(dt));
        let now_dispatched = stealth_state == StealthState::PoliceDispatched;
        if now_dispatched && !self.prev_police_dispatched {
            effects.push(GameplayEffect::SetWantedLevel(2));
        }
        self.prev_police_dispatched = now_dispatched;

        if input.press_r
            && let StealthState::Interruptible911Call { caller_id, .. } = stealth_state
        {
            self.stealth
                .on_event(StealthEvent::CallerSubduedOrIntimidated { npc_id: caller_id });
            self.banner = Some(("Witness intimidated — 911 call aborted!".to_owned(), 3.0));
        }

        // Locate closest interior to player.
        let nearest = self.find_nearest_interior(engine, player_pos);

        // Update active interior & entry banner.
        if let Some((pid, dist)) = nearest {
            if dist <= ENTRY_INTERACT_RADIUS_M
                || engine
                    .profile(pid)
                    .is_some_and(|p| p.world_aabb.distance_to_point(player_pos) <= 0.5)
            {
                if self.active_interior != Some(pid) {
                    self.active_interior = Some(pid);
                    let rec = self.save_records.entry(pid).or_default();
                    rec.discovered = true;
                    rec.refresh_timers(epoch_seconds);
                    if let Some(p) = engine.profile(pid) {
                        let policy = evaluate_door_policy(
                            p,
                            hour,
                            Some(rec),
                            six_sdk::state::AccessDisposition::UnclaimedNpc,
                            on_mission,
                        );
                        let tag = if p.is_unlisted_mlo { " [Unlisted]" } else { "" };
                        let status = match policy {
                            DoorPolicy::OpenSilent | DoorPolicy::OwnerUnlocked => "Open",
                            DoorPolicy::LockedBreachable { .. } => "Locked (Hold [F] Lockpick)",
                            DoorPolicy::PreservedNativeKeypad => "Keypad Locked",
                            DoorPolicy::YieldedToMission => "Mission Active",
                        };
                        self.banner = Some((format!("{}{tag} — {status}", p.display_name), 4.5));
                    }
                }
            } else if dist > VENUE_EXIT_RADIUS_M && self.active_interior.is_some() {
                self.active_interior = None;
                self.stealth.on_event(StealthEvent::PlayerExitedZone);
                self.prev_police_dispatched = false;
                self.lockpick_progress = 0.0;
                self.safe_crack_progress = 0.0;
            }
        }

        // Handle [F8] Inspector Menu navigation if open.
        if self.inspector.open {
            self.handle_inspector_input(engine, nearest.map(|(pid, _)| pid), hour, input, &mut effects);
        }

        // Handle Floor Picker if open.
        let mut floor_picker_lines = Vec::new();
        if let Some(mut fp) = self.floor_picker.take()
            && let Some(profile) = engine.profile(fp.placement_id)
            && let ElevatorResolution::SyntheticFloorPicker(stops) =
                engine.resolve_elevator_mode(profile)
            && !stops.is_empty()
        {
            if input.nav_up && fp.selected_idx > 0 {
                fp.selected_idx -= 1;
            }
            if input.nav_down && fp.selected_idx + 1 < stops.len() {
                fp.selected_idx += 1;
            }
            if input.nav_confirm || input.press_e {
                let chosen = &stops[fp.selected_idx];
                effects.push(GameplayEffect::TeleportPlayer(chosen.arrival_pos));
                self.banner = Some((
                    format!("Elevator -> {}", chosen.floor_label),
                    3.0,
                ));
            } else if input.nav_back {
                // Dismiss menu.
            } else {
                for (idx, stop) in stops.iter().enumerate() {
                    floor_picker_lines.push((stop.floor_label.clone(), idx == fp.selected_idx));
                }
                self.floor_picker = Some(fp);
            }
        }

        // Context prompts & interactions (when menus are closed).
        let mut prompt_text = None;
        let mut progress_pct: Option<u8> = None;

        if self.floor_picker.is_none()
            && !self.inspector.open
            && !on_mission
            && let Some((pid, dist)) = nearest
            && let Some(profile) = engine.profile(pid)
        {
            let rec_snapshot = self.save_records.get(&pid).cloned().unwrap_or_default();
            let policy = evaluate_door_policy(
                profile,
                hour,
                Some(&rec_snapshot),
                six_sdk::state::AccessDisposition::UnclaimedNpc,
                on_mission,
            );
            let door_forced = (rec_snapshot.forced_doors_mask & 1) != 0;
            let door_open = door_forced
                || matches!(policy, DoorPolicy::OpenSilent | DoorPolicy::OwnerUnlocked);

            // 1. Fence / Pawn shop cash-out has top priority when carrying loot inside an open fence.
            if self.carry_bag_value > 0 && profile.is_fence_or_pawn && door_open && dist <= FENCE_RADIUS_M {
                prompt_text = Some(format!(
                    "[E] Fence Stolen Goods (+${} Dirty Cash)",
                    self.carry_bag_value
                ));
                if input.press_e {
                    let payout = self.carry_bag_value;
                    self.carry_bag_value = 0;
                    self.carry_bag_items = 0;
                    effects.push(GameplayEffect::CreditDirtyCash(payout));
                    effects.push(GameplayEffect::PersistSaves);
                    self.banner = Some((format!("Fenced loot for +${payout} Dirty Cash"), 3.5));
                }
            }
            // 2. Elevator floor picker.
            else if dist <= ELEVATOR_RADIUS_M
                && matches!(
                    engine.resolve_elevator_mode(profile),
                    ElevatorResolution::SyntheticFloorPicker(stops) if !stops.is_empty()
                )
            {
                prompt_text = Some("[E] Use Elevator (Floor Picker)".to_owned());
                if input.press_e {
                    self.floor_picker = Some(FloorPickerMenu {
                        placement_id: pid,
                        selected_idx: 0,
                    });
                }
            }
            // 3. Locked door lockpick (Hold [F]).
            else if !door_open
                && dist <= ENTRY_INTERACT_RADIUS_M
                && let DoorPolicy::LockedBreachable {
                    difficulty_tier,
                    balcony_bypass_open,
                } = policy
            {
                let bypass_hint = if balcony_bypass_open {
                    " | Balcony/Roof Open"
                } else {
                    ""
                };
                prompt_text = Some(format!(
                    "[Hold F] Lockpick Door (Tier {difficulty_tier}){bypass_hint}"
                ));
                if input.hold_f {
                    let needed = 1.2 + 0.6 * f32::from(difficulty_tier);
                    self.lockpick_progress = (self.lockpick_progress + dt / needed).min(1.0);
                    progress_pct = Some((self.lockpick_progress * 100.0).round() as u8);
                    if self.lockpick_progress >= 1.0 {
                        self.lockpick_progress = 0.0;
                        let rec = self.save_records.entry(pid).or_default();
                        rec.forced_doors_mask |= 1;
                        self.stealth.on_event(StealthEvent::QuietLockpickEntry);
                        if profile.has_commercial_alarm && difficulty_tier >= 2 {
                            self.stealth.on_event(StealthEvent::CommercialAlarmTripped);
                        }
                        self.banner = Some(("Door Picked — Sneak Inside!".to_owned(), 3.0));
                        effects.push(GameplayEffect::PersistSaves);
                    }
                } else {
                    self.lockpick_progress = 0.0;
                }
            }
            // 4. Looting & Safe cracking when inside/open.
            else if door_open {
                let avail = active_loot_spawns(profile, Some(&rec_snapshot));
                if let Some((best_loot, _)) = avail
                    .into_iter()
                    .map(|l| (l, l.pos.dist_sq_2d(player_pos)))
                    .filter(|(_, d2)| *d2 <= LOOT_RADIUS_M * LOOT_RADIUS_M)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                {
                    if best_loot.kind == LootKind::Safe {
                        prompt_text = Some(format!(
                            "[Hold F] Crack Safe (${})",
                            best_loot.base_value
                        ));
                        if input.hold_f {
                            self.safe_crack_progress = (self.safe_crack_progress + dt / 3.5).min(1.0);
                            progress_pct = Some((self.safe_crack_progress * 100.0).round() as u8);
                            if self.safe_crack_progress >= 1.0 {
                                self.safe_crack_progress = 0.0;
                                self.collect_loot(
                                    pid,
                                    best_loot.slot_index,
                                    best_loot.base_value,
                                    true,
                                    epoch_seconds,
                                    profile,
                                    player_vel,
                                );
                                effects.push(GameplayEffect::PersistSaves);
                            }
                        } else {
                            self.safe_crack_progress = 0.0;
                        }
                    } else {
                        prompt_text = Some(format!(
                            "[E] Loot {:?} (${})",
                            best_loot.kind, best_loot.base_value
                        ));
                        if input.press_e {
                            self.collect_loot(
                                pid,
                                best_loot.slot_index,
                                best_loot.base_value,
                                false,
                                epoch_seconds,
                                profile,
                                player_vel,
                            );
                            effects.push(GameplayEffect::PersistSaves);
                        }
                    }
                }
            }
        }

        let stealth_alert = match self.stealth.state {
            StealthState::Clear => None,
            StealthState::UndetectedStealth => Some("STEALTH: Undetected".to_owned()),
            StealthState::CivilianGraceWarning { remaining_sec } => {
                Some(format!("TRESPASSING: Leave in {remaining_sec:.1}s"))
            }
            StealthState::Interruptible911Call { remaining_sec, .. } => Some(format!(
                "911 CALL IN PROGRESS ({remaining_sec:.1}s) — PRESS [R] TO INTIMIDATE!"
            )),
            StealthState::ArmedGuardCombat => Some("COMBAT: Armed Guard Alerted!".to_owned()),
            StealthState::CommercialAlarmCountdown { remaining_sec } => {
                Some(format!("SILENT ALARM: Police arriving in {remaining_sec:.1}s"))
            }
            StealthState::PoliceDispatched => Some("POLICE DISPATCHED (2 Stars)".to_owned()),
        };

        let visible = self.inspector.open
            || !floor_picker_lines.is_empty()
            || self.banner.is_some()
            || prompt_text.is_some()
            || stealth_alert.is_some()
            || self.carry_bag_items > 0;

        let nearest_summary = if visible
            && let Some((pid, dist)) = nearest
            && let Some(p) = engine.profile(pid)
        {
            format!("{} (#{} | {:.0}m)", p.display_name, pid, dist)
        } else {
            String::new()
        };

        let inspector_lines = if self.inspector.open {
            self.build_inspector_lines(engine, player_pos, nearest.map(|(pid, _)| pid))
        } else {
            Vec::new()
        };

        let hud = HudRenderModel {
            visible,
            banner_text: self.banner.as_ref().map(|(t, _)| t.clone()),
            prompt_text,
            progress_pct,
            stealth_alert,
            carry_bag_items: self.carry_bag_items,
            carry_bag_value: self.carry_bag_value,
            dirty_cash,
            game_hour: hour,
            floor_picker_lines,
            inspector_open: self.inspector.open,
            inspector_lines,
            nearest_summary,
        };
        (hud, effects)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_loot(
        &mut self,
        pid: u32,
        slot_index: u8,
        base_value: u32,
        is_safe: bool,
        epoch_seconds: i64,
        profile: &InteriorProfile,
        player_vel: Vec3,
    ) {
        self.carry_bag_items += 1;
        self.carry_bag_value += i64::from(base_value);
        let rec = self.save_records.entry(pid).or_default();
        rec.looted_mask |= 1u64 << (slot_index.min(63));
        if is_safe {
            rec.cracked_safes_mask |= 1u32 << (slot_index.min(31));
        }
        rec.record_burglary_hit(epoch_seconds, 3, 2);

        if is_safe && rec.security_heat_tier >= 2 {
            self.stealth.on_event(StealthEvent::CommercialAlarmTripped);
        } else if player_vel.length() > 4.5 || profile.category == VenueCategory::PublicCommercial {
            if profile.category == VenueCategory::HighSecurityBank {
                self.stealth.on_event(StealthEvent::SpottedByArmedGuard);
            } else {
                // Ensure civilian sighting escalates to interruptible 911 call on repeat/crime.
                self.stealth
                    .on_event(StealthEvent::SpottedByCivilian { npc_id: 1 });
                self.stealth
                    .on_event(StealthEvent::SpottedByCivilian { npc_id: 1 });
            }
        }
        self.banner = Some((
            format!("Bagged +${base_value} (Total Bag: ${})", self.carry_bag_value),
            2.5,
        ));
    }

    fn find_nearest_interior(&mut self, engine: &InteriorsEngine, pos: Vec3) -> Option<(u32, f32)> {
        let cat_len = engine.catalog().interiors.len();
        if self.cached_nearest_valid
            && self.cached_nearest_cat_len == cat_len
            && (pos - self.cached_nearest_pos).length_sq() < 0.25
        {
            return self.cached_nearest_id.and_then(|pid| {
                let p = engine.profile(pid)?;
                let d = p.effective_entry_pos().dist_sq_2d(pos).sqrt();
                Some((pid, d))
            });
        }
        let cands = engine.nearby_candidates(pos, 180.0);
        let res = cands
            .into_iter()
            .filter_map(|pid| {
                let p = engine.profile(pid)?;
                let d2 = p.effective_entry_pos().dist_sq_2d(pos);
                Some((pid, d2.sqrt()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        self.cached_nearest_pos = pos;
        self.cached_nearest_valid = true;
        self.cached_nearest_cat_len = cat_len;
        self.cached_nearest_id = res.map(|(pid, _)| pid);
        res
    }

    fn filtered_interiors<'a>(&self, engine: &'a InteriorsEngine) -> Vec<&'a InteriorProfile> {
        let filter = BrowserFilter::ALL[self.inspector.filter_idx % BrowserFilter::ALL.len()];
        engine
            .catalog()
            .interiors
            .iter()
            .filter(|p| filter.matches(p))
            .collect()
    }

    fn handle_inspector_input(
        &mut self,
        engine: &InteriorsEngine,
        nearest_pid: Option<u32>,
        hour: u8,
        input: &UiInputSnapshot,
        effects: &mut Vec<GameplayEffect>,
    ) {
        const ROW_COUNT: usize = 6;
        if input.nav_up {
            self.inspector.selected_row = self.inspector.selected_row.saturating_sub(1);
        }
        if input.nav_down && self.inspector.selected_row + 1 < ROW_COUNT {
            self.inspector.selected_row += 1;
        }
        if input.nav_back {
            self.inspector.open = false;
            return;
        }

        let filtered = self.filtered_interiors(engine);
        if !filtered.is_empty() && self.inspector.browser_idx >= filtered.len() {
            self.inspector.browser_idx = 0;
        }

        match self.inspector.selected_row {
            0 => {
                if input.nav_left {
                    self.inspector.filter_idx =
                        (self.inspector.filter_idx + BrowserFilter::ALL.len() - 1)
                            % BrowserFilter::ALL.len();
                    self.inspector.browser_idx = 0;
                } else if input.nav_right {
                    self.inspector.filter_idx =
                        (self.inspector.filter_idx + 1) % BrowserFilter::ALL.len();
                    self.inspector.browser_idx = 0;
                }
            }
            1 => {
                if !filtered.is_empty() {
                    if input.nav_left {
                        self.inspector.browser_idx =
                            (self.inspector.browser_idx + filtered.len() - 1) % filtered.len();
                    } else if input.nav_right {
                        self.inspector.browser_idx =
                            (self.inspector.browser_idx + 1) % filtered.len();
                    } else if input.nav_confirm {
                        let target = filtered[self.inspector.browser_idx];
                        effects.push(GameplayEffect::TeleportPlayer(target.effective_entry_pos()));
                        self.banner = Some((format!("Teleported -> {}", target.display_name), 3.0));
                    }
                }
            }
            2 => {
                if input.nav_confirm
                    && let Some(pid) = nearest_pid
                    && let Some(p) = engine.profile(pid)
                {
                    effects.push(GameplayEffect::TeleportPlayer(p.effective_entry_pos()));
                    self.banner = Some((format!("Snapped -> {}", p.display_name), 3.0));
                }
            }
            3 => {
                if input.nav_left {
                    self.inspector.time_preset_idx =
                        (self.inspector.time_preset_idx + TimePreset::ALL.len() - 1)
                            % TimePreset::ALL.len();
                } else if input.nav_right {
                    self.inspector.time_preset_idx =
                        (self.inspector.time_preset_idx + 1) % TimePreset::ALL.len();
                } else if input.nav_confirm {
                    let preset = TimePreset::ALL[self.inspector.time_preset_idx];
                    let target_h = match preset {
                        TimePreset::NightBurglary => 2,
                        TimePreset::NoonOpen => 12,
                        TimePreset::PlusOneHour => (i32::from(hour) + 1) % 24,
                        TimePreset::MinusOneHour => (i32::from(hour) + 23) % 24,
                    };
                    effects.push(GameplayEffect::SetTimeOfDay(target_h, 0, 0));
                }
            }
            4 => {
                if input.nav_confirm {
                    effects.push(GameplayEffect::SetWantedLevel(0));
                    self.stealth.on_event(StealthEvent::PlayerExitedZone);
                    self.prev_police_dispatched = false;
                }
            }
            5 => {
                if let Some(pid) = nearest_pid
                    && let Some(p) = engine.profile(pid)
                    && !p.entity_sets.is_empty()
                {
                    if input.nav_left {
                        self.inspector.entity_set_idx =
                            (self.inspector.entity_set_idx + p.entity_sets.len() - 1)
                                % p.entity_sets.len();
                    } else if input.nav_right {
                        self.inspector.entity_set_idx =
                            (self.inspector.entity_set_idx + 1) % p.entity_sets.len();
                    } else if input.nav_confirm {
                        let es = p.entity_sets[self.inspector.entity_set_idx % p.entity_sets.len()];
                        effects.push(GameplayEffect::ProbeEntitySetNative(es));
                        effects.push(GameplayEffect::WriteDevOverride(InteriorOverride {
                            archetype_hash: p.archetype_hash,
                            placement_id: Some(p.placement_id),
                            display_name: None,
                            category: None,
                            open_hour: None,
                            close_hour: None,
                            preserve_native_keypad: None,
                            has_commercial_alarm: None,
                            has_balcony_or_roof_entry: None,
                            elevator_priority: None,
                            entity_sets: Some(vec![es]),
                            conflicting_entity_sets: None,
                            extra_loot_spawns: Vec::new(),
                            extra_npc_schedules: Vec::new(),
                        }));
                    }
                }
            }
            _ => {}
        }
    }

    fn build_inspector_lines(
        &self,
        engine: &InteriorsEngine,
        player_pos: Vec3,
        nearest_pid: Option<u32>,
    ) -> Vec<(String, bool)> {
        let filter = BrowserFilter::ALL[self.inspector.filter_idx % BrowserFilter::ALL.len()];
        let filtered = self.filtered_interiors(engine);
        let browser_line = if let Some(p) = filtered.get(self.inspector.browser_idx) {
            let d = p.effective_entry_pos().dist_sq_2d(player_pos).sqrt();
            format!(
                "Teleport [{}/{}]: < {} ({:.0}m) >",
                self.inspector.browser_idx + 1,
                filtered.len(),
                p.display_name,
                d
            )
        } else {
            "Teleport: < No matches >".to_owned()
        };
        let preset = TimePreset::ALL[self.inspector.time_preset_idx % TimePreset::ALL.len()];
        let es_line = if let Some(pid) = nearest_pid
            && let Some(p) = engine.profile(pid)
            && !p.entity_sets.is_empty()
        {
            let es = p.entity_sets[self.inspector.entity_set_idx % p.entity_sets.len()];
            format!("EntitySet Probe: < {es:#010x} >")
        } else {
            "EntitySet Probe: < None on nearest >".to_owned()
        };

        vec![
            (format!("Category: < {} >", filter.label()), self.inspector.selected_row == 0),
            (browser_line, self.inspector.selected_row == 1),
            ("Snap to Nearest Entrance [Enter]".to_owned(), self.inspector.selected_row == 2),
            (format!("Time: < {} > [Enter]", preset.label()), self.inspector.selected_row == 3),
            ("Clear Wanted Level [Enter]".to_owned(), self.inspector.selected_row == 4),
            (es_line, self.inspector.selected_row == 5),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use six_sdk::catalog::{ElevatorFloorStop, ElevatorPriority, InteriorCatalog, LootSpawn};
    use six_sdk::math::{Aabb3, PlacementTransform};

    fn test_catalog() -> InteriorCatalog {
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);
        let pawn_pos = Vec3::new(300.0, 100.0, 5.0);
        let shop = InteriorProfile {
            placement_id: 1,
            archetype_hash: 0xAAAA,
            display_name: "Vice Jewelry".to_owned(),
            is_unlisted_mlo: true,
            category: VenueCategory::PublicCommercial,
            transform: PlacementTransform {
                pos: shop_pos,
                ..Default::default()
            },
            world_aabb: Aabb3 {
                min: Vec3::new(90.0, 90.0, 2.0),
                max: Vec3::new(110.0, 110.0, 10.0),
            },
            entry_pos: Some(shop_pos),
            is_fence_or_pawn: false,
            open_hour: 9,
            close_hour: 21,
            preserve_native_keypad: false,
            has_commercial_alarm: false,
            has_balcony_or_roof_entry: false,
            elevator_priority: ElevatorPriority::SyntheticFallback,
            elevator_stops: vec![ElevatorFloorStop {
                floor_label: "Roof".to_owned(),
                target_placement_id: 1,
                arrival_pos: Vec3::new(100.0, 100.0, 45.0),
            }],
            entity_sets: vec![0xBEEF_0001],
            conflicting_entity_sets: Vec::new(),
            rooms: Vec::new(),
            prop_anchors: Vec::new(),
            loot_spawns: vec![
                LootSpawn {
                    slot_index: 0,
                    kind: LootKind::Jewelry,
                    prop_hash: 0,
                    pos: shop_pos,
                    base_value: 3_500,
                },
                LootSpawn {
                    slot_index: 1,
                    kind: LootKind::Safe,
                    prop_hash: 0,
                    pos: shop_pos,
                    base_value: 15_000,
                },
            ],
            npc_schedules: Vec::new(),
        };
        let pawn = InteriorProfile {
            placement_id: 2,
            archetype_hash: 0xBBBB,
            display_name: "Zenon's Pawn Shop".to_owned(),
            is_unlisted_mlo: false,
            category: VenueCategory::PublicCommercial,
            transform: PlacementTransform {
                pos: pawn_pos,
                ..Default::default()
            },
            world_aabb: Aabb3 {
                min: Vec3::new(290.0, 90.0, 2.0),
                max: Vec3::new(310.0, 110.0, 10.0),
            },
            entry_pos: Some(pawn_pos),
            is_fence_or_pawn: true,
            open_hour: 0,
            close_hour: 0,
            preserve_native_keypad: false,
            has_commercial_alarm: false,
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
        InteriorCatalog {
            schema_version: 1,
            game_build: "1.0.2.1".to_owned(),
            interiors: vec![shop, pawn],
        }
    }

    #[test]
    fn full_end_to_end_lockpick_loot_witness_fence_and_inspector_flow() {
        let mut cat = test_catalog();
        // Remove elevator from shop #1 for the burglary leg so [E]/[F] door lockpick triggers directly.
        cat.interiors[0].elevator_stops.clear();
        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);

        // 1. Hold [F] at 02:00 night to lockpick locked shop door.
        for _ in 0..16 {
            let _ = ctrl.tick(
                &engine,
                &plan,
                shop_pos,
                Vec3::ZERO,
                false,
                2,
                1_000_000,
                0.2,
                0,
                &UiInputSnapshot {
                    hold_f: true,
                    ..Default::default()
                },
            );
        }
        assert_eq!(ctrl.save_records[&1].forced_doors_mask, 1);

        // 2. Press [E] to loot Jewelry ($3,500) -> witness starts 911 call -> press [R] to silence.
        let (hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
        );
        assert_eq!(hud.carry_bag_value, 3_500);
        assert_eq!(
            ctrl.stealth.state,
            StealthState::Interruptible911Call {
                caller_id: 1,
                remaining_sec: 5.0
            }
        );

        let _ = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                press_r: true,
                ..Default::default()
            },
        );
        assert_eq!(ctrl.stealth.state, StealthState::UndetectedStealth);

        // 3. Walk to Zenon's Pawn Shop (300, 100, 5) and press [E] to fence stolen goods.
        let pawn_pos = Vec3::new(300.0, 100.0, 5.0);
        let (_, eff) = ctrl.tick(
            &engine,
            &plan,
            pawn_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
        );
        assert!(eff.contains(&GameplayEffect::CreditDirtyCash(3_500)));
        assert_eq!(ctrl.carry_bag_value, 0);

        // 4. Open [F8] Dev Inspector, switch to Browser row, confirm teleport to #1.
        let _ = ctrl.tick(
            &engine,
            &plan,
            pawn_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            3_500,
            &UiInputSnapshot {
                toggle_f8: true,
                ..Default::default()
            },
        );
        let (_, tp_eff) = ctrl.tick(
            &engine,
            &plan,
            pawn_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            3_500,
            &UiInputSnapshot {
                nav_down: true,
                nav_confirm: true,
                ..Default::default()
            },
        );
        assert!(tp_eff.contains(&GameplayEffect::TeleportPlayer(shop_pos)));
    }

    #[test]
    fn hud_auto_hides_in_idle_freeroam_and_shows_on_activity() {
        let engine = InteriorsEngine::new(test_catalog());
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let far_pos = Vec3::new(9_000.0, 9_000.0, 5.0);

        let (idle_hud, _) = ctrl.tick(
            &engine,
            &plan,
            far_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
        );
        assert!(!idle_hud.visible);

        // Toggle inspector open -> HUD becomes visible
        let (insp_hud, _) = ctrl.tick(
            &engine,
            &plan,
            far_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                toggle_f8: true,
                ..Default::default()
            },
        );
        assert!(insp_hud.visible);
        assert!(insp_hud.inspector_open);

        // Toggle inspector closed -> HUD hides again
        let (closed_hud, _) = ctrl.tick(
            &engine,
            &plan,
            far_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                toggle_f8: true,
                ..Default::default()
            },
        );
        assert!(!closed_hud.visible);

        // Carrying loot keeps HUD visible even in freeroam
        ctrl.carry_bag_items = 1;
        ctrl.carry_bag_value = 500;
        let (bag_hud, _) = ctrl.tick(
            &engine,
            &plan,
            far_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
        );
        assert!(bag_hud.visible);
    }
}
