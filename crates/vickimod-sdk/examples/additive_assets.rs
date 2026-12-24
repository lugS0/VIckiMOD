//! Offline preflight of a custom sign, icon and label. No renderer or game.
use vickimod_sdk::{
    assets::{Asset, Catalog, Error, Prop, Texture, Vertex, label_name},
    hash::joaat_ci,
    loot_spawn::content::{Definition, Kind, Record, Site},
    math::Vec3,
};

fn main() -> Result<(), Error> {
    // Supply actual reserved IDs from a known catalog in a packaging tool.
    let mut catalog = Catalog::new([joaat_ci("stock_sign")]);
    let sign = Prop {
        texture: "art.checkerboard".into(),
        vertices: [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .map(|[u, v]| Vertex {
                position: [u, 0., 1. - v],
                uv: [u, v],
            })
            .into(),
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    catalog.add(
        "booth",
        [
            ("booth.sign".into(), Asset::Prop(sign)),
            ("booth.title".into(), Asset::Label("Parking pass".into())),
        ],
    )?;
    let pass = Definition {
        id: "booth.pass".into(),
        name: "Parking pass".into(),
        native: 0,
        model: Some("booth.sign".into()),
        icon: Some("art.checkerboard".into()),
        label: label_name("booth.title"),
        kind: Kind::Item {
            group: "booth.passes".into(),
        },
    };
    let record = Record::encode(&pass).expect("valid VIckiMOD definition");
    let site = Site::new(Vec3::ZERO, None, [(pass.id.clone(), 1)]).unwrap();
    let original_site = serde_json::to_vec(&site).unwrap();
    // The saved site remains intact when a provider is missing.
    assert!(matches!(catalog.bind(&pass), Err(Error::Missing(key)) if key == "art.checkerboard"));
    let texture = Texture {
        width: 2,
        height: 2,
        rgba: vec![
            255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255,
        ],
    };
    catalog.add(
        "art",
        [("art.checkerboard".into(), Asset::Texture(texture))],
    )?;
    let restored: Site = serde_json::from_slice(&original_site).unwrap();
    let count = restored
        .resolve(|id| {
            record
                .decode()
                .filter(|d| d.id == id && catalog.bind(d).is_ok())
        })
        .unwrap();
    assert_eq!(count, 1);
    let assets = catalog.bind(&pass)?;
    let model = assets.model.unwrap();
    assert!(std::ptr::eq(model.texture, assets.icon.unwrap()));
    println!(
        "{} resolved offline with {} triangles and a {}x{} shared texture",
        assets.label.unwrap(),
        model.prop.indices.len() / 3,
        model.texture.width,
        model.texture.height
    );
    Ok(())
}
