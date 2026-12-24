//! Client-side Co-Op session state: post-intro hosting gate, Character-Role
//! `missions_coop.json` Story Runner, Ready-Check + `"Clear Heat First"`,
//! localized Wanted contagion, bleedout revives, contextual friendly fire, and 3D stealth pings.

use std::collections::BTreeMap;

use vickimod_sdk::coop::{
    CoopMessage, FriendlyFireRule, HostProtagonistChoice, MissionSyncProfile, MissionsCoopCatalog,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::OwnerId;

pub const BLEEDOUT_WINDOW_SEC: f32 = 45.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionLaunchPlan {
    pub mission_id: String,
    pub profile: MissionSyncProfile,
    pub story_runner_peer_id: Option<u8>,
    pub auto_park_personal_vehicles: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BleedoutState {
    pub active: bool,
    pub remaining_sec: f32,
    pub removed_from_active_heist: bool,
    pub respawn_without_clock_skip: bool,
}

impl Default for BleedoutState {
    fn default() -> Self {
        Self {
            active: false,
            remaining_sec: 0.0,
            removed_from_active_heist: false,
            respawn_without_clock_skip: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StealthPing {
    pub peer_id: u8,
    pub world_pos: Vec3,
    pub label: String,
    pub ttl_sec: f32,
}

pub struct CoopClientSession {
    pub local_peer_id: u8,
    pub local_actor: OwnerId,
    pub peer_actors: BTreeMap<u8, OwnerId>,
    pub missions: MissionsCoopCatalog,
    pub friendly_fire: FriendlyFireRule,
    pub bleedout: BleedoutState,
    pub pings: Vec<StealthPing>,
}

impl CoopClientSession {
    pub fn new(missions: MissionsCoopCatalog) -> Self {
        Self {
            local_peer_id: 1,
            local_actor: OwnerId::Lucia,
            peer_actors: BTreeMap::new(),
            missions,
            friendly_fire: FriendlyFireRule::DisabledCoOp,
            bleedout: BleedoutState::default(),
            pings: Vec::new(),
        }
    }

    /// Hosting unlocks once `"first_open_world_duo_freeroam"` is cleared (or post-intro jump-in).
    pub const fn can_host_session(cleared_post_intro: bool, use_post_intro_jump_in: bool) -> bool {
        cleared_post_intro || use_post_intro_jump_in
    }

    pub fn resolve_mission_runner(
        &self,
        mission_id: &str,
    ) -> (MissionSyncProfile, HostProtagonistChoice, Option<u8>) {
        let (profile, lead) = self.missions.profile_for(mission_id);
        let target_owner = lead.as_owner();
        let runner_peer = self
            .peer_actors
            .iter()
            .find_map(|(&pid, &owner)| (owner == target_owner).then_some(pid));
        (profile, lead, runner_peer)
    }

    pub fn evaluate_mission_launch(
        &self,
        mission_id: &str,
        votes: &[CoopMessage],
    ) -> Result<MissionLaunchPlan, &'static str> {
        if votes.is_empty() {
            return Err("No partner votes received");
        }
        for v in votes {
            if let CoopMessage::MissionReadyVote {
                ready,
                wanted_stars,
                busy_in_score,
                ..
            } = v
            {
                if !ready {
                    return Err("Partner declined or not ready");
                }
                if *wanted_stars > 0 {
                    return Err("Clear Heat First: a player still has Wanted stars");
                }
                if *busy_in_score {
                    return Err("Wait for partner to finish active burglary/heist/race");
                }
            }
        }
        let (profile, _, runner) = self.resolve_mission_runner(mission_id);
        Ok(MissionLaunchPlan {
            mission_id: mission_id.to_owned(),
            profile,
            story_runner_peer_id: runner,
            auto_park_personal_vehicles: true,
        })
    }

    pub const fn propagate_accomplice_wanted(
        criminal_stars: u8,
        partner_in_same_getaway_or_aiding: bool,
        partner_current_stars: u8,
    ) -> u8 {
        if partner_in_same_getaway_or_aiding && criminal_stars > partner_current_stars {
            criminal_stars
        } else {
            partner_current_stars
        }
    }

    pub fn enter_bleedout(&mut self) {
        self.bleedout = BleedoutState {
            active: true,
            remaining_sec: BLEEDOUT_WINDOW_SEC,
            removed_from_active_heist: false,
            respawn_without_clock_skip: false,
        };
    }

    pub fn revive_by_partner(&mut self) -> bool {
        if !self.bleedout.active {
            return false;
        }
        self.bleedout = BleedoutState::default();
        true
    }

    pub fn tick_bleedout(&mut self, dt: f32, in_planned_heist: bool) {
        if !self.bleedout.active {
            return;
        }
        self.bleedout.remaining_sec -= dt.max(0.0);
        if self.bleedout.remaining_sec <= 0.0 {
            self.bleedout.active = false;
            self.bleedout.remaining_sec = 0.0;
            self.bleedout.respawn_without_clock_skip = true;
            if in_planned_heist {
                self.bleedout.removed_from_active_heist = true;
            }
        }
    }

    pub const fn effective_friendly_fire(
        rule: FriendlyFireRule,
        in_competitive_activity: bool,
        uninvited_private_trespass: bool,
    ) -> bool {
        matches!(rule, FriendlyFireRule::HostHardcoreEnabled)
            || in_competitive_activity
            || uninvited_private_trespass
    }

    pub fn push_ping(&mut self, peer_id: u8, world_pos: Vec3, label: String) {
        self.pings.push(StealthPing {
            peer_id,
            world_pos,
            label,
            ttl_sec: 12.0,
        });
    }

    pub fn tick_pings(&mut self, dt: f32) {
        for p in &mut self.pings {
            p.ttl_sec -= dt.max(0.0);
        }
        self.pings.retain(|p| p.ttl_sec > 0.0);
    }
}
