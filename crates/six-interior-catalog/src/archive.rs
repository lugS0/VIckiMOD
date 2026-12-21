//! Read public zlib payloads in the RPF9 data area. The 0DRPz resource layout,
//! alignment and continuation rules follow Mandy's world_index.py and
//! world_census.py (GPL-3.0). No table of contents or external tool is used.
use crate::mlo;
use anyhow::{Context, Result, ensure};
use flate2::{Decompress, FlushDecompress, Status};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    thread,
};

const CHUNK: usize = 16 << 20;
const MAX_RESOURCE: usize = 64 << 20;
const BLOCK: usize = 64 << 10;
const SIGNATURE: &[u8] = b"0DRPz";

pub(crate) fn data_start(header: &[u8], size: u64) -> Result<u64> {
    ensure!(
        header.len() >= 8 && &header[..4] == b"9FPR",
        "Expected an RPF9 archive"
    );
    let start = u32::from_le_bytes(header[4..8].try_into().unwrap()) as u64;
    ensure!((8..=size).contains(&start), "Invalid RPF9 data offset");
    Ok(start)
}

pub(crate) fn zlib(data: &[u8]) -> bool {
    matches!(data, [0x78, 0x01 | 0x5e | 0x9c | 0xda, ..])
}

// Bound read-ahead separately from the absolute range owned by this worker.
// A stream at a partition edge may need continuation pages in the next range.
struct Window {
    file: File,
    bytes: Vec<u8>,
    remaining: u64,
}

impl Window {
    fn read_to(&mut self, end: usize) -> Result<()> {
        let old = self.bytes.len();
        let add = (end.saturating_sub(old) as u64).min(self.remaining) as usize;
        if add != 0 {
            self.bytes.resize(old + add, 0);
            self.file.read_exact(&mut self.bytes[old..])?;
            self.remaining -= add as u64;
        }
        Ok(())
    }

    fn page(
        &mut self,
        start: usize,
        decoder: &mut Decompress,
        out: &mut Vec<u8>,
    ) -> Result<Option<usize>> {
        decoder.reset(true);
        let mut pos = start;
        while out.len() < MAX_RESOURCE && pos < start + MAX_RESOURCE {
            self.read_to(pos + BLOCK)?;
            let before = out.len();
            let old = decoder.total_out();
            out.resize((before + BLOCK).min(MAX_RESOURCE), 0);
            let status = decoder.decompress(
                &self.bytes[pos..],
                &mut out[before..],
                FlushDecompress::None,
            );
            out.truncate(before + (decoder.total_out() - old) as usize);
            let next = start + decoder.total_in() as usize;
            match status {
                Ok(Status::StreamEnd) => return Ok(Some(next)),
                Err(_) => break,
                _ if next == pos && out.len() == before => break,
                _ => pos = next,
            }
        }
        Ok(None)
    }

    fn resource(
        &mut self,
        start: usize,
        decoder: &mut Decompress,
        out: &mut Vec<u8>,
    ) -> Result<bool> {
        // Most streams contain other assets. Inflate just the header before
        // committing to reading the whole page and verifying its checksum.
        decoder.reset(true);
        let mut prefix = [0; 21];
        let probe = &self.bytes[start..self.bytes.len().min(start + 512)];
        if decoder
            .decompress(probe, &mut prefix, FlushDecompress::None)
            .is_err()
            || (decoder.total_out() == 21 && &prefix[16..] != SIGNATURE)
        {
            return Ok(false);
        }
        out.clear();
        let Some(mut end) = self.page(start, decoder, out)? else {
            return Ok(false);
        };
        for page in 1..=64 {
            let Some(need) = mlo::required_len(out) else {
                break;
            };
            if need <= out.len() {
                return Ok(true);
            }
            if need > MAX_RESOURCE || page == 64 || end - start >= MAX_RESOURCE {
                break;
            }
            let next = end.next_multiple_of(16);
            self.read_to(next + 2)?;
            let Some(tail) = self.bytes.get(next..) else {
                break;
            };
            if zlib(tail) {
                let first = out.len();
                let Some(after) = self.page(next, decoder, out)? else {
                    break;
                };
                if out.len() == first || out[first..].get(16..21) == Some(SIGNATURE) {
                    break;
                }
                end = after;
            } else {
                end = next + (need - out.len());
                self.read_to(end)?;
                let Some(extra) = self.bytes.get(next..end) else {
                    break;
                };
                if extra.iter().all(|b| *b == 0) {
                    break;
                }
                out.extend_from_slice(extra);
            }
        }
        Ok(false)
    }
}

#[derive(Default)]
pub(crate) struct Records {
    pub archetypes: Vec<Value>,
    pub placements: Vec<Value>,
}

fn scan_range(path: &Path, mut base: u64, end: u64, size: u64, windowed: bool) -> Result<Records> {
    let mut input = Window {
        file: File::open(path)?,
        bytes: Vec::new(),
        remaining: 0,
    };
    let mut records = Records::default();
    let mut decoder = Decompress::new(true);
    let mut resource = Vec::new();
    while base < end {
        let n = (end - base).min(CHUNK as u64) as usize;
        input.file.seek(SeekFrom::Start(base))?;
        input.remaining = size - base;
        input.bytes.clear();
        input.read_to(n + 512)?;
        for i in (0..n).step_by(16) {
            if zlib(&input.bytes[i..]) && input.resource(i, &mut decoder, &mut resource)? {
                mlo::parse(
                    &resource,
                    windowed,
                    &mut records.archetypes,
                    &mut records.placements,
                );
            }
        }
        base += n as u64;
    }
    Ok(records)
}

pub(crate) fn scan(
    path: &Path,
    jobs: usize,
    start: Option<u64>,
    limit: Option<u64>,
) -> Result<Records> {
    ensure!((1..=64).contains(&jobs), "Expected 1 to 64 scan workers");
    let mut file = File::open(path).context("Cannot open levels.rpf")?;
    let size = file.metadata()?.len();
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let data = data_start(&header, size)?;
    let windowed = start.is_some() || limit.is_some();
    let lo = start.unwrap_or(data);
    ensure!(
        lo >= data && lo < size,
        "Scan start outside levels.rpf data"
    );
    let hi = lo + limit.unwrap_or(size).min(size - lo);
    let stride = (hi - lo).div_ceil(jobs as u64).max(1).next_multiple_of(16);
    // Join in increasing archive offset order. Placement IDs persist in saves.
    thread::scope(|scope| {
        let mut workers = Vec::new();
        for first in (lo.next_multiple_of(16)..hi).step_by(stride as usize) {
            workers.push(thread::Builder::new().spawn_scoped(scope, move || {
                scan_range(path, first, hi.min(first + stride), size, windowed)
            })?);
        }
        let mut records = Records::default();
        for worker in workers {
            let parsed = worker
                .join()
                .map_err(|_| anyhow::anyhow!("Catalog scanner stopped"))??;
            records.archetypes.extend(parsed.archetypes);
            records.placements.extend(parsed.placements);
        }
        Ok(records)
    })
}
