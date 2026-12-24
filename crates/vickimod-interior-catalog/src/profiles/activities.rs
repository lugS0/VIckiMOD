//! Derive loot, furniture anchors, and NPC shifts from each placement's local rooms.
use anyhow::Result;
use serde_json::{Value, json};

use super::geometry::{Room, Transform};
use super::or;

fn loot(category: &str, tr: Transform, rooms: &[Room]) -> Value {
    let kinds: &[(&str, u32)] = match category {
        "high_security_bank" => &[
            ("safe", 45000),
            ("jewelry", 12000),
            ("loose_cash", 6500),
            ("ammo", 2500),
        ],
        "gang_compound" | "illegal_shop_front" => &[
            ("drug_brick", 8500),
            ("safe", 18000),
            ("ammo", 2200),
            ("medical_snack", 900),
        ],
        "penthouse_high_rise" => &[
            ("jewelry", 14000),
            ("safe", 25000),
            ("loose_cash", 4500),
            ("medical_snack", 1200),
        ],
        "public_commercial" => &[("loose_cash", 1800), ("safe", 7500), ("medical_snack", 600)],
        "private_residence" => &[
            ("jewelry", 3500),
            ("loose_cash", 1400),
            ("medical_snack", 500),
            ("safe", 6000),
        ],
        _ => &[
            ("loose_cash", 1500),
            ("ammo", 1200),
            ("jewelry", 2500),
            ("medical_snack", 500),
        ],
    };
    tr.centers(rooms, 0.85).iter().enumerate().map(|(i, point)| {
        let (kind, value) = kinds[i % kinds.len()];
        json!({"slot_index": i, "kind": kind, "prop_hash": 0, "pos": point, "base_value": value})
    }).collect()
}

fn anchors(category: &str, tr: Transform, rooms: &[Room]) -> Value {
    let centers = tr.centers(rooms, 0.6);
    let kinds: &[&str] = match category {
        "private_residence" | "penthouse_high_rise" => {
            &["sleep_bed", "wardrobe_mirror", "radio_toggle", "sit"]
        }
        "public_commercial" => &["sit", "radio_toggle", "wardrobe_mirror"],
        _ => &["sit", "radio_toggle"],
    };
    let heading = tr.heading();
    kinds
        .iter()
        .take(centers.len().max(2))
        .enumerate()
        .map(|(i, kind)| {
            let mut pos = centers[i % centers.len()];
            pos.x += if i % 2 == 0 { 1.2 } else { -1.2 };
            pos.y += if i < 2 { 0.8 } else { -0.8 };
            json!({"kind": kind, "prop_hash": 0, "pos": pos, "heading_deg": heading})
        })
        .collect()
}

fn schedules(category: &str, open: u8, close: u8, tr: Transform, rooms: &[Room]) -> Value {
    let centers = tr.centers(rooms, 0.9);
    let shifts: &[(&str, u8, u8)] = match category {
        "high_security_bank" => &[
            ("clerk", 9, 17),
            ("armed_guard", 9, 17),
            ("armed_guard", 17, 9),
        ],
        "gang_compound" | "illegal_shop_front" => &[("gang_member", 0, 0), ("armed_guard", 0, 0)],
        "public_commercial" if open == close => &[("clerk", 0, 0), ("patron", 0, 0)],
        "public_commercial" => &[
            ("clerk", open, close),
            ("patron", open, close),
            ("janitor", close, (close % 24 + 2) % 24),
        ],
        "private_residence" | "penthouse_high_rise" => &[("resident", 19, 8)],
        "industrial_warehouse" => &[("clerk", 7, 19), ("armed_guard", 19, 7)],
        _ => &[("janitor", 10, 18)],
    };
    shifts
        .iter()
        .enumerate()
        .map(|(i, (role, start, end))| {
            json!({"role": role, "ped_model_hash": 0, "start_hour": start, "end_hour": end,
               "spawn_pos": centers[i % centers.len()], "scenario_hash": 0})
        })
        .collect()
}

pub(super) fn populate(entry: &mut Value, regenerate: bool) -> Result<()> {
    // Older catalogs may omit the transform or individual transform fields.
    let tr = Transform::from_existing(&entry["transform"])?;
    let rooms: Vec<Room> = or(&entry["rooms"], Vec::new())?;
    let category = entry["category"].as_str().unwrap_or_default();
    let open = or(&entry["open_hour"], 8)?;
    let close = or(&entry["close_hour"], 20)?;
    let always_open =
        category == "public_commercial" && open == close && entry["has_commercial_alarm"] != true;
    let spawns = if always_open {
        json!([])
    } else {
        loot(category, tr, &rooms)
    };
    let missing = |v: &Value| v.as_array().is_none_or(Vec::is_empty);
    let props = if always_open {
        Some(json!([]))
    } else if regenerate || missing(&entry["prop_anchors"]) {
        Some(anchors(category, tr, &rooms))
    } else {
        None
    };
    let npcs = (regenerate || missing(&entry["npc_schedules"]))
        .then(|| schedules(category, open, close, tr, &rooms));
    entry["loot_spawns"] = spawns;
    if let Some(props) = props {
        entry["prop_anchors"] = props;
    }
    if let Some(npcs) = npcs {
        entry["npc_schedules"] = npcs;
    }
    Ok(())
}
