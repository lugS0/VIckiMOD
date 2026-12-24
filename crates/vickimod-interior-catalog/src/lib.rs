//! Offline generation of VIckiMOD Interiors catalogs.
mod archive;
mod locations;
mod mlo;
pub mod profiles;

use anyhow::{Result, ensure};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

/// Keep the first definition of each archetype. Only diagnostic window
/// scans in the original generator resolve entity sets, including those
/// defined by a later copy of an archetype.
pub fn scan(game: &Path, jobs: usize, start: Option<u64>, limit: Option<u64>) -> Result<Value> {
    let mut summary = locations::read(&game.join("common.rpf"))?;
    let records = archive::scan(&game.join("levels.rpf"), jobs, start, limit)?;
    let mut seen = HashMap::<u64, usize>::new();
    let mut archetypes = Vec::<Value>::new();
    for mut arch in records.archetypes {
        let Some(hash) = arch["name"].as_u64() else {
            continue;
        };
        if let Some(&index) = seen.get(&hash) {
            let sets = &mut archetypes[index]["default_entity_sets"];
            if sets.as_array().is_none_or(Vec::is_empty)
                && arch["default_entity_sets"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
            {
                *sets = arch["default_entity_sets"].take();
            }
            continue;
        }
        arch["key_name"] = Value::String(
            summary["key_names"][hash.to_string()]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        seen.insert(hash, archetypes.len());
        archetypes.push(arch);
    }
    summary["archetypes"] = Value::Array(archetypes);
    summary["placements"] = Value::Array(records.placements);
    Ok(summary)
}

pub fn generate(game: &Path, jobs: usize, start: Option<u64>, limit: Option<u64>) -> Result<Value> {
    let summary = scan(game, jobs, start, limit)?;
    let catalog = profiles::build(&summary)?;
    if start.is_none() && limit.is_none() {
        check_full_scan(catalog["interiors"].as_array().map_or(0, Vec::len))?;
    }
    Ok(catalog)
}

fn check_full_scan(count: usize) -> Result<()> {
    // A single missing record shifts all following save IDs. This invariant
    // is specific to full scans of the supported build, never user catalogs.
    ensure!(
        count == 2590,
        "Expected 2590 interior placements for build 1.0.2.1, found {count}. Check the original game archives."
    );
    Ok(())
}

pub fn refresh(catalog: &mut Value, common: &Path) -> Result<()> {
    profiles::refresh(catalog, &locations::read(common)?)
}

#[test]
fn rejects_partial_or_duplicate_full_scans() {
    assert!(check_full_scan(0).is_err());
    assert!(check_full_scan(2589).is_err());
    assert!(check_full_scan(2590).is_ok());
    assert!(check_full_scan(2591).is_err());
}
