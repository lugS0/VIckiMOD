//! Stage 1 Mod 02 (`vickimod_properties.asi`) gameplay loop:
//! - Physical garage acquisition (`~INPUT_LOOT~` on-site or `[F11]` Dev Inspector)
//! - Drive-in multi-bay vehicle storage (`~INPUT_VEH_HORN~`) & on-foot bay recall (`~INPUT_LOOT~`)
//! - Physical vehicle streaming (`<= 110m` materialize / `>= 185m` despawn hysteresis)
//! - Persistent `StoryGateOverride` (`AutoCampaign` / `PostStoryEndgame` / `EarlyPreBuckMe`)
//! - `[F11]` Tab 2 Dev Inspector & `[F9]` Garage Radar

use std::collections::HashMap;

use vickimod_sdk::abi::{
    DoorIndicatorV1, MAX_DOOR_INDICATORS, PerfMonitorState, PlayerVehicleSnapshot, WatchedActionV1,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::{OwnerId, StoryGateOverride};

use crate::catalog::{PropertyCatalog, PropertyDef, PropertyKind};
use crate::fleet::{
    FleetManager, SavedVehicleSpec, TrackerState, known_vehicle_catalogue, vehicle_label_for_key,
};
use crate::market::{MarketError, PropertyMarket, PurchaseChannel};

pub const SIGN_INTERACT_RADIUS_M: f32 = 8.0;
pub const BAY_INTERACT_RADIUS_M: f32 = 4.5;
pub const MARKER_DRAW_RADIUS_M: f32 = 34.0;
pub const BAY_STREAM_IN_RADIUS_M: f32 = 110.0;
pub const BAY_STREAM_OUT_RADIUS_M: f32 = 185.0;
pub const BAY_CHECKOUT_RADIUS_M: f32 = 14.0;
pub const CONFIRM_WINDOW_SEC: f32 = 4.0;

/// RAGE 9 action hashes (`keymap_default.tsv`).
pub const ACTION_ONFOOT_INTERACT: u32 = 0x41AC_83D1; // INPUT_LOOT (default E / Pad Y)
pub const ACTION_VEH_STORE: u32 = 0x63A0_D258; // INPUT_VEH_HORN (default E / Pad L3)
pub const ACTION_SECONDARY: u32 = 0x7384_6677; // INPUT_DETONATE (default G / D-Pad Right)
pub const ACTION_CYCLE_BAY: u32 = 0xCF8A_4ECA; // INPUT_REVEAL_HUD (default Z / D-Pad Down)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PropertyFilter {
    #[default]
    All,
    GaragesAndEstates,
    OwnedOnly,
    HideoutsAndChopShops,
}

impl PropertyFilter {
    pub const ALL: [Self; 4] = [
        Self::All,
        Self::GaragesAndEstates,
        Self::OwnedOnly,
        Self::HideoutsAndChopShops,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::GaragesAndEstates => "Garages & Estates",
            Self::OwnedOnly => "Owned Only",
            Self::HideoutsAndChopShops => "Hideouts & Chop Shops",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GarageRadarMode {
    #[default]
    SyncF9Monitor,
    F9FullOnly,
    AlwaysOn,
    Off,
}

impl GarageRadarMode {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropUiInput {
    pub inspector_open: bool,
    pub is_active_tab: bool,
    pub perf_monitor: PerfMonitorState,
    pub f10_menu_open: bool,
    pub nav_up: bool,
    pub nav_down: bool,
    pub nav_left: bool,
    pub nav_right: bool,
    pub nav_confirm: bool,
    pub press_interact: bool,
    pub press_veh_store: bool,
    pub press_secondary: bool,
    pub press_cycle_bay: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropUiOutput {
    pub native_prompt: Option<String>,
    pub watched_actions: Vec<WatchedActionV1>,
    pub markers: Vec<DoorIndicatorV1>,
    pub inspector_status: String,
    pub inspector_rows: Vec<String>,
    pub selected_row: usize,
    pub radar_lines: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyEffect {
    ClaimPersonalInterior {
        placement_id: u32,
        owner: OwnerId,
    },
    ClaimSyndicateInterior {
        placement_id: u32,
        enterprise_hash: u32,
    },
    ReleaseInterior(u32),
    TeleportPlayer(Vec3),
    RequestVehicleSpawn {
        tag: u64,
        model_key: u64,
        pos: Vec3,
        heading_deg: f32,
    },
    DespawnVehicle(u32),
    SetStoryGateOverride(StoryGateOverride),
    CreditDevFunds {
        actor: OwnerId,
        dirty_delta: i64,
        buckme_delta: i64,
    },
    SpendWallet {
        actor: OwnerId,
        use_buckme: bool,
        amount: i64,
    },
    CreditResale {
        actor: OwnerId,
        use_buckme: bool,
        amount: i64,
    },
    PostHudNotification(String),
    PersistSidecar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BayRuntimeState {
    Unspawned { retry_cooldown_ms: u32 },
    Spawning { tag: u64 },
    Materialized { entity_id: u32, checked_out: bool },
}

impl Default for BayRuntimeState {
    fn default() -> Self {
        Self::Unspawned {
            retry_cooldown_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PropInspectorState {
    pub selected_row: usize,
    pub filter_idx: usize,
    pub browser_idx: usize,
    pub bay_cursor: usize,
    pub test_vehicle_idx: usize,
}

pub struct PropertyGameplay {
    pub inspector: PropInspectorState,
    pub radar_mode: GarageRadarMode,
    pub bay_runtime: HashMap<(u32, u8), BayRuntimeState>,
    pub selected_bay_by_prop: HashMap<u32, usize>,
    next_spawn_tag: u64,
    pending_test_spawns: Vec<u64>,
    confirm_action: Option<(u32, u8, f32)>,
    last_actor: Option<OwnerId>,
}

impl Default for PropertyGameplay {
    fn default() -> Self {
        Self {
            inspector: PropInspectorState::default(),
            radar_mode: GarageRadarMode::SyncF9Monitor,
            bay_runtime: HashMap::new(),
            selected_bay_by_prop: HashMap::new(),
            next_spawn_tag: 1,
            pending_test_spawns: Vec::new(),
            confirm_action: None,
            last_actor: None,
        }
    }
}

impl PropertyGameplay {
    pub(crate) fn pause_interactions(&mut self) {
        self.confirm_action = None;
        self.last_actor = None;
    }

    pub fn on_spawn_completed(&mut self, tag: u64, result: Result<u32, ()>) {
        if let Some(pos) = self.pending_test_spawns.iter().position(|&t| t == tag) {
            self.pending_test_spawns.remove(pos);
            return;
        }
        for state in self.bay_runtime.values_mut() {
            if matches!(*state, BayRuntimeState::Spawning { tag: t } if t == tag) {
                *state = match result {
                    Ok(entity_id) if entity_id != 0 => BayRuntimeState::Materialized {
                        entity_id,
                        checked_out: false,
                    },
                    _ => BayRuntimeState::Unspawned {
                        retry_cooldown_ms: 5_000,
                    },
                };
                break;
            }
        }
    }

    pub fn active_spawn_tags(&self) -> Vec<u64> {
        let mut tags: Vec<u64> = self
            .bay_runtime
            .values()
            .filter_map(|st| match *st {
                BayRuntimeState::Spawning { tag } => Some(tag),
                _ => None,
            })
            .collect();
        tags.extend(self.pending_test_spawns.iter().copied());
        tags
    }

    fn alloc_spawn_tag(&mut self) -> u64 {
        let tag = self.next_spawn_tag;
        self.next_spawn_tag = self.next_spawn_tag.saturating_add(1).max(1);
        tag
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        catalog: &PropertyCatalog,
        market: &mut PropertyMarket,
        fleet: &mut FleetManager,
        story_gate: &mut StoryGateOverride,
        actor: OwnerId,
        player_pos: Vec3,
        player_heading_deg: f32,
        player_veh: &PlayerVehicleSnapshot,
        dirty_cash: i64,
        clean_buckme: i64,
        on_mission: bool,
        epoch_sec: i64,
        dt: f32,
        input: &PropUiInput,
    ) -> (PropUiOutput, Vec<PropertyEffect>) {
        let mut effects = Vec::new();
        let dt = dt.clamp(0.0, 0.25);

        if self.last_actor.replace(actor) != Some(actor) {
            self.confirm_action = None;
        }
        if let Some((pid, kind, rem)) = self.confirm_action {
            let next_rem = rem - dt;
            if next_rem <= 0.0 {
                self.confirm_action = None;
            } else {
                self.confirm_action = Some((pid, kind, next_rem));
            }
        }

        // Cool down failed spawn retries.
        let dt_ms = (dt * 1000.0) as u32;
        for st in self.bay_runtime.values_mut() {
            if let BayRuntimeState::Unspawned { retry_cooldown_ms } = st {
                *retry_cooldown_ms = retry_cooldown_ms.saturating_sub(dt_ms);
            }
        }

        // Handle [F11] Tab 2 Dev Inspector input when active and F10 menu is closed.
        if input.inspector_open && input.is_active_tab && !input.f10_menu_open {
            self.handle_inspector_input(
                catalog,
                market,
                fleet,
                story_gate,
                actor,
                player_pos,
                player_heading_deg,
                player_veh,
                dirty_cash,
                clean_buckme,
                epoch_sec,
                &mut effects,
                input,
            );
        }

        // Track checked-out vehicles and stream owned garage bays in/out.
        self.tick_bay_streaming(
            catalog,
            market,
            fleet,
            player_pos,
            player_veh,
            on_mission,
            &mut effects,
        );

        // In-world markers, prompts, and PAD::* interactions.
        let (native_prompt, watched_actions, markers) = if on_mission {
            (None, Vec::new(), Vec::new())
        } else {
            self.tick_world_interactions(
                catalog,
                market,
                fleet,
                *story_gate,
                actor,
                player_pos,
                player_veh,
                dirty_cash,
                clean_buckme,
                epoch_sec,
                input,
                &mut effects,
            )
        };

        let (inspector_status, inspector_rows) = self.build_inspector_view(
            catalog,
            market,
            fleet,
            *story_gate,
            player_pos,
            dirty_cash,
            clean_buckme,
        );

        let radar_lines = if self.radar_mode.is_active(input.perf_monitor) && !input.f10_menu_open {
            self.build_garage_radar_lines(catalog, market, fleet, player_pos)
        } else {
            Vec::new()
        };

        (
            PropUiOutput {
                native_prompt,
                watched_actions,
                markers,
                inspector_status: format!("{actor:?} | {inspector_status}"),
                inspector_rows,
                selected_row: self.inspector.selected_row,
                radar_lines,
            },
            effects,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_bay_streaming(
        &mut self,
        catalog: &PropertyCatalog,
        market: &PropertyMarket,
        fleet: &FleetManager,
        player_pos: Vec3,
        player_veh: &PlayerVehicleSnapshot,
        on_mission: bool,
        effects: &mut Vec<PropertyEffect>,
    ) {
        for &pid in market.owned.keys() {
            let Some(prop) = catalog.find(pid) else {
                continue;
            };
            let dist = prop.pos.distance(player_pos);

            for bay in &prop.bays {
                let key = (pid, bay.bay_id);
                let Some(saved) = fleet.find_bay_vehicle(pid, bay.bay_id) else {
                    if let Some(BayRuntimeState::Materialized {
                        entity_id,
                        checked_out: false,
                    }) = self.bay_runtime.remove(&key)
                        && (!player_veh.in_vehicle || player_veh.entity_id != entity_id)
                    {
                        effects.push(PropertyEffect::DespawnVehicle(entity_id));
                    }
                    continue;
                };

                let entry = self.bay_runtime.entry(key).or_default();
                if let BayRuntimeState::Materialized {
                    entity_id,
                    checked_out,
                } = entry
                {
                    if player_veh.in_vehicle
                        && player_veh.entity_id == *entity_id
                        && bay.pos.distance(player_pos) > BAY_CHECKOUT_RADIUS_M
                    {
                        *checked_out = true;
                    }
                    if dist >= BAY_STREAM_OUT_RADIUS_M
                        && !*checked_out
                        && (!player_veh.in_vehicle || player_veh.entity_id != *entity_id)
                    {
                        let eid = *entity_id;
                        *entry = BayRuntimeState::Unspawned {
                            retry_cooldown_ms: 0,
                        };
                        effects.push(PropertyEffect::DespawnVehicle(eid));
                    }
                    continue;
                }

                if !on_mission
                    && dist <= BAY_STREAM_IN_RADIUS_M
                    && matches!(
                        self.bay_runtime.get(&key),
                        None | Some(BayRuntimeState::Unspawned {
                            retry_cooldown_ms: 0
                        })
                    )
                    && saved.model_key != 0
                {
                    let tag = self.alloc_spawn_tag();
                    self.bay_runtime
                        .insert(key, BayRuntimeState::Spawning { tag });
                    effects.push(PropertyEffect::RequestVehicleSpawn {
                        tag,
                        model_key: saved.model_key,
                        pos: bay.pos,
                        heading_deg: bay.heading_deg,
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_world_interactions(
        &mut self,
        catalog: &PropertyCatalog,
        market: &mut PropertyMarket,
        fleet: &mut FleetManager,
        story_gate: StoryGateOverride,
        actor: OwnerId,
        player_pos: Vec3,
        player_veh: &PlayerVehicleSnapshot,
        dirty_cash: i64,
        clean_buckme: i64,
        epoch_sec: i64,
        input: &PropUiInput,
        effects: &mut Vec<PropertyEffect>,
    ) -> (Option<String>, Vec<WatchedActionV1>, Vec<DoorIndicatorV1>) {
        let mut markers = Vec::new();
        for prop in &catalog.properties {
            let owned = market.owned.contains_key(&prop.property_id);
            let dist_prop = prop.pos.distance(player_pos);
            if !owned && dist_prop <= MARKER_DRAW_RADIUS_M {
                let state = if prop.kind.is_legitimate_real_estate() {
                    2 // Sky Cyan
                } else {
                    3 // Gold
                };
                markers.push(DoorIndicatorV1 {
                    pos: prop.pos,
                    state,
                    alpha: 210,
                    _pad: [0; 2],
                });
            } else if owned && dist_prop <= MARKER_DRAW_RADIUS_M {
                for bay in &prop.bays {
                    if markers.len() >= MAX_DOOR_INDICATORS {
                        break;
                    }
                    let occupied = fleet
                        .find_bay_vehicle(prop.property_id, bay.bay_id)
                        .is_some();
                    markers.push(DoorIndicatorV1 {
                        pos: bay.pos,
                        state: if occupied { 5 } else { 4 },
                        alpha: 200,
                        _pad: [0; 2],
                    });
                }
            }
            if markers.len() >= MAX_DOOR_INDICATORS {
                break;
            }
        }

        // Priority 1: Player is near an owned garage bay.
        let mut nearest_bay: Option<(&PropertyDef, usize, f32)> = None;
        for prop in &catalog.properties {
            if !market.owned.contains_key(&prop.property_id) {
                continue;
            }
            for (idx, bay) in prop.bays.iter().enumerate() {
                let d = bay.pos.distance(player_pos);
                if d <= BAY_INTERACT_RADIUS_M && nearest_bay.is_none_or(|(_, _, best_d)| d < best_d)
                {
                    nearest_bay = Some((prop, idx, d));
                }
            }
        }

        if let Some((prop, bay_idx, _)) = nearest_bay {
            let bay = &prop.bays[bay_idx];
            let pid = prop.property_id;
            let bay_id = bay.bay_id;

            if player_veh.in_vehicle && player_veh.model_key != 0 {
                let veh_name = vickimod_sdk::features::vehicle_label(player_veh.model_key)
                    .unwrap_or_else(|| vehicle_label_for_key(player_veh.model_key));
                let status = if let Some(existing) = fleet.find_bay_vehicle(pid, bay_id) {
                    format!("Replaces {}", existing.presentation_name())
                } else {
                    "Empty".to_owned()
                };
                let prompt = format!(
                    "{} - Bay #{} ({}). Press ~INPUT_VEH_HORN~ to store {}.",
                    prop.name, bay_id, status, veh_name
                );
                let watched = vec![WatchedActionV1 {
                    action_hash: ACTION_VEH_STORE,
                    suppress_vanilla: true,
                    ..Default::default()
                }];
                if input.press_veh_store {
                    self.store_player_vehicle_in_bay(
                        prop.name.as_str(),
                        pid,
                        bay_id,
                        actor,
                        player_veh,
                        fleet,
                        effects,
                    );
                }
                return (Some(prompt), watched, markers);
            }

            // On foot inside an owned bay.
            if let Some(saved) = fleet.find_bay_vehicle(pid, bay_id).cloned() {
                let confirming_remove = matches!(self.confirm_action, Some((cpid, cbay, _)) if cpid == pid && cbay == bay_id);
                let prompt = if confirming_remove {
                    format!(
                        "{} - Bay #{}: {}. Press ~INPUT_DETONATE~ again to remove {}.",
                        prop.name,
                        bay_id,
                        saved.presentation_name(),
                        saved.presentation_name()
                    )
                } else {
                    format!(
                        "{} - Bay #{}: {}. ~INPUT_LOOT~ Summon | ~INPUT_DETONATE~ Remove",
                        prop.name,
                        bay_id,
                        saved.presentation_name()
                    )
                };
                let watched = vec![
                    WatchedActionV1 {
                        action_hash: ACTION_ONFOOT_INTERACT,
                        suppress_vanilla: true,
                        ..Default::default()
                    },
                    WatchedActionV1 {
                        action_hash: ACTION_SECONDARY,
                        suppress_vanilla: true,
                        ..Default::default()
                    },
                ];
                if input.press_interact {
                    self.summon_bay_vehicle(pid, bay_id, bay.pos, bay.heading_deg, fleet, effects);
                } else if input.press_secondary {
                    if confirming_remove {
                        self.confirm_action = None;
                        if let Some(removed) = fleet.remove_bay_vehicle(pid, bay_id) {
                            if let Some(BayRuntimeState::Materialized { entity_id, .. }) =
                                self.bay_runtime.remove(&(pid, bay_id))
                                && (!player_veh.in_vehicle || player_veh.entity_id != entity_id)
                            {
                                effects.push(PropertyEffect::DespawnVehicle(entity_id));
                            }
                            effects.push(PropertyEffect::PersistSidecar);
                            effects.push(PropertyEffect::PostHudNotification(format!(
                                "Removed {} from {} Bay #{}.",
                                removed.presentation_name(),
                                prop.name,
                                bay_id
                            )));
                        }
                    } else {
                        self.confirm_action = Some((pid, bay_id, CONFIRM_WINDOW_SEC));
                    }
                }
                return (Some(prompt), watched, markers);
            }
        }

        // Priority 2: Near a property sign (either unowned For Sale or owned management).
        let nearest_sign = catalog
            .properties
            .iter()
            .map(|p| (p, p.pos.distance(player_pos)))
            .filter(|(_, d)| *d <= SIGN_INTERACT_RADIUS_M)
            .min_by(|a, b| a.1.total_cmp(&b.1));

        if let Some((prop, _)) = nearest_sign {
            let pid = prop.property_id;
            if vickimod_sdk::save_events::synchronized() && !market.owned.contains_key(&pid) {
                return (None, Vec::new(), markers);
            }
            if market.owned.contains_key(&pid) {
                let total_bays = prop.bays.len();
                let used_bays = fleet.vehicles_at_property(pid).len();
                let sel_idx = self
                    .selected_bay_by_prop
                    .get(&pid)
                    .copied()
                    .unwrap_or(0)
                    .min(total_bays.saturating_sub(1));

                let mut watched = vec![WatchedActionV1 {
                    action_hash: ACTION_SECONDARY,
                    suppress_vanilla: true,
                    ..Default::default()
                }];
                let bay_desc = if let Some(bay) = prop.bays.get(sel_idx) {
                    watched.push(WatchedActionV1 {
                        action_hash: ACTION_CYCLE_BAY,
                        suppress_vanilla: true,
                        ..Default::default()
                    });
                    watched.push(WatchedActionV1 {
                        action_hash: ACTION_ONFOOT_INTERACT,
                        suppress_vanilla: true,
                        ..Default::default()
                    });
                    let occ = fleet
                        .find_bay_vehicle(pid, bay.bay_id)
                        .map_or_else(|| "Empty".to_owned(), |v| v.presentation_name());
                    format!("Bay #{}: {occ}", bay.bay_id)
                } else {
                    "No Bays".to_owned()
                };

                if input.press_cycle_bay && total_bays > 0 {
                    let next = (sel_idx + 1) % total_bays;
                    self.selected_bay_by_prop.insert(pid, next);
                } else if input.press_interact
                    && let Some(bay) = prop.bays.get(sel_idx)
                {
                    self.summon_bay_vehicle(
                        pid,
                        bay.bay_id,
                        bay.pos,
                        bay.heading_deg,
                        fleet,
                        effects,
                    );
                }

                if vickimod_sdk::save_events::synchronized() {
                    watched.retain(|a| a.action_hash != ACTION_SECONDARY);
                    let prompt = format!("{} (Owned). {}", prop.name, bay_desc);
                    return (Some(prompt), watched, markers);
                }
                let resale = (prop.price * 75) / 100;
                let confirming_sell =
                    matches!(self.confirm_action, Some((cpid, 0xFF, _)) if cpid == pid);
                if input.press_secondary {
                    if confirming_sell {
                        self.confirm_action = None;
                        self.sell_owned_property(
                            catalog, market, fleet, pid, actor, player_veh, effects,
                        );
                    } else {
                        self.confirm_action = Some((pid, 0xFF, CONFIRM_WINDOW_SEC));
                    }
                }

                let prompt = if confirming_sell {
                    format!(
                        "{}: Press ~INPUT_DETONATE~ again to sell for ${}.",
                        prop.name, resale
                    )
                } else if total_bays > 0 {
                    format!(
                        "{} ({}/{} Bays | {}). ~INPUT_REVEAL_HUD~ Cycle | ~INPUT_LOOT~ Summon | ~INPUT_DETONATE~ Sell (${})",
                        prop.name, used_bays, total_bays, bay_desc, resale
                    )
                } else {
                    format!("{} (Owned). ~INPUT_DETONATE~ Sell (${})", prop.name, resale)
                };
                return (Some(prompt), watched, markers);
            } else {
                // Unowned property sign: For Sale / Claimable!
                let currency_label = if prop.kind.is_legitimate_real_estate() {
                    "BuckMe"
                } else {
                    "Dirty Cash"
                };
                let lock_reason = self.purchase_lock_reason(prop, market, story_gate, epoch_sec);
                let prompt = if let Some(reason) = lock_reason {
                    format!(
                        "{} ({} Bays | ${} {}). Locked: {}.",
                        prop.name,
                        prop.bays.len(),
                        prop.price,
                        currency_label,
                        reason
                    )
                } else {
                    format!(
                        "{} ({} Bays | ${} {}). Press ~INPUT_LOOT~ to buy.",
                        prop.name,
                        prop.bays.len(),
                        prop.price,
                        currency_label
                    )
                };
                let watched = vec![WatchedActionV1 {
                    action_hash: ACTION_ONFOOT_INTERACT,
                    suppress_vanilla: true,
                    ..Default::default()
                }];
                if input.press_interact {
                    let _ = self.try_buy_property(
                        catalog,
                        market,
                        pid,
                        actor,
                        PurchaseChannel::OnSiteYardSignOrClaim,
                        story_gate,
                        epoch_sec,
                        dirty_cash,
                        clean_buckme,
                        effects,
                    );
                }
                return (Some(prompt), watched, markers);
            }
        }

        (None, Vec::new(), markers)
    }

    fn purchase_lock_reason(
        &self,
        prop: &PropertyDef,
        market: &PropertyMarket,
        story_gate: StoryGateOverride,
        epoch_sec: i64,
    ) -> Option<&'static str> {
        if story_gate != StoryGateOverride::PostStoryEndgame
            && let Some(flag) = &prop.story_protect_flag
            && !market.flags.cleared_story_flags.contains(flag)
        {
            return Some("Story Protected (use [F11] Story Gate Override)");
        }
        if prop.kind.is_criminal_empire()
            && story_gate != StoryGateOverride::PostStoryEndgame
            && !market.flags.raided_compounds.contains(&prop.property_id)
        {
            return Some("Raid Compound First (or [F11] Story Gate Override)");
        }
        if prop.kind.is_legitimate_real_estate() {
            let buckme_ok = match story_gate {
                StoryGateOverride::PostStoryEndgame => true,
                StoryGateOverride::EarlyPreBuckMe => false,
                StoryGateOverride::AutoCampaign => market.flags.buckme_unlocked,
            };
            if !buckme_ok {
                return Some("BuckMe Locked (use [F11] Story Gate Override)");
            }
            if !market.is_for_sale_with_override(prop, epoch_sec, story_gate) {
                return Some("Not listed this week (use [F11] Story Gate Override)");
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_buy_property(
        &mut self,
        catalog: &PropertyCatalog,
        market: &mut PropertyMarket,
        property_id: u32,
        actor: OwnerId,
        channel: PurchaseChannel,
        story_gate: StoryGateOverride,
        epoch_sec: i64,
        dirty_cash: i64,
        clean_buckme: i64,
        effects: &mut Vec<PropertyEffect>,
    ) -> Result<(), MarketError> {
        let mut spent_buckme = 0i64;
        let mut spent_dirty = 0i64;
        let res = market.buy_property_with_override(
            catalog,
            property_id,
            actor,
            channel,
            epoch_sec,
            story_gate,
            |use_buckme, amt| {
                if use_buckme {
                    if clean_buckme - spent_buckme >= amt {
                        spent_buckme += amt;
                        true
                    } else {
                        false
                    }
                } else if dirty_cash - spent_dirty >= amt {
                    spent_dirty += amt;
                    true
                } else {
                    false
                }
            },
        );

        match res {
            Ok(_) => {
                if spent_buckme > 0 {
                    effects.push(PropertyEffect::SpendWallet {
                        actor,
                        use_buckme: true,
                        amount: spent_buckme,
                    });
                }
                if spent_dirty > 0 {
                    effects.push(PropertyEffect::SpendWallet {
                        actor,
                        use_buckme: false,
                        amount: spent_dirty,
                    });
                }
                if let Some(prop) = catalog.find(property_id) {
                    if prop.kind.is_criminal_empire() {
                        effects.push(PropertyEffect::ClaimSyndicateInterior {
                            placement_id: prop.placement_id,
                            enterprise_hash: prop.enterprise_hash,
                        });
                    } else {
                        effects.push(PropertyEffect::ClaimPersonalInterior {
                            placement_id: prop.placement_id,
                            owner: actor,
                        });
                    }
                    effects.push(PropertyEffect::PostHudNotification(format!(
                        "Purchased {} ({} Bays)!",
                        prop.name,
                        prop.bays.len()
                    )));
                }
                effects.push(PropertyEffect::PersistSidecar);
                Ok(())
            }
            Err(err) => {
                let msg = match err {
                    MarketError::InsufficientFunds => {
                        "Insufficient funds (use [F11] Dev Funds Grant to test).".to_owned()
                    }
                    MarketError::StoryProtected => {
                        "Story-protected property (enable [F11] Post-Story Override).".to_owned()
                    }
                    MarketError::BuckMeLocked => {
                        "BuckMe is locked (enable [F11] Post-Story Override).".to_owned()
                    }
                    MarketError::CompoundNotRaided => {
                        "Compound locked until raided (or enable [F11] Post-Story Override)."
                            .to_owned()
                    }
                    _ => format!("Cannot purchase property: {err:?}"),
                };
                effects.push(PropertyEffect::PostHudNotification(msg));
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sell_owned_property(
        &mut self,
        catalog: &PropertyCatalog,
        market: &mut PropertyMarket,
        fleet: &mut FleetManager,
        property_id: u32,
        actor: OwnerId,
        player_veh: &PlayerVehicleSnapshot,
        effects: &mut Vec<PropertyEffect>,
    ) {
        let Some(prop) = catalog.find(property_id) else {
            return;
        };
        let use_buckme = prop.kind.is_legitimate_real_estate();
        match market.sell_property(catalog, property_id, actor) {
            Ok(resale) => {
                for bay in &prop.bays {
                    let _ = fleet.remove_bay_vehicle(property_id, bay.bay_id);
                    if let Some(BayRuntimeState::Materialized { entity_id, .. }) =
                        self.bay_runtime.remove(&(property_id, bay.bay_id))
                        && (!player_veh.in_vehicle || player_veh.entity_id != entity_id)
                    {
                        effects.push(PropertyEffect::DespawnVehicle(entity_id));
                    }
                }
                effects.push(PropertyEffect::CreditResale {
                    actor,
                    use_buckme,
                    amount: resale,
                });
                effects.push(PropertyEffect::ReleaseInterior(prop.placement_id));
                effects.push(PropertyEffect::PersistSidecar);
                effects.push(PropertyEffect::PostHudNotification(format!(
                    "Sold {} for ${}.",
                    prop.name, resale
                )));
            }
            Err(err) => {
                effects.push(PropertyEffect::PostHudNotification(format!(
                    "Cannot sell {}: {err:?}",
                    prop.name
                )));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn store_player_vehicle_in_bay(
        &mut self,
        prop_name: &str,
        property_id: u32,
        bay_id: u8,
        actor: OwnerId,
        player_veh: &PlayerVehicleSnapshot,
        fleet: &mut FleetManager,
        effects: &mut Vec<PropertyEffect>,
    ) {
        if !player_veh.in_vehicle || player_veh.model_key == 0 {
            effects.push(PropertyEffect::PostHudNotification(
                "Enter a vehicle first to store it in a bay.".to_owned(),
            ));
            return;
        }
        let veh_name = vehicle_label_for_key(player_veh.model_key);
        let (_, displaced) = fleet.park_or_replace_in_bay(SavedVehicleSpec {
            vehicle_id: 0,
            property_id,
            bay_id,
            original_owner: actor,
            model_key: player_veh.model_key,
            display_name: veh_name.clone(),
            primary_color: 0,
            secondary_color: 0,
            livery_id: -1,
            plate: "LEONIDA".to_owned(),
            fuel_pct: 100,
            tracker: TrackerState::LegalClean,
            impounded: false,
            destroyed: false,
        });
        if displaced.is_some()
            && let Some(BayRuntimeState::Materialized { entity_id, .. }) =
                self.bay_runtime.get(&(property_id, bay_id)).copied()
            && entity_id != player_veh.entity_id
        {
            effects.push(PropertyEffect::DespawnVehicle(entity_id));
        }
        if player_veh.entity_id != 0 {
            self.bay_runtime.insert(
                (property_id, bay_id),
                BayRuntimeState::Materialized {
                    entity_id: player_veh.entity_id,
                    checked_out: false,
                },
            );
        }
        effects.push(PropertyEffect::PersistSidecar);
        effects.push(PropertyEffect::PostHudNotification(format!(
            "Stored {} in {} Bay #{}.",
            vickimod_sdk::features::vehicle_label(player_veh.model_key).unwrap_or(veh_name),
            prop_name,
            bay_id
        )));
    }

    pub fn summon_bay_vehicle(
        &mut self,
        property_id: u32,
        bay_id: u8,
        pos: Vec3,
        heading_deg: f32,
        fleet: &FleetManager,
        effects: &mut Vec<PropertyEffect>,
    ) {
        let Some(saved) = fleet.find_bay_vehicle(property_id, bay_id) else {
            effects.push(PropertyEffect::PostHudNotification(format!(
                "Bay #{bay_id} is empty."
            )));
            return;
        };
        if let Some(BayRuntimeState::Materialized { entity_id, .. }) =
            self.bay_runtime.get(&(property_id, bay_id)).copied()
        {
            effects.push(PropertyEffect::DespawnVehicle(entity_id));
        }
        let tag = self.alloc_spawn_tag();
        self.bay_runtime
            .insert((property_id, bay_id), BayRuntimeState::Spawning { tag });
        effects.push(PropertyEffect::RequestVehicleSpawn {
            tag,
            model_key: saved.model_key,
            pos,
            heading_deg,
        });
        effects.push(PropertyEffect::PostHudNotification(format!(
            "Summoning {} to Bay #{}.",
            saved.presentation_name(),
            bay_id
        )));
    }

    pub fn filtered_properties<'a>(
        &self,
        catalog: &'a PropertyCatalog,
        market: &PropertyMarket,
    ) -> Vec<&'a PropertyDef> {
        let filter = PropertyFilter::ALL[self.inspector.filter_idx % PropertyFilter::ALL.len()];
        catalog
            .properties
            .iter()
            .filter(|p| match filter {
                PropertyFilter::All => true,
                PropertyFilter::GaragesAndEstates => p.kind.is_legitimate_real_estate(),
                PropertyFilter::OwnedOnly => market.owned.contains_key(&p.property_id),
                PropertyFilter::HideoutsAndChopShops => {
                    p.kind == PropertyKind::OffTheBooksHideout || p.kind == PropertyKind::ChopShop
                }
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_inspector_input(
        &mut self,
        catalog: &PropertyCatalog,
        market: &mut PropertyMarket,
        fleet: &mut FleetManager,
        story_gate: &mut StoryGateOverride,
        actor: OwnerId,
        player_pos: Vec3,
        player_heading_deg: f32,
        player_veh: &PlayerVehicleSnapshot,
        dirty_cash: i64,
        clean_buckme: i64,
        epoch_sec: i64,
        effects: &mut Vec<PropertyEffect>,
        input: &PropUiInput,
    ) {
        const NUM_ROWS: usize = 9;
        if input.nav_up {
            self.inspector.selected_row = (self.inspector.selected_row + NUM_ROWS - 1) % NUM_ROWS;
        }
        if input.nav_down {
            self.inspector.selected_row = (self.inspector.selected_row + 1) % NUM_ROWS;
        }

        let filtered = self.filtered_properties(catalog, market);
        if !filtered.is_empty() {
            self.inspector.browser_idx %= filtered.len();
        } else {
            self.inspector.browser_idx = 0;
        }

        let selected_prop = filtered.get(self.inspector.browser_idx).copied();
        let bays_len = selected_prop.map_or(0, |p| p.bays.len());
        if bays_len > 0 {
            self.inspector.bay_cursor %= bays_len;
        } else {
            self.inspector.bay_cursor = 0;
        }

        let test_models = known_vehicle_catalogue();
        if !test_models.is_empty() {
            self.inspector.test_vehicle_idx %= test_models.len();
        }

        match self.inspector.selected_row {
            // 0: Story Gate Override
            0 if input.nav_left || input.nav_right || input.nav_confirm => {
                let cur = StoryGateOverride::ALL
                    .iter()
                    .position(|&m| m == *story_gate)
                    .unwrap_or(0);
                let next = if input.nav_left {
                    (cur + StoryGateOverride::ALL.len() - 1) % StoryGateOverride::ALL.len()
                } else {
                    (cur + 1) % StoryGateOverride::ALL.len()
                };
                *story_gate = StoryGateOverride::ALL[next];
                effects.push(PropertyEffect::SetStoryGateOverride(*story_gate));
                effects.push(PropertyEffect::PostHudNotification(format!(
                    "Story Gate Override: {}",
                    story_gate.label()
                )));
            }
            // 1: Property Filter
            1 if input.nav_left || input.nav_right || input.nav_confirm => {
                let len = PropertyFilter::ALL.len();
                self.inspector.filter_idx = if input.nav_left {
                    (self.inspector.filter_idx + len - 1) % len
                } else {
                    (self.inspector.filter_idx + 1) % len
                };
                self.inspector.browser_idx = 0;
            }
            // 2: Browse Property + Enter=Teleport
            2 if input.nav_left && !filtered.is_empty() => {
                self.inspector.browser_idx =
                    (self.inspector.browser_idx + filtered.len() - 1) % filtered.len();
                self.inspector.bay_cursor = 0;
            }
            2 if input.nav_right && !filtered.is_empty() => {
                self.inspector.browser_idx = (self.inspector.browser_idx + 1) % filtered.len();
                self.inspector.bay_cursor = 0;
            }
            2 if input.nav_confirm => {
                if let Some(p) = selected_prop {
                    effects.push(PropertyEffect::TeleportPlayer(p.pos));
                }
            }
            // 3: Buy / Sell Selected Property
            3 if input.nav_confirm && !vickimod_sdk::save_events::synchronized() => {
                if let Some(p) = selected_prop {
                    if market.owned.contains_key(&p.property_id) {
                        self.sell_owned_property(
                            catalog,
                            market,
                            fleet,
                            p.property_id,
                            actor,
                            player_veh,
                            effects,
                        );
                    } else {
                        let channel = if p.kind.is_legitimate_real_estate() {
                            PurchaseChannel::ViceCityRealEstateApp
                        } else {
                            PurchaseChannel::OnSiteYardSignOrClaim
                        };
                        let _ = self.try_buy_property(
                            catalog,
                            market,
                            p.property_id,
                            actor,
                            channel,
                            *story_gate,
                            epoch_sec,
                            dirty_cash,
                            clean_buckme,
                            effects,
                        );
                    }
                }
            }
            // 4: Cycle Garage Bay + Enter=Summon
            4 if input.nav_left && bays_len > 0 => {
                self.inspector.bay_cursor = (self.inspector.bay_cursor + bays_len - 1) % bays_len;
            }
            4 if input.nav_right && bays_len > 0 => {
                self.inspector.bay_cursor = (self.inspector.bay_cursor + 1) % bays_len;
            }
            4 if input.nav_confirm => {
                if let Some(p) = selected_prop
                    && market.owned.contains_key(&p.property_id)
                    && let Some(bay) = p.bays.get(self.inspector.bay_cursor)
                {
                    self.summon_bay_vehicle(
                        p.property_id,
                        bay.bay_id,
                        bay.pos,
                        bay.heading_deg,
                        fleet,
                        effects,
                    );
                }
            }
            // 5: Store Current Vehicle in Selected Owned Bay
            5 if input.nav_confirm => {
                if let Some(p) = selected_prop
                    && market.owned.contains_key(&p.property_id)
                    && let Some(bay) = p.bays.get(self.inspector.bay_cursor)
                {
                    self.store_player_vehicle_in_bay(
                        &p.name,
                        p.property_id,
                        bay.bay_id,
                        actor,
                        player_veh,
                        fleet,
                        effects,
                    );
                } else {
                    effects.push(PropertyEffect::PostHudNotification(
                        "Select an owned garage with bays first.".to_owned(),
                    ));
                }
            }
            // 6: Spawn Test Vehicle ahead of player
            6 if input.nav_left && !test_models.is_empty() => {
                self.inspector.test_vehicle_idx =
                    (self.inspector.test_vehicle_idx + test_models.len() - 1) % test_models.len();
            }
            6 if input.nav_right && !test_models.is_empty() => {
                self.inspector.test_vehicle_idx =
                    (self.inspector.test_vehicle_idx + 1) % test_models.len();
            }
            6 if input.nav_confirm => {
                if let Some(&(label, key)) = test_models.get(self.inspector.test_vehicle_idx) {
                    let rad = player_heading_deg.to_radians();
                    let spawn_pos = Vec3::new(
                        player_pos.x - rad.sin() * 5.0,
                        player_pos.y + rad.cos() * 5.0,
                        player_pos.z + 0.5,
                    );
                    let tag = self.alloc_spawn_tag();
                    self.pending_test_spawns.push(tag);
                    effects.push(PropertyEffect::RequestVehicleSpawn {
                        tag,
                        model_key: key,
                        pos: spawn_pos,
                        heading_deg: player_heading_deg,
                    });
                    effects.push(PropertyEffect::PostHudNotification(format!(
                        "Spawning test vehicle: {label}"
                    )));
                }
            }
            // 7: Dev Funds Grant (+$250k BuckMe, +$50k Dirty)
            7 if input.nav_confirm && !vickimod_sdk::save_events::synchronized() => {
                effects.push(PropertyEffect::CreditDevFunds {
                    actor,
                    dirty_delta: 50_000,
                    buckme_delta: 250_000,
                });
                effects.push(PropertyEffect::PersistSidecar);
                effects.push(PropertyEffect::PostHudNotification(
                    "Dev Grant: +$250,000 Clean BuckMe & +$50,000 Dirty Cash.".to_owned(),
                ));
            }
            // 8: Garage Radar [F9]
            8 if input.nav_left || input.nav_right || input.nav_confirm => {
                let cur = GarageRadarMode::ALL
                    .iter()
                    .position(|&m| m == self.radar_mode)
                    .unwrap_or(0);
                let next = if input.nav_left {
                    (cur + GarageRadarMode::ALL.len() - 1) % GarageRadarMode::ALL.len()
                } else {
                    (cur + 1) % GarageRadarMode::ALL.len()
                };
                self.radar_mode = GarageRadarMode::ALL[next];
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inspector_view(
        &self,
        catalog: &PropertyCatalog,
        market: &PropertyMarket,
        fleet: &FleetManager,
        story_gate: StoryGateOverride,
        player_pos: Vec3,
        dirty_cash: i64,
        clean_buckme: i64,
    ) -> (String, Vec<String>) {
        let synchronized = vickimod_sdk::save_events::synchronized();
        let status = format!(
            "Owned: {} | Vehicles: {} | Gate: {}",
            market.owned.len(),
            fleet.vehicles.len(),
            story_gate.label()
        );
        let status = if synchronized {
            status
        } else {
            format!("BuckMe: ${clean_buckme} | Dirty: ${dirty_cash} | {status}")
        };
        let filter = PropertyFilter::ALL[self.inspector.filter_idx % PropertyFilter::ALL.len()];
        let filtered = self.filtered_properties(catalog, market);
        let selected = filtered
            .get(self.inspector.browser_idx % filtered.len().max(1))
            .copied();

        let browse_line = if let Some(p) = selected {
            let d = p.pos.dist_sq_2d(player_pos).sqrt();
            let owned_tag = market.owned.get(&p.property_id).map_or_else(
                || "FOR SALE".to_owned(),
                |deed| format!("Buyer: {:?}", deed.original_buyer),
            );
            format!(
                "Browse [{}/{}]: < {} ({}B | ${} | {} | {:.0}m) > [Enter=TP]",
                self.inspector.browser_idx + 1,
                filtered.len(),
                p.name,
                p.bays.len(),
                p.price,
                owned_tag,
                d
            )
        } else {
            "Browse: < No matches >".to_owned()
        };

        let buy_sell_line = if synchronized {
            "Buy / Sell disabled during save testing".to_owned()
        } else if let Some(p) = selected {
            if market.owned.contains_key(&p.property_id) {
                format!("Sell Selected (+${}) [Enter]", (p.price * 75) / 100)
            } else {
                let curr = if p.kind.is_legitimate_real_estate() {
                    "BuckMe"
                } else {
                    "Dirty"
                };
                format!("Buy Selected (${} {}) [Enter]", p.price, curr)
            }
        } else {
            "Buy / Sell Selected [Enter]".to_owned()
        };

        let bay_line = if let Some(p) = selected
            && !p.bays.is_empty()
        {
            let idx = self.inspector.bay_cursor % p.bays.len();
            let bay = &p.bays[idx];
            let occ = fleet
                .find_bay_vehicle(p.property_id, bay.bay_id)
                .map_or_else(
                    || "Empty".to_owned(),
                    |v| format!("{} ({:?})", v.presentation_name(), v.original_owner),
                );
            format!(
                "Garage Bay [{}/{}]: < #{}: {} > [Enter=Summon]",
                idx + 1,
                p.bays.len(),
                bay.bay_id,
                occ
            )
        } else {
            "Garage Bay: < None on selected >".to_owned()
        };

        let test_models = known_vehicle_catalogue();
        let test_veh_label = test_models
            .get(self.inspector.test_vehicle_idx % test_models.len().max(1))
            .map_or_else(
                || "None".to_owned(),
                |(label, key)| {
                    vickimod_sdk::features::vehicle_label(*key)
                        .unwrap_or_else(|| (*label).to_owned())
                },
            );

        let rows = vec![
            format!("Story Gate Override: < {} >", story_gate.label()),
            format!("Property Filter: < {} >", filter.label()),
            browse_line,
            buy_sell_line,
            bay_line,
            "Store Current Vehicle in Bay [Enter]".to_owned(),
            format!("Spawn Test Vehicle: < {} > [Enter]", test_veh_label),
            if synchronized {
                "Dev Funds Grant disabled".to_owned()
            } else {
                "Dev Funds Grant: +$250k BuckMe / +$50k Dirty [Enter]".to_owned()
            },
            format!("Garage Radar [F9]: < {} >", self.radar_mode.label()),
        ];
        (status, rows)
    }

    fn build_garage_radar_lines(
        &self,
        catalog: &PropertyCatalog,
        market: &PropertyMarket,
        fleet: &FleetManager,
        player_pos: Vec3,
    ) -> Vec<String> {
        let mut items: Vec<(f32, String)> = market
            .owned
            .keys()
            .filter_map(|pid| {
                let p = catalog.find(*pid)?;
                let d = p.pos.distance(player_pos);
                let used = fleet.vehicles_at_property(*pid).len();
                Some((
                    d,
                    format!("{} ({}/{}B | {:.0}m)", p.name, used, p.bays.len(), d),
                ))
            })
            .collect();
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        items.into_iter().take(6).map(|(_, s)| s).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_catalog() -> PropertyCatalog {
        let json = include_str!("../../../catalog/properties/leonida_properties.json");
        serde_json::from_str(json).expect("valid leonida_properties.json")
    }

    #[test]
    fn new_purchase_tracks_jason_without_reassigning_lucias_existing_deed() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        let mut fleet = FleetManager::default();
        let mut gp = PropertyGameplay::default();
        let mut gate = StoryGateOverride::PostStoryEndgame;
        let mut effects = Vec::new();
        gp.try_buy_property(
            &cat,
            &mut market,
            1003,
            OwnerId::Lucia,
            PurchaseChannel::ViceCityRealEstateApp,
            gate,
            0,
            0,
            250_000,
            &mut effects,
        )
        .unwrap();

        gp.inspector.browser_idx = cat
            .properties
            .iter()
            .position(|p| p.property_id == 1002)
            .unwrap();
        gp.inspector.selected_row = 3;
        let (ui, effects) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Jason,
            Vec3::ZERO,
            0.0,
            &PlayerVehicleSnapshot::default(),
            50_000,
            250_000,
            false,
            0,
            0.05,
            &PropUiInput {
                inspector_open: true,
                is_active_tab: true,
                nav_confirm: true,
                ..Default::default()
            },
        );
        assert!(ui.inspector_status.starts_with("Jason"));
        assert!(ui.inspector_rows[2].contains("Buyer: Jason"));
        assert!(effects.contains(&PropertyEffect::SpendWallet {
            actor: OwnerId::Jason,
            use_buckme: true,
            amount: 85_000,
        }));
        assert!(effects.contains(&PropertyEffect::ClaimPersonalInterior {
            placement_id: cat.find(1002).unwrap().placement_id,
            owner: OwnerId::Jason,
        }));
        assert_eq!(market.owned[&1003].original_buyer, OwnerId::Lucia);
        assert_eq!(market.owned[&1002].original_buyer, OwnerId::Jason);
        gp.confirm_action = Some((1002, 1, 0.8));
        let (ui, _) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            Vec3::ZERO,
            0.0,
            &PlayerVehicleSnapshot::default(),
            50_000,
            105_000,
            false,
            0,
            0.05,
            &PropUiInput::default(),
        );
        assert!(gp.confirm_action.is_none());
        assert!(ui.inspector_status.starts_with("Lucia"));
        assert!(ui.inspector_rows[2].contains("Buyer: Jason"));
        assert_eq!(
            market.sell_property(&cat, 1002, OwnerId::Lucia),
            Err(MarketError::UnauthorizedOwner)
        );
    }

    #[test]
    fn story_gate_override_unlocks_chapter_locked_and_endgame_garages() {
        assert_eq!(
            vickimod_sdk::hash::joaat_ci("INPUT_VEH_HORN"),
            ACTION_VEH_STORE
        );
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        let mut fleet = FleetManager::default();
        let mut gp = PropertyGameplay::default();
        let mut gate = StoryGateOverride::AutoCampaign;
        let mut eff = Vec::new();

        // In AutoCampaign with buckme_unlocked=false, Sky Garage (#1004, story_protect_flag) is locked.
        let res_locked = gp.try_buy_property(
            &cat,
            &mut market,
            1004,
            OwnerId::Lucia,
            PurchaseChannel::ViceCityRealEstateApp,
            gate,
            0,
            0,
            5_000_000,
            &mut eff,
        );
        assert_eq!(res_locked, Err(MarketError::StoryProtected));

        // Flip StoryGateOverride to PostStoryEndgame -> Sky Garage (#1004) & Chop Shop (#2006) unlock immediately!
        gate = StoryGateOverride::PostStoryEndgame;
        eff.clear();
        assert!(
            gp.try_buy_property(
                &cat,
                &mut market,
                1004,
                OwnerId::Lucia,
                PurchaseChannel::ViceCityRealEstateApp,
                gate,
                0,
                0,
                5_000_000,
                &mut eff,
            )
            .is_ok()
        );
        assert!(eff.iter().any(|e| matches!(
            e,
            PropertyEffect::ClaimPersonalInterior {
                placement_id: 90,
                owner: OwnerId::Lucia
            }
        )));

        // Sell #1004 -> removes claim & credits 75% resale.
        let mut sell_eff = Vec::new();
        gp.sell_owned_property(
            &cat,
            &mut market,
            &mut fleet,
            1004,
            OwnerId::Lucia,
            &PlayerVehicleSnapshot::default(),
            &mut sell_eff,
        );
        assert!(!market.owned.contains_key(&1004));
        assert!(sell_eff.contains(&PropertyEffect::ReleaseInterior(90)));
    }

    #[test]
    fn drive_in_bay_storage_multi_car_persistence_and_checkout_hysteresis() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        market.flags.buckme_unlocked = true;
        let mut fleet = FleetManager::default();
        let mut gp = PropertyGameplay::default();
        let mut gate = StoryGateOverride::AutoCampaign;

        let prop = cat.find(1002).unwrap();
        let mut buy_eff = Vec::new();
        gp.try_buy_property(
            &cat,
            &mut market,
            1002,
            OwnerId::Lucia,
            PurchaseChannel::OnSiteYardSignOrClaim,
            gate,
            0,
            0,
            500_000,
            &mut buy_eff,
        )
        .unwrap();

        // Park Car 1 in Bay 1 via INPUT_VEH_HORN.
        let bay1 = prop.bays[0].pos;
        let veh1 = PlayerVehicleSnapshot {
            in_vehicle: true,
            entity_id: 701,
            model_key: known_vehicle_catalogue()[0].1,
            pos: bay1,
            heading_deg: 90.0,
        };
        let (_, eff1) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            bay1,
            90.0,
            &veh1,
            0,
            400_000,
            false,
            0,
            0.05,
            &PropUiInput {
                press_veh_store: true,
                ..Default::default()
            },
        );
        assert_eq!(
            fleet.find_bay_vehicle(1002, 1).unwrap().original_owner,
            OwnerId::Lucia
        );
        assert!(eff1.contains(&PropertyEffect::PersistSidecar));

        // Park Car 2 in Bay 2 via INPUT_VEH_HORN -> multi-car storage without touching Bay 1!
        let bay2 = prop.bays[1].pos;
        let veh2 = PlayerVehicleSnapshot {
            in_vehicle: true,
            entity_id: 702,
            model_key: known_vehicle_catalogue()[1].1,
            pos: bay2,
            heading_deg: 90.0,
        };
        gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            bay2,
            90.0,
            &veh2,
            0,
            400_000,
            false,
            0,
            0.05,
            &PropUiInput {
                press_veh_store: true,
                ..Default::default()
            },
        );
        assert_eq!(fleet.vehicles_at_property(1002).len(), 2);

        // Drive Car 2 far away (> 185m) -> Car 2 is marked checked_out (kept!), while Car 1 despawns.
        let far = Vec3::new(prop.pos.x + 250.0, prop.pos.y, prop.pos.z);
        let veh2_far = PlayerVehicleSnapshot { pos: far, ..veh2 };
        let (_, far_eff) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            far,
            90.0,
            &veh2_far,
            0,
            400_000,
            false,
            0,
            0.05,
            &PropUiInput::default(),
        );
        assert!(far_eff.contains(&PropertyEffect::DespawnVehicle(701)));
        assert!(!far_eff.contains(&PropertyEffect::DespawnVehicle(702)));

        // Return on foot within 110m -> Car 1 auto-streams back into Bay 1, Car 2 stays checked_out.
        let near = Vec3::new(prop.pos.x + 50.0, prop.pos.y, prop.pos.z);
        let (_, return_eff) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            near,
            0.0,
            &PlayerVehicleSnapshot::default(),
            0,
            400_000,
            false,
            0,
            0.05,
            &PropUiInput::default(),
        );
        assert!(return_eff.iter().any(|e| matches!(
            e,
            PropertyEffect::RequestVehicleSpawn { model_key, .. }
                if *model_key == veh1.model_key
        )));
    }

    #[test]
    fn dev_inspector_funds_grant_teleport_and_test_vehicle_spawner() {
        let cat = sample_catalog();
        let mut market = PropertyMarket::default();
        let mut fleet = FleetManager::default();
        let mut gp = PropertyGameplay::default();
        let mut gate = StoryGateOverride::AutoCampaign;

        // Row 0 -> Confirm cycles StoryGateOverride to PostStoryEndgame
        let (_, eff0) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            Vec3::ZERO,
            0.0,
            &PlayerVehicleSnapshot::default(),
            0,
            0,
            false,
            0,
            0.05,
            &PropUiInput {
                inspector_open: true,
                is_active_tab: true,
                nav_confirm: true,
                ..Default::default()
            },
        );
        assert_eq!(gate, StoryGateOverride::PostStoryEndgame);
        assert!(eff0.contains(&PropertyEffect::SetStoryGateOverride(
            StoryGateOverride::PostStoryEndgame
        )));

        // Move down to Row 6 (Spawn Test Vehicle) & confirm
        gp.inspector.selected_row = 6;
        let (_, eff6) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            Vec3::new(100.0, 200.0, 5.0),
            0.0,
            &PlayerVehicleSnapshot::default(),
            0,
            0,
            false,
            0,
            0.05,
            &PropUiInput {
                inspector_open: true,
                is_active_tab: true,
                nav_confirm: true,
                ..Default::default()
            },
        );
        assert!(
            eff6.iter()
                .any(|e| matches!(e, PropertyEffect::RequestVehicleSpawn { .. }))
        );

        // Move down to Row 7 (Dev Funds Grant) & confirm
        gp.inspector.selected_row = 7;
        let (_, eff7) = gp.tick(
            &cat,
            &mut market,
            &mut fleet,
            &mut gate,
            OwnerId::Lucia,
            Vec3::ZERO,
            0.0,
            &PlayerVehicleSnapshot::default(),
            0,
            0,
            false,
            0,
            0.05,
            &PropUiInput {
                inspector_open: true,
                is_active_tab: true,
                nav_confirm: true,
                ..Default::default()
            },
        );
        assert!(eff7.contains(&PropertyEffect::CreditDevFunds {
            actor: OwnerId::Lucia,
            dirty_delta: 50_000,
            buckme_delta: 250_000,
        }));
    }
}
