//! Read-only inventory labels for validation. Keep the authorization catalog separate.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

static LABELS: OnceLock<BTreeMap<u32, Item>> = OnceLock::new();
// Weapon, finish and component text banks relative to the corresponding
// loot language stream. Each unit is a 4 KiB archive page.
const PAGES: [[u64; 3]; 13] = [
    [44, 46, 48],
    [47, 50, 52],
    [46, 49, 51],
    [48, 51, 53],
    [48, 51, 53],
    [48, 51, 53],
    [47, 50, 52],
    [49, 52, 54],
    [47, 50, 52],
    [47, 50, 52],
    [48, 51, 53],
    [51, 54, 56],
    [48, 51, 53],
];
const BANKS: [(usize, usize, u32); 3] = [
    (362, 32, 0x362c337e),
    (219, 16, 0x1c187b1f),
    (562, 64, 0x599a84fe),
];

fn wide(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}
fn bank(b: &[u8], (count, blocks, anchor): (usize, usize, u32)) -> Option<BTreeMap<u32, Item>> {
    let [refs, groups, strings] = sections(b)?;
    if groups.len() != blocks * 272 || !refs.len().is_multiple_of(16) || refs.len() > count * 16 {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut out = BTreeMap::new();
    for g in groups.as_chunks::<272>().0 {
        for (i, r) in g[16..].as_chunks::<16>().0.iter().enumerate() {
            if g[i] == 0x80 {
                continue;
            }
            let id = word(r, 0)?;
            if id == 0 || !ids.insert(id) {
                return None;
            }
            // Large banks exceed 255 references and 4095 bytes of text.
            let ptr = wide(r, 8)?;
            match ptr & 0xffffff {
                1 => {}
                // Indirect translations in some locales. Use the English ID match.
                5 => continue,
                _ => return None,
            }
            let index = usize::try_from(ptr >> 24).ok()?;
            if index >= refs.len() / 16 || !seen.insert(index) {
                return None;
            }
            let addr = wide(refs, index * 16 + 8)?;
            if addr & 0xfffff != 4 {
                return None;
            }
            let start = usize::try_from(addr >> 20).ok()?;
            if start > 0 && *strings.get(start - 1)? != 0 {
                return None;
            }
            let tail = strings.get(start..)?;
            let text = std::str::from_utf8(&tail[..tail.iter().position(|&x| x == 0)?]).ok()?;
            let mut item = Item {
                id,
                ..Default::default()
            };
            if text.is_empty()
                || text.len() >= item.label.len()
                || text.chars().any(char::is_control)
            {
                continue;
            }
            item.label[..text.len()].copy_from_slice(text.as_bytes());
            out.insert(id, item);
        }
    }
    (ids.len() == count && seen.len() == refs.len() / 16 && ids.contains(&anchor)).then_some(out)
}
fn load_labels(file: &Path, offset: u64) -> Option<BTreeMap<u32, Item>> {
    let mut f = File::open(file).ok()?;
    let pages = PAGES.get(LANG.iter().position(|&(_, pos)| pos == offset)?)?;
    let mut labels = BTreeMap::new();
    for (i, spec) in BANKS.into_iter().enumerate() {
        let base = bank(
            &inflate(&mut f, LANG[0].1 + 4096 * PAGES[0][i], 65536)?,
            spec,
        )?;
        let translated = (offset != LANG[0].1)
            .then(|| bank(&inflate(&mut f, offset + 4096 * pages[i], 65536)?, spec))
            .flatten();
        for (id, english) in base {
            let value = translated
                .as_ref()
                .and_then(|m| m.get(&id))
                .copied()
                .unwrap_or(english);
            if labels.insert(id, value).is_some() {
                return None;
            }
        }
    }
    Some(labels)
}
pub(super) fn init(path: &Path, offset: u64) {
    if let Some(labels) = load_labels(path, offset) {
        let _ = LABELS.set(labels);
    }
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_inventory_name_v1(id: u32) -> Item {
    let loot = lookup(id);
    if loot.id != 0 {
        return loot;
    }
    LABELS
        .get()
        .and_then(|m| m.get(&id))
        .copied()
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_bank_never_returns_labels() {
        assert!(bank(&[], BANKS[0]).is_none());
        assert!(bank(&[0; 2048], BANKS[1]).is_none());
        assert!(wide(&[0; 7], 0).is_none());
    }
    #[test]
    #[ignore = "requires local game data.rpf"]
    fn verify_local_equipment_names() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../GTA6.Xbox.v1.0.2.1/data.rpf");
        let mut file = File::open(&path).unwrap();
        for (i, &(lang, pos)) in LANG.iter().enumerate() {
            for (j, spec) in BANKS.into_iter().enumerate() {
                let data = inflate(&mut file, pos + 4096 * PAGES[i][j], 65536).unwrap();
                assert!(bank(&data, spec).is_some(), "{lang} {j}");
            }
            let m = load_labels(&path, pos).unwrap();
            assert_eq!(m.len(), 1143);
            for id in [0x362C337E, 0x6B992EEE, 0x1c187b1f, 0xE84AF651, 0xDC6F5E9A] {
                assert!(m[&id].name().is_some());
                assert_eq!(m[&id].category, OTHER);
            }
            if lang == "en" {
                assert_eq!(m[&0x362c337e].name(), Some("Girardi ES9"));
                assert_eq!(m[&0x6b992eee].name(), Some("Hunting Knife"));
                assert_eq!(m[&0xdc6f5e9a].name(), Some("14\" Short"));
            }
        }
    }
}
