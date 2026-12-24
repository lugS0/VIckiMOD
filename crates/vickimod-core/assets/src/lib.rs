//! Read-only indexing of plain, page-aligned zlib resources. No archive
//! directory or gameplay cache is required. Only caller-supplied SHA-256
//! matches are returned. A location is a hint, never proof of identity.
pub mod labels;
use flate2::bufread::ZlibDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

const WINDOW: usize = 16 << 20;
const MAX: usize = 64 << 20;
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Piece {
    pub offset: u64,
    pub encoded: u32,
    pub len: usize,
}
pub type Locations = BTreeMap<String, Vec<Piece>>;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn inflate(input: impl io::BufRead, body: &mut Vec<u8>) -> io::Result<u32> {
    let mut d = ZlibDecoder::new(input);
    let before = body.len();
    d.by_ref()
        .take((MAX + 1 - before) as u64)
        .read_to_end(body)?;
    if body.len() <= before || body.len() > MAX || d.total_in() == 0 || d.total_in() > MAX as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(d.total_in() as u32)
}

pub fn read(file: &mut File, pieces: &[Piece], hash: &str) -> io::Result<Vec<u8>> {
    if !(1..=64).contains(&pieces.len()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = Vec::new();
    for p in pieces {
        file.seek(SeekFrom::Start(p.offset))?;
        let before = body.len();
        if p.encoded == 0 {
            if p.len == 0 || p.len > 65535 || p.len > MAX - before {
                return Err(io::ErrorKind::InvalidData.into());
            }
            body.resize(before + p.len, 0);
            file.read_exact(&mut body[before..])?;
            continue;
        }
        let used = inflate(BufReader::new(file.take(p.encoded.into())), &mut body)?;
        if used != p.encoded || body.len() - before != p.len {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    if digest(&body) != hash {
        return Err(io::Error::other("resource digest mismatch"));
    }
    Ok(body)
}

/// Stock storage layout. A raw final piece is accepted only after an
/// exact digest match, and only for the declared candidate lengths.
#[derive(Clone, Copy)]
pub enum Layout<'a> {
    Resource(&'a std::collections::BTreeSet<usize>),
    Paged(&'a [u8]),
}

/// Keys are expected stock digests. Values are the optional size of the
/// system section. Each section can occupy a page run and a partial page.
pub fn locate(
    path: &Path,
    size: u64,
    layout: Layout<'_>,
    wanted: &BTreeMap<String, Option<usize>>,
) -> io::Result<Locations> {
    let f = File::open(path)?;
    if f.metadata()?.len() != size {
        return Err(io::Error::other("stock file size mismatch"));
    }
    if wanted.is_empty() {
        return Ok(Locations::new());
    }
    let next = AtomicU64::new(0);
    let n = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(12)
        .min(size.div_ceil(WINDOW as u64) as usize);
    let workers = std::thread::scope(|scope| {
        let mut tasks = Vec::new();
        for _ in 0..n {
            tasks.push(scope.spawn(|| scan(path, size, &next, layout, wanted)));
        }
        tasks
            .into_iter()
            .map(|t| {
                t.join()
                    .map_err(|_| io::Error::other("resource worker failed"))?
            })
            .collect::<io::Result<Vec<_>>>()
    })?;
    let mut all = Locations::new();
    for (key, v) in workers.into_iter().flatten() {
        if all.get(&key).is_none_or(|old| old[0].offset > v[0].offset) {
            all.insert(key, v);
        }
    }
    Ok(all)
}

fn scan(
    path: &Path,
    size: u64,
    next: &AtomicU64,
    layout: Layout<'_>,
    wanted: &BTreeMap<String, Option<usize>>,
) -> io::Result<Locations> {
    let mut file = File::open(path)?;
    let mut overflow = File::open(path)?;
    let mut buf = vec![0; WINDOW];
    let mut body = Vec::new();
    let mut found = Locations::new();
    let systems: std::collections::BTreeSet<_> = wanted.values().flatten().copied().collect();
    let singles = wanted.values().any(Option::is_none);
    loop {
        let start = next.fetch_add(WINDOW as u64, Ordering::Relaxed);
        if start >= size {
            break;
        }
        let bytes = &mut buf[..(size - start).min(WINDOW as u64) as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(bytes)?;
        let (skip, count) = match layout {
            Layout::Resource(_) => (16, 4),
            Layout::Paged(_) => (0, 64),
        };
        for i in (skip..bytes.len().saturating_sub(1)).step_by(4096) {
            if !matches!(bytes[i..i + 2], [120, 1 | 94 | 156 | 218]) {
                continue;
            }
            let mut at = start + i as u64;
            let mut parts = Vec::with_capacity(4);
            let mut split = false;
            body.clear();
            for j in 0..count {
                let before = body.len();
                // Continue across a worker boundary only if the slice runs out.
                let slice = bytes.get((at - start) as usize..).unwrap_or_default();
                let mut local = slice;
                let mut used = inflate(&mut local, &mut body);
                if local.is_empty() && start + (bytes.len() as u64) < size {
                    body.truncate(before);
                    overflow.seek(SeekFrom::Start(at))?;
                    used = inflate(BufReader::new((&mut overflow).take(MAX as u64)), &mut body);
                }
                let encoded = match used {
                    Ok(n) => n,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::InvalidData
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::InvalidInput
                        ) =>
                    {
                        break;
                    }
                    Err(e) => return Err(e),
                };
                let len = body.len() - before;
                parts.push(Piece {
                    offset: at,
                    encoded,
                    len,
                });
                at = (at + u64::from(encoded)).next_multiple_of(16);
                if let Layout::Paged(magic) = layout {
                    if !body.starts_with(magic) {
                        break;
                    }
                } else if j > 0 && systems.contains(&before) {
                    split = true;
                }
                if split || singles {
                    let hash = digest(&body);
                    if let Some(expected) = wanted.get(&hash)
                        && expected.is_none_or(|s| {
                            parts
                                .iter()
                                .take(j)
                                .scan(0, |sum, p| {
                                    *sum += p.len;
                                    Some(*sum)
                                })
                                .any(|n| n == s)
                        })
                    {
                        found.entry(hash).or_insert(parts);
                        break;
                    }
                }
                if at >= size {
                    break;
                }
                if let Layout::Resource(sizes) = layout {
                    if j == 0 && len.is_multiple_of(65536) && !sizes.is_empty() {
                        // Some small tails are stored verbatim after a compressed run.
                        for &total in sizes.range((len + 1)..len + 65536) {
                            let n = total - len;
                            if at + n as u64 > size {
                                break;
                            }
                            if let Some(raw) =
                                bytes.get((at - start) as usize..(at - start) as usize + n)
                            {
                                body.extend_from_slice(raw);
                            } else {
                                overflow.seek(SeekFrom::Start(at))?;
                                body.resize(total, 0);
                                overflow.read_exact(&mut body[len..])?;
                            }
                            let hash = digest(&body);
                            body.truncate(len);
                            if wanted.get(&hash) == Some(&None) {
                                found.entry(hash).or_insert_with(|| {
                                    vec![
                                        parts[0].clone(),
                                        Piece {
                                            offset: at,
                                            encoded: 0,
                                            len: n,
                                        },
                                    ]
                                });
                                break;
                            }
                        }
                    }
                    if !len.is_multiple_of(65536) && !systems.contains(&body.len()) {
                        break;
                    }
                    if j >= 1 && !split && !systems.contains(&body.len()) {
                        break;
                    }
                } else if len != 65536 {
                    break;
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::{fs, io::Write};
    fn append(buf: &mut Vec<u8>, data: &[u8]) {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
        z.write_all(data).unwrap();
        buf.extend(z.finish().unwrap());
        buf.resize(buf.len().next_multiple_of(16), 0);
    }
    #[test]
    fn independent_sections_raw_tail_and_page_chains() {
        let dir = std::env::temp_dir().join(format!(
            "vickimod-read-test-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("synthetic.bin");
        let mut bytes = vec![0; 16];
        let sys = vec![0x11; 65536];
        append(&mut bytes, &sys);
        bytes.extend([77; 32]);
        let raw = digest(&[sys.as_slice(), &[77; 32]].concat());
        bytes.resize(4096 + 16, 0);
        append(&mut bytes, &[80; 64]);
        append(&mut bytes, &[82; 96]);
        let body = [&[80u8; 64][..], &[82; 96]].concat();
        let model = digest(&body);
        bytes.resize(8192, 0);
        for _ in 0..5 {
            append(&mut bytes, &sys)
        }
        append(&mut bytes, &[3; 256]);
        let paged = digest(&[sys.repeat(5), vec![3; 256]].concat());
        fs::write(&path, &bytes).unwrap();
        let size = bytes.len() as u64;
        let jobs = BTreeMap::from([
            (raw.clone(), None),
            (model.clone(), Some(64)),
            (digest(b"missing"), None),
        ]);
        let loc = locate(&path, size, Layout::Resource(&[65568].into()), &jobs).unwrap();
        assert_eq!(loc.len(), 2);
        assert_eq!(loc[&raw][1].encoded, 0);
        let mut f = File::open(&path).unwrap();
        assert_eq!(read(&mut f, &loc[&model], &model).unwrap(), body);
        assert!(read(&mut f, &loc[&model], &raw).is_err());
        assert!(locate(&path, size - 1, Layout::Paged(&[17]), &jobs).is_err());
        let loc = locate(
            &path,
            size,
            Layout::Paged(&[17]),
            &BTreeMap::from([(paged.clone(), None)]),
        )
        .unwrap();
        assert_eq!(loc[&paged].len(), 6);
        drop(f);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
