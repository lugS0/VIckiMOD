//! Read-only consumer of VODKA's decoded store v1. Ignore other stores,
//! incomplete runs, old incompatible records and torn writes. Never open a
//! game archive or start the store's maintenance/writer threads.
use super::{
    Piece,
    delta::{LIMIT, digest},
};
use crate::textures::require;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Clone)]
struct Record {
    key: [u8; 48],
    at: u64,
    path_len: usize,
    piece: Piece,
    crc: u32,
}
pub(super) struct Cache {
    data: File,
    records: Vec<Record>,
}
fn int(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn long(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}
impl Cache {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let mut data = File::open(dir.join("data.bin"))?;
        let mut index = File::open(dir.join("index.bin"))?;
        let (mut h, mut i) = ([0u8; 48], [0u8; 48]);
        data.read_exact(&mut h)?;
        index.read_exact(&mut i)?;
        require(
            h == i && &i[..16] == b"larp dstorage\0\0\0",
            "incompatible store",
        )?;
        require(
            index.metadata()?.len() <= 256 << 20,
            "oversized store index",
        )?;
        let mut raw = Vec::new();
        index.take(256 << 20).read_to_end(&mut raw)?;
        let mut records = Vec::new();
        for b in raw.as_chunks::<72>().0 {
            let path_len = int(b, 56) as usize;
            let len = int(b, 60) as usize;
            let offset = long(b, 24);
            let encoded = int(b, 32);
            if int(b, 44) != 1
                || int(b, 40) as usize != len
                || !(1..=LIMIT).contains(&len)
                || !(1..=1024).contains(&path_len)
                || encoded == 0
                || offset
                    .checked_add(encoded as u64)
                    .is_none_or(|end| end > long(b, 8))
                || crc32fast::hash(&b[..68]) != int(b, 68)
            {
                continue;
            }
            records.push(Record {
                key: b[..48].try_into().unwrap(),
                at: long(b, 48),
                path_len,
                piece: Piece {
                    offset,
                    encoded,
                    len,
                },
                crc: int(b, 64),
            });
        }
        records.sort_unstable_by_key(|r| (long(&r.key, 8), long(&r.key, 16), r.piece.offset));
        Ok(Self { data, records })
    }

    // A stock resource has a page-aligned part and an optional final partial
    // page per section. Each successful request is a separate cache record.
    pub fn find(
        &mut self,
        archive: &str,
        size: u64,
        virtuals: &BTreeSet<usize>,
        wanted: &BTreeSet<String>,
    ) -> io::Result<BTreeMap<String, Vec<usize>>> {
        let mut matches = BTreeMap::new();
        for (idx, first) in self.records.iter().enumerate() {
            if long(&first.key, 8) != size || first.piece.offset % 4096 != 16 {
                continue;
            }
            let mut at = first.piece.offset;
            let mut len = 0;
            let mut ids = Vec::new();
            let mut sys = false;
            for (j, r) in self.records[idx..]
                .iter()
                .take(if virtuals.is_empty() { 2 } else { 4 })
                .enumerate()
            {
                if first.key[..24] != r.key[..24] || r.piece.offset != at {
                    break;
                }
                len += r.piece.len;
                if len > LIMIT {
                    break;
                }
                ids.push(idx + j);
                let Some(next) = at.checked_add(u64::from(r.piece.encoded) + 15) else {
                    break;
                };
                at = next & !15;
                if !virtuals.is_empty() && !sys {
                    if virtuals.contains(&len) {
                        sys = true;
                        continue;
                    }
                    if j == 0 && len % 65536 == 0 {
                        continue;
                    }
                    break;
                }
                if let Ok((body, _)) = self.read(archive, &ids) {
                    let hash = digest(&body);
                    if wanted.contains(&hash) {
                        matches.insert(hash, ids);
                        break;
                    }
                }
            }
        }
        Ok(matches)
    }

    pub fn read(&self, archive: &str, ids: &[usize]) -> io::Result<(Vec<u8>, Vec<Piece>)> {
        let mut f = &self.data;
        let mut body = Vec::new();
        let mut pieces = Vec::new();
        for &id in ids {
            let r = &self.records[id];
            f.seek(SeekFrom::Start(r.at))?;
            let mut h = vec![0; 56 + r.path_len];
            f.read_exact(&mut h)?;
            let path = std::str::from_utf8(&h[56..]).unwrap_or_default();
            require(
                &h[..4] == b"LDSR"
                    && int(&h, 4) as usize == r.path_len
                    && h[8..56] == r.key
                    && path.rsplit(['/', '\\']).next() == Some(archive),
                "stale cache record",
            )?;
            let start = body.len();
            body.resize(start + r.piece.len, 0);
            f.read_exact(&mut body[start..])?;
            require(
                crc32fast::hash(&body[start..]) == r.crc,
                "corrupt cache record",
            )?;
            pieces.push(r.piece.clone());
        }
        Ok((body, pieces))
    }
}
