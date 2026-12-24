//! Local inspector navigation. The return point survives missing collision
//! at the destination and is discarded on a save switch.
use super::{GameplayEffect, InteriorProfile, UiInputSnapshot, Vec3, in_room, native_only};

#[derive(Debug, Clone, Default)]
pub(super) struct RoomAccess {
    placement: Option<u32>,
    selected: usize,
    visit: Option<(u32, usize, Vec3)>,
}

impl RoomAccess {
    #[cfg(test)]
    pub(super) fn visiting(&self) -> bool {
        self.visit.is_some()
    }

    pub(super) fn update(
        &mut self,
        site: Option<&InteriorProfile>,
        player: Vec3,
        on_mission: bool,
        controls: Option<&UiInputSnapshot>,
        effects: &mut Vec<GameplayEffect>,
    ) -> String {
        if on_mission {
            return "Room access unavailable during missions".to_owned();
        }
        if let Some((pid, number, origin)) = self.visit {
            if controls.is_some_and(|i| i.nav_confirm) {
                effects.push(GameplayEffect::TeleportPlayer(origin));
                self.visit = None;
                return format!("Returning from #{pid} room {number}");
            }
            return format!("Return from #{pid} room {number} [Enter]");
        }
        let Some(profile) = site.filter(|p| p.native_business() && !native_only(p)) else {
            return "Room access (approach a vanilla business)".to_owned();
        };
        let pid = profile.placement_id;
        if self.placement != Some(pid) {
            self.placement = Some(pid);
            self.selected = 0;
        }
        let rooms = business_rooms(profile);
        if rooms.is_empty() {
            return format!("Room access #{pid} (no usable rooms)");
        }
        self.selected %= rooms.len();
        if let Some(input) = controls {
            if input.nav_left {
                self.selected = (self.selected + rooms.len() - 1) % rooms.len();
            } else if input.nav_right {
                self.selected = (self.selected + 1) % rooms.len();
            } else if input.nav_confirm {
                let (number, pos) = rooms[self.selected];
                self.visit = Some((pid, number, player));
                effects.push(GameplayEffect::TeleportPlayer(pos));
                return format!("Return from #{pid} room {number} [Enter]");
            }
        }
        format!(
            "Room access #{pid} < Room {} > [Enter]",
            rooms[self.selected].0
        )
    }
}

/// Inspection only. Room boxes give us candidate floor positions but no
/// door handles or guarantee that a particular floor is walkable.
pub(super) fn business_rooms(profile: &InteriorProfile) -> Vec<(usize, Vec3)> {
    if !profile.native_business() || native_only(profile) {
        return Vec::new();
    }
    let tr = profile.transform;
    profile
        .rooms
        .iter()
        .enumerate()
        .filter_map(|(idx, room)| {
            let b = room.local_aabb;
            if (b.max.z - b.min.z) * tr.scale_z < 1.9 {
                return None;
            }
            let local = Vec3::new(
                (b.min.x + b.max.x) * 0.5 * tr.scale_xy,
                (b.min.y + b.max.y) * 0.5 * tr.scale_xy,
                b.min.z * tr.scale_z + 0.85,
            );
            let pos = tr.pos + tr.rot.conjugate().rotate_vec3(local);
            in_room(profile, pos, room).then_some((idx, pos))
        })
        .collect()
}
