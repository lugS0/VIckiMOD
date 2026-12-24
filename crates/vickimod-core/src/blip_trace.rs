//! Read-only v1.0.2.1 map blip observations. Publication alone does not
//! establish whether a marker or a floor tint is visible on the radar.

use crate::memory::{peek_bytes, peek_val};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{Duration, Instant};
use vickimod_sdk::math::Vec3;

const POOL_SLOT: usize = 0x07BC_6828;
const STRIDE: usize = 0x150;
const MAX_SLOTS: usize = 8192;
const MAX_LIVE: usize = 2048;
const POLY: usize = 0x0619_76A0;
const POINT: usize = 0x066E_0090;
const RADIUS: usize = 0x0662_47C0;

fn word(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn pointer(data: &[u8], offset: usize) -> Option<usize> {
    let addr = usize::from_le_bytes(data.get(offset..offset + 8)?.try_into().ok()?);
    (addr >= 0x10000).then_some(addr)
}

fn location(base: usize, addr: usize, player: Vec3) -> Option<String> {
    let kind = peek_val::<usize>(addr)?.checked_sub(base)?;
    let (label, offset) = match kind {
        POINT => ("point", 0x10),
        RADIUS => ("radius", 0x20),
        POLY => ("poly", 0x30),
        0x0662_4C00 => ("obb", 0),
        0x0662_4E20 => ("cylinder", 0),
        0x0662_4AF0 => ("sphere", 0),
        0x0662_48D0 | 0x0662_4D10 | 0x0662_49E0 => ("area", 0),
        _ => return None,
    };
    let mut out = label.to_owned();
    if kind != POINT && kind != RADIUS {
        // The area constructor stores the input hash at +0x20. The vector
        // at +8 is a translation, so never filter these IDs by that vector.
        let area = peek_val::<u32>(addr.checked_add(0x20)?)?;
        let _ = write!(out, " area={area:08X}");
    }
    if offset != 0 {
        let [x, y, z] = peek_val::<[f32; 3]>(addr.checked_add(offset)?)?;
        if ![x, y, z].iter().all(|v| v.is_finite()) {
            return None;
        }
        if kind != POLY && (x - player.x).hypot(y - player.y) > 125.0 {
            return None;
        }
        let field = if kind == POLY { "bounds_anchor" } else { "pos" };
        let _ = write!(out, " {field}={x:.1},{y:.1},{z:.1}");
    }
    Some(out)
}

#[derive(Default, PartialEq)]
struct Snapshot {
    live: usize,
    bank: Option<BankPolygon>,
    markers: BTreeMap<u32, String>,
}

// The polygon constructor stores the third ADD argument at +0x28 and
// the fourth at +0x18. Copy only these two booleans, never a game handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BankPolygon {
    pub(crate) id: u32,
    pub(crate) flags: [bool; 2],
}

fn bank_polygon(base: usize, record: &[u8]) -> Option<BankPolygon> {
    if word(record, 0x88)? != 0x50E5_1B78
        || word(record, 0x110)? != 0x1F5E_72FD
        || record[0x114] & 1 == 0
    {
        return None;
    }
    let address = pointer(record, 0xb0)?;
    let location = peek_val::<[u8; 0x29]>(address)?;
    if pointer(&location, 0)? != base.checked_add(POLY)? || location[0x28] > 1 || location[0x18] > 1
    {
        return None;
    }
    Some(BankPolygon {
        id: word(&location, 0x20)?,
        flags: [location[0x28] != 0, location[0x18] != 0],
    })
}

pub(crate) fn published_bank(base: usize) -> Option<BankPolygon> {
    scan(base, Scan::Bank)?.bank
}

#[derive(Clone, Copy)]
enum Scan {
    Count,
    Bank,
    Nearby(Vec3),
}

fn snapshot(base: usize, player: Vec3) -> Option<Snapshot> {
    scan(base, Scan::Nearby(player))
}

fn scan(base: usize, mode: Scan) -> Option<Snapshot> {
    let slot = base.checked_add(POOL_SLOT)?;
    let pool = peek_val::<usize>(slot)?;
    let header = peek_val::<[u8; 0x34]>(pool)?;
    let entries = pointer(&header, 0)?;
    let count = word(&header, 0xc)? as usize;
    if word(&header, 8)? as usize != STRIDE || !(1..=MAX_SLOTS).contains(&count) {
        return None;
    }
    let flags = pointer(&header, 0x28)?;
    let mask = word(&header, 0x30)?;
    let slots = peek_bytes(flags, count * 4)?;
    let mut result = Snapshot::default();
    // Skip unallocated tail pages. Check generation and removal before
    // looking at a location, including for unpublished records.
    let active = slots
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, buf)| {
            let bits = word(buf, 0)?;
            (bits >> 31 == 0 && mask & !bits == 0).then_some((i, bits >> 24))
        })
        .take(MAX_LIVE + 1)
        .collect::<Vec<_>>();
    if active.len() > MAX_LIVE {
        return None;
    }
    if let Some(&(last, _)) = active.last() {
        let data = peek_bytes(entries, (last + 1) * STRIDE)?;
        for (i, generation) in active {
            let record = &data[i * STRIDE..(i + 1) * STRIDE];
            let handle = word(record, 0x140)?;
            if handle != ((i as u32) << 8 | generation) || record[0x14a] != 0 {
                continue;
            }
            result.live += 1;
            let player = match mode {
                Scan::Count => continue,
                Scan::Bank => {
                    if let Some(bank) = bank_polygon(base, record) {
                        result.bank = Some(bank);
                        break;
                    }
                    continue;
                }
                Scan::Nearby(player) => player,
            };
            let Some(desc) = pointer(record, 0xb0).and_then(|p| location(base, p, player)) else {
                continue;
            };
            let style = word(record, 0x88)?;
            let category = word(record, 0x110)?;
            let published = record[0x114] & 1;
            result.markers.insert(
                handle,
                format!("{desc} style={style:08X} category={category:08X} published={published}"),
            );
        }
    }
    if peek_val::<usize>(slot)? != pool || peek_bytes(flags, count * 4)? != slots {
        return None;
    }
    Some(result)
}

/// Read a specific handle independently of the current script. A missing
/// handle and an unreadable pool have different consequences for recovery.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Marker {
    Missing,
    Present(u32),
}

pub(crate) fn marker(base: usize, handle: u32) -> Option<Marker> {
    let slot = base.checked_add(POOL_SLOT)?;
    let pool = peek_val::<usize>(slot)?;
    let header = peek_val::<[u8; 0x34]>(pool)?;
    let entries = pointer(&header, 0)?;
    let count = word(&header, 0xc)? as usize;
    let i = (handle >> 8) as usize;
    if word(&header, 8)? as usize != STRIDE || !(1..=MAX_SLOTS).contains(&count) || i >= count {
        return None;
    }
    let flag = pointer(&header, 0x28)?.checked_add(i * 4)?;
    let mask = word(&header, 0x30)?;
    let bits = peek_val::<u32>(flag)?;
    let result = if bits >> 31 != 0 || mask & !bits != 0 || bits >> 24 != handle & 0xff {
        Marker::Missing
    } else {
        let record = peek_val::<[u8; STRIDE]>(entries.checked_add(i * STRIDE)?)?;
        let location = pointer(&record, 0xb0)?;
        if word(&record, 0x140)? != handle
            || record[0x14a] != 0
            || peek_val::<usize>(location)? != base.checked_add(POLY)?
        {
            return None;
        }
        Marker::Present(peek_val::<u32>(location.checked_add(0x20)?)?)
    };
    (peek_val::<usize>(slot)? == pool
        && peek_val::<u32>(flag)? == bits
        && peek_val::<[u8; 0x34]>(pool)? == header)
        .then_some(result)
}

/// Wait for the gameplay HUD to populate before requesting any new areas.
/// Counting needs no per-marker location reads.
pub(crate) fn map_ready(base: usize) -> bool {
    scan(base, Scan::Count).is_some_and(|s| s.live >= 50)
}

pub(crate) fn supported(base: usize) -> bool {
    BlipTrace::start(base).is_some()
}

#[derive(Default)]
pub(crate) struct BlipTrace {
    base: usize,
    last: Option<Instant>,
    previous: Option<Snapshot>,
}

impl BlipTrace {
    pub(crate) fn start(base: usize) -> Option<Self> {
        // Verify the pool load and GET_BLIP_COORDS location pointer load.
        (peek_val::<[u8; 7]>(base.checked_add(0x00C1_A91C)?)?
            == [0x48, 0x8b, 0x0d, 0x05, 0xbf, 0xfa, 0x06]
            && peek_val::<[u8; 7]>(base.checked_add(0x05E5_368C)?)?
                == [0x48, 0x8b, 0x88, 0xb0, 0, 0, 0])
        .then_some(Self {
            base,
            ..Self::default()
        })
    }

    pub(crate) fn append(&mut self, line: &mut String, pos: Vec3) {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        self.last = Some(Instant::now());
        let Some(now) = snapshot(self.base, pos) else {
            line.push_str(" blips=unavailable");
            return;
        };
        let _ = write!(line, " blips={} tracked={}", now.live, now.markers.len());
        let before = self.previous.as_ref().map(|s| &s.markers);
        for (id, desc) in &now.markers {
            if before.and_then(|m| m.get(id)) != Some(desc) {
                let _ = write!(line, " [+{id:08X} {desc}]");
            }
        }
        if let Some(prev) = before {
            for id in prev.keys().filter(|id| !now.markers.contains_key(id)) {
                let _ = write!(line, " [-{id:08X}]");
            }
        }
        self.previous = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put32(buf: &mut [u8], offset: usize, value: u32) {
        buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_ptr(buf: &mut [u8], offset: usize, value: usize) {
        buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn area_ids_are_global_but_points_are_local() {
        let mut data = [0u8; 0x50];
        let addr = data.as_ptr() as usize;
        put_ptr(&mut data, 0, POLY);
        put32(&mut data, 0x20, 0x11223344);
        put32(&mut data, 0x30, 500f32.to_bits());
        let desc = location(0, addr, Vec3::ZERO).unwrap();
        assert_eq!(desc, "poly area=11223344 bounds_anchor=500.0,0.0,0.0");
        put_ptr(&mut data, 0, POINT);
        put32(&mut data, 0x10, 500f32.to_bits());
        assert_eq!(location(0, addr, Vec3::ZERO), None);
        assert!(
            location(0, addr, Vec3::new(500.0, 0.0, 0.0))
                .unwrap()
                .starts_with("point ")
        );
        put_ptr(&mut data, 0, RADIUS);
        put32(&mut data, 0x20, f32::NAN.to_bits());
        assert_eq!(location(0, addr, Vec3::ZERO), None);
    }

    #[test]
    fn filters_invalid_slots_and_emits_changes_only() {
        let mut records = [0u8; STRIDE * 4];
        let mut header = [0u8; 0x34];
        let pool = header.as_ptr() as usize;
        let base = (&pool as *const usize as usize) - POOL_SLOT;
        let mut area = [0u8; 0x50];
        put_ptr(&mut area, 0, base + 0x0662_4C00);
        put32(&mut area, 0x20, 0x1234abcd);
        let flags = [0x82000001u32, 0x02000001, 0x02000001, 0x02000001];
        put_ptr(&mut header, 0, records.as_ptr() as usize);
        put32(&mut header, 8, STRIDE as u32);
        put32(&mut header, 12, 4);
        put_ptr(&mut header, 0x28, flags.as_ptr() as usize);
        put32(&mut header, 0x30, 1);
        for (i, record) in records.as_chunks_mut::<STRIDE>().0.iter_mut().enumerate() {
            put32(record, 0x140, (i as u32) << 8 | 2);
            put32(record, 0x88, 0x50a12a3a);
            put_ptr(record, 0xb0, area.as_ptr() as usize);
            record[0x114] = 1;
        }
        records[STRIDE + 0x14a] = 1;
        records[2 * STRIDE + 0x140] = 3;
        let mut trace = BlipTrace {
            base,
            ..Default::default()
        };
        let mut line = String::new();
        trace.append(&mut line, Vec3::ZERO);
        assert!(line.contains("blips=1 tracked=1 [+00000302 obb area=1234ABCD style=50A12A3A"));
        trace.last = None;
        line.clear();
        trace.append(&mut line, Vec3::ZERO);
        assert_eq!(line, " blips=1 tracked=1");
        assert_eq!(marker(base, 0x302), None); // OBB, not a VIckiMOD polygon
        assert_eq!(published_bank(base), None);
        put32(&mut records, 3 * STRIDE + 0x88, 0x50E5_1B78);
        put32(&mut records, 3 * STRIDE + 0x110, 0x1F5E_72FD);
        assert_eq!(published_bank(base), None); // Only polygons qualify.
        put_ptr(&mut area, 0, base + POLY);
        area[0x28] = 1;
        std::hint::black_box((&area, &records));
        assert_eq!(
            published_bank(base),
            Some(BankPolygon {
                id: 0x1234abcd,
                flags: [true, false]
            })
        );
        area[0x18] = 2;
        std::hint::black_box(&area);
        assert_eq!(published_bank(base), None);
        area[0x18] = 0;
        std::hint::black_box(&area);
        assert_eq!(marker(base, 0x302), Some(Marker::Present(0x1234abcd)));
        assert_eq!(marker(base, 0x301), Some(Marker::Missing));
        put_ptr(&mut area, 0, base + 0x0662_4C00);
        std::hint::black_box(&area);
        records[3 * STRIDE + 0x14a] = 1;
        std::hint::black_box(&records);
        trace.last = None;
        line.clear();
        trace.append(&mut line, Vec3::ZERO);
        assert_eq!(line, " blips=0 tracked=0 [-00000302]");
        put32(&mut header, 12, u32::MAX);
        std::hint::black_box(&header);
        assert!(snapshot(base, Vec3::ZERO).is_none());
    }
}
