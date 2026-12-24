use super::*;

const NAME: &str = "vickimod_7u_crate";
const DEF: usize = 0x200;

fn word(data: &mut [u8], at: usize, n: u32) {
    data[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn long(data: &mut [u8], at: usize, n: u64) {
    data[at..at + 8].copy_from_slice(&n.to_le_bytes());
}

// Synthetic records only. The test does not need donor files or the game.
fn pair() -> (Vec<u8>, Vec<u8>) {
    let mut dr = vec![0; HEADER + 0x5da0 + 16];
    dr[..4].copy_from_slice(b"RSC8");
    word(&mut dr, 4, 0x1fb1);
    word(&mut dr, 8, 0x5dab);
    word(&mut dr, 12, 17);
    let d = &mut dr[HEADER..];
    for (ptr, offset) in [
        (0xc8, 0x36a0),
        (0xa8, 0x5900),
        (0x3710, 0x3b80),
        (0x3b80, 0x3ce0),
        (0x3718, 0xe0),
        (0x3720, 0xe0),
        (0x3728, 0x28e0),
        (0x3730, 0x5d50),
        (0x3740, 0x3dc0),
    ] {
        long(d, ptr, 0x50000000 + offset);
    }
    d[0x5900..0x5900 + 30].copy_from_slice(b"prop_am_camera_action_01a.#dr\0");
    d[0x36b0] = 6;
    d[0x3cf0] = 3;
    long(d, 0x28e0, 2);
    long(d, 0x28e8, 0x0061_0000);
    long(d, 0x2900, 0x3e);
    long(d, 0x2908, 0x0020_07f3_3e40);
    word(d, 0x3738, 0x100010);
    word(d, 0x373c, 7);
    word(d, 0x5d50, 2);
    word(d, 0x5d54, 16);
    write(d, 0x20, &[2., 0., 1., 6_f32.sqrt()]);
    write(d, 0x30, &[0., -1., 0.]);
    write(d, 0x40, &[4., 1., 2.]);
    d[0x5da0..].fill(0x55);

    let mut typ = vec![0; HEADER + 0x300];
    typ[..4].copy_from_slice(b"RSC8");
    word(&mut typ, 4, 0x1f03);
    word(&mut typ, 8, 0x300);
    word(&mut typ, 12, 3);
    let t = &mut typ[HEADER..];
    t[0x10..0x18].copy_from_slice(b"0DRPz\0\0\0");
    long(t, 0x20, 1);
    long(t, 0x38, 0x50000080);
    word(t, 0x4c, 3);
    for (ptr, kind, len, offset) in [
        (0x80, joaat_cs(b"CMapTypes"), 80, 0x100),
        (0x90, 7, 16, 0x180),
        (0xa0, joaat_cs(b"CBaseArchetypeDef"), 184, DEF),
    ] {
        word(t, ptr, kind);
        word(t, ptr + 4, len);
        long(t, ptr + 8, 0x50000000 + offset as u64);
    }
    long(t, 0x118, 2 | (8 << 20));
    word(t, 0x120, 0x10001);
    long(t, 0x188, 3);
    let a = &mut t[DEF..];
    for off in [8, 0x20] {
        long(a, off, 0x0adce584514cfef0);
    }
    for off in [0x78, 0x88] {
        word(a, off, 0x46c25808);
    }
    for off in [0xa0, 0xa8] {
        long(a, off, 0x0cddae4498afb711);
    }
    word(a, 0x80, joaat_ci(CAMERA));
    word(a, 0x84, 2);
    a[0x90..0xa0].fill(99);
    (dr, typ)
}

#[test]
fn aligns_one_box_with_off_centre_drawable_and_drops_donor_extensions() {
    let (mut dr, mut typ) = pair();
    fit_box(NAME, &mut dr, &mut typ).unwrap();
    let d = &dr[HEADER..];
    let a = &typ[HEADER + DEF..];
    assert_eq!(floats(a, 0x40), [0., -1., 0.]);
    assert_eq!(floats(a, 0x4c), [4., 1., 2.]);
    assert_eq!(floats(a, 0x58), [2., 0., 1.]);
    assert_eq!(u32_at(a, 0x80), joaat_ci(NAME));
    assert_eq!(&a[0x90..0xa0], &[0; 16]);
    assert_eq!(u32_at(d, 0x3738), 0x10001);
    assert_eq!(u64_at(d, 0x28e0), 0x3e);
    assert_eq!(u64_at(d, 0x28e8), 0x0020_07f3_3e40);
    assert_eq!(u64_at(d, 0x3740), 0);
    assert_eq!(u32_at(d, 0x5d54), 1);
    assert_eq!(floats(d, 0xe0 + 48), [2., 0., 1.]);
    assert_eq!(floats(d, 0x36a0 + 0x20), [4., 1., 2.]);
    assert_eq!(floats(d, 0x3ce0 + 0x20), [2., 1., 1.]);
    assert_eq!(floats(d, 0x3ce0 + 0x30), [-2., -1., -1.]);
    assert_eq!(f32::from_bits(u32_at(d, 0x3ce0 + 0x6c)), 16.);
    assert_eq!(&d[0x5da0..], &[0x55; 16]);
    assert_eq!(fit_box(NAME, &mut dr, &mut typ), Err(Error::Identity));
}

#[test]
fn other_plugins_can_fit_models_without_truncation_or_hash_reuse() {
    let max = format!("othermod_{}", "a".repeat(16));
    assert_eq!(max.len(), CAMERA.len());
    for name in [
        "othermod_supply_02",
        "vickimod_playground_case",
        "vickimod_playground_kit",
        &max,
    ] {
        let (mut dr, mut typ) = pair();
        let a = &mut typ[HEADER + DEF..];
        for off in [8, 0x20] {
            long(a, off, murmur3_x64_64_ci(name));
        }
        for off in [0x78, 0x88] {
            word(a, off, joaat_ci(name));
        }
        for off in [0xa0, 0xa8] {
            long(a, off, murmur3_x64_64_ci(&format!("vise-addon:{name}")));
        }
        fit_box(name, &mut dr, &mut typ).unwrap();
        let expected = format!("{name}.#dr\0");
        let label = &dr[HEADER + 0x5900..HEADER + 0x5900 + 30];
        assert!(label.starts_with(expected.as_bytes()));
        assert_eq!(u32_at(&typ, HEADER + DEF + 0x80), joaat_ci(name));
        assert_eq!(u64_at(&dr, HEADER + 0x28e0), 0x3e);
    }
}

#[test]
fn rejects_missing_namespace_unsafe_stems_and_overlong_names() {
    assert!(valid_model_name("othermod", "othermod_supply_02"));
    assert!(valid_model_name(
        "vickimod_playground",
        "vickimod_playground_case"
    ));
    assert!(!valid_model_name(
        "vickimod_playground",
        "vickimod_playground_7case"
    ));
    assert!(!valid_model_name("other", "othermod_supply"));
    assert!(!valid_model_name("prop_am", CAMERA));
    for name in [
        "",
        "crate",
        "othermod_",
        "_crate",
        "othermod__box",
        "othermod_Box",
        "2ndmod_box",
        "othermod.loot",
        "othermod/box",
        "othermod\\box",
        "othermod_é",
        "othermod_a2345678901234567",
        CAMERA,
    ] {
        assert!(!valid_model_name("othermod", name), "{name:?}");
    }
}

#[test]
fn rejects_replacement_names_and_wrong_model_or_asset() {
    let (mut dr, mut typ) = pair();
    for name in [
        CAMERA,
        "vickimod_../x",
        "vickimod_",
        "vickimod_OTHER",
        "vickimod_other",
    ] {
        assert_eq!(fit_box(name, &mut dr, &mut typ), Err(Error::Identity));
    }
    for off in [8, 0x20, 0x78, 0x80, 0x84, 0x88, 0xa0, 0xa8] {
        let mut wrong = typ.clone();
        wrong[HEADER + DEF + off] ^= 1;
        assert_eq!(fit_box(NAME, &mut dr, &mut wrong), Err(Error::Identity));
    }
}

#[test]
fn rejects_bad_resources_before_writing() {
    let (dr, typ) = pair();
    for (off, value) in [
        (4, 0),
        (12, 2),
        (0x38 + HEADER, u64::MAX),
        (0x120 + HEADER, 0x20002),
        (0x118 + HEADER, 0),
        (0x188 + HEADER, 1),
        (0x188 + HEADER, 3 | (184 << 20)),
        (0x188 + HEADER, u64::MAX),
        (0xa8 + HEADER, 0x500002f0),
    ] {
        let mut t = typ.clone();
        long(&mut t, off, value);
        let mut d = dr.clone();
        let before = t.clone();
        assert!(fit_box(NAME, &mut d, &mut t).is_err());
        assert_eq!(t, before);
        assert_eq!(d, dr);
    }
    for off in [
        0x20, 0x2c, 0x30, 0x40, 0xc8, 0x36b0, 0x3718, 0x3728, 0x28e0, 0x28e8, 0x2900, 0x2908,
        0x3cf0, 0x5d54,
    ] {
        let mut d = dr.clone();
        word(&mut d, HEADER + off, f32::NAN.to_bits());
        let mut t = typ.clone();
        let before = d.clone();
        assert!(fit_box(NAME, &mut d, &mut t).is_err());
        assert_eq!(d, before);
        assert_eq!(t, typ);
    }
}
