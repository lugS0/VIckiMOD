//! Only these district IDs may replay. Keep unknown places, pickups and
//! discovery rewards on the original game path.
use serde::Deserialize;
use std::path::Path;
use vickimod_sdk::features::{Services, config};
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
    let settings: Settings = config(dir, "districts")?;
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
vickimod_sdk::feature_plugin!(c"vickimod_districts", init);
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
