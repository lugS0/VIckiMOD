//! Convert scanner records to schema 1 interior profiles. Placement order is
//! significant: saves and elevator links refer to the IDs assigned in this pass.
mod activities;
mod geometry;
#[cfg(test)]
mod tests;
mod venue;

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, ensure};
use geometry::{Aabb, Point, Room, Transform};
use serde::Deserialize;
use serde_json::{Value, json};

fn or<'a, T: Deserialize<'a>>(value: &'a Value, default: T) -> Result<T> {
    if value.is_null() {
        Ok(default)
    } else {
        Ok(T::deserialize(value)?)
    }
}

fn items(value: &Value) -> Result<&[Value]> {
    if value.is_null() {
        Ok(&[])
    } else {
        value
            .as_array()
            .map(Vec::as_slice)
            .context("Expected array")
    }
}

fn profiles(catalog: &mut Value) -> Result<&mut [Value]> {
    let rows = catalog
        .get_mut("interiors")
        .and_then(Value::as_array_mut)
        .context("Expected interior profiles")?;
    ensure!(
        rows.iter().all(Value::is_object),
        "Expected interior objects"
    );
    Ok(rows)
}

fn hash(value: &Value) -> Result<u32> {
    match value.as_str() {
        Some(s) => Ok(s.parse()?),
        None => Ok(u32::deserialize(value)?),
    }
}

pub fn humanize(key: &str) -> String {
    let cleaned = key
        .replace("_GFA_BESPOKE", "")
        .replace("_BESPOKE", "")
        .replace("_GFA", "")
        .replace("_GF", "");
    let words = cleaned
        .split('_')
        .filter_map(|word| {
            let mut chars = word.chars();
            let first = chars.next()?.to_uppercase();
            Some(format!("{first}{}", chars.as_str().to_lowercase()))
        })
        .collect::<Vec<_>>();
    if words.is_empty() {
        key.to_owned()
    } else {
        words.join(" ")
    }
}

// Reused models can have different tenants. Resolve the title and entrance
// together, preferring distance to the box and then distance to its origin.
fn match_location<'a>(entry: &mut Value, lookup: &'a Value) -> Result<&'a str> {
    let key = hash(&entry["archetype_hash"])?.to_string();
    let mut title = lookup["location_lookup"][&key].as_str().unwrap_or_default();
    let candidates: Vec<Point> = or(&lookup["entry_points_by_hash"][&key], Vec::new())?;
    entry["entry_pos"] = entry["transform"]["pos"].clone();
    if !candidates.is_empty() {
        let bounds = Aabb::deserialize(&entry["world_aabb"])?;
        let origin = Point::deserialize(&entry["transform"]["pos"])?;
        let nearest = candidates
            .iter()
            .copied()
            .min_by(|&a, &b| {
                bounds
                    .distance(a)
                    .total_cmp(&bounds.distance(b))
                    .then_with(|| origin.distance(a).total_cmp(&origin.distance(b)))
            })
            .context("Missing location")?;
        if bounds.distance(nearest) > 45.0 {
            return Ok("");
        }
        entry["entry_pos"] = json!(nearest);
        // The reference uses a dictionary keyed by (hash, x, y, z); if two
        // points coincide, its last title wins even when explicitly empty.
        if let Some(i) = candidates.iter().rposition(|p| *p == nearest)
            && let Some(name) = lookup["titles_by_hash"][&key][i].as_str()
        {
            title = name;
        }
    }
    let title = title.trim();
    Ok(if title.eq_ignore_ascii_case("INVALID") {
        ""
    } else {
        title
    })
}

fn preserve(entry: &Value) -> bool {
    matches!(
        entry["category"].as_str(),
        None | Some("unknown_unlisted" | "keypad_garage")
    ) || entry["preserve_native_keypad"] == true
}

fn elevators(entries: &mut [Value]) -> Result<()> {
    // Keep the scan order for ties on the same floor. Native puzzle entrances
    // and unknowns are excluded both here and when enriching old catalogs.
    let mut targets = Vec::new();
    for entry in entries.iter().filter(|e| !preserve(e)) {
        targets.push((
            hash(&entry["placement_id"])?,
            Point::deserialize(&entry["transform"]["pos"])?,
        ));
    }
    targets.sort_by(|a, b| {
        a.1.z
            .partial_cmp(&b.1.z)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for entry in entries {
        if preserve(entry) || entry["elevator_priority"] != "physical_stairs_or_balcony" {
            continue;
        }
        let origin = Point::deserialize(&entry["transform"]["pos"])?;
        let stops: Vec<_> = targets
            .iter()
            .filter_map(|(target, p)| {
                if (origin.z - p.z).abs() < 3.5 || (origin.x - p.x).hypot(origin.y - p.y) > 22.0 {
                    return None;
                }
                let label = if p.z > origin.z { "Floor" } else { "Lower" };
                Some(json!({
                    "floor_label": format!("{label} (z={:.0}m)", p.z),
                    "target_placement_id": target, "arrival_pos": p,
                }))
            })
            .collect();
        if !stops.is_empty() {
            entry["elevator_priority"] = "synthetic_fallback".into();
            entry["elevator_stops"] = Value::Array(stops);
        }
    }
    Ok(())
}

pub fn build(summary: &Value) -> Result<Value> {
    ensure!(summary.is_object(), "Expected a scan summary");
    let fixes = geometry::corrections()?;
    let mut archetypes = HashMap::new();
    for arch in items(&summary["archetypes"])? {
        archetypes.insert(hash(&arch["name"])?, arch);
    }
    let mut entries = Vec::new();
    for placement in items(&summary["placements"])? {
        let id = hash(&placement["archetype"])?;
        let Some(&arch) = archetypes.get(&id) else {
            continue;
        };
        let rooms = items(&arch["rooms"])?;
        if rooms.is_empty() {
            continue;
        }
        let rooms = rooms
            .iter()
            .map(Room::from_source)
            .collect::<Result<Vec<_>>>()?;
        let tr = Transform::from_source(placement)?;
        let bounds = Aabb::from_source(arch)?.world(tr)?;
        let priority = if arch["has_native_elevator"] == true {
            "native_moving_cab"
        } else {
            "physical_stairs_or_balcony"
        };
        let sets =
            |field: &str| -> Result<Vec<u32>> { items(&arch[field])?.iter().map(hash).collect() };
        let mut entry = json!({
            "placement_id": entries.len() + 1, "archetype_hash": id,
            "transform": tr, "world_aabb": bounds,
            "elevator_priority": priority, "elevator_stops": [],
            "entity_sets": sets("default_entity_sets")?,
            "conflicting_entity_sets": sets("conflicting_entity_sets")?,
            "rooms": rooms,
        });
        geometry::correct(&mut entry, &fixes)?;
        let title = match_location(&mut entry, summary)?;
        let tags = or::<Vec<&str>>(&arch["tags"], Vec::new())?;
        venue::apply(
            &mut entry,
            arch["key_name"].as_str().unwrap_or_default(),
            &tags,
            title,
            arch["has_balcony"] == true,
        )?;
        entries.push(entry);
    }
    elevators(&mut entries)?;
    let mut catalog = json!({"schema_version": 1, "game_build": "1.0.2.1"});
    catalog["interiors"] = Value::Array(entries);
    enrich(&mut catalog, false)?;
    Ok(catalog)
}

pub fn enrich(catalog: &mut Value, regenerate: bool) -> Result<()> {
    let fixes = geometry::corrections()?;
    let rows = profiles(catalog)?;
    let native = rows
        .iter()
        .filter(|e| preserve(e))
        .map(|e| hash(&e["placement_id"]))
        .collect::<Result<HashSet<_>>>()?;
    for entry in rows {
        geometry::correct(entry, &fixes)?;
        let excluded = native.contains(&hash(&entry["placement_id"])?);
        let mut keep = Vec::new();
        for stop in items(&entry["elevator_stops"])? {
            if !excluded && !native.contains(&hash(&stop["target_placement_id"])?) {
                keep.push(stop.clone());
            }
        }
        if keep.is_empty() && entry["elevator_priority"] == "synthetic_fallback" {
            entry["elevator_priority"] = "physical_stairs_or_balcony".into();
        }
        entry["elevator_stops"] = Value::Array(keep);
        if excluded || entry["category"] == "native_business" {
            entry["loot_spawns"] = json!([]);
            entry["prop_anchors"] = json!([]);
            entry["npc_schedules"] = json!([]);
            entry["has_commercial_alarm"] = false.into();
            if excluded {
                entry["entity_sets"] = json!([]);
                entry["has_balcony_or_roof_entry"] = false.into();
                entry["is_fence_or_pawn"] = false.into();
            }
        } else {
            activities::populate(entry, regenerate)?;
        }
    }
    Ok(())
}

/// Refresh names and activity profiles without renumbering saved placements.
pub fn refresh(catalog: &mut Value, locations: &Value) -> Result<()> {
    let fixes = geometry::corrections()?;
    for entry in profiles(catalog)? {
        geometry::correct(entry, &fixes)?;
        let title = match_location(entry, locations)?;
        let key = hash(&entry["archetype_hash"])?.to_string();
        let model = locations["key_names"][&key].as_str().unwrap_or_default();
        let balcony = entry["has_balcony_or_roof_entry"] == true;
        venue::apply(entry, model, &[], title, balcony)?;
    }
    enrich(catalog, true)
}

pub fn review(catalog: &Value) -> Result<Value> {
    let entries = catalog["interiors"]
        .as_array()
        .context("Expected interior profiles")?;
    Ok(entries
        .iter()
        .filter(|row| row["category"] == "unknown_unlisted")
        .map(|row| {
            json!({
                "placement_id": row["placement_id"], "archetype_hash": row["archetype_hash"],
                "display_name": row["display_name"], "pos": row["transform"]["pos"],
            })
        })
        .collect())
}
