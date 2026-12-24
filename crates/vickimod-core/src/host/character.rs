//! Campaign identity is live evidence, never a field restored from a save.
use super::CoreHost;
use vickimod_sdk::{abi::PlayerKinematics, state::OwnerId};

#[derive(Default)]
pub(super) struct Tracker {
    previous: Option<u32>,
    confirmed: Option<OwnerId>,
    sampled: bool,
}

impl Tracker {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    // Require two consecutive valid samples after a load or character change.
    // Withdraw the old identity on the first mismatch, including an unknown hash.
    fn observe(&mut self, hash: Option<u32>) -> bool {
        let actor = match hash {
            Some(0x072B_3FF4) => Some(OwnerId::Jason),
            Some(0xD058_819F) => Some(OwnerId::Lucia),
            _ => None,
        };
        let previous = self.confirmed;
        let changed = !self.sampled || self.previous != hash;
        self.sampled = true;
        self.previous = hash;
        self.confirmed = if changed { None } else { actor };
        changed || previous != self.confirmed
    }
}

impl CoreHost {
    pub(crate) fn economy_subject(&self) -> Option<(OwnerId, &str)> {
        if !self.kinematics.valid
            || (super::save_events::requested() && !super::save_events::current())
        {
            return None;
        }
        Some((self.character.confirmed?, &self.active_slot))
    }

    pub(crate) fn observe_character(&mut self, hash: Option<u32>) {
        if !self.character.observe(hash) {
            return;
        }
        crate::economy::accounts::invalidate();
        if let Some(actor) = self.character.confirmed {
            self.kinematics.active_actor = actor as u8;
        }
        if self.validation_started {
            let source = hash.map_or_else(|| "missing".to_string(), |h| format!("{h:08X}"));
            self.log(
                2,
                &format!(
                    "protagonist slot={} hash={source} confirmed={:?}",
                    self.active_slot, self.character.confirmed
                ),
            );
            if let Some(actor) = self.character.confirmed {
                self.trace_wallet("selected", actor);
            }
        }
    }

    pub(super) fn trace_wallet(&self, action: &str, actor: OwnerId) {
        if self.validation_started && !super::save_events::synchronized() {
            let (dirty, buckme) = self.get_wallet(actor);
            self.log(
                2,
                &format!(
                    "wallet slot={} action={action} actor={actor:?} dirty={dirty} buckme={buckme}",
                    self.active_slot
                ),
            );
        }
    }

    pub(super) fn player_sample(&self) -> PlayerKinematics {
        let mut sample = self.kinematics;
        if self.title_base != 0 && self.character.confirmed.is_none() {
            sample.valid = false;
            sample.inside_interior_collision = false;
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vickimod_sdk::{hash::joaat_ci, math::Vec3, state::SidecarSaveFile};

    #[test]
    fn requires_fresh_campaign_identity_across_switches_and_loads() {
        let mut host = CoreHost::new(Default::default());
        host.title_base = 1;
        let jason = Some(joaat_ci("player_jason"));
        let lucia = Some(joaat_ci("player_lucia"));
        host.update_kinematics(Some(Vec3::ZERO), 0.1);
        assert!(!host.player_sample().valid);
        for hash in [None, Some(0), Some(42), jason, lucia, jason] {
            host.observe_character(hash);
            assert!(!host.player_sample().valid);
        }
        host.observe_character(jason);
        host.set_active_actor(OwnerId::Lucia);
        assert!(host.player_sample().valid);
        assert_eq!(host.player_sample().active_actor, OwnerId::Jason as u8);
        host.observe_character(lucia);
        assert!(!host.player_sample().valid);
        host.observe_character(lucia);
        assert!(host.player_sample().valid);
        assert_eq!(host.player_sample().active_actor, OwnerId::Lucia as u8);
        host.observe_character(None);
        assert!(!host.player_sample().valid);
        host.observe_character(jason);
        host.install_sidecar("SARC0002", SidecarSaveFile::new("SARC0002"));
        host.update_kinematics(Some(Vec3::ZERO), 0.1);
        host.observe_character(jason);
        assert!(!host.player_sample().valid);
        host.observe_character(jason);
        assert!(host.player_sample().valid);
        host.advance_sample_age(0.25);
        host.advance_sample_age(0.25);
        host.advance_sample_age(0.1);
        host.update_kinematics(Some(Vec3::ZERO), 0.1);
        assert!(!host.player_sample().valid);
    }
}
