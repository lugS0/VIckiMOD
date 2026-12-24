//! Read bounded, version-specific zlib streams locally. No extracted
//! strings or game archives are shipped with the DLL. Never run file I/O
//! from a hook or SDK call.
use flate2::read::ZlibDecoder;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::OnceLock,
};
use vickimod_sdk::loot::*;
static CATALOG: OnceLock<Vec<Item>> = OnceLock::new();
const LANG: &[(&str, u64)] = &[
    ("en", 28405776),
    ("pt", 39587856),
    ("zh", 50950160),
    ("zh-hant", 62373904),
    ("fr", 73572368),
    ("de", 84971536),
    ("it", 95985680),
    ("ja", 106745872),
    ("ko", 118317072),
    ("es-mx", 129552400),
    ("pl", 140926992),
    ("ru", 153006096),
    ("es", 164556816),
];
fn language(tag: &str) -> (&'static str, u64) {
    let tag = tag.to_ascii_lowercase().replace('_', "-");
    let key = match tag.as_str() {
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" | "zh-hant-tw" => "zh-hant",
        "es-mx" | "es-419" | "es-us" => "es-mx",
        _ => tag.split('-').next().unwrap_or("en"),
    };
    LANG.iter()
        .copied()
        .find(|&(s, _)| s == key)
        .unwrap_or(LANG[0])
}
fn category(id: u32) -> u32 {
    match id {
        0x961ede90 | 0xf0c21b48 | 0xc7e59bac | 0x8f07f1c7 | 0xc79e8afa => JEWELRY,
        0xfaef2a6a | 0x4d394efd | 0xe75d177 | 0x20b875fc | 0x38aa25df => MARKED_BILLS,
        0xb86e6a13 | 0x849efa14 | 0xf7e34c21 | 0x8f9d8cfa | 0xed5fee9f | 0xe60d02f5
        | 0xd298fd10 | 0x1447376b | WEED | 0x446b2ffd | 0x2344ad8c | 0xc4068de5 | 0xb09043fb
        | 0xafe9dbaa => NARCOTICS,
        0xf772480a | 0xc464432 | 0xb9118460 | 0x49128045 | 0x9b0ec87 | 0x2d3b4f13 | 0x1e04e7af
        | 0x6dd5a792 => CONTAINER,
        0x661b9048 | 0xcd1039bd => CASH,
        _ => OTHER,
    }
}
fn inflate(f: &mut File, pos: u64, max: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(pos)).ok()?;
    let mut bytes = Vec::new();
    ZlibDecoder::new(f.take(128 * 1024))
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max).then_some(bytes)
}
fn word(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
mod inventory;
fn sections(b: &[u8]) -> Option<[&[u8]; 3]> {
    if b.get(16..20)? != b"0DRP" || word(b, 20)? != 122 {
        return None;
    }
    let desc = (word(b, 56)? & 0xffffff) as usize;
    let section = |i: usize, key: u32| {
        let d = desc + i * 16;
        if word(b, d)? != key {
            return None;
        }
        let offset = (word(b, d + 8)? & 0xffffff) as usize;
        b.get(offset..offset + word(b, d + 4)? as usize)
    };
    let refs = section(0, 0xa8478889)?;
    let groups = section(2, 0x101)?;
    let strings = section(3, 0x10)?;
    Some([refs, groups, strings])
}
fn names(b: &[u8]) -> Option<Vec<Item>> {
    let [refs, groups, strings] = sections(b)?;
    if refs.len() != 47 * 16 || groups.len() != 4 * 272 {
        return None;
    }
    let mut out = vec![Item::default(); 47];
    for g in groups.as_chunks::<272>().0 {
        for (i, r) in g[16..].as_chunks::<16>().0.iter().enumerate() {
            if g[i] == 0x80 {
                continue;
            }
            let id = word(r, 0)?;
            let index = word(r, 8)?;
            if id == 0 || index & 0xffffff != 1 || out.iter().any(|s| s.id == id) {
                return None;
            }
            let n = (index >> 24) as usize;
            let dest = out.get_mut(n)?;
            let addr = word(refs, n * 16 + 8)?;
            if dest.id != 0 || addr & 0xfffff != 4 {
                return None;
            }
            let tail = strings.get((addr >> 20) as usize..)?;
            let bytes = &tail[..tail.iter().position(|&c| c == 0)?];
            if bytes.is_empty()
                || bytes.len() >= dest.label.len()
                || std::str::from_utf8(bytes)
                    .ok()?
                    .chars()
                    .any(char::is_control)
            {
                return None;
            }
            dest.id = id;
            dest.category = category(id);
            dest.label[..bytes.len()].copy_from_slice(bytes);
        }
    }
    (out.iter().all(|s| s.id != 0)
        && out[22].id == 0x961ede90
        && out[43].id == 0xc7e59bac
        && out[44].id == 0x8f07f1c7)
        .then_some(out)
}
fn references(items: &mut [Item], b: &[u8]) -> Option<()> {
    if b.len() != 65536 || b.get(..8)? != b"PSIN\0\x0bY\x40" {
        return None;
    }
    let mut values = std::collections::BTreeMap::new();
    for r in b.get(63168..63376)?.as_chunks::<8>().0 {
        let key = word(r, 0)?;
        if key == 0 {
            continue;
        }
        let v = f32::from_bits(word(r, 4)?);
        if !items
            .iter()
            .any(|s| s.id == key && matches!(s.category, JEWELRY | MARKED_BILLS))
            || !(1.0..=1000000.0).contains(&v)
            || v.fract() != 0.0
            || values.insert(key, v as i64).is_some()
        {
            return None;
        }
    }
    if values.len() != 9 {
        return None;
    }
    for s in items {
        s.reference = values.get(&s.id).copied().unwrap_or(-1);
    }
    Some(())
}
fn load(path: &Path, offset: u64) -> Option<Vec<Item>> {
    let mut f = File::open(path).ok()?;
    let mut header = [0; 4];
    f.read_exact(&mut header).ok()?;
    if header != *b"9FPR" {
        return None;
    }
    let mut items = names(&inflate(&mut f, offset, 4096)?)?;
    if let Some(stream) = inflate(&mut f, 448405504, 65536) {
        let _ = references(&mut items, &stream);
    }
    Some(items)
}
pub(crate) fn init() {
    let cfg = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("launcher-config.json")))
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|v| serde_json::from_slice::<serde_json::Value>(&v).ok())
        .unwrap_or_default();
    let Some(dir) = std::env::var_os("LARP_GAME_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| cfg.pointer("/paths/gameDir")?.as_str().map(Into::into))
    else {
        return;
    };
    let locale = std::env::var("LARP_GAME_LANGUAGE")
        .ok()
        .or_else(|| {
            cfg.pointer("/launch/gameLanguage")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default();
    let lang = language(&locale);
    let file = dir.join("data.rpf");
    if let Some(items) = load(&file, lang.1).or_else(|| load(&file, LANG[0].1)) {
        let _ = CATALOG.set(items);
        if std::env::var("VICKIMOD_CONTENT_TEST").as_deref() == Ok("1") {
            inventory::init(&file, lang.1);
        }
    }
}
pub(super) extern "system" fn at(index: u32) -> Item {
    CATALOG
        .get()
        .and_then(|v| v.get(index as usize))
        .copied()
        .unwrap_or_default()
}
pub(super) extern "system" fn lookup(id: u32) -> Item {
    CATALOG
        .get()
        .and_then(|v| v.iter().find(|s| s.id == id))
        .copied()
        .unwrap_or_default()
}
pub(super) fn label(id: u32) -> String {
    lookup(id).name().map_or_else(
        || format!("{id:08X}"),
        |s| format!("{s} [{:04X}]", id & 0xffff),
    )
}
pub(crate) fn show() {
    use crate::dev_overlay::{self, DevTabModel};
    const CHANNEL: u32 = super::InspectorChannel::Loot as u32;
    static PAGE: parking_lot::Mutex<usize> = parking_lot::Mutex::new(0);
    let input = dev_overlay::poll_input_for_channel(CHANNEL);
    let mut page = PAGE.lock();
    let items = CATALOG.get().map(Vec::as_slice).unwrap_or_default();
    let pages = items.len().div_ceil(9).max(1);
    if input.inspector_open
        && input.is_active_tab
        && !input.f10_menu_open
        && input.nav_up != input.nav_down
    {
        *page = if input.nav_down {
            *page + 1
        } else {
            *page + pages - 1
        } % pages;
    }
    let mut tab = DevTabModel {
        tab_name: "Loot".into(),
        status_line: format!(
            "{} catalog items   Up/Down   {}/{}",
            items.len(),
            *page + 1,
            pages
        ),
        ..Default::default()
    };
    if items.is_empty() {
        tab.rows.push("Local game catalog unavailable".into());
    } else {
        tab.rows
            .push("Item ID   Name   Base table (not payout)".into());
        for s in items.iter().skip(*page * 9).take(9) {
            let v = if s.reference < 0 {
                "?".to_string()
            } else {
                s.reference.to_string()
            };
            tab.rows
                .push(format!("{:08X}  {}  {v}", s.id, s.name().unwrap_or("?")));
        }
    }
    dev_overlay::publish_tab(CHANNEL, tab);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_data_stays_unavailable() {
        assert!(names(&[]).is_none());
        assert!(names(&[0; 4096]).is_none());
        assert_eq!(language("zh-TW"), LANG[3]);
        assert_eq!(language("pt_BR"), LANG[1]);
        assert_eq!(language("auto"), LANG[0]);
        assert!(references(&mut [], &[0; 128]).is_none());
    }
    #[test]
    #[ignore = "requires local game data.rpf"]
    fn verify_local_loot_catalog() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../GTA6.Xbox.v1.0.2.1/data.rpf");
        for &(tag, offset) in LANG {
            let items = load(&path, offset).unwrap_or_else(|| panic!("{tag}"));
            assert_eq!(items.len(), 47);
            assert_eq!(items.iter().filter(|x| x.reference >= 0).count(), 9);
            assert_eq!(
                items[22].reference * 44 + items[43].reference + items[44].reference * 11,
                5210
            );
            if tag == "en" {
                let weed = items.iter().find(|i| i.id == WEED).unwrap();
                assert_eq!(
                    (weed.category, weed.name(), weed.reference),
                    (NARCOTICS, Some("Weed"), -1)
                );
                assert_eq!(items[22].name(), items[43].name());
                assert_ne!(items[22].id, items[43].id);
            }
        }
    }
}
