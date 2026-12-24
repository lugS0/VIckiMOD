use crate::engine::{InteriorsEngine, LIMBO_JOAAT, native_only};
use vickimod_sdk::abi::{MAX_VENUE_QUADS, VENUE_MAP_SIZE, VenueQuadV1};
use vickimod_sdk::catalog::VenueCategory;
use vickimod_sdk::math::Vec3;

fn color(category: VenueCategory) -> Option<[u8; 3]> {
    use VenueCategory::*;
    Some(match category {
        HighSecurityBank => [112, 224, 143],
        GangCompound | IllegalShopFront => [255, 210, 72],
        PublicCommercial => [92, 201, 242],
        PrivateResidence | PenthouseHighRise => [195, 153, 247],
        IndustrialWarehouse => [244, 154, 89],
        NativeBusiness | KeypadGarage | UnknownUnlisted => return None,
    })
}

/// Outdoors, draw the union of nearby room footprints. Indoors, zoom to
/// the active placement and slice rooms at the player's elevation.
pub fn project(engine: &InteriorsEngine, player: Vec3, active: Option<u32>) -> Vec<VenueQuadV1> {
    let radius = if active.is_some() { 22.0 } else { 70.0 };
    let pixels_per_m = VENUE_MAP_SIZE as f32 / (2.0 * radius);
    let mut quads = Vec::new();
    for pid in engine.nearby_candidates(player, radius) {
        let Some(p) = engine.profile(pid) else {
            continue;
        };
        if native_only(p) || active.is_some_and(|id| id != pid) {
            continue;
        }
        let Some(rgb) = color(p.category) else {
            continue;
        };
        let tr = p.transform;
        let local_z = tr.rot.rotate_vec3(player - tr.pos).z / tr.scale_z;
        for r in &p.rooms {
            let lo = r.local_aabb.min;
            let hi = r.local_aabb.max;
            if matches!(r.name_hash, 0 | LIMBO_JOAAT)
                || !(lo.x < hi.x && lo.y < hi.y && lo.z < hi.z && tr.scale_z > 0.0)
                || (local_z - local_z.clamp(lo.z, hi.z)).abs() * tr.scale_z
                    > if active.is_some() { 0.0 } else { 5.0 }
            {
                continue;
            }
            let points = [(lo.x, lo.y), (lo.x, hi.y), (hi.x, hi.y), (hi.x, lo.y)].map(|(x, y)| {
                let v = Vec3::new(x * tr.scale_xy, y * tr.scale_xy, lo.z * tr.scale_z);
                let delta = tr.pos + tr.rot.conjugate().rotate_vec3(v) - player;
                [
                    (delta.x * pixels_per_m).round() as i16,
                    (-delta.y * pixels_per_m).round() as i16,
                ]
            });
            quads.push(VenueQuadV1 { points, rgb });
            if quads.len() == MAX_VENUE_QUADS {
                return quads;
            }
        }
    }
    quads
}
