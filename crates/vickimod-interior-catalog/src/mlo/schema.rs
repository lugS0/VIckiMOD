//! Read the self-described layout of one 0x7a system resource. The layout and
//! limits follow Mandy's world_census.py and world_index.py.

use super::{ARCHETYPE, INSTANCE, ROOM, SET};
use std::ops::Range;

// These accessors are only used on complete, fixed-width table rows. Dynamic
// field offsets are resolved separately within each individual record.
pub(super) fn word(row: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(row[at..at + 4].try_into().unwrap())
}

fn count(row: &[u8], at: usize) -> usize {
    u16::from_le_bytes([row[at], row[at + 1]]) as usize
}

fn system(row: &[u8], at: usize) -> Option<usize> {
    let addr = u64::from_le_bytes(row[at..at + 8].try_into().unwrap());
    (addr >> 28 == 5).then_some((addr & 0x0fff_ffff) as usize)
}

struct Tables {
    structs: Range<usize>,
    blocks: Range<usize>,
}

fn tables(data: &[u8]) -> Option<Tables> {
    let header = data.first_chunk::<0x50>()?;
    if &header[0x10..0x15] != b"0DRPz" {
        return None;
    }
    let ns = count(header, 0x48);
    let nb = count(header, 0x4c);
    if !(1..=4096).contains(&ns) || !(1..=4096).contains(&nb) || count(header, 0x4a) > 4096 {
        return None;
    }
    let st = system(header, 0x28)?;
    let bt = system(header, 0x38)?;
    Some(Tables {
        structs: st..st + ns * 32,
        blocks: bt..bt + nb * 16,
    })
}

fn members(row: &[u8]) -> Option<Range<usize>> {
    let n = count(row, 0x1e);
    if n == 0 {
        return Some(0..0);
    }
    let start = system(row, 0x10)?;
    Some(start..start + n * 16)
}

/// Return the minimum known system extent, including tables crossing pages.
/// Repeat after appending a page because its tables may point farther ahead.
pub fn required_len(data: &[u8]) -> Option<usize> {
    let tables = tables(data)?;
    let mut need = data.len().max(tables.structs.end).max(tables.blocks.end);
    let Some(structs) = data.get(tables.structs) else {
        return Some(need);
    };
    for row in structs.as_chunks::<32>().0 {
        need = need.max(members(row)?.end);
    }
    if let Some(blocks) = data.get(tables.blocks) {
        for block in blocks.as_chunks::<16>().0 {
            let size = word(block, 4) as usize;
            if size > 1 << 24 {
                return None;
            }
            // Graphics blocks have their own segment and no system extent.
            if let Some(start) = system(block, 8) {
                need = need.max(start + size);
            }
        }
    }
    Some(need)
}

#[derive(Clone, Copy)]
pub(super) struct Layout<'a> {
    pub stride: usize,
    pub fields: &'a [[u8; 16]],
}

impl Layout<'_> {
    pub fn field(&self, name: u32) -> Option<&[u8; 16]> {
        self.fields
            .iter()
            .rev()
            .find(|field| word(*field, 0) == name)
    }
}

const ENTITY: u32 = 0xce50_1483;
const MAP: u32 = 0xd359_3fa6;

// Mandy rejects a placement resource if the enclosing map or entity layout
// declares an incompatible type or an out-of-bounds field.
fn valid_field(layout: Layout<'_>, kind: u32, field: &[u8; 16]) -> bool {
    let name = word(field, 0);
    let ty = field[8];
    let valid = match (kind, name) {
        (ENTITY, 0xa023_a02c | 0x67d2_6872)
        | (MAP, 0xe6e1_7f14 | 0xa99c_4651 | 0x67d2_6872 | 0x6a67_5035) => {
            matches!(ty, 0x10..=0x15 | 0x4a)
        }
        (ENTITY, 0xc8a7_b90a | 0x9a7b_6e6d) | (MAP, 0x8bfb_6095) => matches!(ty, 0x08 | 0x4f),
        (ENTITY, 0x0116_6164) | (MAP, 0xdd22_821f | 0xa22e_a335 | 0x1c75_bcf1 | 0x6d07_4437) => {
            matches!(ty, 0x32 | 0x33)
        }
        (ENTITY, 0x77dd_4010) => ty == 0x34,
        (ENTITY, 0x9ca3_2637 | 0x10fb_7c42 | 0xbf74_dfa7 | 0xca97_4bcd) => ty == 0x21,
        (ENTITY, 0x6c8f_1715 | 0x2691_f019) => matches!(ty, 0x10..=0x15 | 0x60),
        (ENTITY, 0xd892_31bd | 0xe74c_3c23 | 0xa687_ac89 | 0x8479_9847) => {
            matches!(ty, 0x10..=0x15)
        }
        _ => return true,
    };
    let width = match ty {
        0x10 | 0x11 | 0x60 => 1,
        0x12 | 0x13 => 2,
        0x08 | 0x4f => 8,
        0x32 | 0x33 => 12,
        0x34 => 16,
        _ => 4,
    };
    valid && u64::from(word(field, 4)) + width <= layout.stride as u64
}

pub(super) struct Resource<'a> {
    pub data: &'a [u8],
    pub blocks: &'a [[u8; 16]],
    pub archetype: Option<Layout<'a>>,
    pub instance: Option<Layout<'a>>,
    pub room: Option<Layout<'a>>,
    pub set: Option<Layout<'a>>,
}

impl<'a> Resource<'a> {
    pub fn read(data: &'a [u8]) -> Option<Self> {
        let tables = tables(data)?;
        let blocks = data.get(tables.blocks)?.as_chunks::<16>().0;
        if !blocks
            .iter()
            .any(|b| matches!(word(b, 0), ARCHETYPE | INSTANCE))
            || required_len(data)? > data.len()
        {
            return None;
        }
        let mut res = Self {
            data,
            blocks,
            archetype: None,
            instance: None,
            room: None,
            set: None,
        };
        for row in data.get(tables.structs)?.as_chunks::<32>().0 {
            let stride = word(row, 0x18) as usize;
            if stride > 1 << 20 || count(row, 0x1e) > 256 {
                return None;
            }
            let fields = data.get(members(row)?)?.as_chunks::<16>().0;
            let layout = Layout { stride, fields };
            let kind = word(row, 0);
            let slot = match kind {
                ARCHETYPE => &mut res.archetype,
                INSTANCE => &mut res.instance,
                ROOM => &mut res.room,
                SET => &mut res.set,
                MAP | ENTITY if !fields.iter().all(|f| valid_field(layout, kind, f)) => {
                    return None;
                }
                _ => continue,
            };
            slot.get_or_insert(layout);
        }
        Some(res)
    }

    pub fn payload(&self, block: &[u8; 16]) -> Option<&'a [u8]> {
        let start = system(block, 8)?;
        self.data.get(start..start + word(block, 4) as usize)
    }
}
