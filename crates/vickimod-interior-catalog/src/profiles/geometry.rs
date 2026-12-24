//! The source quaternion maps world to local coordinates. Keep all intermediate
//! arithmetic in f64, including room centers and AABBs, until the SDK loads JSON.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(super) const LIMBO: u32 = 0xe69e_4c84;

#[derive(Clone, Copy, Default, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Point {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl From<[f64; 3]> for Point {
    fn from([x, y, z]: [f64; 3]) -> Self {
        Self { x, y, z }
    }
}

impl Point {
    pub fn distance(self, b: Point) -> f64 {
        (self.x - b.x).hypot(self.y - b.y).hypot(self.z - b.z)
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Rotation {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}

impl Rotation {
    fn conjugate(self) -> Self {
        let Self { x, y, z, w } = self;
        Self {
            x: -x,
            y: -y,
            z: -z,
            w,
        }
    }

    fn rotate(self, v: Point) -> Point {
        let Self { x, y, z, w } = self;
        let tx = 2.0 * (y * v.z - z * v.y);
        let ty = 2.0 * (z * v.x - x * v.z);
        let tz = 2.0 * (x * v.y - y * v.x);
        Point {
            x: v.x + w * tx + (y * tz - z * ty),
            y: v.y + w * ty + (z * tx - x * tz),
            z: v.z + w * tz + (x * ty - y * tx),
        }
    }
}

fn identity() -> Rotation {
    Rotation {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct Transform {
    pub pos: Point,
    rot: Rotation,
    scale_xy: f64,
    scale_z: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            pos: Point::default(),
            rot: identity(),
            scale_xy: 1.0,
            scale_z: 1.0,
        }
    }
}

impl Transform {
    // The reference enrichment path accepts partially populated transform
    // objects. Keep these per-axis defaults separate from archive decoding.
    pub fn from_existing(value: &Value) -> Result<Self> {
        let p = &value["pos"];
        let r = &value["rot"];
        Ok(Self {
            pos: Point {
                x: super::or(&p["x"], 0.0)?,
                y: super::or(&p["y"], 0.0)?,
                z: super::or(&p["z"], 0.0)?,
            },
            rot: Rotation {
                x: super::or(&r["x"], 0.0)?,
                y: super::or(&r["y"], 0.0)?,
                z: super::or(&r["z"], 0.0)?,
                w: super::or(&r["w"], 1.0)?,
            },
            scale_xy: super::or(&value["scale_xy"], 1.0)?,
            scale_z: super::or(&value["scale_z"], 1.0)?,
        })
    }

    pub fn from_source(pl: &Value) -> Result<Self> {
        Ok(Self {
            pos: super::or(&pl["position"], Point::default())?,
            rot: super::or(&pl["rotation"], identity())?,
            scale_xy: super::or(&pl["scale_xy"], 1.0)?,
            scale_z: super::or(&pl["scale_z"], 1.0)?,
        })
    }

    fn world(self, x: f64, y: f64, z: f64) -> Point {
        let v = self.rot.conjugate().rotate(Point {
            x: x * self.scale_xy,
            y: y * self.scale_xy,
            z: z * self.scale_z,
        });
        Point {
            x: v.x + self.pos.x,
            y: v.y + self.pos.y,
            z: v.z + self.pos.z,
        }
    }

    pub fn heading(self) -> f64 {
        let Rotation { x, y, z, w } = self.rot.conjugate();
        // System atan2 differs in the last bits on musl. Use a portable
        // implementation, then convert radians to degrees as in Python.
        let angle = fpmath::atan2(2.0 * (w * z + x * y), 1.0 - 2.0 * (y * y + z * z));
        angle.to_degrees().rem_euclid(360.0)
    }

    pub fn centers(self, rooms: &[Room], height: f64) -> Vec<Point> {
        let mut centers: Vec<_> = rooms
            .iter()
            .filter(|room| room.name_hash != LIMBO)
            .take(4)
            .map(|room| {
                let Aabb { min, max } = room.local_aabb;
                self.world(0.5 * (min.x + max.x), 0.5 * (min.y + max.y), min.z + height)
            })
            .collect();
        if centers.is_empty() {
            centers.push(Point {
                z: self.pos.z + 0.5,
                ..self.pos
            });
        }
        centers
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub(super) struct Aabb {
    min: Point,
    max: Point,
}

impl Aabb {
    pub fn from_source(arch: &Value) -> Result<Self> {
        Ok(Self {
            min: super::or(&arch["bb_min"], [-5.0, -5.0, -3.0].into())?,
            max: super::or(&arch["bb_max"], [5.0, 5.0, 3.0].into())?,
        })
    }

    fn empty() -> Self {
        Self {
            min: [f64::INFINITY; 3].into(),
            max: [f64::NEG_INFINITY; 3].into(),
        }
    }

    fn include_min(&mut self, p: Point) {
        self.min.x = self.min.x.min(p.x);
        self.min.y = self.min.y.min(p.y);
        self.min.z = self.min.z.min(p.z);
    }

    fn include_max(&mut self, p: Point) {
        self.max.x = self.max.x.max(p.x);
        self.max.y = self.max.y.max(p.y);
        self.max.z = self.max.z.max(p.z);
    }

    pub fn world(self, tr: Transform) -> Result<Self> {
        let mut bounds = Self::empty();
        for x in [self.min.x, self.max.x] {
            for y in [self.min.y, self.max.y] {
                for z in [self.min.z, self.max.z] {
                    let p = tr.world(x, y, z);
                    ensure!(
                        p.x.is_finite() && p.y.is_finite() && p.z.is_finite(),
                        "Non-finite world point"
                    );
                    bounds.include_min(p);
                    bounds.include_max(p);
                }
            }
        }
        Ok(bounds)
    }

    pub fn distance(self, p: Point) -> f64 {
        let gap = |a: f64, x: f64, b: f64| (a - x).max(0.0).max(x - b);
        let dx = gap(self.min.x, p.x, self.max.x);
        let dy = gap(self.min.y, p.y, self.max.y);
        let dz = gap(self.min.z, p.z, self.max.z);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Room {
    pub name_hash: u32,
    #[serde(default)]
    room_key_hash: u32,
    local_aabb: Aabb,
    #[serde(default)]
    restricted: bool,
}

impl Room {
    pub fn from_source(room: &Value) -> Result<Self> {
        let (name_hash, min, max, room_key_hash) = if room.is_array() {
            (
                u32::deserialize(&room[0])?,
                Point::deserialize(&room[1])?,
                Point::deserialize(&room[2])?,
                super::or(&room[3], 0)?,
            )
        } else {
            ensure!(room.is_object(), "Expected room array or object");
            (
                super::or(&room["name"], 0)?,
                super::or(&room["bb_min"], [-2.0; 3].into())?,
                super::or(&room["bb_max"], [2.0; 3].into())?,
                super::or(&room["room_key"], 0)?,
            )
        };
        Ok(Self {
            name_hash,
            room_key_hash,
            local_aabb: Aabb { min, max },
            restricted: false,
        })
    }
}

#[derive(Deserialize)]
pub(super) struct Correction {
    archetype_hash: u32,
    position: Point,
    source_rotation: Rotation,
}

pub(super) fn corrections() -> Result<Vec<Correction>> {
    Ok(serde_json::from_str(include_str!(
        "../../../../catalog/placement_corrections.json"
    ))?)
}

// Match the source transform so corrections survive ID and title changes.
// Rebuild the bounds from the physical rooms so they cover the rotated ends.
pub(super) fn correct(entry: &mut Value, fixes: &[Correction]) -> Result<()> {
    for fix in fixes {
        if entry["archetype_hash"] != fix.archetype_hash {
            continue;
        }
        ensure!(
            entry["transform"].is_object(),
            "Missing placement transform"
        );
        let mut tr = Transform::deserialize(&entry["transform"])?;
        let src = fix.source_rotation;
        let delta = (tr.rot.x - src.x)
            .hypot(tr.rot.y - src.y)
            .hypot(tr.rot.z - src.z)
            .hypot(tr.rot.w - src.w);
        if tr.pos.distance(fix.position) > 0.01 || delta > 1e-5 {
            continue;
        }
        let mut bounds = Aabb::empty();
        for room in super::items(&entry["rooms"])? {
            if !matches!(u32::deserialize(&room["name_hash"])?, 0 | LIMBO) {
                let aabb = Aabb::deserialize(&room["local_aabb"])?;
                bounds.include_min(aabb.min);
                bounds.include_max(aabb.max);
            }
        }
        if bounds.min.x.is_finite() {
            tr.rot = tr.rot.conjugate();
            entry["transform"]["rot"] = serde_json::to_value(tr.rot)?;
            entry["world_aabb"] = serde_json::to_value(bounds.world(tr)?)?;
        }
        break;
    }
    Ok(())
}
