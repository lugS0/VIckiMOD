//! End-to-end Mod 01 interactive gameplay loop:
//! - Automatic location entry banners & multi-day restock/heat refresh
//! - `[E]` Elevator floor picker, room looting, and Pawn/Fence cash-out
//! - `Hold [F]` Door lockpicking & Safe cracking
//! - `[R]` Interruptible 911 witness intimidation + live GTA VI Wanted dispatch
//! - `[F11]` Dev Inspector & 2,590-Interior Teleport Browser (deconflicted from VIcki F7/F8/F10)

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use vickimod_sdk::abi::{DoorIndicatorV1, MAX_DOOR_INDICATORS, PerfMonitorState, WatchedActionV1};
use vickimod_sdk::catalog::{
    InteriorOverride, InteriorProfile, LootKind, NpcRole, PropInteractionKind, VenueCategory,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::{AccessDisposition, InteriorSaveRecord, OwnerId};

use crate::engine::{
    DoorPolicy, ElevatorResolution, FramePlan, InteriorsEngine, active_loot_spawns,
    evaluate_door_policy, in_room, interior_step_in_pos, native_only,
};
use crate::stealth::{StealthEvent, StealthMachine, StealthState};

pub const ENTRY_INTERACT_RADIUS_M: f32 = 2.5;
pub const ELEVATOR_RADIUS_M: f32 = 14.0;
pub const LOOT_RADIUS_M: f32 = 4.5;
pub const PROP_INTERACT_RADIUS_M: f32 = 2.8;
pub const FENCE_RADIUS_M: f32 = 12.0;
pub const DOOR_INDICATOR_RADIUS_M: f32 = 12.0;
pub const MAX_CARRY_BAG_SLOTS: usize = 8;

/// Unrouted `OnFoot` RAGE 9 action hashes from `keymap_default.tsv` so custom
/// `keymappings.xml` rebinds and live KBM/controller switching work natively.
pub const ACTION_INTERACT: u32 = 0x41AC_83D1; // INPUT_LOOT (default E / Pad Y)
pub const ACTION_HOLD_BREACH: u32 = 0xFEFA_B9B4; // INPUT_VEH_EXIT (default F / Pad Y)
pub const ACTION_SUPPRESS_VEH_ENTER: u32 = 0xCEFD_9220; // INPUT_ENTER
pub const ACTION_LOUD_KICK: u32 = 0x7384_6677; // INPUT_DETONATE (default G / D-Pad Right)
pub const ACTION_INTIMIDATE: u32 = 0xFEDB_B790; // INPUT_SHOVE (default R / Pad X)
pub const ACTION_SUPPRESS_RELOAD: u32 = 0xE30C_D707; // INPUT_RELOAD
pub const ACTION_DROP_BAG: u32 = 0x827E_9EE8; // INPUT_SWITCH_SHOULDER (default X / D-Pad Left)
pub const ACTION_CYCLE_FLOOR: u32 = 0xCF8A_4ECA; // INPUT_REVEAL_HUD (default Z / D-Pad Down)

/// Conflicting RAGE 9 arrow/Enter/Backspace pad actions suppressed only while the
/// `[F11]` Dev Inspector is open (leaving WASD / mouse look free).
pub const INSPECTOR_SUPPRESS_ACTIONS: &[u32] = &[
    0x4CF8_71D0, // INPUT_PHONE (Up)
    0xBD38_566B, // INPUT_CELLPHONE_UP
    0xAAA3_B5DE, // INPUT_CELLPHONE_DOWN
    0xB73B_CA77, // INPUT_CONTEXT (Left/Right/Phone)
    0x6319_DB71, // INPUT_CELLPHONE_LEFT
    0x05CA_7C52, // INPUT_CELLPHONE_RIGHT
    0xA65E_BAB4, // INPUT_CELLPHONE_SELECT
    0xDEB3_4313, // INPUT_CELLPHONE_CANCEL
    0xC7B5_340A, // INPUT_FRONTEND_UP
    0x156F_7119, // INPUT_FRONTEND_DOWN
    0x5B48_F938, // INPUT_FRONTEND_LEFT
    0xAABD_B7DE, // INPUT_FRONTEND_RIGHT
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiInputSnapshot {
    pub inspector_open_override: Option<bool>,
    pub toggle_inspector: bool,
    pub perf_monitor: PerfMonitorState,
    pub f10_menu_open: bool,
    pub press_e: bool,
    pub press_g: bool,
    pub press_r: bool,
    pub press_x: bool,
    pub cycle_floor: bool,
    pub hold_f: bool,
    pub nav_up: bool,
    pub nav_down: bool,
    pub nav_left: bool,
    pub nav_right: bool,
    pub nav_confirm: bool,
    pub nav_back: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadarMode {
    #[default]
    SyncF9Monitor,
    F9FullOnly,
    AlwaysOn,
    Off,
}

impl RadarMode {
    pub const ALL: [Self; 4] = [
        Self::SyncF9Monitor,
        Self::F9FullOnly,
        Self::AlwaysOn,
        Self::Off,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::SyncF9Monitor => "Sync [F9]",
            Self::F9FullOnly => "[F9] Full Only",
            Self::AlwaysOn => "Always On",
            Self::Off => "Off",
        }
    }

    pub const fn is_active(self, perf: PerfMonitorState) -> bool {
        match self {
            Self::SyncF9Monitor => perf.is_visible(),
            Self::F9FullOnly => perf.is_full(),
            Self::AlwaysOn => true,
            Self::Off => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserFilter {
    All,
    Discovered,
    Unlisted,
    Penthouses,
    PawnAndFence,
    BanksAndCompounds,
    Commercial,
    Residences,
}

impl BrowserFilter {
    pub const ALL: [Self; 8] = [
        Self::All,
        Self::Discovered,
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
            Self::Discovered => "Discovered Only",
            Self::Unlisted => "Unlisted MLOs",
            Self::Penthouses => "Penthouses & High-Rises",
            Self::PawnAndFence => "Pawn & Fence Shops",
            Self::BanksAndCompounds => "Banks & Compounds",
            Self::Commercial => "Commercial Venues",
            Self::Residences => "Residences",
        }
    }

    pub fn matches(self, p: &InteriorProfile, discovered: bool) -> bool {
        match self {
            Self::All => true,
            Self::Discovered => discovered,
            Self::Unlisted => p.is_unlisted_mlo,
            Self::Penthouses => p.category == VenueCategory::PenthouseHighRise,
            Self::PawnAndFence => p.is_fence_or_pawn,
            Self::BanksAndCompounds => matches!(
                p.category,
                VenueCategory::HighSecurityBank
                    | VenueCategory::GangCompound
                    | VenueCategory::IllegalShopFront
            ),
            Self::Commercial => {
                p.native_business() || p.category == VenueCategory::PublicCommercial
            }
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

#[derive(Debug, Clone, Default)]
pub struct InspectorMenuState {
    pub open: bool,
    pub selected_row: usize,
    pub filter_idx: usize,
    pub browser_idx: usize,
    pub time_preset_idx: usize,
    pub entity_set_idx: usize,
    rooms: RoomAccess,
}

const ROOM_ROW: usize = 8;
const MAP_ROW: usize = ROOM_ROW + 1;

mod room_access;
use room_access::RoomAccess;
#[cfg(test)]
use room_access::business_rooms;

#[derive(Debug, Clone, PartialEq)]
pub enum GameplayEffect {
    TeleportPlayer(Vec3),
    SetPlayerPose(Vec3, f32),
    HealPlayer,
    SetWantedLevel(u8),
    SetTimeOfDay(i32, i32, i32),
    CreditDirtyCash(i64),
    PersistSaves,
    ProbeEntitySetNative(u32),
    WriteDevOverride(InteriorOverride),
    PostHudNotification(String),
}

/// A live ped observation for this tick. A schedule or budget reservation
/// does not identify a spawned ped or establish line of sight.
#[derive(Clone, Copy)]
pub struct Witness {
    pub npc_id: u32,
    pub placement_id: u32,
    pub pos: Vec3,
    pub role: NpcRole,
    pub sees_player: bool,
}

impl Witness {
    fn armed(self) -> bool {
        matches!(self.role, NpcRole::ArmedGuard | NpcRole::GangMember)
    }
}

pub struct WorldQueryCtx<'a> {
    pub witnesses: &'a [Witness],
    pub active_actor: OwnerId,
    pub inside_interior_collision: bool,
    pub query_access: &'a dyn Fn(u32, OwnerId) -> AccessDisposition,
}

fn unclaimed_access(_pid: u32, _actor: OwnerId) -> AccessDisposition {
    AccessDisposition::UnclaimedNpc
}

impl WorldQueryCtx<'static> {
    pub fn unclaimed() -> Self {
        Self {
            active_actor: OwnerId::Lucia,
            inside_interior_collision: false,
            query_access: &unclaimed_access,
            witnesses: &[],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HudRenderModel {
    pub visible: bool,
    pub native_prompt: Option<String>,
    pub watched_actions: Vec<WatchedActionV1>,
    pub door_indicators: Vec<DoorIndicatorV1>,
    pub carry_bag_items: usize,
    pub carry_bag_value: i64,
    pub dirty_cash: i64,
    pub game_hour: u8,
    pub inspector_open: bool,
    pub inspector_lines: Vec<(String, bool)>,
    pub discovery_radar_lines: Vec<String>,
    pub nearest_summary: String,
}

pub struct GameplayController {
    pub save_records: HashMap<u32, InteriorSaveRecord>,
    pub stealth: StealthMachine,
    pub carry_bag_items: usize,
    pub carry_bag_value: i64,
    pub active_interior: Option<u32>,
    pub active_policy: Option<DoorPolicy>,
    pub lockpick_progress: f32,
    pub safe_crack_progress: f32,
    pub inspector: InspectorMenuState,
    pub seated_anchor: Option<(u32, Vec3)>,
    pub radio_states: HashMap<u32, u8>,
    pub elevator_floor_idx: HashMap<u32, usize>,
    pub radar_mode: RadarMode,
    pub(crate) map_debug: bool,
    pub venue_map_enabled: bool,
    legal_open_visit_pid: Option<u32>,
    prev_stealth_tag: u8,
    prev_police_dispatched: bool,
    guard_exposure_sec: f32,
    civilian_warned_in_zone: bool,
    passive_alert: bool,
    lockpick_target: Option<u32>,
    bag_owner: Option<OwnerId>,
    other_bags: std::collections::BTreeMap<OwnerId, (usize, i64)>,
}

impl Default for GameplayController {
    fn default() -> Self {
        Self {
            save_records: HashMap::new(),
            stealth: StealthMachine::default(),
            carry_bag_items: 0,
            carry_bag_value: 0,
            active_interior: None,
            active_policy: None,
            lockpick_progress: 0.0,
            safe_crack_progress: 0.0,
            inspector: InspectorMenuState::default(),
            seated_anchor: None,
            radio_states: HashMap::new(),
            elevator_floor_idx: HashMap::new(),
            radar_mode: RadarMode::SyncF9Monitor,
            map_debug: false,
            venue_map_enabled: false,
            legal_open_visit_pid: None,
            prev_stealth_tag: 0,
            prev_police_dispatched: false,
            guard_exposure_sec: 0.0,
            civilian_warned_in_zone: false,
            passive_alert: false,
            lockpick_target: None,
            bag_owner: None,
            other_bags: Default::default(),
        }
    }
}

impl GameplayController {
    // Bags are session-only. Switching characters must not move a payout
    // or leave an in-progress interaction attached to the next character.
    pub(crate) fn select_character(&mut self, actor: OwnerId) {
        let Some(previous) = self.bag_owner.replace(actor) else {
            return;
        };
        if previous == actor {
            return;
        }
        self.other_bags
            .insert(previous, (self.carry_bag_items, self.carry_bag_value));
        (self.carry_bag_items, self.carry_bag_value) =
            self.other_bags.remove(&actor).unwrap_or_default();
        self.active_interior = None;
        self.active_policy = None;
        self.seated_anchor = None;
        self.legal_open_visit_pid = None;
        self.lockpick_target = None;
        self.lockpick_progress = 0.0;
        self.safe_crack_progress = 0.0;
        self.stealth = StealthMachine::default();
        self.clear_passive_alert();
    }

    pub fn reset_for_save(&mut self, save_records: HashMap<u32, InteriorSaveRecord>) {
        *self = Self {
            save_records,
            map_debug: self.map_debug,
            venue_map_enabled: self.venue_map_enabled,
            radar_mode: self.radar_mode,
            ..Default::default()
        };
    }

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
        vickimod_sdk::state::write_json_atomic(path, records)
    }

    pub fn save_sidecar(&self, path: &Path) -> Result<(), String> {
        Self::write_records_atomic(&self.save_records, path)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        engine: &InteriorsEngine,
        plan: &FramePlan,
        player_pos: Vec3,
        player_vel: Vec3,
        on_mission: bool,
        hour: u8,
        epoch_seconds: i64,
        dt: f32,
        dirty_cash: i64,
        input: &UiInputSnapshot,
    ) -> (HudRenderModel, Vec<GameplayEffect>) {
        self.tick_with_ctx(
            engine,
            plan,
            player_pos,
            player_vel,
            on_mission,
            hour,
            epoch_seconds,
            dt,
            dirty_cash,
            input,
            &WorldQueryCtx::unclaimed(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick_with_ctx(
        &mut self,
        engine: &InteriorsEngine,
        plan: &FramePlan,
        player_pos: Vec3,
        player_vel: Vec3,
        on_mission: bool,
        hour: u8,
        epoch_seconds: i64,
        dt: f32,
        dirty_cash: i64,
        input: &UiInputSnapshot,
        ctx: &WorldQueryCtx<'_>,
    ) -> (HudRenderModel, Vec<GameplayEffect>) {
        let mut effects = Vec::new();
        let dt = dt.clamp(0.0, 0.25);

        if let Some(open) = input.inspector_open_override {
            self.inspector.open = open;
        } else if input.toggle_inspector && !input.f10_menu_open {
            self.inspector.open = !self.inspector.open;
        }
        if !on_mission && !plan.yielded_to_mission && input.press_x && self.carry_bag_items > 0 {
            self.carry_bag_items = 0;
            self.carry_bag_value = 0;
            effects.push(GameplayEffect::PostHudNotification(
                "Dropped contraband bag.".to_owned(),
            ));
        }

        // Resolve occupancy BEFORE ticking timers, even if there is no nearby door.
        let on_mission = on_mission || plan.yielded_to_mission;
        let occupied = if !on_mission && ctx.inside_interior_collision {
            engine.occupied_interior(player_pos)
        } else {
            None
        };
        let nearest = if let Some(pid) = occupied {
            engine
                .profile(pid)
                .map(|p| (pid, p.effective_entry_pos().distance(player_pos)))
        } else {
            self.find_nearest_interior(engine, player_pos)
        };
        if occupied != self.active_interior || on_mission {
            self.stealth.on_event(StealthEvent::PlayerExitedZone);
            self.active_interior = occupied;
            self.legal_open_visit_pid = None;
            self.safe_crack_progress = 0.0;
            self.seated_anchor = None;
            if let Some(pid) = occupied
                && let Some(p) = engine.profile(pid)
            {
                let rec = self.save_records.entry(pid).or_default();
                rec.refresh_timers(epoch_seconds);
                let access = (ctx.query_access)(pid, ctx.active_actor);
                let policy = evaluate_door_policy(p, hour, Some(rec), access, false);
                if matches!(policy, DoorPolicy::OpenSilent | DoorPolicy::OwnerUnlocked) {
                    self.legal_open_visit_pid = Some(pid);
                }
                if !rec.discovered && p.is_unlisted_mlo && !native_only(p) {
                    effects.push(GameplayEffect::PostHudNotification(format!(
                        "~y~{}~s~ discovered.",
                        p.display_name
                    )));
                }
                rec.discovered = true;
            }
            self.clear_passive_alert();
        }
        self.active_policy = None;
        // One visibility decision for trespass, forced entry and theft.
        let witness = occupied.and_then(|pid| {
            let p = engine.profile(pid)?;
            ctx.witnesses
                .iter()
                .copied()
                .filter(|w| {
                    w.sees_player
                        && w.npc_id != 0
                        && w.placement_id == pid
                        && w.pos.distance(player_pos) <= if w.armed() { 7.5 } else { 8.5 }
                        && p.rooms
                            .iter()
                            .any(|r| in_room(p, player_pos, r) && in_room(p, w.pos, r))
                })
                .max_by_key(|w| w.armed())
        });
        let trespass = occupied.and_then(|pid| {
            let p = engine.profile(pid)?;
            let rec = self.save_records.get(&pid)?;
            let access = (ctx.query_access)(pid, ctx.active_actor);
            let policy = evaluate_door_policy(p, hour, Some(rec), access, false);
            self.active_policy = Some(policy.clone());
            (self.legal_open_visit_pid != Some(pid)
                && matches!(policy, DoorPolicy::LockedBreachable { .. }))
            .then_some((p, policy))
        });
        let still_seen = witness.is_some_and(|w| match self.stealth.state {
            StealthState::CivilianGraceWarning { caller_id, .. }
            | StealthState::Interruptible911Call { caller_id, .. } => caller_id == w.npc_id,
            _ => true,
        });
        if trespass.is_none() || !still_seen {
            self.clear_passive_alert();
        }
        if on_mission {
            self.stealth.state = StealthState::Clear;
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
            effects.push(GameplayEffect::PostHudNotification(
                "Witness intimidated — 911 call aborted.".to_owned(),
            ));
        }

        if let Some((profile, policy)) = trespass {
            if is_balcony_bypass_active(profile, &policy, player_pos) {
                self.stealth.on_event(StealthEvent::UnlockedBalconyEntry);
            }
            let guard = witness.is_some_and(Witness::armed);
            if !guard {
                self.guard_exposure_sec = 0.0;
            }
            if matches!(
                self.stealth.state,
                StealthState::Clear | StealthState::UndetectedStealth
            ) {
                if guard {
                    self.guard_exposure_sec += dt;
                    if player_vel.length() > 3.5 || self.guard_exposure_sec >= 1.5 {
                        self.passive_alert = true;
                        self.stealth.on_event(StealthEvent::SpottedByArmedGuard);
                    }
                } else if let Some(w) = witness
                    && !self.civilian_warned_in_zone
                {
                    self.passive_alert = true;
                    self.civilian_warned_in_zone = true;
                    self.stealth
                        .on_event(StealthEvent::SpottedByCivilian { npc_id: w.npc_id });
                }
            }
        }

        if self.inspector.open && !input.f10_menu_open && !on_mission {
            self.handle_inspector_input(
                engine,
                nearest.map(|(pid, _)| pid),
                hour,
                input,
                &mut effects,
            );
        }
        let room_label = if self.inspector.open {
            let site = nearest.and_then(|(pid, distance)| {
                let nearby = !ctx.inside_interior_collision && distance <= 12.0;
                engine
                    .profile(pid)
                    .filter(|_| occupied == Some(pid) || nearby)
            });
            let controls =
                (self.inspector.selected_row == ROOM_ROW && !input.f10_menu_open).then_some(input);
            Some(
                self.inspector
                    .rooms
                    .update(site, player_pos, on_mission, controls, &mut effects),
            )
        } else {
            None
        };

        // Context prompts & interactions (when dev inspector is closed).
        let mut native_prompt: Option<String> = None;
        let mut prompt_uses_interact = false;
        let mut at_synthetic_elevator_multi = false;
        let mut at_locked_door = false;
        let mut at_safe = false;

        if !self.inspector.open && !on_mission {
            if let Some((_, seat_pos)) = self.seated_anchor {
                if (player_pos - seat_pos).length_sq() > 2.25 {
                    self.seated_anchor = None;
                } else {
                    native_prompt = Some("~INPUT_LOOT~ Stand Up".to_owned());
                    prompt_uses_interact = true;
                    if input.press_e {
                        self.seated_anchor = None;
                    }
                }
            }

            if native_prompt.is_none()
                && let Some((pid, dist)) = nearest
                && let Some(profile) = engine.profile(pid)
                && !native_only(profile)
                && (!ctx.inside_interior_collision || occupied == Some(pid))
            {
                let rec_snapshot = self.save_records.get(&pid).cloned().unwrap_or_default();
                let access = (ctx.query_access)(pid, ctx.active_actor);
                let policy =
                    evaluate_door_policy(profile, hour, Some(&rec_snapshot), access, on_mission);
                let door_forced = (rec_snapshot.forced_doors_mask & 1) != 0;
                let balcony_unlocked =
                    occupied == Some(pid) && is_balcony_bypass_active(profile, &policy, player_pos);
                let door_open = door_forced
                    || balcony_unlocked
                    || self.legal_open_visit_pid == Some(pid)
                    || matches!(policy, DoorPolicy::OpenSilent | DoorPolicy::OwnerUnlocked);

                // 1. Fence / Pawn shop cash-out has top priority when carrying loot inside an open fence.
                if !vickimod_sdk::save_events::synchronized()
                    && self.carry_bag_value > 0
                    && occupied == Some(pid)
                    && profile.is_fence_or_pawn
                    && door_open
                    && dist <= FENCE_RADIUS_M
                {
                    native_prompt = Some(format!(
                        "~INPUT_LOOT~ Fence Stolen Goods (~g~+${}~s~)  ~INPUT_SWITCH_SHOULDER~ Drop Bag",
                        self.carry_bag_value
                    ));
                    prompt_uses_interact = true;
                    if input.press_e {
                        let payout = self.carry_bag_value;
                        self.carry_bag_value = 0;
                        self.carry_bag_items = 0;
                        effects.push(GameplayEffect::CreditDirtyCash(payout));
                        effects.push(GameplayEffect::PersistSaves);
                        effects.push(GameplayEffect::PostHudNotification(format!(
                            "Fenced stolen goods for ~g~+${payout}~s~ Dirty Cash."
                        )));
                    }
                }
                // 2. Native inline elevator floor cycling & ride.
                else if occupied == Some(pid)
                    && dist <= ELEVATOR_RADIUS_M
                    && let ElevatorResolution::SyntheticFloorPicker(stops) =
                        engine.resolve_elevator_mode(profile)
                    && !stops.is_empty()
                {
                    let mut idx = *self.elevator_floor_idx.get(&pid).unwrap_or(&0) % stops.len();
                    if input.cycle_floor && stops.len() > 1 {
                        idx = (idx + 1) % stops.len();
                        self.elevator_floor_idx.insert(pid, idx);
                    }
                    at_synthetic_elevator_multi = stops.len() > 1;
                    prompt_uses_interact = true;
                    native_prompt = Some(if stops.len() > 1 {
                        format!(
                            "~INPUT_LOOT~ Elevator: {}  ~INPUT_REVEAL_HUD~ Floor ({}/{})",
                            stops[idx].floor_label,
                            idx + 1,
                            stops.len()
                        )
                    } else {
                        format!("~INPUT_LOOT~ Elevator: {}", stops[idx].floor_label)
                    });
                    if input.press_e {
                        let chosen = &stops[idx];
                        effects.push(GameplayEffect::TeleportPlayer(chosen.arrival_pos));
                        effects.push(GameplayEffect::PostHudNotification(format!(
                            "Elevator: {}",
                            chosen.floor_label
                        )));
                    }
                }
                // 3. Locked door lockpick (Hold) or loud breach.
                else if !door_open
                    && dist <= ENTRY_INTERACT_RADIUS_M
                    && let DoorPolicy::LockedBreachable {
                        difficulty_tier,
                        balcony_bypass_open,
                    } = policy
                {
                    if self.lockpick_target != Some(pid) {
                        self.lockpick_progress = 0.0;
                        self.lockpick_target = Some(pid);
                    }
                    at_locked_door = true;
                    let bypass_hint = if balcony_bypass_open {
                        "  (Balcony Open)"
                    } else {
                        ""
                    };
                    if input.press_g {
                        self.lockpick_progress = 0.0;
                        let rec = self.save_records.entry(pid).or_default();
                        rec.forced_doors_mask |= 1;
                        self.passive_alert = false;
                        self.stealth.on_event(StealthEvent::LoudForceEntry {
                            has_commercial_alarm: profile.has_commercial_alarm,
                        });
                        if !profile.has_commercial_alarm
                            && let Some(w) = witness
                        {
                            self.witnessed_crime(w);
                        }
                        if !ctx.inside_interior_collision {
                            effects.push(GameplayEffect::SetPlayerPose(
                                interior_step_in_pos(profile),
                                0.0,
                            ));
                        }
                        effects.push(GameplayEffect::PostHudNotification(
                            "Door kicked open — loud breach!".to_owned(),
                        ));
                        effects.push(GameplayEffect::PersistSaves);
                    } else if input.hold_f {
                        let needed = 1.2 + 0.6 * f32::from(difficulty_tier);
                        self.lockpick_progress = (self.lockpick_progress + dt / needed).min(1.0);
                        let q_pct = ((self.lockpick_progress * 100.0).round() as u8 / 5) * 5;
                        native_prompt = Some(format!(
                            "Hold ~INPUT_VEH_EXIT~ Picking Lock ({q_pct}%)  ~INPUT_DETONATE~ Kick Door"
                        ));
                        if self.lockpick_progress >= 1.0 {
                            self.lockpick_progress = 0.0;
                            let rec = self.save_records.entry(pid).or_default();
                            rec.forced_doors_mask |= 1;
                            self.stealth.on_event(StealthEvent::QuietLockpickEntry);
                            if profile.has_commercial_alarm && difficulty_tier >= 2 {
                                self.passive_alert = false;
                                self.stealth.on_event(StealthEvent::CommercialAlarmTripped);
                            }
                            effects.push(GameplayEffect::PostHudNotification(
                                "Lock picked — door unlocked.".to_owned(),
                            ));
                            effects.push(GameplayEffect::PersistSaves);
                        }
                    } else {
                        self.lockpick_progress = 0.0;
                        native_prompt = Some(format!(
                            "Hold ~INPUT_VEH_EXIT~ Lockpick (Tier {difficulty_tier})  ~INPUT_DETONATE~ Kick Door{bypass_hint}"
                        ));
                    }
                }
                // 4. Looting, Safe cracking, Diegetic Furniture, and Threshold Step-In when open.
                else if door_open && occupied == Some(pid) {
                    let avail = active_loot_spawns(profile, Some(&rec_snapshot));
                    if let Some((best_loot, _)) = avail
                        .into_iter()
                        // All other loot currently pays synthetic cash or fills
                        // the old mod bag. Leave it untouched until game payouts work.
                        .filter(|l| {
                            !vickimod_sdk::save_events::synchronized()
                                || l.kind == LootKind::MedicalSnack
                        })
                        .map(|l| (l, (l.pos - player_pos).length_sq()))
                        .filter(|(_, d2)| *d2 <= LOOT_RADIUS_M * LOOT_RADIUS_M)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                    {
                        let is_contraband = matches!(
                            best_loot.kind,
                            LootKind::Jewelry | LootKind::DrugBrick | LootKind::Safe
                        );
                        if is_contraband && self.carry_bag_items >= MAX_CARRY_BAG_SLOTS {
                            native_prompt = Some(format!(
                                "Bag Full ({MAX_CARRY_BAG_SLOTS}/{MAX_CARRY_BAG_SLOTS}) — ~INPUT_SWITCH_SHOULDER~ Drop Bag"
                            ));
                        } else if best_loot.kind == LootKind::Safe {
                            at_safe = true;
                            if input.hold_f {
                                self.safe_crack_progress =
                                    (self.safe_crack_progress + dt / 3.5).min(1.0);
                                let q_pct =
                                    ((self.safe_crack_progress * 100.0).round() as u8 / 5) * 5;
                                native_prompt =
                                    Some(format!("Hold ~INPUT_VEH_EXIT~ Cracking Safe ({q_pct}%)"));
                                if self.safe_crack_progress >= 1.0 {
                                    self.safe_crack_progress = 0.0;
                                    self.collect_loot(
                                        pid,
                                        best_loot.slot_index,
                                        best_loot.kind,
                                        best_loot.base_value,
                                        true,
                                        witness,
                                        epoch_seconds,
                                        profile,
                                        player_vel,
                                        &mut effects,
                                    );
                                    effects.push(GameplayEffect::PersistSaves);
                                }
                            } else {
                                self.safe_crack_progress = 0.0;
                                native_prompt = Some(format!(
                                    "Hold ~INPUT_VEH_EXIT~ Crack Safe (${})",
                                    best_loot.base_value
                                ));
                            }
                        } else {
                            prompt_uses_interact = true;
                            let label = match best_loot.kind {
                                LootKind::LooseCash => {
                                    format!("~INPUT_LOOT~ Pocket Cash (+${})", best_loot.base_value)
                                }
                                LootKind::MedicalSnack => {
                                    "~INPUT_LOOT~ Use Meds / Snack (Heal)".to_owned()
                                }
                                LootKind::Ammo => "~INPUT_LOOT~ Grab Ammo & Supplies".to_owned(),
                                _ => format!(
                                    "~INPUT_LOOT~ Bag {:?} (${})",
                                    best_loot.kind, best_loot.base_value
                                ),
                            };
                            native_prompt = Some(label);
                            if input.press_e {
                                self.collect_loot(
                                    pid,
                                    best_loot.slot_index,
                                    best_loot.kind,
                                    best_loot.base_value,
                                    false,
                                    witness,
                                    epoch_seconds,
                                    profile,
                                    player_vel,
                                    &mut effects,
                                );
                                effects.push(GameplayEffect::PersistSaves);
                            }
                        }
                    } else if let Some((anchor, _)) = profile
                        .prop_anchors
                        .iter()
                        .map(|a| (a, (a.pos - player_pos).length_sq()))
                        .filter(|(_, d2)| *d2 <= PROP_INTERACT_RADIUS_M * PROP_INTERACT_RADIUS_M)
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                    {
                        prompt_uses_interact = true;
                        native_prompt = Some(
                            match anchor.kind {
                                PropInteractionKind::Sit => "~INPUT_LOOT~ Sit Down",
                                PropInteractionKind::SleepBed => {
                                    "~INPUT_LOOT~ Rest in Bed (+6h & Heal)"
                                }
                                PropInteractionKind::WardrobeMirror => {
                                    "~INPUT_LOOT~ Use Mirror / Wardrobe"
                                }
                                PropInteractionKind::RadioToggle => {
                                    "~INPUT_LOOT~ Toggle Interior Radio"
                                }
                            }
                            .to_owned(),
                        );
                        if input.press_e {
                            match anchor.kind {
                                PropInteractionKind::Sit => {
                                    effects.push(GameplayEffect::SetPlayerPose(
                                        anchor.pos,
                                        anchor.heading_deg,
                                    ));
                                    self.seated_anchor = Some((pid, anchor.pos));
                                }
                                PropInteractionKind::SleepBed => {
                                    let next_hour = (i32::from(hour) + 6) % 24;
                                    let future_epoch = epoch_seconds + 6 * 3_600;
                                    for rec in self.save_records.values_mut() {
                                        rec.refresh_timers(future_epoch);
                                    }
                                    effects.push(GameplayEffect::SetTimeOfDay(next_hour, 0, 0));
                                    effects.push(GameplayEffect::HealPlayer);
                                    effects.push(GameplayEffect::PersistSaves);
                                    effects.push(GameplayEffect::PostHudNotification(
                                        "Rested 6 hours — health restored.".to_owned(),
                                    ));
                                }
                                PropInteractionKind::WardrobeMirror => {
                                    effects.push(GameplayEffect::SetPlayerPose(
                                        player_pos,
                                        anchor.heading_deg,
                                    ));
                                    if matches!(self.stealth.state, StealthState::UndetectedStealth)
                                    {
                                        self.stealth.state = StealthState::Clear;
                                    }
                                    effects.push(GameplayEffect::PostHudNotification(
                                        "Freshened up at mirror.".to_owned(),
                                    ));
                                }
                                PropInteractionKind::RadioToggle => {
                                    const STATIONS: [&str; 5] = [
                                        "Off",
                                        "WAVE 103.5",
                                        "Flash FM Leonida",
                                        "Calle Ocho",
                                        "Vice Nights FM",
                                    ];
                                    let slot = self.radio_states.entry(pid).or_insert(0);
                                    *slot = (*slot + 1) % (STATIONS.len() as u8);
                                    effects.push(GameplayEffect::PostHudNotification(format!(
                                        "Interior Radio: {}",
                                        STATIONS[*slot as usize]
                                    )));
                                }
                            }
                        }
                    }
                } else if door_open
                    && !profile.native_business()
                    && !ctx.inside_interior_collision
                    && dist <= ENTRY_INTERACT_RADIUS_M
                {
                    prompt_uses_interact = true;
                    native_prompt = Some(format!("~INPUT_LOOT~ Enter {}", profile.display_name));
                    if input.press_e {
                        effects.push(GameplayEffect::SetPlayerPose(
                            interior_step_in_pos(profile),
                            0.0,
                        ));
                    }
                }
            }
        }
        if !at_locked_door {
            self.lockpick_target = None;
            self.lockpick_progress = 0.0;
        }
        if !at_safe {
            self.safe_crack_progress = 0.0;
        }

        // Priority override for interruptible 911 witness call + transition-only stealth notifications.
        if let StealthState::Interruptible911Call { remaining_sec, .. } = self.stealth.state
            && !self.inspector.open
            && !on_mission
        {
            let secs = remaining_sec.ceil().max(1.0) as u32;
            native_prompt = Some(format!(
                "~r~911 Call ({secs}s)~s~  ~INPUT_SHOVE~ Intimidate Witness"
            ));
        }

        let stealth_tag = match self.stealth.state {
            StealthState::Clear => 0,
            StealthState::UndetectedStealth => 1, // Intentionally silent!
            StealthState::CivilianGraceWarning { .. } => 2,
            StealthState::Interruptible911Call { .. } => 3,
            StealthState::ArmedGuardCombat => 4,
            StealthState::CommercialAlarmCountdown { .. } => 5,
            StealthState::PoliceDispatched => 6,
        };
        if stealth_tag != self.prev_stealth_tag {
            self.prev_stealth_tag = stealth_tag;
            match self.stealth.state {
                StealthState::CivilianGraceWarning { remaining_sec, .. } => {
                    effects.push(GameplayEffect::PostHudNotification(format!(
                        "~y~Trespassing~s~ — leave within {:.0}s.",
                        remaining_sec.ceil()
                    )));
                }
                StealthState::Interruptible911Call { .. } => {
                    effects.push(GameplayEffect::PostHudNotification(
                        "~r~Witness calling 911!~s~ Intimidate them before dispatch.".to_owned(),
                    ));
                }
                StealthState::ArmedGuardCombat => {
                    effects.push(GameplayEffect::PostHudNotification(
                        "~r~Armed guard alerted!~s~".to_owned(),
                    ));
                }
                StealthState::CommercialAlarmCountdown { remaining_sec } => {
                    effects.push(GameplayEffect::PostHudNotification(format!(
                        "~r~Silent alarm tripped!~s~ Police in {:.0}s.",
                        remaining_sec.ceil()
                    )));
                }
                StealthState::PoliceDispatched => {
                    effects.push(GameplayEffect::PostHudNotification(
                        "~r~Police dispatched!~s~".to_owned(),
                    ));
                }
                StealthState::Clear | StealthState::UndetectedStealth => {}
            }
        }

        // Build in-game 3D door indicators (<= 12m, outdoors, off-mission).
        let door_indicators = self.build_door_indicators(engine, player_pos, hour, on_mission, ctx);

        // Build context-scoped PAD::* watched actions (empty in idle freeroam!).
        let mut watched_actions = Vec::new();
        if !on_mission && self.carry_bag_items > 0 {
            let prompt_has_drop = native_prompt
                .as_deref()
                .is_some_and(|p| p.contains("INPUT_SWITCH_SHOULDER"));
            watched_actions.push(WatchedActionV1 {
                action_hash: ACTION_DROP_BAG,
                suppress_vanilla: self.active_interior.is_some() || prompt_has_drop,
                ..Default::default()
            });
        }
        if matches!(
            self.stealth.state,
            StealthState::Interruptible911Call { .. }
        ) {
            watched_actions.push(WatchedActionV1 {
                action_hash: ACTION_INTIMIDATE,
                suppress_vanilla: true,
                ..Default::default()
            });
            watched_actions.push(WatchedActionV1 {
                action_hash: ACTION_SUPPRESS_RELOAD,
                suppress_vanilla: true,
                ..Default::default()
            });
        }
        if !on_mission
            && !self.inspector.open
            && (prompt_uses_interact || at_locked_door || at_safe)
        {
            watched_actions.push(WatchedActionV1 {
                action_hash: ACTION_INTERACT,
                suppress_vanilla: prompt_uses_interact,
                ..Default::default()
            });
            if at_synthetic_elevator_multi {
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_CYCLE_FLOOR,
                    suppress_vanilla: true,
                    ..Default::default()
                });
            }
            if at_locked_door {
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_HOLD_BREACH,
                    suppress_vanilla: true,
                    ..Default::default()
                });
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_SUPPRESS_VEH_ENTER,
                    suppress_vanilla: true,
                    ..Default::default()
                });
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_LOUD_KICK,
                    suppress_vanilla: true,
                    ..Default::default()
                });
            } else if at_safe {
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_HOLD_BREACH,
                    suppress_vanilla: true,
                    ..Default::default()
                });
                watched_actions.push(WatchedActionV1 {
                    action_hash: ACTION_SUPPRESS_VEH_ENTER,
                    suppress_vanilla: true,
                    ..Default::default()
                });
            }
        }

        if self.inspector.open && !input.f10_menu_open && !on_mission {
            for &action_hash in INSPECTOR_SUPPRESS_ACTIONS {
                watched_actions.push(WatchedActionV1 {
                    action_hash,
                    suppress_vanilla: true,
                    ..Default::default()
                });
            }
        }

        let radar_active = self.radar_mode.is_active(input.perf_monitor);
        let discovery_radar_lines = if radar_active && !input.f10_menu_open {
            self.build_discovery_radar_lines(engine, player_pos)
        } else {
            Vec::new()
        };

        // Dev-only Win32 overlay visibility: strictly [F11] Inspector or [F9] Radar, hidden during VIcki F10 menu.
        let visible =
            !input.f10_menu_open && (self.inspector.open || !discovery_radar_lines.is_empty());

        let nearest_summary = if visible
            && let Some((pid, dist)) = nearest
            && let Some(p) = engine.profile(pid)
        {
            format!("{} (#{} | {:.0}m)", p.display_name, pid, dist)
        } else {
            String::new()
        };

        let inspector_lines = if self.inspector.open {
            let mut lines = self.build_inspector_lines(
                engine,
                player_pos,
                nearest.map(|(pid, _)| pid),
                ctx.active_actor,
            );
            if let Some(label) = room_label {
                lines.push((label, self.inspector.selected_row == ROOM_ROW));
            }
            if self.map_debug {
                let state = if self.venue_map_enabled { "On" } else { "Off" };
                lines.push((
                    format!("Venue Map: < {state} >"),
                    self.inspector.selected_row == MAP_ROW,
                ));
            }
            lines
        } else {
            Vec::new()
        };

        let hud = HudRenderModel {
            visible,
            native_prompt,
            watched_actions,
            door_indicators,
            carry_bag_items: self.carry_bag_items,
            carry_bag_value: self.carry_bag_value,
            dirty_cash,
            game_hour: hour,
            inspector_open: self.inspector.open,
            inspector_lines,
            discovery_radar_lines,
            nearest_summary,
        };
        (hud, effects)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_loot(
        &mut self,
        pid: u32,
        slot_index: u8,
        kind: LootKind,
        base_value: u32,
        is_safe: bool,
        witness: Option<Witness>,
        epoch_seconds: i64,
        profile: &InteriorProfile,
        player_vel: Vec3,
        effects: &mut Vec<GameplayEffect>,
    ) {
        let rec = self.save_records.entry(pid).or_default();
        rec.looted_mask |= 1u64 << (slot_index.min(63));
        if is_safe {
            rec.cracked_safes_mask |= 1u32 << (slot_index.min(31));
        }
        rec.record_burglary_hit(epoch_seconds, 3, 2);
        let heat = rec.security_heat_tier;

        match kind {
            LootKind::LooseCash => {
                effects.push(GameplayEffect::CreditDirtyCash(i64::from(base_value)));
                effects.push(GameplayEffect::PostHudNotification(format!(
                    "Pocketed ~g~+${base_value}~s~ cash."
                )));
            }
            LootKind::MedicalSnack => {
                effects.push(GameplayEffect::HealPlayer);
                effects.push(GameplayEffect::PostHudNotification(
                    "Used meds/snack — health restored.".to_owned(),
                ));
            }
            LootKind::Ammo => {
                effects.push(GameplayEffect::CreditDirtyCash(i64::from(base_value / 2)));
                effects.push(GameplayEffect::PostHudNotification(
                    "Collected ammo & supplies.".to_owned(),
                ));
            }
            LootKind::Jewelry | LootKind::DrugBrick | LootKind::Safe => {
                self.carry_bag_items += 1;
                self.carry_bag_value += i64::from(base_value);
                effects.push(GameplayEffect::PostHudNotification(format!(
                    "Bagged +${base_value} (Bag: ${}).",
                    self.carry_bag_value
                )));
            }
        }

        if is_safe && heat >= 2 && profile.has_commercial_alarm {
            self.passive_alert = false;
            self.stealth.on_event(StealthEvent::CommercialAlarmTripped);
        } else if let Some(w) = witness
            && (player_vel.length() > 4.5
                || profile.category == VenueCategory::PublicCommercial
                || profile.category == VenueCategory::HighSecurityBank)
        {
            self.witnessed_crime(w);
        }
    }

    fn witnessed_crime(&mut self, w: Witness) {
        self.passive_alert = false;
        if w.armed() {
            self.stealth.on_event(StealthEvent::SpottedByArmedGuard);
        } else {
            self.stealth
                .on_event(StealthEvent::WitnessedCrime { npc_id: w.npc_id });
        }
    }

    fn clear_passive_alert(&mut self) {
        self.guard_exposure_sec = 0.0;
        self.civilian_warned_in_zone = false;
        // Deliberate breaches and witnessed theft can still bring the police.
        if self.passive_alert {
            self.stealth.state = StealthState::Clear;
            self.passive_alert = false;
        }
    }

    fn find_nearest_interior(&self, engine: &InteriorsEngine, pos: Vec3) -> Option<(u32, f32)> {
        engine
            .nearby_candidates(pos, 180.0)
            .into_iter()
            .filter_map(|pid| {
                Some((
                    pid,
                    engine.profile(pid)?.effective_entry_pos().distance(pos),
                ))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn filtered_interiors<'a>(&self, engine: &'a InteriorsEngine) -> Vec<&'a InteriorProfile> {
        let filter = BrowserFilter::ALL[self.inspector.filter_idx % BrowserFilter::ALL.len()];
        engine
            .catalog()
            .interiors
            .iter()
            .filter(|p| {
                let discovered = self
                    .save_records
                    .get(&p.placement_id)
                    .is_some_and(|r| r.discovered);
                filter.matches(p, discovered)
            })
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
        let row_count = ROOM_ROW + 1 + usize::from(self.map_debug);
        if input.nav_up {
            self.inspector.selected_row = self.inspector.selected_row.saturating_sub(1);
        }
        if input.nav_down && self.inspector.selected_row + 1 < row_count {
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
                        effects.push(GameplayEffect::PostHudNotification(format!(
                            "Teleported -> {}",
                            target.display_name
                        )));
                    }
                }
            }
            2 => {
                if input.nav_confirm
                    && let Some(pid) = nearest_pid
                    && let Some(p) = engine.profile(pid)
                {
                    effects.push(GameplayEffect::TeleportPlayer(p.effective_entry_pos()));
                    effects.push(GameplayEffect::PostHudNotification(format!(
                        "Snapped -> {}",
                        p.display_name
                    )));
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
                    self.stealth.state = StealthState::Clear;
                    self.clear_passive_alert();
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
            6 if input.nav_left || input.nav_right || input.nav_confirm => {
                let cur = RadarMode::ALL
                    .iter()
                    .position(|&m| m == self.radar_mode)
                    .unwrap_or(0);
                let next = if input.nav_left {
                    (cur + RadarMode::ALL.len() - 1) % RadarMode::ALL.len()
                } else {
                    (cur + 1) % RadarMode::ALL.len()
                };
                self.radar_mode = RadarMode::ALL[next];
            }
            MAP_ROW
                if self.map_debug && (input.nav_left || input.nav_right || input.nav_confirm) =>
            {
                self.venue_map_enabled = !self.venue_map_enabled;
            }
            _ => {}
        }
    }

    fn build_inspector_lines(
        &self,
        engine: &InteriorsEngine,
        player_pos: Vec3,
        nearest_pid: Option<u32>,
        active_actor: OwnerId,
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
        let radar_label = self.radar_mode.label();
        let actor_label = match active_actor {
            OwnerId::Jason => "Jason",
            OwnerId::Associate3 => "Associate 3",
            OwnerId::Associate4 => "Associate 4",
            OwnerId::Lucia => "Lucia",
        };

        vec![
            (
                format!("Category: < {} >", filter.label()),
                self.inspector.selected_row == 0,
            ),
            (browser_line, self.inspector.selected_row == 1),
            (
                "Snap to Nearest Entrance [Enter]".to_owned(),
                self.inspector.selected_row == 2,
            ),
            (
                format!("Time: < {} > [Enter]", preset.label()),
                self.inspector.selected_row == 3,
            ),
            (
                "Clear Wanted Level [Enter]".to_owned(),
                self.inspector.selected_row == 4,
            ),
            (es_line, self.inspector.selected_row == 5),
            (
                format!("Debug Radar [F9]: < {radar_label} >"),
                self.inspector.selected_row == 6,
            ),
            (
                format!("Active Protagonist: {actor_label} (automatic)"),
                self.inspector.selected_row == 7,
            ),
        ]
    }

    fn build_discovery_radar_lines(
        &self,
        engine: &InteriorsEngine,
        player_pos: Vec3,
    ) -> Vec<String> {
        let mut hits: Vec<(f32, &str, Vec3)> = self
            .save_records
            .iter()
            .filter(|(_, rec)| rec.discovered)
            .filter_map(|(&pid, _)| {
                let p = engine.profile(pid)?;
                let ep = p.effective_entry_pos();
                let d2 = ep.dist_sq_2d(player_pos);
                (d2 <= 600.0 * 600.0).then_some((d2.sqrt(), p.display_name.as_str(), ep))
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        if hits.is_empty() {
            return vec!["No discovered interiors within 600m".to_owned()];
        }
        hits.into_iter()
            .take(4)
            .map(|(dist, name, ep)| {
                let b = compass_bearing(player_pos, ep);
                format!("{name} — {dist:.0}m {b}")
            })
            .collect()
    }

    fn build_door_indicators(
        &self,
        engine: &InteriorsEngine,
        player_pos: Vec3,
        hour: u8,
        on_mission: bool,
        ctx: &WorldQueryCtx<'_>,
    ) -> Vec<DoorIndicatorV1> {
        if on_mission || ctx.inside_interior_collision {
            return Vec::new();
        }
        let mut out: Vec<(f32, DoorIndicatorV1)> = Vec::new();
        for pid in engine.nearby_candidates(player_pos, DOOR_INDICATOR_RADIUS_M + 4.0) {
            let Some(p) = engine.profile(pid) else {
                continue;
            };
            let ep = p.effective_entry_pos();
            if native_only(p) || p.native_business() || (ep.z - player_pos.z).abs() > 3.0 {
                continue;
            }
            let d = ep.dist_sq_2d(player_pos).sqrt();
            if d > DOOR_INDICATOR_RADIUS_M {
                continue;
            }
            let rec = self.save_records.get(&pid);
            let access = (ctx.query_access)(pid, ctx.active_actor);
            let policy = evaluate_door_policy(p, hour, rec, access, on_mission);
            let forced = rec.is_some_and(|r| (r.forced_doors_mask & 1) != 0);
            let state = if forced
                || self.legal_open_visit_pid == Some(pid)
                || matches!(policy, DoorPolicy::OpenSilent | DoorPolicy::OwnerUnlocked)
            {
                0u8
            } else if matches!(policy, DoorPolicy::LockedBreachable { .. }) {
                1u8
            } else {
                continue;
            };
            let max_alpha = if state == 0 { 185.0f32 } else { 155.0f32 };
            let t =
                ((DOOR_INDICATOR_RADIUS_M - d) / (DOOR_INDICATOR_RADIUS_M - 5.0)).clamp(0.0, 1.0);
            let alpha = (35.0 + (max_alpha - 35.0) * t).round() as u8;
            out.push((
                d,
                DoorIndicatorV1 {
                    pos: ep,
                    state,
                    alpha,
                    _pad: [0; 2],
                },
            ));
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter()
            .take(MAX_DOOR_INDICATORS)
            .map(|(_, ind)| ind)
            .collect()
    }
}

fn is_balcony_bypass_active(
    profile: &InteriorProfile,
    policy: &DoorPolicy,
    player_pos: Vec3,
) -> bool {
    matches!(
        policy,
        DoorPolicy::LockedBreachable {
            balcony_bypass_open: true,
            ..
        }
    ) && ((profile.world_aabb.max.z - profile.world_aabb.min.z >= 4.5
        && player_pos.z >= profile.world_aabb.min.z + 4.0)
        || player_pos.z >= profile.effective_entry_pos().z + 3.5)
}

fn compass_bearing(from: Vec3, to: Vec3) -> &'static str {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    if dx.abs() < 1.0 && dy.abs() < 1.0 {
        return "HERE";
    }
    let deg = dx.atan2(dy).to_degrees().rem_euclid(360.0);
    match deg as u32 {
        338..=360 | 0..=22 => "N",
        23..=67 => "NE",
        68..=112 => "E",
        113..=157 => "SE",
        158..=202 => "S",
        203..=247 => "SW",
        248..=292 => "W",
        _ => "NW",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_keep_bags_separate_and_reload_clears_both() {
        let mut g = GameplayController::default();
        g.select_character(OwnerId::Jason);
        g.carry_bag_items = 2;
        g.carry_bag_value = 800;
        g.lockpick_progress = 0.8;
        g.select_character(OwnerId::Lucia);
        assert_eq!((g.carry_bag_items, g.carry_bag_value), (0, 0));
        assert_eq!(g.lockpick_progress, 0.0);
        g.carry_bag_value = 20;
        g.select_character(OwnerId::Jason);
        assert_eq!((g.carry_bag_items, g.carry_bag_value), (2, 800));
        g.reset_for_save(HashMap::new());
        g.select_character(OwnerId::Lucia);
        g.select_character(OwnerId::Jason);
        assert_eq!(g.carry_bag_value, 0);
        assert!(g.other_bags.values().all(|&bag| bag == (0, 0)));
    }

    use vickimod_sdk::catalog::{ElevatorFloorStop, ElevatorPriority, InteriorCatalog, LootSpawn};
    use vickimod_sdk::math::{Aabb3, PlacementTransform};

    const JANITOR: Witness = Witness {
        npc_id: 77,
        placement_id: 1,
        pos: Vec3 {
            x: 100.0,
            y: 100.0,
            z: 5.0,
        },
        role: NpcRole::Janitor,
        sees_player: true,
    };

    fn indoors() -> WorldQueryCtx<'static> {
        WorldQueryCtx {
            inside_interior_collision: true,
            ..WorldQueryCtx::unclaimed()
        }
    }

    fn test_catalog() -> InteriorCatalog {
        let room = vickimod_sdk::catalog::RoomProfile {
            name_hash: 99,
            room_key_hash: 1,
            local_aabb: Aabb3 {
                min: Vec3::new(-5.0, -4.0, -1.0),
                max: Vec3::new(6.0, 4.0, 5.0),
            },
            restricted: false,
        };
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
            rooms: vec![room.clone()],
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
            npc_schedules: vec![vickimod_sdk::catalog::NpcSchedule {
                role: NpcRole::Janitor,
                ped_model_hash: 0,
                start_hour: 0,
                end_hour: 6,
                spawn_pos: shop_pos,
                scenario_hash: 0,
            }],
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
            rooms: vec![room.clone()],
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

    mod occupancy;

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
        let (hud, _) = ctrl.tick_with_ctx(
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
            &WorldQueryCtx {
                witnesses: &[JANITOR],
                ..indoors()
            },
        );
        assert_eq!(hud.carry_bag_value, 3_500);
        assert_eq!(
            ctrl.stealth.state,
            StealthState::Interruptible911Call {
                caller_id: 77,
                remaining_sec: 5.0
            }
        );

        let _ = ctrl.tick_with_ctx(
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
            &indoors(),
        );
        assert_eq!(ctrl.stealth.state, StealthState::UndetectedStealth);

        // 3. Walk to Zenon's Pawn Shop (300, 100, 5) and press [E] to fence stolen goods.
        let pawn_pos = Vec3::new(300.0, 100.0, 5.0);
        let (_, eff) = ctrl.tick_with_ctx(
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
            &indoors(),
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
                toggle_inspector: true,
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
                toggle_inspector: true,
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
                toggle_inspector: true,
                ..Default::default()
            },
        );
        assert!(!closed_hud.visible);

        // Carrying loot keeps dev overlay hidden (native-only!) in freeroam.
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
        assert!(!bag_hud.visible);
        assert!(
            bag_hud
                .watched_actions
                .iter()
                .any(|w| w.action_hash == ACTION_DROP_BAG)
        );
    }

    #[test]
    fn loud_breach_balcony_bypass_and_empty_offhours_stealth() {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.clear();
        cat.interiors[0].has_balcony_or_roof_entry = true;
        cat.interiors[0].has_commercial_alarm = true;
        cat.interiors[0].npc_schedules.clear();
        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);

        // 1. Balcony/roof approach at elevated Z -> unlocks without lockpick + UndetectedStealth.
        let balcony_pos = Vec3::new(100.0, 100.0, 9.0);
        let (hud, _) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            balcony_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
            &indoors(),
        );
        assert!(hud.native_prompt.is_some());
        assert_eq!(ctrl.stealth.state, StealthState::UndetectedStealth);

        // 2. Empty off-hours room -> looting jewelry stays undetected (no psychic 911).
        let (_, _) = ctrl.tick_with_ctx(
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
            &indoors(),
        );
        assert_eq!(ctrl.stealth.state, StealthState::UndetectedStealth);

        // 3. Loud breach ([G]) on locked door with commercial alarm -> triggers alarm & steps inside.
        let mut ctrl2 = GameplayController::default();
        let (_, eff) = ctrl2.tick(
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
                press_g: true,
                ..Default::default()
            },
        );
        assert_eq!(ctrl2.save_records[&1].forced_doors_mask, 1);
        assert!(matches!(
            ctrl2.stealth.state,
            StealthState::CommercialAlarmCountdown { .. }
        ));
        assert!(
            eff.iter()
                .any(|e| matches!(e, GameplayEffect::SetPlayerPose(_, _)))
        );
    }

    #[test]
    fn immediate_cash_meds_vs_contraband_bag_drop_and_furniture_use() {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.clear();
        cat.interiors[0].open_hour = 0;
        cat.interiors[0].close_hour = 0;
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);
        cat.interiors[0].loot_spawns = vec![
            LootSpawn {
                slot_index: 0,
                kind: LootKind::LooseCash,
                prop_hash: 0,
                pos: shop_pos,
                base_value: 1_250,
            },
            LootSpawn {
                slot_index: 1,
                kind: LootKind::MedicalSnack,
                prop_hash: 0,
                pos: Vec3::new(102.0, 100.0, 5.0),
                base_value: 400,
            },
            LootSpawn {
                slot_index: 2,
                kind: LootKind::DrugBrick,
                prop_hash: 0,
                pos: Vec3::new(104.0, 100.0, 5.0),
                base_value: 7_000,
            },
        ];
        cat.interiors[0].world_aabb.max.x = 116.0;
        cat.interiors[0].rooms[0].local_aabb.max.x = 16.0;
        cat.interiors[0].prop_anchors = vec![
            vickimod_sdk::catalog::PropAnchor {
                kind: PropInteractionKind::Sit,
                prop_hash: 0,
                pos: Vec3::new(110.0, 100.0, 5.0),
                heading_deg: 90.0,
            },
            vickimod_sdk::catalog::PropAnchor {
                kind: PropInteractionKind::SleepBed,
                prop_hash: 0,
                pos: Vec3::new(114.0, 100.0, 5.0),
                heading_deg: 180.0,
            },
        ];

        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        ctrl.save_records.entry(1).or_default().forced_doors_mask |= 1;

        // LooseCash credits immediately with 0 carry bag slots used.
        let (_, cash_eff) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert!(cash_eff.contains(&GameplayEffect::CreditDirtyCash(1_250)));
        assert_eq!(ctrl.carry_bag_items, 0);

        // MedicalSnack heals immediately.
        let (_, med_eff) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            Vec3::new(102.0, 100.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            1_250,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert!(med_eff.contains(&GameplayEffect::HealPlayer));
        assert_eq!(ctrl.carry_bag_items, 0);

        // DrugBrick fills carry bag, [X] drops it.
        let _ = ctrl.tick_with_ctx(
            &engine,
            &plan,
            Vec3::new(104.0, 100.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            1_250,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert_eq!(ctrl.carry_bag_items, 1);
        let _ = ctrl.tick_with_ctx(
            &engine,
            &plan,
            Vec3::new(104.0, 100.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            1_250,
            &UiInputSnapshot {
                press_x: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert_eq!(ctrl.carry_bag_items, 0);

        // Sit Down -> Stand Up; SleepBed -> +6h & HealPlayer.
        let (_, sit_eff) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            Vec3::new(110.0, 100.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            1_250,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert!(sit_eff.contains(&GameplayEffect::SetPlayerPose(
            Vec3::new(110.0, 100.0, 5.0),
            90.0
        )));
        assert!(ctrl.seated_anchor.is_some());

        let (_, bed_eff) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            Vec3::new(114.0, 100.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            1_250,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert!(bed_eff.contains(&GameplayEffect::SetTimeOfDay(18, 0, 0)));
        assert!(bed_eff.contains(&GameplayEffect::HealPlayer));
    }

    #[test]
    fn inter_mod_ownership_access_and_discovery_radar_toggle() {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.clear();
        cat.interiors[0].loot_spawns.clear();
        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);

        let owned_ctx = WorldQueryCtx {
            active_actor: OwnerId::Jason,
            inside_interior_collision: false,
            query_access: &|_pid, _actor| AccessDisposition::OwnerFullAccess,
            witnesses: &[],
        };

        // Owned venue at 02:00 night grants OwnerUnlocked + threshold step-in prompt.
        let (hud, eff) = ctrl.tick_with_ctx(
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
                perf_monitor: PerfMonitorState::Simple,
                press_e: true,
                ..Default::default()
            },
            &owned_ctx,
        );
        assert!(hud.visible);
        assert!(!hud.discovery_radar_lines.is_empty());
        assert!(!hud.discovery_radar_lines[0].contains("Vice Jewelry"));
        let (inside, _) = ctrl.tick_with_ctx(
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
                perf_monitor: PerfMonitorState::Simple,
                ..Default::default()
            },
            &WorldQueryCtx {
                inside_interior_collision: true,
                ..owned_ctx
            },
        );
        assert!(inside.discovery_radar_lines[0].contains("Vice Jewelry"));
        assert!(
            eff.iter()
                .any(|e| matches!(e, GameplayEffect::SetPlayerPose(_, _)))
        );
    }

    #[test]
    fn unlisted_only_notifications_native_elevator_and_3d_door_indicators() {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.push(ElevatorFloorStop {
            floor_label: "Penthouse".to_owned(),
            target_placement_id: 1,
            arrival_pos: Vec3::new(100.0, 100.0, 80.0),
        });
        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();

        // 1. Far freeroam -> zero watched actions, zero door indicators.
        let (far_hud, _) = ctrl.tick(
            &engine,
            &plan,
            Vec3::new(9_000.0, 9_000.0, 5.0),
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
        );
        assert!(far_hud.watched_actions.is_empty());
        assert!(far_hud.door_indicators.is_empty());

        // 2. Listed pawn shop (#2, is_unlisted_mlo = false) -> NO entry notification, OpenUnlocked indicator.
        let pawn_pos = Vec3::new(300.0, 100.0, 5.0);
        let (pawn_hud, pawn_eff) = ctrl.tick(
            &engine,
            &plan,
            pawn_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
        );
        assert!(
            !pawn_eff
                .iter()
                .any(|e| matches!(e, GameplayEffect::PostHudNotification(_)))
        );
        assert_eq!(pawn_hud.door_indicators.len(), 1);
        assert_eq!(pawn_hud.door_indicators[0].state, 0);

        // 3. Unlisted shop (#1, is_unlisted_mlo = true) at night -> entry notification + Locked indicator + ~INPUT_*~ elevator cycling.
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);
        let (shop_hud, shop_eff) = ctrl.tick_with_ctx(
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
                cycle_floor: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert!(shop_eff.iter().any(
            |e| matches!(e, GameplayEffect::PostHudNotification(s) if s.contains("discovered"))
        ));
        assert!(shop_hud.door_indicators.is_empty());
        let (outside, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            2,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
        );
        assert_eq!(outside.door_indicators.len(), 1);
        assert_eq!(outside.door_indicators[0].state, 1);
        let prompt = shop_hud.native_prompt.as_deref().unwrap_or("");
        assert!(prompt.contains("~INPUT_LOOT~"));
        assert!(prompt.contains("~INPUT_REVEAL_HUD~"));
        assert!(prompt.contains("Penthouse"));
    }

    #[test]
    fn open_commercial_looting_does_not_lock_door_mid_visit() {
        let mut cat = test_catalog();
        cat.interiors[0].elevator_stops.clear();
        let engine = InteriorsEngine::new(cat);
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);

        // Enter during open hours (12:00) and loot jewelry -> security_heat_tier rises,
        // but legal_open_visit_pid keeps door_open == true so prompt doesn't flip to LockedBreachable.
        let (hud, _) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                press_e: true,
                ..Default::default()
            },
            &indoors(),
        );
        assert_eq!(ctrl.carry_bag_items, 1);
        assert!(ctrl.save_records[&1].security_heat_tier > 0);
        let (after_hud, _) = ctrl.tick_with_ctx(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot::default(),
            &indoors(),
        );
        assert!(
            !after_hud
                .native_prompt
                .as_deref()
                .unwrap_or("")
                .contains("Lockpick")
        );
        let _ = hud;
    }

    #[test]
    fn f9_three_state_monitor_sync_and_f10_menu_isolation() {
        let engine = InteriorsEngine::new(test_catalog());
        let plan = FramePlan::default();
        let mut ctrl = GameplayController::default();
        let shop_pos = Vec3::new(100.0, 100.0, 5.0);

        // Discover #1 so the radar has an entry to render when active.
        ctrl.save_records.insert(
            1,
            InteriorSaveRecord {
                discovered: true,
                ..Default::default()
            },
        );

        // 1. F9 Off -> radar hidden.
        let (off_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                perf_monitor: PerfMonitorState::Off,
                ..Default::default()
            },
        );
        assert!(off_hud.discovery_radar_lines.is_empty());

        // 2. F9 Simple & Full -> radar visible in SyncF9Monitor mode.
        let (simple_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                perf_monitor: PerfMonitorState::Simple,
                ..Default::default()
            },
        );
        assert!(!simple_hud.discovery_radar_lines.is_empty());

        let (full_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                perf_monitor: PerfMonitorState::Full,
                ..Default::default()
            },
        );
        assert!(!full_hud.discovery_radar_lines.is_empty());

        // 3. F9 cycles back to Off -> radar hides again.
        let (cycled_off_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                perf_monitor: PerfMonitorState::Off,
                ..Default::default()
            },
        );
        assert!(cycled_off_hud.discovery_radar_lines.is_empty());

        // 4. Open [F11] Inspector -> visible + suppresses conflicting RAGE 9 pad actions.
        let (insp_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                toggle_inspector: true,
                ..Default::default()
            },
        );
        assert!(insp_hud.visible);
        assert!(insp_hud.inspector_open);
        assert!(
            insp_hud
                .watched_actions
                .iter()
                .any(|w| w.action_hash == INSPECTOR_SUPPRESS_ACTIONS[0] && w.suppress_vanilla)
        );

        // 5. While VIcki F10 menu is open -> Mod 01 overlay hides and ignores nav/toggle.
        let (f10_hud, _) = ctrl.tick(
            &engine,
            &plan,
            shop_pos,
            Vec3::ZERO,
            false,
            12,
            1_000_000,
            0.05,
            0,
            &UiInputSnapshot {
                f10_menu_open: true,
                toggle_inspector: true,
                perf_monitor: PerfMonitorState::Full,
                nav_down: true,
                ..Default::default()
            },
        );
        assert!(!f10_hud.visible);
        assert!(f10_hud.discovery_radar_lines.is_empty());
        assert_eq!(ctrl.inspector.selected_row, 0);
        assert!(ctrl.inspector.open);
    }
}
