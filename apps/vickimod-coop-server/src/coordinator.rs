//! Authoritative OneSync-style Co-Op coordinator (`vickimod_coop_server.exe`).
//! Handles 2P campaign -> 4P post-campaign slots, strict mod parity handshake,
//! consensual freeroam role swaps, `350m -> 220m` split-bubble adoption, and
//! dedicated `COOP_` save slot mirroring.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use vickimod_sdk::coop::{
    BUBBLE_ADOPT_RADIUS_M, BUBBLE_SUPPRESS_RADIUS_M, CAMPAIGN_MAX_SLOTS, COOP_MAX_SLOTS,
    CoopMessage, HostProtagonistChoice, ModParityDigest, open_message, seal_message,
};
use vickimod_sdk::math::Vec3;
use vickimod_sdk::state::OwnerId;

#[derive(Debug, Clone)]
pub struct ConnectedPeer {
    pub peer_id: u8,
    pub endpoint: String,
    pub peer_name: String,
    pub actor: OwnerId,
    pub pos: Vec3,
    pub vel: Vec3,
    pub wanted_stars: u8,
    pub downed: bool,
}

#[derive(Debug, Clone)]
pub struct EntityBubbleRecord {
    pub entity_id: u64,
    pub owner_peer_id: u8,
    pub pos: Vec3,
}

pub struct CoopCoordinator {
    pub session_key: [u8; 32],
    pub expected_parity: ModParityDigest,
    pub host_choice: HostProtagonistChoice,
    pub campaign_complete: bool,
    pub dedicated_coop_slot: String,
    pub saves_dir: PathBuf,
    pub peers: BTreeMap<u8, ConnectedPeer>,
    pub entities: BTreeMap<u64, EntityBubbleRecord>,
    next_peer_id: u8,
}

impl CoopCoordinator {
    pub fn new(
        session_key: [u8; 32],
        expected_parity: ModParityDigest,
        host_choice: HostProtagonistChoice,
        campaign_complete: bool,
        slot_name: &str,
        saves_dir: PathBuf,
    ) -> Self {
        let dedicated_coop_slot = if slot_name.starts_with("COOP_") {
            slot_name.to_owned()
        } else {
            format!("COOP_{slot_name}")
        };
        Self {
            session_key,
            expected_parity,
            host_choice,
            campaign_complete,
            dedicated_coop_slot,
            saves_dir,
            peers: BTreeMap::new(),
            entities: BTreeMap::new(),
            next_peer_id: 1,
        }
    }

    pub fn max_slots(&self) -> usize {
        if self.campaign_complete {
            COOP_MAX_SLOTS
        } else {
            CAMPAIGN_MAX_SLOTS
        }
    }

    /// Suppresses new unsynced ambient spawns when converging players are in `(220m..=350m]`.
    pub fn is_in_approach_corridor(a: Vec3, b: Vec3) -> bool {
        let d2 = a.dist_sq_2d(b);
        d2 > BUBBLE_ADOPT_RADIUS_M * BUBBLE_ADOPT_RADIUS_M
            && d2 <= BUBBLE_SUPPRESS_RADIUS_M * BUBBLE_SUPPRESS_RADIUS_M
    }

    /// Bidirectionally adopts/migrates entity authority within `220m` to the closest peer.
    pub fn arbitrate_entity_owner(&mut self, entity_id: u64, entity_pos: Vec3) -> Option<u8> {
        let max_d2 = BUBBLE_ADOPT_RADIUS_M * BUBBLE_ADOPT_RADIUS_M;
        let closest = self
            .peers
            .values()
            .filter_map(|p| {
                let d2 = p.pos.dist_sq_2d(entity_pos);
                (d2 <= max_d2).then_some((d2, p.peer_id))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)?;

        self.entities.insert(
            entity_id,
            EntityBubbleRecord {
                entity_id,
                owner_peer_id: closest,
                pos: entity_pos,
            },
        );
        Some(closest)
    }

    /// Consensual freeroam role-swap between `Lucia` and `Jason` (blocked during missions).
    pub fn swap_protagonist_roles(&mut self, on_mission: bool) -> bool {
        if on_mission {
            return false;
        }
        let mut p1 = None;
        let mut p2 = None;
        for (&pid, peer) in &self.peers {
            if peer.actor.is_campaign_protagonist() {
                if p1.is_none() {
                    p1 = Some(pid);
                } else if p2.is_none() {
                    p2 = Some(pid);
                }
            }
        }
        if let (Some(id1), Some(id2)) = (p1, p2) {
            let a1 = self.peers[&id1].actor;
            let a2 = self.peers[&id2].actor;
            self.peers.get_mut(&id1).expect("p1").actor = a2;
            self.peers.get_mut(&id2).expect("p2").actor = a1;
            true
        } else {
            false
        }
    }

    fn assign_actor_for_slot(&self, peer_count_after_join: usize) -> OwnerId {
        match peer_count_after_join {
            1 => self.host_choice.as_owner(),
            2 => self.host_choice.partner_owner(),
            3 => OwnerId::Associate3,
            _ => OwnerId::Associate4,
        }
    }

    /// Processes an incoming sealed UDP datagram and returns `(target_endpoint, sealed_frame)` replies.
    pub fn handle_datagram(
        &mut self,
        from_endpoint: &str,
        raw_frame: &[u8],
    ) -> Vec<(String, Vec<u8>)> {
        let Ok(msg) = open_message(raw_frame, &self.session_key) else {
            return Vec::new();
        };

        let mut replies = Vec::new();
        match msg {
            CoopMessage::HandshakeReq {
                peer_name, parity, ..
            } => {
                if parity != self.expected_parity {
                    let ack = CoopMessage::HandshakeAck {
                        accepted: false,
                        assigned_peer_id: 0,
                        assigned_actor: OwnerId::Lucia,
                        reason: "Mod/catalog parity mismatch".to_owned(),
                    };
                    if let Ok(frame) = seal_message(&ack, &self.session_key) {
                        replies.push((from_endpoint.to_owned(), frame));
                    }
                    return replies;
                }
                if self.peers.len() >= self.max_slots() {
                    let ack = CoopMessage::HandshakeAck {
                        accepted: false,
                        assigned_peer_id: 0,
                        assigned_actor: OwnerId::Lucia,
                        reason: "Session full for current campaign state".to_owned(),
                    };
                    if let Ok(frame) = seal_message(&ack, &self.session_key) {
                        replies.push((from_endpoint.to_owned(), frame));
                    }
                    return replies;
                }

                let peer_id = self.next_peer_id;
                self.next_peer_id += 1;
                let actor = self.assign_actor_for_slot(self.peers.len() + 1);
                self.peers.insert(
                    peer_id,
                    ConnectedPeer {
                        peer_id,
                        endpoint: from_endpoint.to_owned(),
                        peer_name,
                        actor,
                        pos: Vec3::ZERO,
                        vel: Vec3::ZERO,
                        wanted_stars: 0,
                        downed: false,
                    },
                );

                let ack = CoopMessage::HandshakeAck {
                    accepted: true,
                    assigned_peer_id: peer_id,
                    assigned_actor: actor,
                    reason: format!(
                        "{} joined slot {peer_id} on {}",
                        self.peers[&peer_id].peer_name, self.dedicated_coop_slot
                    ),
                };
                if let Ok(frame) = seal_message(&ack, &self.session_key) {
                    replies.push((from_endpoint.to_owned(), frame));
                }
            }
            CoopMessage::KinematicsUpdate {
                peer_id,
                actor,
                pos,
                vel,
                wanted_stars,
                downed,
            } => {
                if let Some(p) = self.peers.get_mut(&peer_id) {
                    p.actor = actor;
                    p.pos = pos;
                    p.vel = vel;
                    p.wanted_stars = wanted_stars;
                    p.downed = downed;
                }
                let fwd = CoopMessage::KinematicsUpdate {
                    peer_id,
                    actor,
                    pos,
                    vel,
                    wanted_stars,
                    downed,
                };
                if let Ok(frame) = seal_message(&fwd, &self.session_key) {
                    for (&pid, p) in &self.peers {
                        if pid != peer_id {
                            replies.push((p.endpoint.clone(), frame.clone()));
                        }
                    }
                }
            }
            CoopMessage::SaveSnapshotChunk {
                slot_name: _,
                payload_json,
            } => {
                let _ = fs::create_dir_all(&self.saves_dir);
                let out_path = Path::new(&self.saves_dir)
                    .join(format!("{}.vickimod.json", self.dedicated_coop_slot));
                let _ = fs::write(out_path, payload_json.as_bytes());
                let mirror = CoopMessage::SaveSnapshotChunk {
                    slot_name: self.dedicated_coop_slot.clone(),
                    payload_json,
                };
                if let Ok(frame) = seal_message(&mirror, &self.session_key) {
                    for p in self.peers.values() {
                        if p.endpoint != from_endpoint {
                            replies.push((p.endpoint.clone(), frame.clone()));
                        }
                    }
                }
            }
            other => {
                if let Ok(frame) = seal_message(&other, &self.session_key) {
                    for p in self.peers.values() {
                        if p.endpoint != from_endpoint {
                            replies.push((p.endpoint.clone(), frame.clone()));
                        }
                    }
                }
            }
        }
        replies
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_parity() -> ModParityDigest {
        ModParityDigest {
            game_build: "1.0.2.1".to_owned(),
            core_abi_version: 2,
            active_plugins: vec!["vickimod_interiors".into(), "vickimod_coop".into()],
            catalog_blake3_hex: "00".repeat(32),
        }
    }

    #[test]
    fn campaign_caps_at_2p_honors_host_choice_and_expands_to_4p_post_campaign() {
        let key = [0x11u8; 32];
        let dir = std::env::temp_dir().join("vickimod_coop_srv_test_cap");
        let _ = fs::remove_dir_all(&dir);
        let mut coord = CoopCoordinator::new(
            key,
            test_parity(),
            HostProtagonistChoice::Jason,
            false,
            "SARC0001",
            dir.clone(),
        );
        assert_eq!(coord.dedicated_coop_slot, "COOP_SARC0001");

        // Peer 1 (Host chooses Jason)
        let req1 = seal_message(
            &CoopMessage::HandshakeReq {
                peer_name: "Host".into(),
                parity: test_parity(),
                preferred_slot: None,
            },
            &key,
        )
        .unwrap();
        let rep1 = coord.handle_datagram("10.0.0.1:1001", &req1);
        let ack1 = open_message(&rep1[0].1, &key).unwrap();
        assert!(matches!(
            ack1,
            CoopMessage::HandshakeAck {
                accepted: true,
                assigned_actor: OwnerId::Jason,
                ..
            }
        ));

        // Peer 2 (Partner gets Lucia)
        let rep2 = coord.handle_datagram("10.0.0.2:1002", &req1);
        let ack2 = open_message(&rep2[0].1, &key).unwrap();
        assert!(matches!(
            ack2,
            CoopMessage::HandshakeAck {
                accepted: true,
                assigned_actor: OwnerId::Lucia,
                ..
            }
        ));

        // Peer 3 rejected during campaign
        let rep3 = coord.handle_datagram("10.0.0.3:1003", &req1);
        let ack3 = open_message(&rep3[0].1, &key).unwrap();
        assert!(matches!(
            ack3,
            CoopMessage::HandshakeAck {
                accepted: false,
                ..
            }
        ));

        // Post-campaign unlocks Associate3 & Associate4
        coord.campaign_complete = true;
        let rep3_ok = coord.handle_datagram("10.0.0.3:1003", &req1);
        let ack3_ok = open_message(&rep3_ok[0].1, &key).unwrap();
        assert!(matches!(
            ack3_ok,
            CoopMessage::HandshakeAck {
                accepted: true,
                assigned_actor: OwnerId::Associate3,
                ..
            }
        ));

        // Parity mismatch rejected
        let mut bad_parity = test_parity();
        bad_parity.core_abi_version = 99;
        let bad_req = seal_message(
            &CoopMessage::HandshakeReq {
                peer_name: "Bad".into(),
                parity: bad_parity,
                preferred_slot: None,
            },
            &key,
        )
        .unwrap();
        let bad_rep = coord.handle_datagram("10.0.0.4:1004", &bad_req);
        let bad_ack = open_message(&bad_rep[0].1, &key).unwrap();
        assert!(matches!(
            bad_ack,
            CoopMessage::HandshakeAck {
                accepted: false,
                ..
            }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn onesync_bubble_adoption_corridor_and_save_mirroring() {
        let key = [0x22u8; 32];
        let dir = std::env::temp_dir().join("vickimod_coop_srv_test_bubble");
        let _ = fs::remove_dir_all(&dir);
        let mut coord = CoopCoordinator::new(
            key,
            test_parity(),
            HostProtagonistChoice::Lucia,
            true,
            "COOP_MAIN",
            dir.clone(),
        );
        let req = seal_message(
            &CoopMessage::HandshakeReq {
                peer_name: "P".into(),
                parity: test_parity(),
                preferred_slot: None,
            },
            &key,
        )
        .unwrap();
        coord.handle_datagram("127.0.0.1:4001", &req);
        coord.handle_datagram("127.0.0.1:4002", &req);

        assert!(CoopCoordinator::is_in_approach_corridor(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(280.0, 0.0, 0.0)
        ));
        assert!(!CoopCoordinator::is_in_approach_corridor(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(180.0, 0.0, 0.0)
        ));

        // Move peer 1 to (0,0,0) and peer 2 to (150,0,0)
        let k1 = seal_message(
            &CoopMessage::KinematicsUpdate {
                peer_id: 1,
                actor: OwnerId::Lucia,
                pos: Vec3::ZERO,
                vel: Vec3::ZERO,
                wanted_stars: 0,
                downed: false,
            },
            &key,
        )
        .unwrap();
        let k2 = seal_message(
            &CoopMessage::KinematicsUpdate {
                peer_id: 2,
                actor: OwnerId::Jason,
                pos: Vec3::new(150.0, 0.0, 0.0),
                vel: Vec3::ZERO,
                wanted_stars: 0,
                downed: false,
            },
            &key,
        )
        .unwrap();
        coord.handle_datagram("127.0.0.1:4001", &k1);
        coord.handle_datagram("127.0.0.1:4002", &k2);

        // Entity at x=120 is closer to Peer 2 -> adopted by Peer 2
        assert_eq!(
            coord.arbitrate_entity_owner(9001, Vec3::new(120.0, 0.0, 0.0)),
            Some(2)
        );
        assert_eq!(coord.entities[&9001].entity_id, 9001);
        assert_eq!(coord.entities[&9001].owner_peer_id, 2);
        assert_eq!(coord.entities[&9001].pos.x, 120.0);

        // Role swap blocked on mission, allowed in freeroam
        assert!(!coord.swap_protagonist_roles(true));
        assert!(coord.swap_protagonist_roles(false));
        assert_eq!(coord.peers[&1].actor, OwnerId::Jason);
        assert_eq!(coord.peers[&2].actor, OwnerId::Lucia);

        // Save snapshot chunk writes COOP_MAIN.vickimod.json and mirrors to Peer 2
        let save = seal_message(
            &CoopMessage::SaveSnapshotChunk {
                slot_name: "IGNORED".into(),
                payload_json: "{\"ok\":true}".into(),
            },
            &key,
        )
        .unwrap();
        let mirrored = coord.handle_datagram("127.0.0.1:4001", &save);
        assert_eq!(mirrored.len(), 1);
        assert_eq!(mirrored[0].0, "127.0.0.1:4002");
        assert!(dir.join("COOP_MAIN.vickimod.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
