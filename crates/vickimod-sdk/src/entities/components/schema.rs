use super::*;
use crate::{hash::murmur3_x64_64_ci, loot::FILLABLE_BAG, loot_spawn::trial::ITEMS};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct World {
    version: u32,
    placements: Vec<Row>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    name: String,
    model: String,
    offset: [f32; 3],
    heading: f32,
    radius: f32,
    respawn_ms: Option<u32>,
    label: String,
    access: String,
    actor: Option<u8>,
    owner: Option<u8>,
    grants: Option<Vec<u8>>,
    payment: Option<Payment>,
    loot: Option<Vec<Item>>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payment {
    method: String,
    amount: i64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    item: u32,
    count: u32,
}
impl Row {
    fn policy(&self) -> Option<Policy> {
        match (
            self.access.as_str(),
            self.actor,
            self.owner,
            &self.grants,
            &self.payment,
        ) {
            ("anyone", None, None, None, None) => Some(Policy::Anyone),
            ("actor", Some(a @ 0..=1), None, None, None) => Some(Policy::Actor(a)),
            ("owner", None, Some(a @ 0..=1), None, None) => Some(Policy::Owner(a)),
            ("owner", None, None, None, Some(p)) if (1..=1_000_000).contains(&p.amount) => {
                let method = match p.method.as_str() {
                    "cash" => Method::Cash,
                    "checking" => Method::Checking,
                    _ => return None,
                };
                Some(Policy::Paid(method, p.amount))
            }
            ("grant", None, None, Some(actors), None) => {
                let mut mask = 0;
                for &actor in actors {
                    if actor > 1 || mask & (1 << actor) != 0 {
                        return None;
                    }
                    mask |= 1 << actor;
                }
                Some(Policy::Grant(mask))
            }
            _ => None,
        }
    }
}
fn bag(items: &[Item]) -> Result<Manifest, &'static str> {
    let mut m = Manifest {
        model_item: FILLABLE_BAG,
        ..Default::default()
    };
    for row in items {
        let i = ITEMS
            .iter()
            .position(|(item, _)| row.item == *item)
            .ok_or("unsupported item")?;
        if m.counts[i] != 0 || row.count == 0 {
            return Err("duplicate or empty stack");
        }
        m.counts[i] = row.count;
    }
    m.valid().then_some(m).ok_or("invalid bag contents")
}
fn identifier(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_lowercase())
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
fn label(value: &str) -> bool {
    (1..=48).contains(&value.len())
        && value.trim() == value
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_'.,!?$()".contains(&b))
}

/// Compile a bounded v1 scene. Offsets are right, forward and up in metres.
/// Only the caller can resolve a symbolic name to a trusted native model.
pub fn compile(
    bytes: &[u8],
    anchor: Vec3,
    heading: f32,
    mut resolve: impl FnMut(&str) -> Option<u64>,
) -> Result<Vec<Site>, &'static str> {
    if bytes.len() > 16384
        || !heading.is_finite()
        || anchor.x.abs() >= 15000.
        || anchor.y.abs() >= 15000.
        || !(-200.0..2000.).contains(&anchor.z)
    {
        return Err("invalid anchor or file size");
    }
    let world: World = serde_json::from_slice(bytes).map_err(|_| "invalid site JSON")?;
    if world.version != 1 || !(1..=32).contains(&world.placements.len()) {
        return Err("unsupported version or site count");
    }
    let mut keys = HashSet::new();
    let (s, c) = heading.to_radians().sin_cos();
    world
        .placements
        .into_iter()
        .map(|row| {
            if row.name.len() > 63
                || !row.name.split('.').all(identifier)
                || row.model.len() > 63
                || !identifier(&row.model)
                || !label(&row.label)
                || !(0.0 < row.radius && row.radius <= 8.0)
                || row.heading.abs() > 360.
                || row.offset.iter().any(|v| v.abs() > 10000.)
                || row.respawn_ms.is_some_and(|ms| ms > 86_400_000)
            {
                return Err("invalid site fields");
            }
            let key = murmur3_x64_64_ci(&row.name);
            if !keys.insert(key) {
                return Err("duplicate site");
            }
            let policy = row.policy().ok_or("invalid site access")?;
            let bag = row.loot.as_deref().map(bag).transpose()?;
            let model = resolve(&row.model).ok_or("unregistered model")?;
            let [right, forward, up] = row.offset;
            let placement = Placement {
                key,
                model,
                point: anchor + Vec3::new(c * right - s * forward, s * right + c * forward, up),
                heading: (heading + row.heading).rem_euclid(360.),
                radius: row.radius,
                frozen: true,
                respawn_ms: row.respawn_ms,
                consumed: false,
                cooldown_ms: 0,
            };
            if !placement.valid() {
                return Err("invalid placement");
            }
            // Bind saves to semantic configuration, including the resolved model.
            // Do not fingerprint trigonometric output, which varies by platform.
            let normalized = serde_json::to_vec(&(1, &row, model, anchor, heading))
                .map_err(|_| "invalid site")?;
            let mut fingerprint = [0; 16];
            fingerprint.copy_from_slice(&blake3::hash(&normalized).as_bytes()[..16]);
            Ok(Site {
                name: row.name,
                label: row.label,
                placement,
                policy,
                bag,
                fingerprint,
            })
        })
        .collect()
}
