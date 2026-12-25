//! Strict v1.7 and v1.9 installation from stock files. Only write a catalog after
//! every requested asset has matched its original and replacement digests.
use super::*;
use crate::textures::{self, POOLS};
use std::io::Cursor;
use vickimod_core_assets::{
    self as core, Layout,
    labels::{Label, changes},
};
const DATA: u64 = 481544304;
const V17: &str = "0580cb3e76bce08e503cac7a4184fde13be362c7aecef156c1bf002db2214080";
const V19: &str = "ed90790015a88599dcfdf2f00ce17155f6c4e263400095f63af7065eb16a2c07";

// The upstream model list provides the model stems needed by VIckiMOD garage
// callers. Localized game labels use independent 32-bit text keys.
fn names(path: &Path) -> io::Result<BTreeMap<String, String>> {
    require(path.metadata()?.len() < 1 << 20, "oversized vehicle list")?;
    let text = fs::read_to_string(path)?;
    let mut make = "";
    let mut names = BTreeMap::new();
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            make = heading.trim();
        }
        if let Some((name, stem)) = line
            .strip_prefix("| ")
            .and_then(|x| x.strip_suffix("` |"))
            .and_then(|x| x.split_once(" | `"))
        {
            let name = name.split(" **").next().unwrap_or("").trim();
            let label = if make == "-" {
                name.to_owned()
            } else {
                format!("{make} {name}")
            };
            require(
                safe(stem)
                    && !make.is_empty()
                    && !name.is_empty()
                    && label.len() <= 128
                    && !label.chars().any(char::is_control)
                    && names.insert(stem.to_owned(), label).is_none(),
                "bad vehicle list",
            )?;
        }
    }
    require(names.len() == 168, "expected 168 vehicle names")?;
    Ok(names)
}

pub fn prepare(source: impl Read, game: &Path, out: &Path, list: Option<&Path>) -> io::Result<()> {
    let models = list.map(names).transpose()?;
    require(!out.try_exists()?, "output already exists")?;
    let mut pack = Vec::new();
    source.take(512 << 20).read_to_end(&mut pack)?;
    let (expected_ranges, fixed) = match digest(&pack).as_str() {
        V17 => (510, 123),
        V19 => (559, 132),
        _ => {
            return Err(io::Error::other(
                "expected the original v1.7 or v1.9 logos.pak",
            ));
        }
    };
    let textures = textures::import(pack.as_slice())?;
    let mut ranges = 0;
    for pool in POOLS {
        ranges +=
            textures::load(Cursor::new(&textures), pool, File::open(game.join(pool))?)?.ranges();
    }
    let mut payload = pack.as_slice();
    let index: Index = read_header(&mut payload)?;
    let mut groups: BTreeMap<(&str, bool), Vec<_>> = BTreeMap::new();
    let mut tails = BTreeSet::new();
    for p in index.patches {
        let archive = match p.archive.as_str() {
            "data.rpf" if p.size == DATA => "data.rpf",
            "levels.rpf" if p.size == LEVELS => "levels.rpf",
            "packs.rpf" if p.size == PACKS => "packs.rpf",
            name if POOLS.contains(&name) => continue,
            _ => return Err(io::Error::other("unrecognized vehicle input")),
        };
        for raw in p.entries {
            let e: Entry = serde_json::from_value(raw)?;
            let delta = payload
                .get(e.at as usize..)
                .and_then(|b| b.get(..e.len))
                .ok_or(io::ErrorKind::UnexpectedEof)?;
            if archive == "packs.rpf" {
                tails.insert(delta::target_size(delta)?);
            }
            let group = (archive, e.name == SPORT_META);
            groups
                .entry(group)
                .or_default()
                .push((e, delta, p.nested.join("/")));
        }
    }
    let mut labels = BTreeSet::<Label>::new();
    let mut summary = BTreeMap::new();
    let mut catalog = Catalog::default();
    let dir = out.join("vehicle-assets");
    fs::create_dir(out)?;
    fs::create_dir(&dir)?;
    let empty = BTreeSet::new();
    for ((archive, paged), jobs) in groups {
        let size = match archive {
            "data.rpf" => DATA,
            "packs.rpf" => PACKS,
            _ => LEVELS,
        };
        let layout = match archive {
            "packs.rpf" => Layout::Resource(&tails),
            _ if paged => Layout::Paged(b"PSIN"),
            _ => Layout::Resource(&empty),
        };
        let path = game.join(archive);
        let wanted = jobs
            .iter()
            .map(|(e, _, _)| (e.old.clone(), e.virt))
            .collect();
        println!("Checking {} resources in {archive}", jobs.len());
        let mut locations = core::locate(&path, size, layout, &wanted)?;
        let mut file = File::open(path)?;
        for (e, delta, nested) in jobs {
            let pieces = locations.remove(&e.old).ok_or_else(|| {
                io::Error::other(format!("missing stock resource {nested}/{}", e.name))
            })?;
            let old = core::read(&mut file, &pieces, &e.old)?;
            let body = decode(&old, delta, &e.new)?;
            if archive == "data.rpf" {
                let edits = changes(&old, &body)
                    .map_err(|err| io::Error::other(format!("{nested}/{}: {err}", e.name)))?;
                summary.insert(format!("{nested}/{}", e.name), edits.len());
                labels.extend(edits);
                continue;
            }
            require(valid(&e.name, e.virt), "invalid resource name")?;
            if let Some(sys) = e.virt {
                require(
                    sys < old.len()
                        && sys < body.len()
                        && old.len().is_multiple_of(16)
                        && body.len().is_multiple_of(16),
                    "invalid model sections",
                )?;
            } else {
                require(paged || old.len() == body.len(), "unexpected metadata size")?;
                write(&dir.join(&e.old), &old)?;
            }
            write(&dir.join(if paged { SPORT_META } else { &e.new }), &body)?;
            let asset = Asset {
                name: e.name,
                original: e.old,
                target: e.new,
                system: e.virt,
                source_len: old.len(),
                pieces,
            };
            if paged {
                catalog.resized = Some(asset)
            } else {
                catalog.assets.push(asset)
            }
        }
    }
    let streams = catalog.assets.iter().filter(|a| a.system.is_some()).count();
    require(
        ranges == expected_ranges
            && streams == 898
            && catalog.assets.len() == streams + fixed
            && catalog.resized.is_some()
            && summary.len() == 26
            && !labels.is_empty(),
        "incomplete vehicle catalog",
    )?;
    let mut keys = BTreeSet::new();
    require(
        labels.iter().all(|l| keys.insert((l.key, &l.original))),
        "conflicting text changes",
    )?;
    println!(
        "Verified {ranges} texture ranges, {streams} streams, {fixed} fixed and 1 resized metadata files, {} edits in {} tables ({} unique)",
        summary.values().sum::<usize>(),
        summary.len(),
        labels.len()
    );
    write(&out.join("vehicle-textures.vickimod"), &textures)?;
    if let Some(names) = models {
        write(
            &dir.join("models.json"),
            &serde_json::to_vec_pretty(&names)?,
        )?;
    }
    write(
        &dir.join("tables.json"),
        &serde_json::to_vec_pretty(&summary)?,
    )?;
    write(&dir.join("labels.json"), &serde_json::to_vec(&labels)?)?;
    write(&dir.join("catalog.json"), &serde_json::to_vec(&catalog)?)
}
