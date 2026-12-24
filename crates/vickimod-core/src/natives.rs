//! RAGE 9 `v1.0.2.1` script native scanner & 16-byte-aligned `CallContext` invoker.
//! Discovers ~6,805 native handlers by their `cmp dword [rcx + 10h], 0` + `js`
//! error-hash store signature and `.pdata` function bounds.

use std::slice;

pub const GET_PLAYER_CHARACTER_HASH: u64 = 0x6BB6_83FC_651C_CE47;
pub const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
pub const GET_ENTITY_COORDS: u64 = 0x6C66_0BB2_5792_A0F9;
pub const SET_ENTITY_COORDS: u64 = 0xF9F5_FD94_F97B_C258;
pub const SET_ENTITY_HEADING: u64 = 0xBA3B_9AE4_30D4_63F9;
pub const SET_ENTITY_INVINCIBLE: u64 = 0x3BD9_0347_5A3C_78C9;
pub const CLEAR_PLAYER_WANTED_LEVEL: u64 = 0x6D73_8559_B1B4_6693;
pub const GET_INTERIOR_FROM_COLLISION: u64 = 0xDE70_5969_AFAB_2E5A;
pub const GET_INTERIOR_FROM_ENTITY: u64 = 0xA89B_909E_4BE8_9767;
pub const GET_ROOM_KEY_FROM_ENTITY: u64 = 0x14AD_5039_F891_B91F;
pub const ACTIVATE_INTERIOR_ENTITY_SET: u64 = 0x3207_5696_6C76_D04C;
pub const PAD_DISABLE_CONTROL_ACTION: u64 = 0xF863_0943_0166_4992;
pub const PAD_IS_DISABLED_CONTROL_PRESSED: u64 = 0x6A8D_A5B5_0C5D_E432;
pub const PAD_IS_DISABLED_CONTROL_JUST_PRESSED: u64 = 0xE224_B6D0_A7FB_E8EF;
pub const PAD_IS_CONTROL_JUST_RELEASED: u64 = 0x62C7_BE19_AF06_BFDA;
pub const PAD_IS_DISABLED_CONTROL_RELEASED: u64 = 0x0C77_8822_9B71_1C18;
pub const GRAPHICS_PROJECT: u64 = 0x3374_F139_34AF_2850;

const COUNT_CHECK: [u8; 4] = [0x83, 0x79, 0x10, 0x00];
const MOST_BEFORE: u32 = 0x20;
const NATIVE_SLOTS: usize = 32;

#[repr(C)]
struct CallContext {
    args: *mut u64,
    ret: *mut u64,
    count: i32,
    rest: [u32; 23],
}

#[repr(C, align(16))]
struct Slots([u64; NATIVE_SLOTS]);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Natives {
    list: Vec<(u64, u32)>,
    pub repeated: usize,
    pub unplaced: usize,
}

impl Natives {
    pub fn find(&self, hash: u64) -> Option<u32> {
        self.list
            .binary_search_by_key(&hash, |e| e.0)
            .ok()
            .map(|i| self.list[i].1)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Scans raw `(rva, bytes)` executable sections + `.pdata` unwind table.
    pub fn scan(code: &[(usize, &[u8])], functions: &[(u32, u32)]) -> Self {
        let mut found: Vec<(u64, u32)> = Vec::new();
        let mut unplaced = 0usize;

        for &(start, bytes) in code {
            let mut from = 0usize;
            while let Some(k) = bytes
                .get(from..)
                .and_then(|rest| rest.windows(4).position(|w| w == COUNT_CHECK))
            {
                let at = from + k;
                from = at + 1;
                let Some(hash) = error_target(bytes, at)
                    .and_then(|t| bytes.get(t..))
                    .and_then(error_hash)
                else {
                    continue;
                };
                let Ok(rva) = u32::try_from(start + at) else {
                    continue;
                };
                match function_start(functions, rva).filter(|&begin| rva - begin <= MOST_BEFORE) {
                    Some(begin) => found.push((hash, begin)),
                    None => unplaced += 1,
                }
            }
        }

        found.sort_unstable();
        found.dedup();
        let mut natives = Natives {
            unplaced,
            ..Natives::default()
        };
        for group in found.chunk_by(|a, b| a.0 == b.0) {
            match group {
                [one] => natives.list.push(*one),
                _ => natives.repeated += 1,
            }
        }
        natives
    }

    /// Scans a live mapped PE32+ image in-process.
    ///
    /// # Safety
    /// `title_base..title_base + image_size` must be a valid mapped PE32+ image.
    pub unsafe fn scan_mapped(title_base: usize, image_size: usize) -> Self {
        let img = unsafe { slice::from_raw_parts(title_base as *const u8, image_size) };
        let Some((code_secs, pdata_bytes)) = pe_sections(img, false) else {
            return Self::default();
        };
        let functions = functions_of(pdata_bytes);
        Self::scan(&code_secs, &functions)
    }

    /// Scans an on-disk PE32+ file buffer using raw file offsets.
    pub fn scan_pe_file(file_bytes: &[u8]) -> Self {
        let Some((code_secs, pdata_bytes)) = pe_sections(file_bytes, true) else {
            return Self::default();
        };
        let functions = functions_of(pdata_bytes);
        Self::scan(&code_secs, &functions)
    }
}

/// Calls a native handler at `handler_addr` with up to 32 `u64` argument slots.
///
/// # Safety
/// Must be called on the title's own thread (e.g. from `Defer(4)`), and `handler_addr`
/// must be a valid RAGE 9 script native handler in the mapped title image.
pub unsafe fn call_native(handler_addr: usize, args: &[u64]) -> [u64; 4] {
    let mut slots = Slots([0; NATIVE_SLOTS]);
    let n = args.len().min(NATIVE_SLOTS);
    slots.0[..n].copy_from_slice(&args[..n]);
    let mut ret = Slots([0; NATIVE_SLOTS]);
    let mut ctx = CallContext {
        args: slots.0.as_mut_ptr(),
        ret: ret.0.as_mut_ptr(),
        count: n as i32,
        rest: [0; 23],
    };
    let handler: unsafe extern "system" fn(*mut CallContext) =
        unsafe { std::mem::transmute(handler_addr) };
    unsafe { handler(&mut ctx) };
    [ret.0[0], ret.0[1], ret.0[2], ret.0[3]]
}

pub fn functions_of(pdata: &[u8]) -> Vec<(u32, u32)> {
    let (chunks, _) = pdata.as_chunks::<12>();
    let mut functions: Vec<(u32, u32)> = chunks
        .iter()
        .map(|e| {
            (
                u32::from_le_bytes([e[0], e[1], e[2], e[3]]),
                u32::from_le_bytes([e[4], e[5], e[6], e[7]]),
            )
        })
        .filter(|&(begin, end)| begin < end)
        .collect();
    functions.sort_unstable();
    functions
}

fn function_start(functions: &[(u32, u32)], rva: u32) -> Option<u32> {
    let i = functions.partition_point(|f| f.0 <= rva).checked_sub(1)?;
    let (begin, end) = functions[i];
    (rva < end).then_some(begin)
}

fn error_target(code: &[u8], at: usize) -> Option<usize> {
    let tail = code.get(at + 4..at + 14)?;
    for k in 0..tail.len() {
        if tail[k] == 0x78 {
            let rel = *tail.get(k + 1)? as i8;
            return (at + 4 + k + 2).checked_add_signed(rel as isize);
        }
        if tail[k] == 0x0F && tail.get(k + 1) == Some(&0x88) {
            let rel = i32::from_le_bytes(tail.get(k + 2..k + 6)?.try_into().ok()?);
            return (at + 4 + k + 6).checked_add_signed(rel as isize);
        }
    }
    None
}

fn error_hash(block: &[u8]) -> Option<u64> {
    let b = block.get(..16)?;
    let load = b[..2] == [0x48, 0x8B] && (b[2] & 0xF8) == 0 && !matches!(b[2], 4 | 5);
    let movabs = b[3] == 0x48 && (0xB8..=0xBF).contains(&b[4]);
    let store = b[13..15] == [0x48, 0x89] && (b[15] & 0xC7) == 0 && (b[15] >> 3) == (b[4] - 0xB8);
    (load && movabs && store).then(|| u64::from_le_bytes(b[5..13].try_into().unwrap()))
}

type PeSections<'a> = (Vec<(usize, &'a [u8])>, &'a [u8]);

pub fn pe_sections(bytes: &[u8], use_raw_offsets: bool) -> Option<PeSections<'_>> {
    if bytes.len() < 0x100 || &bytes[0..2] != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes[0x3C..0x40].try_into().ok()?) as usize;
    if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
        return None;
    }
    let nsec = u16::from_le_bytes(bytes[pe + 6..pe + 8].try_into().ok()?) as usize;
    let opt_sz = u16::from_le_bytes(bytes[pe + 20..pe + 22].try_into().ok()?) as usize;
    let sec_off = pe + 24 + opt_sz;

    let mut code = Vec::new();
    let mut pdata: &[u8] = &[];
    for i in 0..nsec {
        let s = bytes.get(sec_off + i * 40..sec_off + (i + 1) * 40)?;
        let name_raw = &s[0..8];
        let vsz = u32::from_le_bytes(s[8..12].try_into().ok()?) as usize;
        let rva = u32::from_le_bytes(s[12..16].try_into().ok()?) as usize;
        let rsz = u32::from_le_bytes(s[16..20].try_into().ok()?) as usize;
        let roff = u32::from_le_bytes(s[20..24].try_into().ok()?) as usize;
        let chars = u32::from_le_bytes(s[36..40].try_into().ok()?);

        let (off, len) = if use_raw_offsets {
            (roff, vsz.min(rsz))
        } else {
            (rva, vsz)
        };
        let Some(sec_bytes) = bytes.get(off..off + len) else {
            continue;
        };
        if (chars & 0x2000_0000) != 0 {
            code.push((rva, sec_bytes));
        }
        if name_raw.starts_with(b".pdata\0") || name_raw == b".pdata\0\0" {
            pdata = sec_bytes;
        }
    }
    Some((code, pdata))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_handler(hash: u64) -> Vec<u8> {
        let mut code = vec![0x56, 0x57, 0x48, 0x83, 0xEC, 0x28];
        code.extend(COUNT_CHECK);
        code.extend([0x48, 0x89, 0xCE, 0x78, 0x01, 0xC3]);
        code.extend([0x48, 0x8B, 0x06, 0x48, 0xB9]);
        code.extend(hash.to_le_bytes());
        code.extend([0x48, 0x89, 0x08, 0xC3]);
        code
    }

    #[test]
    fn scans_synthetic_native_handlers() {
        let h1 = synthetic_handler(PLAYER_PED_ID);
        let h2 = synthetic_handler(GET_ENTITY_COORDS);
        let mut code = Vec::new();
        let mut funcs = Vec::new();
        for h in [h1, h2] {
            let b = 0x1000 + code.len() as u32;
            funcs.push((b, b + h.len() as u32));
            code.extend(h);
            code.resize(code.len().next_multiple_of(16), 0xCC);
        }
        let natives = Natives::scan(&[(0x1000, &code)], &funcs);
        assert_eq!(natives.find(PLAYER_PED_ID), Some(0x1000));
        assert_eq!(natives.find(GET_ENTITY_COORDS), Some(0x1000 + 0x30));
    }
}
