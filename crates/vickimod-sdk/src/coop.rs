//! Shared Mod 04 (`vickimod_coop.asi` + `vickimod_coop_server.exe`) 4-slot Co-Op protocol,
//! BLAKE3-authenticated packet framing, invite tickets, and `missions_coop.json` schema.

use serde::{Deserialize, Serialize};
use vickimod_sdk_helpers::*;

mod vickimod_sdk_helpers {
    pub use crate::math::Vec3;
    pub use crate::state::OwnerId;
}

pub const COOP_MAX_SLOTS: usize = 4;
pub const CAMPAIGN_MAX_SLOTS: usize = 2;
pub const BUBBLE_SUPPRESS_RADIUS_M: f32 = 350.0;
pub const BUBBLE_ADOPT_RADIUS_M: f32 = 220.0;
pub const FRAME_MAGIC: [u8; 4] = *b"VIM4";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostProtagonistChoice {
    Lucia,
    Jason,
}

impl HostProtagonistChoice {
    pub const fn as_owner(self) -> OwnerId {
        match self {
            Self::Lucia => OwnerId::Lucia,
            Self::Jason => OwnerId::Jason,
        }
    }

    pub const fn partner_owner(self) -> OwnerId {
        match self {
            Self::Lucia => OwnerId::Jason,
            Self::Jason => OwnerId::Lucia,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModParityDigest {
    pub game_build: String,
    pub core_abi_version: u32,
    pub active_plugins: Vec<String>,
    pub catalog_blake3_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteTicket {
    pub endpoint: String,
    pub session_key_hex: String,
    pub parity_digest_hex: String,
    pub host_choice: HostProtagonistChoice,
}

impl InviteTicket {
    pub fn encode(&self) -> Result<String, String> {
        let json = serde_json::to_string(self).map_err(|e| format!("encode ticket: {e}"))?;
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        Ok(format!("VICKIMODCOOP1-{hex}"))
    }

    pub fn decode(ticket: &str) -> Result<Self, String> {
        let hex = ticket
            .trim()
            .strip_prefix("VICKIMODCOOP1-")
            .ok_or_else(|| "invalid invite ticket prefix".to_owned())?;
        if !hex.len().is_multiple_of(2) {
            return Err("odd hex length in invite ticket".to_owned());
        }
        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for i in (0..hex.len()).step_by(2) {
            let b = u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|e| format!("invalid hex in ticket: {e}"))?;
            bytes.push(b);
        }
        serde_json::from_slice(&bytes).map_err(|e| format!("decode ticket: {e}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionSyncProfile {
    SoloSpectate,
    TurnBasedSwitch,
    SimultaneousCoOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionCoopEntry {
    pub mission_id: String,
    pub title: String,
    pub lead_protagonist: HostProtagonistChoice,
    pub profile: MissionSyncProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionsCoopCatalog {
    pub schema_version: u32,
    pub default_fallback: MissionSyncProfile,
    pub post_intro_milestone: String,
    pub missions: Vec<MissionCoopEntry>,
}

impl Default for MissionsCoopCatalog {
    fn default() -> Self {
        Self {
            schema_version: 1,
            default_fallback: MissionSyncProfile::TurnBasedSwitch,
            post_intro_milestone: "first_open_world_duo_freeroam".to_owned(),
            missions: Vec::new(),
        }
    }
}

impl MissionsCoopCatalog {
    pub fn profile_for(&self, mission_id: &str) -> (MissionSyncProfile, HostProtagonistChoice) {
        if let Some(m) = self.missions.iter().find(|m| m.mission_id == mission_id) {
            (m.profile, m.lead_protagonist)
        } else {
            (self.default_fallback, HostProtagonistChoice::Lucia)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendlyFireRule {
    DisabledCoOp,
    HostHardcoreEnabled,
    CompetitiveOrTrespassAuto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CoopMessage {
    HandshakeReq {
        peer_name: String,
        parity: ModParityDigest,
        preferred_slot: Option<u8>,
    },
    HandshakeAck {
        accepted: bool,
        assigned_peer_id: u8,
        assigned_actor: OwnerId,
        reason: String,
    },
    KinematicsUpdate {
        peer_id: u8,
        actor: OwnerId,
        pos: Vec3,
        vel: Vec3,
        wanted_stars: u8,
        downed: bool,
    },
    MissionReadyPrompt {
        mission_id: String,
        requester_peer_id: u8,
    },
    MissionReadyVote {
        peer_id: u8,
        ready: bool,
        wanted_stars: u8,
        busy_in_score: bool,
    },
    StealthPing3D {
        peer_id: u8,
        world_pos: Vec3,
        label: String,
    },
    SaveSnapshotChunk {
        slot_name: String,
        payload_json: String,
    },
}

/// Seals a `CoopMessage` with a keyed BLAKE3 authentication tag (`VIM4` + 16-byte MAC + payload).
pub fn seal_message(msg: &CoopMessage, session_key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let payload = serde_json::to_vec(msg).map_err(|e| format!("serialize CoopMessage: {e}"))?;
    let mac = blake3::keyed_hash(session_key, &payload);
    let mut out = Vec::with_capacity(4 + 16 + payload.len());
    out.extend_from_slice(&FRAME_MAGIC);
    out.extend_from_slice(&mac.as_bytes()[..16]);
    out.extend_from_slice(&payload);
    Ok(out)
}

pub fn open_message(frame: &[u8], session_key: &[u8; 32]) -> Result<CoopMessage, String> {
    if frame.len() < 20 || frame[..4] != FRAME_MAGIC {
        return Err("invalid CoopMessage frame header".to_owned());
    }
    let tag = &frame[4..20];
    let payload = &frame[20..];
    let expected = blake3::keyed_hash(session_key, payload);
    if &expected.as_bytes()[..16] != tag {
        return Err("CoopMessage BLAKE3 MAC mismatch".to_owned());
    }
    serde_json::from_slice(payload).map_err(|e| format!("decode CoopMessage: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_ticket_and_blake3_framing_roundtrip() {
        let ticket = InviteTicket {
            endpoint: "127.0.0.1:29600".to_owned(),
            session_key_hex: "00".repeat(32),
            parity_digest_hex: "ab".repeat(32),
            host_choice: HostProtagonistChoice::Jason,
        };
        let encoded = ticket.encode().unwrap();
        assert!(encoded.starts_with("VICKIMODCOOP1-"));
        assert_eq!(InviteTicket::decode(&encoded).unwrap(), ticket);

        let key = [0x42u8; 32];
        let msg = CoopMessage::StealthPing3D {
            peer_id: 1,
            world_pos: Vec3::new(10.0, 20.0, 3.0),
            label: "Camera Box".to_owned(),
        };
        let mut frame = seal_message(&msg, &key).unwrap();
        assert_eq!(open_message(&frame, &key).unwrap(), msg);
        frame[10] ^= 0xFF;
        assert!(open_message(&frame, &key).is_err());
    }
}
