//! Fast 2D spatial grid with 3D AABB two-ring velocity-lookahead queries.

use std::collections::HashMap;

use crate::math::{Aabb3, Vec3, lookahead_center};

#[derive(Debug, Clone)]
struct GridEntry {
    placement_id: u32,
    aabb: Aabb3,
}

#[derive(Debug, Clone, Default)]
pub struct RingQueryResult {
    /// Placements within `outer_radius` of `pos` OR `lookahead_center` (sorted ascending by distance).
    pub outer_prestream: Vec<(u32, f32)>,
    /// Placements within `inner_radius` of `pos` (sorted ascending by distance).
    pub inner_room_life: Vec<(u32, f32)>,
}

pub struct SpatialGrid2D {
    cell_size: f32,
    entries: Vec<GridEntry>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl SpatialGrid2D {
    pub fn new(cell_size: f32) -> Self {
        Self {
            cell_size: cell_size.max(16.0),
            entries: Vec::new(),
            cells: HashMap::new(),
        }
    }

    pub fn insert(&mut self, placement_id: u32, aabb: Aabb3) {
        let idx = self.entries.len();
        self.entries.push(GridEntry { placement_id, aabb });

        let min_cx = (aabb.min.x / self.cell_size).floor() as i32;
        let max_cx = (aabb.max.x / self.cell_size).floor() as i32;
        let min_cy = (aabb.min.y / self.cell_size).floor() as i32;
        let max_cy = (aabb.max.y / self.cell_size).floor() as i32;

        for cx in min_cx..=max_cx {
            for cy in min_cy..=max_cy {
                self.cells.entry((cx, cy)).or_default().push(idx);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn query_two_rings(
        &self,
        pos: Vec3,
        vel: Vec3,
        outer_radius: f32,
        inner_radius: f32,
        lookahead_secs: f32,
        max_lookahead_shift: f32,
    ) -> RingQueryResult {
        let look = lookahead_center(pos, vel, lookahead_secs, max_lookahead_shift);
        let mut seen = Vec::with_capacity(48);

        self.collect_cells(pos, outer_radius, &mut seen);
        if (look.x - pos.x).abs() > 1.0 || (look.y - pos.y).abs() > 1.0 {
            self.collect_cells(look, outer_radius, &mut seen);
        }
        seen.sort_unstable();
        seen.dedup();

        let mut result = RingQueryResult::default();
        for idx in seen {
            let entry = &self.entries[idx];
            let d_pos = entry.aabb.distance_to_point(pos);
            let d_look = entry.aabb.distance_to_point(look);
            let min_d = d_pos.min(d_look);

            if d_pos <= inner_radius {
                result.inner_room_life.push((entry.placement_id, d_pos));
            }
            if min_d <= outer_radius {
                result.outer_prestream.push((entry.placement_id, min_d));
            }
        }

        result
            .inner_room_life
            .sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        result
            .outer_prestream
            .sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        result
    }

    fn collect_cells(&self, center: Vec3, radius: f32, seen: &mut Vec<usize>) {
        let min_cx = ((center.x - radius) / self.cell_size).floor() as i32;
        let max_cx = ((center.x + radius) / self.cell_size).floor() as i32;
        let min_cy = ((center.y - radius) / self.cell_size).floor() as i32;
        let max_cy = ((center.y + radius) / self.cell_size).floor() as i32;

        for cx in min_cx..=max_cx {
            for cy in min_cy..=max_cy {
                if let Some(indices) = self.cells.get(&(cx, cy)) {
                    seen.extend_from_slice(indices);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_matches_brute_force_over_2590_leonida_placements() {
        let mut grid = SpatialGrid2D::new(128.0);
        let mut raw = Vec::with_capacity(2590);

        // Deterministic LCG across Leonida's [-13312..5120] x [-9728..11264] bounds.
        let mut seed: u64 = 0x51A0_0001;
        let mut next_f = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as f32) / ((u32::MAX >> 1) as f32)
        };

        for id in 0..2590u32 {
            let x = -13312.0 + next_f() * 18432.0;
            let y = -9728.0 + next_f() * 20992.0;
            let z = next_f() * 200.0;
            let aabb = Aabb3 {
                min: Vec3::new(x - 10.0, y - 10.0, z - 4.0),
                max: Vec3::new(x + 10.0, y + 10.0, z + 6.0),
            };
            grid.insert(id, aabb);
            raw.push((id, aabb));
        }

        let pos = Vec3::new(-1850.0, 5640.0, 35.0);
        let vel = Vec3::new(22.0, -15.0, -10.0);
        let res = grid.query_two_rings(pos, vel, 160.0, 45.0, 2.5, 160.0);
        let look = lookahead_center(pos, vel, 2.5, 160.0);

        let mut expected_outer = Vec::new();
        let mut expected_inner = Vec::new();
        for (id, aabb) in raw {
            let d_pos = aabb.distance_to_point(pos);
            let d_look = aabb.distance_to_point(look);
            let min_d = d_pos.min(d_look);
            if d_pos <= 45.0 {
                expected_inner.push((id, d_pos));
            }
            if min_d <= 160.0 {
                expected_outer.push((id, min_d));
            }
        }
        expected_inner.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        expected_outer.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

        assert_eq!(res.inner_room_life, expected_inner);
        assert_eq!(res.outer_prestream, expected_outer);
    }
}
