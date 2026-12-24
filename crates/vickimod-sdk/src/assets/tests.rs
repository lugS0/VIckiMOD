use super::*;
use crate::loot_spawn::content::Kind;

fn tex(value: u8) -> Asset {
    Asset::Texture(Texture {
        width: 1,
        height: 1,
        rgba: vec![value; 4],
    })
}

fn triangle() -> Prop {
    Prop {
        texture: "other.paint".into(),
        vertices: [[0., 0.], [1., 0.], [0., 1.]]
            .map(|[x, y]| Vertex {
                position: [x, y, 0.],
                uv: [x, y],
            })
            .into(),
        indices: vec![0, 1, 2],
    }
}

#[test]
fn stock_and_provider_collisions_reject_whole_batches_without_replacement() {
    let mut c = Catalog::new([joaat_ci("stock_logo"), joaat_ci("MOD_DEFAULT_NAME")]);
    c.add("one", [("one.logo".into(), tex(1))]).unwrap();
    c.add("two", [("two.logo".into(), tex(2))]).unwrap();
    assert_eq!(c.texture("one.logo").unwrap().rgba, [1; 4]);
    assert_eq!(c.texture("two.logo").unwrap().rgba, [2; 4]);
    assert!(matches!(
        c.add(
            "stock",
            [("stock.new".into(), tex(3)), ("stock.logo".into(), tex(4))]
        ),
        Err(Error::Collision(_))
    ));
    assert!(matches!(c.texture("stock.new"), Err(Error::Missing(_))));
    assert!(
        c.add(
            "default",
            [("default.name".into(), Asset::Label("New".into()))]
        )
        .is_err()
    );
    assert!(c.add("one", [("one.logo".into(), tex(5))]).is_err());
    assert_eq!(c.texture("one.logo").unwrap().rgba, [1; 4]);
    assert!(c.add("one", [("other.logo".into(), tex(6))]).is_err());
    assert_eq!(c.bytes, 8);
}

#[test]
fn ambiguous_flattened_names_fail_even_with_distinct_content_ids() {
    let mut c = Catalog::new([]);
    c.add("shop_a", [("shop_a.item".into(), tex(1))]).unwrap();
    assert!(matches!(
        c.add("shop", [("shop.a_item".into(), tex(2))]),
        Err(Error::Collision(_))
    ));
    assert_eq!(c.texture("shop_a.item").unwrap().rgba, [1; 4]);
}

#[test]
fn late_providers_and_wrong_kinds() {
    let mut c = Catalog::new([]);
    let mut item = Definition {
        id: "shop.pass".into(),
        name: "Pass".into(),
        native: 0,
        model: Some("shop.sign".into()),
        icon: Some("other.paint".into()),
        label: label_name("shop.title"),
        kind: Kind::Item {
            group: "shop.items".into(),
        },
    };
    c.add(
        "shop",
        [
            ("shop.sign".into(), Asset::Prop(triangle())),
            ("shop.title".into(), Asset::Label("Pass".into())),
        ],
    )
    .unwrap();
    assert!(matches!(c.bind(&item),Err(Error::Missing(name)) if name=="other.paint"));
    c.add("other", [("other.paint".into(), tex(55))]).unwrap();
    let ready = c.bind(&item).unwrap();
    assert!(std::ptr::eq(
        ready.model.unwrap().texture,
        ready.icon.unwrap()
    ));
    assert_eq!(ready.label, Some("Pass"));
    item.icon = item.model.take();
    assert!(matches!(c.bind(&item), Err(Error::WrongKind(_))));
}

#[test]
fn reject_malformed_mesh_pixels_and_control_text() {
    let mut c = Catalog::new([]);
    for i in 0..7 {
        let mut shape = triangle();
        match i {
            0 => shape.vertices[0].uv[1] = f32::NAN,
            1 => shape.vertices[0].position[0] = f32::INFINITY,
            2 => shape.indices[0] = 3,
            3 => shape.indices[0] = 1,
            4 => shape.indices.push(1),
            5 => shape.vertices[2].position = [2., 0., 0.],
            _ => shape.texture = "../bad".into(),
        }
        assert!(
            c.add("mod", [("mod.mesh".into(), Asset::Prop(shape))])
                .is_err()
        );
    }
    for asset in [
        Asset::Texture(Texture {
            width: 4096,
            height: 4096,
            rgba: vec![0; 4],
        }),
        Asset::Label("".into()),
        Asset::Label("a\nb".into()),
        Asset::Label("a".repeat(1025)),
    ] {
        assert!(c.add("mod", [("mod.invalid".into(), asset)]).is_err());
    }
    assert!(c.entries.is_empty());
}

#[test]
fn temporary_providers_own_exact_namespaces_and_cannot_revoke_later_mounts() {
    let mut c = Catalog::new([joaat_ci("other_stock")]);
    c.add("shop", [("shop.sign".into(), Asset::Prop(triangle()))])
        .unwrap();
    let before = c.bytes;
    assert!(c.mount("shop", [("shop.icon".into(), tex(1))]).is_err());
    assert!(c.mount("other", []).is_err());
    assert!(
        c.mount(
            "other",
            [
                ("other.paint".into(), tex(1)),
                ("other.stock".into(), tex(2))
            ]
        )
        .is_err()
    );
    assert_eq!(c.bytes, before);
    let offer = |value| {
        [
            ("other.paint".into(), tex(value)),
            ("other.name".into(), Asset::Label("VICKIMOD".into())),
        ]
    };
    let original = c.mount("other", offer(3)).unwrap();
    assert_eq!(c.model("shop.sign").unwrap().texture.rgba, [3; 4]);
    assert_eq!(c.label("MOD_OTHER_NAME"), Ok("VICKIMOD"));
    assert!(c.add("other", [("other.extra".into(), tex(1))]).is_err());
    let mut another = Catalog::new([]);
    let wrong = another.mount("other", offer(1)).unwrap();
    assert!(!c.unmount(&wrong));
    assert!(c.unmount(&original));
    assert!(c.label("MOD_OTHER_NAME").is_err());
    assert_eq!(c.bytes, before);
    assert!(matches!(c.model("shop.sign"), Err(Error::Missing(id)) if id=="other.paint"));
    assert!(c.add("other", [("other.stock".into(), tex(1))]).is_err());
    let second = c.mount("other", offer(8)).unwrap();
    assert!(!c.unmount(&original));
    assert_eq!(c.model("shop.sign").unwrap().texture.rgba, [8; 4]);
    assert!(c.unmount(&second));
}

unsafe extern "system" fn emit(
    ctx: *mut c_void,
    name: *const u8,
    n: usize,
    text: *const u8,
    m: usize,
) -> bool {
    // SAFETY: the test owns each span and a counter for the synchronous call.
    unsafe {
        *ctx.cast::<usize>() += 1;
        std::slice::from_raw_parts(name, n) == b"MOD_VICKIMOD_PLAYGROUND"
            && std::slice::from_raw_parts(text, m) == b"Test"
    }
}

unsafe extern "system" fn read(hash: u32, out: *mut u8, size: usize) -> usize {
    if hash != 0x20b8c4ee || size < 4 {
        return 0;
    }
    // SAFETY: the wrapper supplies a live output buffer of sufficient size.
    unsafe {
        out.copy_from_nonoverlapping(b"Test".as_ptr(), 4);
    }
    4
}

#[test]
fn additive_label_abi_only_emits_labels_and_requires_exact_readback() {
    let mut c = Catalog::new([]);
    let mut calls = 0usize;
    c.add(
        "vickimod",
        [
            ("vickimod.logo".into(), tex(1)),
            ("vickimod.playground".into(), Asset::Label("Test".into())),
        ],
    )
    .unwrap();
    // SAFETY: the test callbacks retain only the static reader.
    let reader = unsafe { c.offer_labels((&raw mut calls).cast(), emit, read) }.unwrap();
    assert_eq!(calls, 1);
    assert!(reader.matches(&c, "MOD_VICKIMOD_PLAYGROUND"));
    assert!(!reader.matches(&c, "MOD_MISSING"));
    let mut other = Catalog::new([]);
    other
        .add(
            "vickimod",
            [("vickimod.playground".into(), Asset::Label("Changed".into()))],
        )
        .unwrap();
    assert!(!reader.matches(&other, "MOD_VICKIMOD_PLAYGROUND"));
    assert!(unsafe { other.offer_labels((&raw mut calls).cast(), emit, read) }.is_none());
}
