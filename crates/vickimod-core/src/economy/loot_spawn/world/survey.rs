//! Snapshot both lookup tables on the bridge worker. Read-only, no resolver
//! calls, no native handles or pointers in the returned data.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering::*};
static BASE: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn set_base(base: usize) {
    BASE.store(base, Release)
}
fn sample(root: usize, arena: usize, n: u16, table: usize) -> Option<Vec<u64>> {
    let mut rows = Vec::new();
    if root != 0 {
        let count = peek_val::<u32>(root.checked_add(20)?)? as usize;
        if count > 4096 {
            return None;
        }
        if count > 0 {
            let offsets = peek_val::<usize>(root.checked_add(24)?)?;
            if arena == 0 {
                return None;
            }
            let bytes = crate::memory::peek_bytes(offsets, count * 4)?;
            for &b in bytes.as_chunks::<4>().0 {
                let delta = u32::from_le_bytes(b);
                let Some(r) = arena
                    .checked_add(delta as usize)
                    .filter(|_| delta != 0)
                    .and_then(peek_val::<[u8; 36]>)
                else {
                    rows.push(0);
                    continue;
                };
                let key = u32::from_le_bytes(r[32..36].try_into().ok()?);
                let p = usize::from_le_bytes(r[16..24].try_into().ok()?);
                let status = if r[25] != 1 || p == 0 {
                    1u64
                } else {
                    match p.checked_add(8).and_then(peek_val::<u32>) {
                        Some(k) if k == key => 2,
                        Some(_) => 3,
                        None => 0,
                    }
                };
                // Record only exact known item IDs in the definition prefix.
                // These are leads for validation, never spawn authorization.
                let hits = if status == 2 {
                    p.checked_add(12)
                        .and_then(peek_val::<[u32; 13]>)
                        .map_or(0, |fields| {
                            vickimod_sdk::loot_spawn::trial::ITEMS
                                .iter()
                                .enumerate()
                                .fold(0u64, |bits, (i, (id, _))| {
                                    bits | (u64::from(fields.contains(id)) << i)
                                })
                        })
                } else {
                    0
                };
                rows.push(hits << 40 | status << 32 | u64::from(key));
            }
            if peek_val::<u32>(root.checked_add(20)?)? as usize != count
                || peek_val::<usize>(root.checked_add(24)?)? != offsets
                || crate::memory::peek_bytes(offsets, count * 4)? != bytes
            {
                return None;
            }
        }
    }
    if n > 4096 || (n > 0 && table == 0) {
        return None;
    }
    for i in 0..usize::from(n) {
        let p = peek_val::<usize>(table.checked_add(i * 8)?)?;
        if p == 0 {
            return None;
        }
        rows.push(4u64 << 32 | u64::from(peek_val::<u32>(p.checked_add(8)?)?));
    }
    Some(rows)
}
/// # Safety
/// out must point to capacity writable u64 elements.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_pickup_survey_v1(
    out: *mut u64,
    capacity: usize,
) -> usize {
    let base = BASE.load(Acquire);
    if out.is_null()
        || capacity != 8192
        || base == 0
        || !host::economy_current()
        || STATE.lock().stage == OFF
        || !sites::SITES
            .iter()
            .skip(1)
            .all(|&(r, v)| peek_val::<u128>(base + r) == Some(v))
    {
        return 0;
    }
    let revision = host::economy_revision();
    let pointers = || {
        Some((
            peek_val::<usize>(base + 0x856e320)?,
            peek_val::<usize>(base + 0xab83ec0)?,
            peek_val::<u16>(base + 0x856e210)?,
            peek_val::<usize>(base + 0x856e208)?,
        ))
    };
    let Some(p) = pointers() else { return 0 };
    let Some(rows) = sample(p.0, p.1, p.2, p.3) else {
        return 0;
    };
    if pointers() != Some(p) || revision != host::economy_revision() || !host::economy_current() {
        return 0;
    }
    unsafe { std::ptr::copy_nonoverlapping(rows.as_ptr(), out, rows.len()) }
    rows.len()
}
#[test]
fn full_survey_has_no_128_row_cutoff() {
    let mut payload = [0u32; 16];
    payload[2] = 91;
    payload[4] = vickimod_sdk::loot::WEED;
    let mut row = [0u8; 40];
    row[36..].copy_from_slice(&91u32.to_le_bytes());
    row[29] = 1;
    row[20..28].copy_from_slice(&(payload.as_ptr() as usize).to_le_bytes());
    let offsets = [4u32; 768];
    let mut header = [0u8; 32];
    header[20..24].copy_from_slice(&768u32.to_le_bytes());
    header[24..].copy_from_slice(&(offsets.as_ptr() as usize).to_le_bytes());
    let f = [payload.as_ptr() as usize];
    let all = sample(
        header.as_ptr() as usize,
        row.as_ptr() as usize,
        1,
        f.as_ptr() as usize,
    )
    .unwrap();
    assert_eq!(all.len(), 769);
    assert_eq!(all[767], (1u64 << 40) | 2u64 << 32 | 91);
    assert_eq!(all[768], 4u64 << 32 | 91);
    assert!(sample(0, 0, 4097, 1).is_none());
    std::hint::black_box((&payload, &row, &offsets, &header, &f));
}
