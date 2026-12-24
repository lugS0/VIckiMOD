//! First matching rule wins. Model abbreviations, tags, and titles have different
//! scopes. In particular, a model without its tenant must not acquire an alarm.
use std::collections::HashSet;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::geometry::LIMBO;

struct Words<'a>(HashSet<&'a str>);

impl<'a> Words<'a> {
    fn new(text: &'a str) -> Self {
        Self(
            text.split(|c: char| !c.is_ascii_alphanumeric() && c != 'ñ')
                .filter(|s| !s.is_empty())
                .collect(),
        )
    }

    fn any(&self, tokens: &[&str]) -> bool {
        tokens.iter().any(|token| self.0.contains(token))
    }

    fn all(&self, tokens: &[&str]) -> bool {
        tokens.iter().all(|token| self.0.contains(token))
    }
}

fn fold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

fn classify(model: &Words<'_>, key: &Words<'_>, title: &Words<'_>) -> &'static str {
    let either = |tokens: &[&str]| key.any(tokens) || title.any(tokens);
    if either(&["keypad"]) || (either(&["garage"]) && either(&["code"])) {
        return "keypad_garage";
    }
    if key.any(&["grg", "lok"]) || title.all(&["lakeside", "bank", "shed"]) {
        return "unknown_unlisted";
    }
    if either(&["front"]) && either(&["illegal", "backroom"]) || title.any(&["dripdrops"]) {
        return "illegal_shop_front";
    }
    if either(&[
        "compound",
        "gang",
        "cartel",
        "stashhouse",
        "drugstorageshack",
        "illegalcampsite",
        "sound4sound",
        "slatortowing",
        "kingpinbowling",
    ]) || key.any(&["stash"])
        || title.all(&["stash", "house"])
        || title.all(&["synthetics", "lab"])
        || title.all(&["polilla", "negra", "safehouse"])
        || title.all(&["houselockup", "ptt"])
        || title.all(&["janjaks", "garage"])
        || title.all(&["june", "importexport"])
    {
        return "gang_compound";
    }
    if either(&[
        "bank",
        "fleecabank",
        "sinfronteranationalbank",
        "shorefront",
        "shorefronthq",
        "coopbanking",
        "vault",
    ]) {
        return "high_security_bank";
    }
    if either(&["penthouse"]) || key.any(&["sky"]) {
        return "penthouse_high_rise";
    }
    if model.any(&[
        "mod", "clt", "gym", "tat", "har", "gun", "cnv", "ffd", "del", "lqr", "pwn", "jwl", "gas",
        "bar",
    ]) {
        return if title.0.is_empty() {
            "unknown_unlisted"
        } else {
            "native_business"
        };
    }
    if title.any(&["vicevinyl", "gym", "fitness", "venusfitness"])
        || title.all(&["jackson", "firearms"])
    {
        return "native_business";
    }
    if title.any(&[
        "shop",
        "jewelers",
        "jewelry",
        "pawn",
        "pawnshop",
        "empeños",
        "empeno",
        "salon",
        "barber",
        "deli",
        "store",
        "coffee",
        "volcanocoffee",
        "minimart",
        "restaurant",
        "hotel",
        "motel",
        "club",
        "bar",
        "247",
        "firearms",
        "supermarket",
        "xerogastation",
        "rongasstation",
        "starletmotel",
        "yhotel",
        "aparthotel",
        "cafe",
    ]) || key.any(&["club", "shop", "pawn", "store", "motel", "salon"])
    {
        return "public_commercial";
    }
    if key.any(&["bnk"]) {
        return "high_security_bank";
    }
    if either(&["warehouse", "hangar"]) || key.any(&["whs"]) {
        return "industrial_warehouse";
    }
    if either(&[
        "residence",
        "villa",
        "apartment",
        "apartments",
        "condominium",
        "condominiums",
        "condos",
    ]) || key.any(&["hse", "house", "apt"])
    {
        return "private_residence";
    }
    "unknown_unlisted"
}

pub(super) fn apply(
    entry: &mut Value,
    model: &str,
    tags: &[&str],
    title: &str,
    balcony: bool,
) -> Result<()> {
    let model = fold(model);
    let names = fold(title);
    let combined = format!("{model} {}", fold(&tags.join(" ")));
    let model = Words::new(&model);
    let name = Words::new(&names);
    let category = classify(&model, &Words::new(&combined), &name);
    let (open, close, alarm) = match category {
        "illegal_shop_front" => (10, 22, true),
        "high_security_bank" => (9, 17, true),
        "penthouse_high_rise" => (0, 0, true),
        "public_commercial" => (8, 22, true),
        "industrial_warehouse" => (7, 19, true),
        _ => (0, 0, false),
    };
    let pawn = [
        "pawn", "pawnshop", "pawncity", "pwn", "empenos", "empeños", "empeno", "fence", "salvage",
    ];
    let restricted = matches!(
        category,
        "high_security_bank" | "gang_compound" | "private_residence" | "penthouse_high_rise"
    );
    entry["display_name"] = if title.is_empty() {
        format!("Leonida Interior #{}", entry["placement_id"]).into()
    } else {
        title.into()
    };
    entry["is_unlisted_mlo"] = title.is_empty().into();
    entry["category"] = category.into();
    entry["open_hour"] = json!(open);
    entry["close_hour"] = json!(close);
    entry["preserve_native_keypad"] = (category == "keypad_garage").into();
    entry["has_commercial_alarm"] = alarm.into();
    entry["has_balcony_or_roof_entry"] = (balcony || category == "penthouse_high_rise").into();
    entry["is_fence_or_pawn"] = (matches!(category, "public_commercial" | "native_business")
        && (model.any(&pawn) || name.any(&pawn)))
    .into();
    for room in entry["rooms"].as_array_mut().context("Missing rooms")? {
        ensure!(room.is_object(), "Missing room record");
        room["restricted"] = (restricted && room["name_hash"] != LIMBO).into();
    }
    Ok(())
}
