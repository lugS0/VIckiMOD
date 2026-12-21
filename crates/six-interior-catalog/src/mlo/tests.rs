use super::*;

fn put<const N: usize>(buf: &mut [u8], at: usize, n: [u8; N]) {
    buf[at..at + N].copy_from_slice(&n);
}

fn field(buf: &mut [u8], at: usize, hash: u32, offset: u32, kind: u8) {
    put(buf, at, hash.to_le_bytes());
    put(buf, at + 4, offset.to_le_bytes());
    buf[at + 8] = kind;
}

fn pointer(buf: &mut [u8], at: usize, start: u32) {
    put(buf, at, (0x5000_0000 | start).to_le_bytes());
}

// A resource with four layouts, each at different offsets. The room array
// starts in the middle of the first block and the set array precedes the rooms
// member in the schema. Positions and rotations have nonstandard offsets.
fn resource() -> Vec<u8> {
    let mut b = vec![0; 0x420];
    put(&mut b, 0x10, *b"0DRPz");
    pointer(&mut b, 0x28, 0x60);
    pointer(&mut b, 0x38, 0xe0);
    b[0x48] = 4;
    b[0x4c] = 4;
    let mut member = 0x120;
    for (i, (kind, stride, block, size, fields)) in [
        (
            ROOM,
            0x20u32,
            0x300,
            0x60u32,
            &[
                (NAME, 0, 0x4a),
                (ROOM_KEY, 4, 0x4a),
                (BB_MIN, 8, 0x33),
                (BB_MAX, 20, 0x33),
            ][..],
        ),
        (
            ARCHETYPE,
            0x40,
            0x360,
            0x40,
            &[
                (ENTITY_SETS, 0, 0x52),
                (123, 16, 0x52),
                (NAME, 32, 0x4a),
                (BB_MIN, 36, 0x32),
                (BB_MAX, 48, 0x32),
            ],
        ),
        (
            INSTANCE,
            0x30,
            0x3a0,
            0x60,
            &[
                (POSITION, 0, 0x32),
                (SCALE_XY, 12, 0x21),
                (SCALE_Z, 16, 0x21),
                (ARCHETYPE_NAME, 20, 0x4a),
                (ROTATION, 24, 0x34),
            ],
        ),
        (SET, 4, 0x400, 12, &[(NAME, 0, 0x4a)]),
    ]
    .into_iter()
    .enumerate()
    {
        let row = 0x60 + i * 32;
        put(&mut b, row, kind.to_le_bytes());
        pointer(&mut b, row + 16, member);
        put(&mut b, row + 24, stride.to_le_bytes());
        b[row + 30] = fields.len() as u8;
        for &(hash, offset, ty) in fields {
            field(&mut b, member as usize, hash, offset, ty);
            member += 16;
        }
        let info = 0xe0 + i * 16;
        put(&mut b, info, kind.to_le_bytes());
        put(&mut b, info + 4, size.to_le_bytes());
        pointer(&mut b, info + 8, block);
    }
    b[0x320] = 21;
    b[0x340] = 22;
    b[0x344] = 32;
    put(&mut b, 0x348, (-2.0f32).to_le_bytes());
    b[0x360] = 4;
    b[0x368] = 3;
    put(&mut b, 0x370, (1u64 | (0x20 << 20)).to_le_bytes());
    b[0x378] = 2;
    b[0x380] = 55;
    put(&mut b, 0x384, (-7.0f32).to_le_bytes());
    for (i, at) in [0x3a0, 0x3d0].into_iter().enumerate() {
        put(&mut b, at, (100.0 + i as f32).to_le_bytes());
        put(&mut b, at + 12, 1.0f32.to_le_bytes());
        put(&mut b, at + 16, 0.998f32.to_le_bytes());
        b[at + 20] = 55;
        put(&mut b, at + 36, 1.0f32.to_le_bytes());
    }
    b[0x400] = 101;
    b[0x408] = 102;
    b
}

fn decoded(input: &[u8], windowed: bool) -> (Vec<Value>, Vec<Value>) {
    let mut items = (Vec::new(), Vec::new());
    parse(input, windowed, &mut items.0, &mut items.1);
    items
}

#[test]
fn reads_layouts_by_hash_and_preserves_source_order_and_float_precision() {
    let (arch, rows) = decoded(&resource(), false);
    assert_eq!(arch.len(), 1);
    assert_eq!(arch[0]["name"], 55);
    assert_eq!(arch[0]["bb_min"][0], -7.0);
    assert_eq!(arch[0]["rooms"][0][0], 21);
    assert_eq!(
        arch[0]["rooms"][1],
        json!([22, [-2.0, 0.0, 0.0], [0.0, 0.0, 0.0], 32])
    );
    assert_eq!(arch[0]["default_entity_sets"], json!([]));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["archetype"], 55);
    assert_eq!(rows[0]["position"][0], 100.0);
    assert_eq!(rows[1]["position"][0], 101.0);
    assert_eq!(rows[1]["rotation"], json!([0.0, 0.0, 0.0, 1.0]));
    assert_eq!(rows[1]["scale_z"], f64::from(0.998f32));
    let (arch, _) = decoded(&resource(), true);
    assert_eq!(arch[0]["default_entity_sets"], json!([101, 102]));
}

#[test]
fn resolves_continuations_in_stages_and_ignores_graphics_pointers() {
    let mut b = resource();
    assert_eq!(required_len(&b[..0x50]), Some(0x120));
    assert_eq!(required_len(&b[..0xe0]), Some(0x210));
    assert_eq!(required_len(&b[..0x120]), Some(0x40c));
    assert_eq!(required_len(&b), Some(b.len()));
    put(&mut b, 0x118, 0x6000_5000u64.to_le_bytes());
    assert_eq!(required_len(&b[..0x120]), Some(0x400));
    assert_eq!(decoded(&b, true).0[0]["default_entity_sets"], json!([]));
    put(&mut b, 0xe4, u32::MAX.to_le_bytes());
    assert_eq!(required_len(&b), None);
}

#[test]
fn rejects_truncated_and_invalid_tables_and_bounds_arrays_to_their_own_block() {
    let mut b = resource();
    for len in 0..0x40c {
        assert_eq!(decoded(&b[..len], true), (vec![], vec![]));
    }
    b[0x378] = 3;
    assert_eq!(decoded(&b, false).0[0]["rooms"], json!([]));
    b[0x378] = 1;
    put(&mut b, 0x370, 4097u64.to_le_bytes());
    assert_eq!(decoded(&b, false).0[0]["rooms"], json!([]));
    put(&mut b, 0x370, u64::MAX.to_le_bytes());
    assert_eq!(decoded(&b, false).0[0]["rooms"], json!([]));
    put(&mut b, 0x70, 0x6000_0000u64.to_le_bytes());
    assert_eq!(required_len(&b), None);
    assert_eq!(decoded(&b, true), (vec![], vec![]));
}

#[test]
fn oversized_record_counts_discard_only_the_invalid_resource() {
    let mut b = resource();
    let (mut definitions, mut rows) = decoded(&b, false);
    put(&mut b, 0xb8, 1u32.to_le_bytes());
    put(&mut b, 0x104, 65_536u32.to_le_bytes());
    b.resize(0x3a0 + 65_536, 0);
    parse(&b, false, &mut definitions, &mut rows);
    assert_eq!(definitions.len(), 1);
    assert_eq!(rows.len(), 2);
}

#[test]
fn split_resources_cross_worker_boundaries_without_reordering_or_duplicates() -> anyhow::Result<()>
{
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    fn stream(buf: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(buf)?;
        encoder.finish()
    }

    // Each resource starts 16 bytes before a worker boundary. The first
    // crosses a compressed continuation, the second a raw system page.
    let mut archive = vec![0; 0x4010];
    put(&mut archive, 0, *b"9FPR");
    put(&mut archive, 4, 0x10u32.to_le_bytes());
    for (start, name) in [(0x1000usize, 65), (0x2000, 34), (0x3000, 55)] {
        let mut data = resource();
        for i in [0x380, 0x3b4, 0x3e4] {
            data[i] = name;
        }
        let (page, tail) = match start {
            0x1000 => (stream(&data[..0x100])?, stream(&data[0x100..])?),
            0x2000 => (stream(&data[..0x300])?, data[0x300..].to_vec()),
            _ => (stream(&data)?, Vec::new()),
        };
        archive[start..start + page.len()].copy_from_slice(&page);
        let next = (start + page.len()).next_multiple_of(16);
        archive[next..next + tail.len()].copy_from_slice(&tail);
    }
    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(&archive)?;
    file.flush()?;
    let single = crate::archive::scan(file.path(), 1, None, None)?;
    let parallel = crate::archive::scan(file.path(), 4, None, None)?;
    assert_eq!(single.archetypes, parallel.archetypes);
    assert_eq!(single.placements, parallel.placements);
    let names: Vec<_> = single.placements.iter().map(|p| &p["archetype"]).collect();
    assert_eq!(json!(names), json!([65, 65, 34, 34, 55, 55]));
    assert_eq!(single.archetypes.len(), 3);
    assert_eq!(single.archetypes[0]["default_entity_sets"], json!([]));

    let partial = crate::archive::scan(file.path(), 4, Some(0x1001), None)?;
    assert_eq!(partial.placements, &single.placements[2..]);
    assert_eq!(
        partial.archetypes[0]["default_entity_sets"],
        json!([101, 102])
    );
    Ok(())
}
