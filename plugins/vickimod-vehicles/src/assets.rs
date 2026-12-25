//! Vehicle policy for the VIcki resource interface. No archive edits.
//! Only unmodified release deltas for verified pairs can be mounted.
mod cache;
mod delta;
pub mod offline;
#[cfg(windows)]
mod provider;
use crate::textures::{read_header, require};
use delta::{LIMIT, decode, digest};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};
use vickimod_core_assets::Piece;

#[derive(Deserialize)]
struct Index {
    patches: Vec<Patch>,
}
#[derive(Deserialize)]
struct Patch {
    #[serde(default)]
    nested: Vec<String>,
    archive: String,
    size: u64,
    entries: Vec<serde_json::Value>,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
    at: u64,
    len: usize,
    virt: Option<usize>,
    old: String,
    new: String,
}
#[derive(Deserialize, Serialize)]
struct Asset {
    name: String,
    original: String,
    target: String,
    system: Option<usize>,
    source_len: usize,
    pieces: Vec<Piece>,
}
#[derive(Default, Deserialize, Serialize)]
struct Catalog {
    assets: Vec<Asset>,
    missing: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resized: Option<Asset>,
}
const LEVELS: u64 = 76155065056;
const PACKS: u64 = 4798213264;
const SPORT_META: &str = "vehicles_cars_sport.zmt";
// The pack also ships individual badge parts with no LOD suffix. Never treat
// a misspelled or missing LOD as an independent replacement.
const PARTS: [&str; 4] = [
    "sovereign107_mudguard_f_badge.zdr",
    "burrito_wing_lf_badge.zft",
    "burrito_wing_rf_badge.zft",
    "burrito_door_dside_r_badge.zft",
];
fn pair(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    if !matches!(ext, "zft" | "zdr") {
        return None;
    }
    let (base, level) = stem.rsplit_once('_')?;
    let level = match level {
        "hi" => "mid",
        "mid" => "hi",
        _ => return None,
    };
    Some(format!("{base}_{level}.{ext}"))
}
fn safe(stem: &str) -> bool {
    (1..=120).contains(&stem.len())
        && stem
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}
fn valid(name: &str, sys: Option<usize>) -> bool {
    if let Some(sys) = sys {
        (16..LIMIT).contains(&sys)
            && sys.is_multiple_of(16)
            && (pair(name).is_some() || PARTS.contains(&name))
            && name.rsplit_once('.').is_some_and(|(stem, _)| safe(stem))
    } else {
        name == SPORT_META
            || name == "lights_and_vehicleinfo.zmt"
            || name.strip_suffix("/vehicleinfostr.zmt").is_some_and(safe)
            || name.strip_suffix("/vehicleinfo.zmt").is_some_and(safe)
    }
}
fn hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}
fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut f = File::create_new(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Prepare a new profile from previously decoded game requests. Optionally
/// accept unwrapped, user-supplied stock model bodies by their exact names.
pub fn prepare(
    mut pack: impl Read,
    store: &Path,
    dir: &Path,
    loose: Option<&Path>,
) -> io::Result<()> {
    let index: Index = read_header(&mut pack)?;
    let mut jobs = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut virtuals = BTreeSet::new();
    let mut wanted = BTreeSet::new();
    for p in index.patches {
        let levels = match p.archive.as_str() {
            "levels.rpf" if p.size == LEVELS => true,
            "packs.rpf" if p.size == PACKS => false,
            _ => continue,
        };
        for raw in p.entries {
            let e: Entry = serde_json::from_value(raw)?;
            require(
                (e.virt.is_some() || e.name == SPORT_META) == levels
                    && valid(&e.name, e.virt)
                    && hex(&e.old)
                    && hex(&e.new)
                    && (1..=8 << 20).contains(&e.len)
                    && e.at <= 512 << 20
                    && names.insert(e.name.clone())
                    && wanted.insert(e.old.clone()),
                "invalid or duplicate vehicle entry",
            )?;
            if let Some(v) = e.virt {
                virtuals.insert(v);
            }
            require(jobs.insert(e.at, e).is_none(), "duplicate delta offset")?;
        }
    }
    require(
        !virtuals.is_empty() && jobs.len() <= 4096,
        "missing or oversized vehicle catalog",
    )?;
    let mut cache = cache::Cache::open(store)?;
    let mut found = cache.find("levels.rpf", LEVELS, &virtuals, &wanted)?;
    if let Some(e) = jobs.values().find(|e| e.name == SPORT_META) {
        found.extend(cache.find(
            "levels.rpf",
            LEVELS,
            &BTreeSet::new(),
            &BTreeSet::from([e.old.clone()]),
        )?);
    }
    found.extend(cache.find("packs.rpf", PACKS, &BTreeSet::new(), &wanted)?);
    let mut available = BTreeSet::new();
    let mut supplied = BTreeMap::new();
    for e in jobs.values() {
        if found.contains_key(&e.old) {
            available.insert(e.name.clone());
        } else if e.virt.is_some()
            && let Some(root) = loose
        {
            let file = root.join(&e.name);
            if file.try_exists()? {
                require(
                    file.metadata()?.len() <= LIMIT as u64 && digest(&fs::read(&file)?) == e.old,
                    "wrong loose stock model",
                )?;
                supplied.insert(e.name.clone(), file);
                available.insert(e.name.clone());
            }
        }
    }
    fs::create_dir(dir)?;
    let mut catalog = Catalog::default();
    let mut pos = 0;
    let mut written = 0u64;
    for (at, e) in jobs {
        require(at >= pos, "overlapping delta")?;
        if !available.contains(&e.name)
            || pair(&e.name).is_some_and(|other| !available.contains(&other))
        {
            catalog.missing.push(e.name);
            continue;
        }
        let archive = if e.virt.is_some() || e.name == SPORT_META {
            "levels.rpf"
        } else {
            "packs.rpf"
        };
        let (old, pieces) = if let Some(path) = supplied.get(&e.name) {
            (fs::read(path)?, Vec::new())
        } else {
            cache.read(archive, &found[&e.old])?
        };
        require(digest(&old) == e.old, "stock asset changed")?;
        let skip = at - pos;
        require(
            io::copy(&mut pack.by_ref().take(skip), &mut io::sink())? == skip,
            "truncated pack",
        )?;
        let mut compressed = vec![0; e.len];
        pack.read_exact(&mut compressed)?;
        pos = at + e.len as u64;
        let new = decode(&old, &compressed, &e.new)?;
        written += new.len() as u64;
        require(written <= 16 << 30, "oversized outputs")?;
        if let Some(sys) = e.virt {
            require(
                sys < old.len()
                    && sys < new.len()
                    && old.len().is_multiple_of(16)
                    && new.len().is_multiple_of(16),
                "invalid model sections",
            )?;
        } else {
            if old.len() != new.len() {
                println!("Skipping {} because its decoded size changed", e.name);
                catalog.missing.push(e.name);
                continue;
            }
            write(&dir.join(&e.old), &old)?;
        }
        write(&dir.join(&e.new), &new)?;
        catalog.assets.push(Asset {
            name: e.name,
            original: e.old,
            target: e.new,
            system: e.virt,
            source_len: old.len(),
            pieces,
        });
    }
    for ext in [".zft", ".zdr", ".zmt"] {
        let count = catalog
            .assets
            .iter()
            .filter(|a| a.name.ends_with(ext))
            .count();
        let total = names.iter().filter(|s| s.ends_with(ext)).count();
        println!("{ext}: {count}/{total} verified and staged");
    }
    println!(
        "{} unavailable or waiting for matching LOD. Language tables excluded.",
        catalog.missing.len()
    );
    write(
        &dir.join("catalog.json"),
        &serde_json::to_vec_pretty(&catalog)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_drawables_require_both_levels_and_matching_stock() {
        use flate2::{Compression, write::ZlibEncoder};
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!(
            "vickimod-asset-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let mut header = [0; 48];
        header[..13].copy_from_slice(b"larp dstorage");
        for f in ["index.bin", "data.bin"] {
            write(&dir.join(f), &header).unwrap();
        }
        let mut body = Vec::new();
        let mut entries = Vec::new();
        for (n, level) in [(1u8, "hi"), (2, "mid")] {
            let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
            z.write_all(&[48, 1, 48]).unwrap();
            z.write_all(&[n + 2; 48]).unwrap();
            let compressed = z.finish().unwrap();
            entries.push(json!({"name":format!("example_{level}.zdr"),"at":body.len(),"len":compressed.len(),"virt":16,
                "old":digest(&[n;32]),"new":digest(&[n+2;48])}));
            body.extend(compressed);
        }
        let index = serde_json::to_vec(
            &json!({"patches":[{"archive":"levels.rpf","size":LEVELS,"entries":entries}]}),
        )
        .unwrap();
        let pack = [
            b"LOGOPAK1".as_slice(),
            &(index.len() as u64).to_le_bytes(),
            &index,
            &body,
        ]
        .concat();
        let import = |name: &str| {
            let out = dir.join(name);
            prepare(&pack[..], &dir, &out, Some(&dir)).unwrap();
            serde_json::from_slice::<Catalog>(&fs::read(out.join("catalog.json")).unwrap()).unwrap()
        };
        write(&dir.join("example_hi.zdr"), &[1; 32]).unwrap();
        assert_eq!(import("one").missing.len(), 2);
        write(&dir.join("example_mid.zdr"), &[2; 32]).unwrap();
        assert_eq!(import("both").assets.len(), 2);
        fs::write(dir.join("example_mid.zdr"), [99; 32]).unwrap();
        assert!(prepare(&pack[..], &dir, &dir.join("bad"), Some(&dir)).is_err());
        assert!(!dir.join("bad/catalog.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn strict_selection() {
        assert!(valid(SPORT_META, None));
        assert!(!valid("vehicles_other.zmt", None));
        assert!(
            PARTS
                .iter()
                .all(|s| valid(s, Some(4960)) && pair(s).is_none())
        );
        assert!(!valid("other_badge.zdr", Some(4960)));
        assert!(!valid("a.b/../../foo_hi.zft", Some(4960)));
        assert!(!valid("a.b_mid.zft", Some(4960)));
        assert_eq!(pair("pmp700_hi.zft").unwrap(), "pmp700_mid.zft");
        assert!(valid("bison_badge_mid.zdr", Some(128)));
        assert!(valid("bison/vehicleinfostr.zmt", None));
        assert!(valid("aphid/vehicleinfo.zmt", None));
        assert!(valid("lights_and_vehicleinfo.zmt", None));
        assert!(!valid("lights_and_vehicleinfo.zmt", Some(16)));
        assert!(!valid("vehicleinfo.zmt", None));
        assert!(!valid("../aphid/vehicleinfo.zmt", None));
        assert!(!valid("aphid/lights_and_vehicleinfo.zmt", None));
        for s in [
            "../x_hi.zft",
            "bison_lo.zft",
            "bison_hi.zft.exe",
            "D:/x_hi.zft",
        ] {
            assert!(!valid(s, Some(32)));
        }
        assert!(!valid("bison_hi.zft", None));
    }
}
