//! Offline native prop authoring for the 1.0.2.1 action camera template.
//! Inputs are trusted, locally exported **add-on** resources. A successful
//! conversion says nothing about streaming, registration or live collision.
//! See docs/native-archetypes.md for the exact input contract.

use crate::hash::{joaat_ci, joaat_cs, murmur3_x64_64_ci};

const HEADER: usize = 16;
const CAMERA: &str = "prop_am_camera_action_01a";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("expected a decoded 1.0.2.1 RSC8 resource")]
    Resource,
    #[error("expected an independent map types file with exactly one base archetype")]
    MapTypes,
    #[error("expected matching mod-owned model, asset and archetype identifiers")]
    Identity,
    #[error("unsupported collision template")]
    Collision,
    #[error("drawable needs a finite bounding box and matching sphere")]
    Bounds,
}

type Result<T> = std::result::Result<T, Error>;

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

fn system(bytes: &[u8], kind: u32) -> Result<&[u8]> {
    if bytes.len() < HEADER || &bytes[..4] != b"RSC8" || u32_at(bytes, 4) != kind {
        return Err(Error::Resource);
    }
    let sys_flags = u32_at(bytes, 8);
    let gfx_flags = u32_at(bytes, 12);
    let sys = (sys_flags & 0x7fff_fff0) as usize;
    let gfx = (gfx_flags & 0xffff_fff0) as usize;
    if (sys_flags & 15) << 4 | (gfx_flags & 15) != kind & 255
        || !(0xd0..=super::MAX_BYTES).contains(&sys)
        || gfx > super::MAX_BYTES
        || (kind == 0x1f03) != (gfx == 0)
        || bytes.len() != HEADER + sys + gfx
    {
        return Err(Error::Resource);
    }
    Ok(&bytes[HEADER..HEADER + sys])
}

// Only read pointers inside a record whose full length has already been checked.
fn pointer(data: &[u8], field: usize, size: usize) -> Result<usize> {
    let raw = u64_at(data, field);
    let offset = raw.checked_sub(0x5000_0000).ok_or(Error::Resource)?;
    if size > data.len() || offset > (data.len() - size) as u64 {
        return Err(Error::Resource);
    }
    Ok(offset as usize)
}

// Meta pointers encode a one-based block and a byte offset into that block.
fn record(data: &[u8], packed: u64, kind: u32, stride: usize) -> Result<usize> {
    let count = (u32_at(data, 0x4c) & 0xffff) as usize;
    let table = pointer(data, 0x38, count * 16)?;
    let index = (packed & 0xfffff) as usize;
    if index == 0 || index > count || packed >> 56 != 0 {
        return Err(Error::MapTypes);
    }
    let entry = table + (index - 1) * 16;
    let length = u32_at(data, entry + 4) as usize;
    let offset = packed >> 20;
    if u32_at(data, entry) != kind
        || !length.is_multiple_of(stride)
        || !offset.is_multiple_of(stride as u64)
        || offset + stride as u64 > length as u64
    {
        return Err(Error::MapTypes);
    }
    Ok(pointer(data, entry + 8, length)? + offset as usize)
}

fn archetype(data: &[u8], name: &str) -> Result<usize> {
    if &data[0x10..0x18] != b"0DRPz\0\0\0" {
        return Err(Error::MapTypes);
    }
    let root = record(data, u64_at(data, 0x20), joaat_cs(b"CMapTypes"), 80)?;
    // Both length and capacity must be one. Never alter a stock table.
    if u32_at(data, root + 0x20) != 0x10001 {
        return Err(Error::MapTypes);
    }
    let list = record(data, u64_at(data, root + 0x18), 7, 8)?;
    let at = record(
        data,
        u64_at(data, list),
        joaat_cs(b"CBaseArchetypeDef"),
        184,
    )?;
    let short = joaat_ci(name);
    let model = murmur3_x64_64_ci(name);
    let guid = u64_at(data, at + 0xa0);
    if matches!(short, 0 | u32::MAX)
        || matches!(model, 0 | u64::MAX)
        || short == joaat_ci(CAMERA)
        || model == murmur3_x64_64_ci(CAMERA)
        || u64_at(data, at + 8) != model
        || u64_at(data, at + 0x20) != model
        || u32_at(data, at + 0x78) != short
        || u32_at(data, at + 0x88) != short
        || u32_at(data, at + 0x84) != 2
        || u32_at(data, at + 0x80) != joaat_ci(CAMERA)
        || guid == 0
        || guid != murmur3_x64_64_ci(&format!("vise-addon:{name}"))
        || guid != u64_at(data, at + 0xa8)
    {
        return Err(Error::Identity);
    }
    Ok(at)
}

fn floats(data: &[u8], at: usize) -> [f32; 3] {
    std::array::from_fn(|i| f32::from_bits(u32_at(data, at + 4 * i)))
}

fn write(data: &mut [u8], at: usize, values: &[f32]) {
    for (i, value) in values.iter().enumerate() {
        data[at + 4 * i..at + 4 * i + 4].copy_from_slice(&value.to_le_bytes());
    }
}

fn identifier(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Validate a complete stem against a provider, e.g. `othermod` and
/// `othermod_supply_02`. The template reserves 25 bytes before ".#dr".
pub fn valid_model_name(provider: &str, name: &str) -> bool {
    name.len() <= CAMERA.len()
        && name != CAMERA
        && identifier(provider)
        && name
            .strip_prefix(provider)
            .and_then(|s| s.strip_prefix('_'))
            .is_some_and(identifier)
}

/// Fit one axis-aligned solid box to a local drawable exported by VISE
/// stream-prop in add-on mode. Pass the exact stem without a file extension.
/// Only the known template layout is supported. Failures leave both inputs intact.
pub fn fit_box(name: &str, drawable: &mut [u8], map_types: &mut [u8]) -> Result<()> {
    // The raw resources do not carry a plugin ID. Require a legal split.
    // The CLI and host check the actual provider before using the stem.
    if name.len() > CAMERA.len()
        || !name
            .match_indices('_')
            .any(|(i, _)| valid_model_name(&name[..i], name))
    {
        return Err(Error::Identity);
    }
    let at = archetype(system(map_types, 0x1f03)?, name)?;
    let d = system(drawable, 0x1fb1)?;
    // This template has an embedded compound, a shared current/previous
    // transform array, and a box as the first child. Pin the exact offsets
    // so a malformed pointer cannot redirect writes into an unrelated record.
    let compound = 0x36a0;
    let child = 0x3ce0;
    let matrix = 0xe0;
    let counts = 0x5d50;
    let label = 0x5900;
    let filters = 0x28e0;
    if d.len() != 0x5da0
        || pointer(d, 0xc8, 0xb0)? != compound
        || pointer(d, 0xa8, 30)? != label
        || &d[label..label + 30] != b"prop_am_camera_action_01a.#dr\0"
        || d[compound + 0x10] != 6
        || u32_at(d, compound + 0x98) != 0x0010_0010
        || u32_at(d, compound + 0x9c) != 7
        || pointer(d, compound + 0x70, 128)? != 0x3b80
        || pointer(d, 0x3b80, 0x70)? != child
        || d[child + 0x10] != 3
        || pointer(d, compound + 0x78, 64)? != matrix
        || pointer(d, compound + 0x80, 64)? != matrix
        || pointer(d, compound + 0x88, 16 * 16)? != filters
        || u64_at(d, filters) != 0x02
        || u64_at(d, filters + 8) != 0x0061_0000
        || u64_at(d, filters + 32) != 0x3e
        || u64_at(d, filters + 40) != 0x0020_07f3_3e40
        || pointer(d, compound + 0x90, 16)? != counts
        || u32_at(d, counts) != 2
        || u32_at(d, counts + 4) != 16
    {
        return Err(Error::Collision);
    }

    let lo = floats(d, 0x30);
    let hi = floats(d, 0x40);
    let centre = floats(d, 0x20);
    let radius = f32::from_bits(u32_at(d, 0x2c));
    let size: [f32; 3] = std::array::from_fn(|i| hi[i] - lo[i]);
    let half = size.map(|a| a * 0.5);
    let [x, y, z] = size;
    let [xx, yy, zz] = size.map(|a| a * a);
    if !size.iter().all(|a| (0.01..=50.0).contains(a))
        || !(0..3).all(|i| (centre[i] - (lo[i] + half[i])).abs() <= 0.0001)
        || !radius.is_finite()
        || (radius - (xx + yy + zz).sqrt() * 0.5).abs() > 0.0001
    {
        return Err(Error::Bounds);
    }
    let margin = half.into_iter().fold(0.16_f32, f32::min) * 0.25;
    let inertia = [(yy + zz) / 12., (xx + zz) / 12., (xx + yy) / 12., x * y * z];

    // The first camera box has a narrow collision filter. Use the third
    // child's combined filter, also used by single-box cabinets and the
    // stock wood crate. Keep the box material and existing allocations.
    let d = &mut drawable[HEADER..];
    d.copy_within(filters + 32..filters + 48, filters);
    d[label..label + 30].fill(0);
    let filename = format!("{name}.#dr");
    d[label..label + filename.len()].copy_from_slice(filename.as_bytes());
    for (base, min, max, origin) in [
        (compound, lo, hi, centre),
        (child, half.map(|a| -a), half, [0.; 3]),
    ] {
        write(d, base + 0x14, &[radius]);
        write(d, base + 0x20, &max);
        write(d, base + 0x2c, &[margin]);
        write(d, base + 0x30, &min);
        write(d, base + 0x40, &origin);
        write(d, base + 0x50, &origin);
        write(d, base + 0x60, &inertia);
    }
    write(
        d,
        matrix,
        &[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., centre[0], centre[1], centre[2], 0.,
        ],
    );
    d[compound + 0x98..compound + 0x9c].copy_from_slice(&0x10001u32.to_le_bytes());
    d[compound + 0xa0..compound + 0xa8].fill(0);
    d[counts + 4..counts + 8].copy_from_slice(&1u32.to_le_bytes());

    let a = &mut map_types[HEADER + at..];
    write(a, 0x40, &lo);
    write(a, 0x4c, &hi);
    write(a, 0x58, &centre);
    write(a, 0x64, &[radius]);
    a[0x80..0x84].copy_from_slice(&joaat_ci(name).to_le_bytes());
    a[0x90..0xa0].fill(0); // No camera-specific extensions.
    Ok(())
}

#[cfg(test)]
mod tests;
