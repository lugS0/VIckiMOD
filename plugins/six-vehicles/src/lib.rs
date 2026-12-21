//! Presentation overrides keyed by full model ID. Never change the saved identity.
pub mod assets;
pub mod textures;
use serde::Deserialize;
use six_sdk::features::{Services, VehicleLabel, config};
use std::{collections::BTreeMap, path::Path, sync::OnceLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    key: String,
    make: String,
    model: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    models: Vec<Model>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            models: vec![
                Model {
                    key: "0xC39F87F8ECBDA3FB".into(),
                    make: "Porsche".into(),
                    model: "911".into(),
                },
                Model {
                    key: "0x76E8A9BAE0C07D92".into(),
                    make: "Maybach".into(),
                    model: "62".into(),
                },
            ],
        }
    }
}
type Catalogue = BTreeMap<u64, VehicleLabel>;
static MODELS: OnceLock<Catalogue> = OnceLock::new();
fn catalogue(settings: Settings) -> Result<Catalogue, String> {
    let mut labels = Catalogue::new();
    for m in settings.models {
        let text = m.key.strip_prefix("0x").unwrap_or(&m.key);
        let id = u64::from_str_radix(text, 16)
            .ok()
            .filter(|id| *id != 0 && text.len() == 16)
            .ok_or_else(|| format!("expected a 16-digit model key, got {}", m.key))?;
        let name = format!("{} {}", m.make.trim(), m.model.trim());
        if m.make.trim().is_empty()
            || m.model.trim().is_empty()
            || name.len() > 128
            || name.contains(['~', '<', '>'])
            || name.chars().any(char::is_control)
        {
            return Err(format!("invalid name for {}", m.key));
        }
        let mut label = VehicleLabel {
            len: name.len() as u32,
            ..Default::default()
        };
        label.utf8[..name.len()].copy_from_slice(name.as_bytes());
        if labels.insert(id, label).is_some() {
            return Err(format!("duplicate model {}", m.key));
        }
    }
    Ok(labels)
}
extern "system" fn lookup(key: u64, out: &mut VehicleLabel) -> bool {
    let Some(label) = MODELS.get().and_then(|c| c.get(&key)) else {
        return false;
    };
    *out = *label;
    true
}
pub fn init(api: &Services, dir: &Path) -> Result<bool, String> {
    let mut labels = Catalogue::new();
    let path = dir.join("vehicle-assets/models.json");
    if path.try_exists().map_err(|e| e.to_string())? {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let models: BTreeMap<String, String> =
            serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        for (stem, name) in models {
            let mut label = VehicleLabel::default();
            if stem.is_empty()
                || name.is_empty()
                || name.len() > label.utf8.len()
                || name.chars().any(char::is_control)
            {
                return Err("invalid imported label".into());
            }
            label.len = name.len() as u32;
            label.utf8[..name.len()].copy_from_slice(name.as_bytes());
            if labels
                .insert(six_sdk::hash::murmur3_x64_64_ci(&stem), label)
                .is_some()
            {
                return Err("duplicate imported model".into());
            }
        }
    }
    if labels.is_empty() || dir.join("vehicles.json").exists() {
        labels.extend(catalogue(config(dir, "vehicles")?)?);
    }
    MODELS.set(labels).map_err(|_| "already initialized")?;
    Ok((api.vehicles)(lookup))
}
six_sdk::feature_plugin!(c"six_vehicles", init);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_keys_only() {
        let c = catalogue(Settings::default()).unwrap();
        let name = &c[&0xc39f87f8ecbda3fb];
        assert_eq!(&name.utf8[..name.len as usize], b"Porsche 911");
        assert!(!c.contains_key(&0xecbda3fb));
    }
    #[test]
    fn invalid_overrides() {
        let mut s = Settings::default();
        s.models[0].key = s.models[1].key.to_lowercase();
        assert!(catalogue(s).is_err());
        let mut s = Settings::default();
        s.models[1].model = "Á".repeat(65);
        assert!(catalogue(s).is_err());
    }
}
