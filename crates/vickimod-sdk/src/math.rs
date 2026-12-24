//! 3D math, RAGE Z-up transforms, and velocity-lookahead helpers.

use serde::{Deserialize, Serialize};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    pub fn length_sq(self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn dist_sq_2d(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        dx * dx + dy * dy
    }

    pub fn distance(self, other: Self) -> f32 {
        (self - other).length()
    }
}

impl std::ops::Add for Vec3 {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl std::ops::Sub for Vec3 {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 1.0,
        }
    }
}

impl Quat {
    pub const fn conjugate(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    /// Rotates a vector `v` by this unit quaternion (`q * v * q^-1`).
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let qv = Vec3::new(self.x, self.y, self.z);
        let t = Vec3::new(
            2.0 * (qv.y * v.z - qv.z * v.y),
            2.0 * (qv.z * v.x - qv.x * v.z),
            2.0 * (qv.x * v.y - qv.y * v.x),
        );
        Vec3::new(
            v.x + self.w * t.x + (qv.y * t.z - qv.z * t.y),
            v.y + self.w * t.y + (qv.z * t.x - qv.x * t.z),
            v.z + self.w * t.z + (qv.x * t.y - qv.y * t.x),
        )
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Aabb3 {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb3 {
    pub fn distance_to_point(&self, p: Vec3) -> f32 {
        let dx = if p.x < self.min.x {
            self.min.x - p.x
        } else if p.x > self.max.x {
            p.x - self.max.x
        } else {
            0.0
        };
        let dy = if p.y < self.min.y {
            self.min.y - p.y
        } else if p.y > self.max.y {
            p.y - self.max.y
        } else {
            0.0
        };
        let dz = if p.z < self.min.z {
            self.min.z - p.z
        } else if p.z > self.max.z {
            p.z - self.max.z
        } else {
            0.0
        };
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlacementTransform {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale_xy: f32,
    pub scale_z: f32,
}

impl Default for PlacementTransform {
    fn default() -> Self {
        Self {
            pos: Vec3::default(),
            rot: Quat::default(),
            scale_xy: 1.0,
            scale_z: 1.0,
        }
    }
}

impl PlacementTransform {
    /// Computes an axis-aligned world bounding box from local interior bounds,
    /// using the conjugated placement quaternion (RAGE `CMloInstanceDef` convention).
    pub fn transform_local_aabb(&self, local: Aabb3) -> Aabb3 {
        let world_rot = self.rot.conjugate();
        let sx = self.scale_xy;
        let sz = self.scale_z;
        let xs = [local.min.x * sx, local.max.x * sx];
        let ys = [local.min.y * sx, local.max.y * sx];
        let zs = [local.min.z * sz, local.max.z * sz];

        let mut min = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut max = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);

        for &x in &xs {
            for &y in &ys {
                for &z in &zs {
                    let p = world_rot.rotate_vec3(Vec3::new(x, y, z)) + self.pos;
                    min.x = min.x.min(p.x);
                    min.y = min.y.min(p.y);
                    min.z = min.z.min(p.z);
                    max.x = max.x.max(p.x);
                    max.y = max.y.max(p.y);
                    max.z = max.z.max(p.z);
                }
            }
        }
        Aabb3 { min, max }
    }
}

/// Projects the player's current position forward along `vel * lookahead_secs`,
/// clamped to `max_shift` meters so high-speed driving or parachuting pre-streams
/// destination balcony/roof interiors before touchdown.
pub fn lookahead_center(pos: Vec3, vel: Vec3, lookahead_secs: f32, max_shift: f32) -> Vec3 {
    if lookahead_secs <= 0.0 || max_shift <= 0.0 {
        return pos;
    }
    let delta = vel.scale(lookahead_secs);
    let dist = delta.length();
    if dist <= 1e-4 {
        return pos;
    }
    let clamped = if dist > max_shift {
        delta.scale(max_shift / dist)
    } else {
        delta
    };
    pos + clamped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conjugate_quaternion_rotates_90deg_z() {
        let half = std::f32::consts::FRAC_PI_4;
        // Stored quaternion whose conjugate rotates +90° around Z.
        let stored = Quat {
            x: 0.0,
            y: 0.0,
            z: -half.sin(),
            w: half.cos(),
        };
        let rotated = stored.conjugate().rotate_vec3(Vec3::new(1.0, 0.0, 0.0));
        assert!(rotated.x.abs() < 1e-5);
        assert!((rotated.y - 1.0).abs() < 1e-5);
        assert!(rotated.z.abs() < 1e-5);
    }

    #[test]
    fn parachute_lookahead_reaches_highrise_balcony() {
        // Player gliding down at (-18, -12, -22) m/s toward a z = 164.9m penthouse balcony.
        let pos = Vec3::new(36.0, -864.0, 230.0);
        let vel = Vec3::new(-18.0, -12.0, -22.0);
        let projected = lookahead_center(pos, vel, 3.0, 160.0);
        let penthouse_box = Aabb3 {
            min: Vec3::new(-32.0, -915.0, 158.0),
            max: Vec3::new(-4.0, -885.0, 174.0),
        };
        assert!(penthouse_box.distance_to_point(pos) > 70.0);
        assert!(penthouse_box.distance_to_point(projected) < 12.0);
    }
}
