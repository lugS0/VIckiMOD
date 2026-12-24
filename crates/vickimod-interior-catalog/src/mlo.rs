//! Decode interior archetypes, rooms and placements in resource order.
//! Based on Mandy's world_interior_names.py, world_archetypes.py and docs/world.md
//! (GPL-3.0, https://github.com/bogusz58/mandy/tree/19d5f83cd5e22408f4fc7b010428889e1422fde8).

mod schema;
#[cfg(test)]
mod tests;

pub use schema::required_len;
use schema::{Layout, Resource, word};
use serde_json::{Value, json};

// Case-sensitive joaat IDs from the resource schema. Offsets are per resource.
const ARCHETYPE: u32 = 0x1050_6455; // CMloArchetypeDef
const INSTANCE: u32 = 0x09cc_28be; // CMloInstanceDef
const ROOM: u32 = 0x0b18_11f1; // CMloRoomDef
const SET: u32 = 0xd6a7_99f9; // CMloEntitySet
const NAME: u32 = 0xe6e1_7f14;
const BB_MIN: u32 = 0xd9ef_8236;
const BB_MAX: u32 = 0xe78a_a618;
const ROOM_KEY: u32 = 0xa261_e0a9;
const ENTITY_SETS: u32 = 0x45bc_b930;
const ARCHETYPE_NAME: u32 = 0xa023_a02c;
const POSITION: u32 = 0x0116_6164;
const ROTATION: u32 = 0x77dd_4010;
const SCALE_XY: u32 = 0x9ca3_2637;
const SCALE_Z: u32 = 0x10fb_7c42;

struct Record<'a> {
    layout: Layout<'a>,
    bytes: &'a [u8],
}

impl<'a> Record<'a> {
    fn field(&self, name: u32) -> Option<(u8, &'a [u8])> {
        let field = self.layout.field(name)?;
        Some((field[8], self.bytes.get(word(field, 4) as usize..)?))
    }

    fn hash(&self, name: u32) -> Option<u32> {
        let (ty, data) = self.field(name)?;
        match ty {
            0x10 | 0x11 | 0x60 => Some(u32::from(*data.first()?)),
            0x12 | 0x13 => Some(u32::from(u16::from_le_bytes(*data.first_chunk()?))),
            0x14 | 0x15 | 0x4a => Some(u32::from_le_bytes(*data.first_chunk()?)),
            _ => None,
        }
    }

    // Widen the stored numbers before any arithmetic or JSON formatting.
    fn vector<const N: usize>(&self, name: u32) -> Option<[f64; N]> {
        let (_, data) = self.field(name)?;
        let mut values = [0.0; N];
        for (i, value) in values.iter_mut().enumerate() {
            let scalar = f32::from_le_bytes(*data.get(4 * i..)?.first_chunk()?);
            if !scalar.is_finite() {
                return None;
            }
            *value = f64::from(scalar);
        }
        Some(values)
    }

    fn placement(&self) -> Option<Value> {
        let name = self.hash(ARCHETYPE_NAME)?;
        let position = self.vector::<3>(POSITION)?;
        Some(json!({
            "archetype": name,
            "position": position,
            "rotation": self.vector::<4>(ROTATION).unwrap_or([0.0, 0.0, 0.0, 1.0]),
            "scale_xy": self.vector::<1>(SCALE_XY).unwrap_or([1.0])[0],
            "scale_z": self.vector::<1>(SCALE_Z).unwrap_or([1.0])[0],
        }))
    }

    fn room(&self) -> Option<Value> {
        let name = self.hash(NAME)?;
        let lo = self.vector::<3>(BB_MIN)?;
        let hi = self.vector::<3>(BB_MAX)?;
        Some(json!([name, lo, hi, self.hash(ROOM_KEY).unwrap_or(0)]))
    }

    fn array(
        &self,
        resource: &Resource<'a>,
        field: &[u8; 16],
        kind: u32,
        layout: Layout<'a>,
    ) -> Option<std::slice::ChunksExact<'a, u8>> {
        // The low 20 bits select a 1-based block. The remaining bits hold
        // a byte displacement within that block, shared by multiple arrays.
        let data = self
            .bytes
            .get(word(field, 4) as usize..)?
            .first_chunk::<10>()?;
        let pointer = u64::from_le_bytes(*data.first_chunk()?);
        let count = u16::from_le_bytes([data[8], data[9]]) as usize;
        if count == 0 || layout.stride == 0 {
            return None;
        }
        let index = ((pointer & 0x000f_ffff) as usize).checked_sub(1)?;
        let block = resource.blocks.get(index)?;
        if word(block, 0) != kind {
            return None;
        }
        let offset = usize::try_from(pointer >> 20).ok()?;
        let tail = resource.payload(block)?.get(offset..)?;
        let bytes = tail.get(..layout.stride.checked_mul(count)?)?;
        Some(bytes.chunks_exact(layout.stride))
    }

    fn archetype(
        &self,
        resource: &Resource<'a>,
        windowed: bool,
        budget: &mut usize,
        out: &mut Vec<Value>,
    ) -> Option<()> {
        let Some(name) = self.hash(NAME) else {
            return Some(());
        };
        let mut rooms = Vec::new();
        if let Some(layout) = resource.room
            && let Some(rows) = self
                .layout
                .fields
                .iter()
                .filter(|f| f[8] == 0x52)
                .find_map(|field| self.array(resource, field, ROOM, layout))
        {
            *budget = budget.checked_sub(rows.len())?;
            rooms.extend(rows.filter_map(|bytes| Record { layout, bytes }.room()));
        }
        // The original generator scans entity sets only when --start or
        // --limit is supplied. Full catalogs depend on the empty default.
        let mut sets = Vec::new();
        if windowed
            && let Some(layout) = resource.set
            && let Some(field) = self.layout.field(ENTITY_SETS)
            && let Some(rows) = self.array(resource, field, SET, layout)
        {
            *budget = budget.checked_sub(rows.len())?;
            sets.extend(
                rows.filter_map(|bytes| Record { layout, bytes }.hash(NAME))
                    .filter(|&id| id != 0),
            );
        }
        out.push(json!({
            "name": name,
            "bb_min": self.vector::<3>(BB_MIN),
            "bb_max": self.vector::<3>(BB_MAX),
            "tags": [],
            "rooms": rooms,
            "default_entity_sets": sets,
        }));
        Some(())
    }
}

impl Resource<'_> {
    fn decode(
        &self,
        windowed: bool,
        archetypes: &mut Vec<Value>,
        placements: &mut Vec<Value>,
    ) -> Option<()> {
        // Many pointers can alias the same bytes. Limit the total number of
        // emitted records per resource independently of the compressed size.
        let mut budget = 65_536usize;
        for block in self.blocks {
            let kind = word(block, 0);
            let layout = match kind {
                ARCHETYPE => self.archetype,
                INSTANCE => self.instance,
                _ => continue,
            };
            let (Some(layout), Some(payload)) = (layout, self.payload(block)) else {
                continue;
            };
            if layout.stride == 0 || !payload.len().is_multiple_of(layout.stride) {
                continue;
            }
            let rows = payload.chunks_exact(layout.stride);
            budget = budget.checked_sub(rows.len())?;
            for bytes in rows {
                let record = Record { layout, bytes };
                if kind == ARCHETYPE {
                    record.archetype(self, windowed, &mut budget, archetypes)?;
                } else if let Some(placement) = record.placement() {
                    placements.push(placement);
                }
            }
        }
        Some(())
    }
}

/// Decode one fully assembled resource. The source order determines placement IDs.
pub fn parse(
    data: &[u8],
    windowed: bool,
    archetypes: &mut Vec<Value>,
    placements: &mut Vec<Value>,
) {
    if let Some(resource) = Resource::read(data) {
        let initial = (archetypes.len(), placements.len());
        if resource.decode(windowed, archetypes, placements).is_none() {
            archetypes.truncate(initial.0);
            placements.truncate(initial.1);
        }
    }
}
