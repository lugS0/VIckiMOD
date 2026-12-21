//! Decode plain label changes from an existing pair of 0DRP resources.
//! Layout references: mandy docs/text.md, verified on 1.0.2.1. No table
//! pointers or untranslated game text are needed by the host.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Label {
    pub key: u32,
    pub original: String,
    pub replacement: String,
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn ptr(b: &[u8], i: usize) -> Option<usize> {
    let p = u32_at(b, i)?;
    (p >> 28 == 5 && u32_at(b, i + 4)? == 0).then_some((p & 0x0fffffff) as usize)
}

fn table(b: &[u8]) -> Option<BTreeMap<u32, &[u8]>> {
    if b.get(16..20)? != b"0DRP" {
        return None;
    }
    let mut out = BTreeMap::new();
    for d in (0..b.len().saturating_sub(55)).step_by(4) {
        if u32_at(b, d + 24)? != 0x101 || u32_at(b, d + 12)? != 16 || u32_at(b, d + 40)? != 16 {
            continue;
        }
        let (Some(index), Some(hashes), Some(_), Some(_)) =
            (ptr(b, d), ptr(b, d + 32), ptr(b, d + 16), ptr(b, d + 48))
        else {
            continue;
        };
        let n = u32_at(b, d + 28)? as usize;
        let mut chunks = Vec::new();
        for desc in b[d + 40..].as_chunks::<16>().0 {
            let Some(start) = ptr(desc, 8) else { break };
            if u32_at(desc, 0)? == 16 {
                chunks.push(b.get(start..start + u32_at(desc, 4)? as usize)?);
                if chunks.len() == 4 {
                    break;
                }
            }
        }
        for entry in b.get(hashes..hashes + n)?.as_chunks::<16>().0 {
            let key = u32_at(entry, 0)?;
            if key == 0 || u32_at(entry, 4)? != 0 || entry[8] != 1 {
                continue;
            }
            let slot = index + 16 * ((u32_at(entry, 11)? & 0xffffff) as usize) + 8;
            let loc = u64::from_le_bytes(b.get(slot..slot + 8)?.try_into().ok()?);
            let bytes = chunks
                .get((loc & 3) as usize)?
                .get((loc >> 20) as usize..)?;
            let word = &bytes[..bytes.iter().position(|&x| x == 0)?];
            if out.insert(key, word).is_some_and(|s| s != word) {
                return None;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn changes(stock: &[u8], target: &[u8]) -> io::Result<Vec<Label>> {
    let invalid = || io::Error::other("incompatible label tables");
    let old = table(stock).ok_or_else(invalid)?;
    let new = table(target).ok_or_else(invalid)?;
    if old.keys().ne(new.keys()) {
        return Err(invalid());
    }
    let words = |b: &[u8]| {
        std::str::from_utf8(b)
            .ok()
            .filter(|s| (1..=4096).contains(&s.len()) && !s.chars().any(char::is_control))
            .map(str::to_owned)
            .ok_or_else(invalid)
    };
    old.into_iter()
        .filter_map(|(key, a)| {
            let b = new[&key];
            (a != b).then(|| {
                Ok(Label {
                    key,
                    original: words(a)?,
                    replacement: words(b)?,
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_label_in_second_chunk() {
        let mut a = vec![0u8; 256];
        a[16..20].copy_from_slice(b"0DRP");
        for (offset, word) in [
            (32, 0x50000090u32),
            (44, 16),
            (48, 0x50000070),
            (56, 257),
            (60, 16),
            (64, 0x50000080),
            (72, 16),
            (76, 3),
            (80, 0x500000a0),
            (88, 16),
            (92, 4),
            (96, 0x500000b0),
            (128, 9),
            (136, 1),
            (152, 5),
        ] {
            a[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
        }
        a[176..179].copy_from_slice(b"old");
        let mut b = a.clone();
        b[176..179].copy_from_slice(b"new");
        assert_eq!(
            changes(&a, &b).unwrap(),
            [Label {
                key: 9,
                original: "old".into(),
                replacement: "new".into()
            }]
        );
        assert!(changes(&a, &b[..179]).is_err());
        b[128] = 3;
        assert!(changes(&a, &b).is_err());
    }
}
