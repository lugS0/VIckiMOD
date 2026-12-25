//! Only these district IDs may replay. Keep unknown places, pickups and
//! discovery rewards on the original game path.
use serde::Deserialize;
use std::{path::Path, time::Duration};
use vickimod_sdk::features::{Services, config};

vickimod_sdk::vicki_mod_api::mod_options_json!(
    r#"{
  "schema": 1,
  "title": "VIckiMOD Districts",
  "description": "Choose which districts use the game's original banner path on re-entry.",
  "options": [
    {
      "key": "exclude",
      "type": "multiselect",
      "label": "Excluded districts",
      "description": "Selected districts use the original game banner path instead of replaying on re-entry.",
      "default": [],
      "choices": [
        { "value": "0x56479F41", "label": "VCIA" },
        { "value": "0x36F4173E", "label": "Ambrosia" },
        { "value": "0xB12A0A24", "label": "Balsero" },
        { "value": "0xECE4EE09", "label": "Bayside" },
        { "value": "0xCDCA5611", "label": "Belville" },
        { "value": "0x95228F71", "label": "Bonanza" },
        { "value": "0xE4A8B377", "label": "Buckskin Swamp" },
        { "value": "0x60E39D50", "label": "Capri" },
        { "value": "0x3997008B", "label": "Catalan Key" },
        { "value": "0x9F251DD8", "label": "Crosstown" },
        { "value": "0x1F384860", "label": "Dalton Island" },
        { "value": "0x7CF3687B", "label": "Decor District" },
        { "value": "0x66A2E17C", "label": "Downtown" },
        { "value": "0x4CEC5455", "label": "Draper Island" },
        { "value": "0xE791B84C", "label": "Emerald Springs" },
        { "value": "0xE313341F", "label": "Gloriana Key" },
        { "value": "0xF8664824", "label": "Grassrivers" },
        { "value": "0x315DEA54", "label": "Grayson" },
        { "value": "0x3449F4D2", "label": "Hamlet" },
        { "value": "0xCA5FA335", "label": "Kelly County" },
        { "value": "0x1648C4D5", "label": "Key Lento" },
        { "value": "0x5D863FBE", "label": "La Perle" },
        { "value": "0x929D2EAD", "label": "Leaf Links" },
        { "value": "0x7AFD4B35", "label": "Leonard County" },
        { "value": "0x9FED6CDE", "label": "Little Cuba" },
        { "value": "0x4FB5B74A", "label": "Lummox County" },
        { "value": "0x34C7479F", "label": "Mariana County" },
        { "value": "0xA060F298", "label": "Mile Zero Air Station" },
        { "value": "0x3A23E5F9", "label": "Millport" },
        { "value": "0xA190AD96", "label": "Mount Kalaga National Park" },
        { "value": "0xAFFB0292", "label": "Ocean Beach" },
        { "value": "0xC2FCF989", "label": "Peacock Bay" },
        { "value": "0x9D36AE72", "label": "Port Gellhorn" },
        { "value": "0x6A0FC78F", "label": "Port Vice City" },
        { "value": "0xF6637AD6", "label": "Rialto Islands" },
        { "value": "0x268E4438", "label": "Rockridge" },
        { "value": "0x97B6D840", "label": "Salton" },
        { "value": "0x317CA4DC", "label": "Southside" },
        { "value": "0x77E6FFE0", "label": "Southwind" },
        { "value": "0x11BC6333", "label": "Starfish Island" },
        { "value": "0x817EF811", "label": "Stockyard" },
        { "value": "0xDD9856DC", "label": "Tequesta" },
        { "value": "0xA61A9B22", "label": "Tequesta Retreat" },
        { "value": "0x3DFEE6FF", "label": "Vice-Dale County" },
        { "value": "0x99240D99", "label": "Waning Sands" },
        { "value": "0x8CDBAC58", "label": "Washington Beach" },
        { "value": "0xDA21C37F", "label": "Watson Bay" },
        { "value": "0x234881B8", "label": "Waxman Island" }
      ]
    }
  ]
}"#
);
const DISTRICTS: [u32; 48] = [
    0x56479F41, // VCIA
    0x36F4173E, // Ambrosia
    0xB12A0A24, // Balsero
    0xECE4EE09, // Bayside
    0xCDCA5611, // Belville
    0x95228F71, // Bonanza
    0xE4A8B377, // Buckskin Swamp
    0x60E39D50, // Capri
    0x3997008B, // Catalan Key
    0x9F251DD8, // Crosstown
    0x1F384860, // Dalton Island
    0x7CF3687B, // Decor District
    0x66A2E17C, // Downtown
    0x4CEC5455, // Draper Island
    0xE791B84C, // Emerald Springs
    0xE313341F, // Gloriana Key
    0xF8664824, // Grassrivers
    0x315DEA54, // Grayson
    0x3449F4D2, // Hamlet
    0xCA5FA335, // Kelly County
    0x1648C4D5, // Key Lento
    0x5D863FBE, // La Perle
    0x929D2EAD, // Leaf Links
    0x7AFD4B35, // Leonard County
    0x9FED6CDE, // Little Cuba
    0x4FB5B74A, // Lummox County
    0x34C7479F, // Mariana County
    0xA060F298, // Mile Zero Air Station
    0x3A23E5F9, // Millport
    0xA190AD96, // Mount Kalaga National Park
    0xAFFB0292, // Ocean Beach
    0xC2FCF989, // Peacock Bay
    0x9D36AE72, // Port Gellhorn
    0x6A0FC78F, // Port Vice City
    0xF6637AD6, // Rialto Islands
    0x268E4438, // Rockridge
    0x97B6D840, // Salton
    0x317CA4DC, // Southside
    0x77E6FFE0, // Southwind
    0x11BC6333, // Starfish Island
    0x817EF811, // Stockyard
    0xDD9856DC, // Tequesta
    0xA61A9B22, // Tequesta Retreat
    0x3DFEE6FF, // Vice-Dale County
    0x99240D99, // Waning Sands
    0x8CDBAC58, // Washington Beach
    0xDA21C37F, // Watson Bay
    0x234881B8, // Waxman Island
];
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    exclude: Vec<String>,
}
pub fn init(api: &Services, dir: &Path) -> Result<bool, String> {
    let mut settings: Settings = config(dir, "districts")?;
    if let Some(hs) = vickimod_sdk::host_settings::wait_for_settings(Duration::from_millis(150))
        && let Some(list) = hs.get_string_vec("exclude")
    {
        settings.exclude = list;
    }
    let mut ids = DISTRICTS;
    for value in settings.exclude {
        let hash = u32::from_str_radix(value.trim_start_matches("0x"), 16)
            .map_err(|_| "invalid district hash")?;
        let entry = ids
            .iter_mut()
            .find(|x| **x == hash && hash != 0)
            .ok_or("unknown or duplicate district")?;
        *entry = 0;
    }
    Ok((api.districts)(&ids))
}
vickimod_sdk::feature_plugin_host!(c"vickimod_districts", init);
#[cfg(test)]
mod tests {
    #[test]
    fn valid_districts() {
        let set = super::DISTRICTS
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(set.len(), 48);
        assert!(!set.contains(&0));
    }
}
