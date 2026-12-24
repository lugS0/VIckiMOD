//! A small flight case in metres. Every surface and texel is generated here.
//! The texture atlas holds the printed panels, lid, side grips and trim.
use super::{ASSET, ATLAS};
use six_sdk::assets::{Asset, Catalog, Error, Prop, Provider, Texture, Vertex};

const GOLD: [u8; 3] = [248, 166, 39];
const INK: [u8; 3] = [26, 37, 51];
const STEEL: [u8; 3] = [158, 174, 177];
const WHITE: [u8; 3] = [247, 241, 205];

fn insignia(x: i32, y: i32) -> bool {
    // Stencil cut from a 128 × 60 rectangle, with a slight forward slant.
    let x = x - (60 - y) / 6;
    if !(0..60).contains(&y) {
        return false;
    }
    match x {
        0..=45 => {
            !(12..48).contains(&y)
                || (24..36).contains(&y)
                || (x < 14 && y < 30)
                || (x >= 32 && y >= 30)
        }
        54..=68 => true,
        76..=125 => {
            let d = (y - 30).abs();
            ((x - 101).abs() - d * 3 / 5).abs() <= 8
        }
        _ => false,
    }
}

fn panel(x: i32, y: i32) -> [u8; 3] {
    if (x - 128).abs() >= 116 || !(6..=133).contains(&y) {
        return INK;
    }
    if !(16..=123).contains(&y) {
        return if ((x + y) / 12) % 2 == 0 { GOLD } else { INK };
    }
    if (x - 128).abs() >= 103 || !(22..118).contains(&y) {
        return GOLD;
    }
    if insignia(x - 60, y - 33) {
        return WHITE;
    }
    if (99..109).contains(&y) && (58..198).contains(&x) {
        return if x < 154 || (x + y) % 12 < 7 {
            GOLD
        } else {
            INK
        };
    }
    INK
}

fn grip(x: i32, y: i32) -> [u8; 3] {
    let dx = (x - 64).abs();
    if dx > 51 || !(6..76).contains(&y) {
        return INK;
    }
    if dx > 43 || !(12..70).contains(&y) {
        return GOLD;
    }
    if y < 41 {
        if dx < 33 && (20..29).contains(&y) {
            return STEEL;
        }
        return INK;
    }
    if dx < 30 && y < 64 {
        if y < 47 {
            return WHITE;
        }
        // Small directional pair below the recessed grip.
        let local = (dx - 14).abs();
        if local <= 2 || (y - 49 - local).abs() <= 1 {
            return WHITE;
        }
    }
    INK
}

fn atlas() -> Texture {
    let mut rgba = Vec::with_capacity(256 * 256 * 4);
    for y in 0..256 {
        for x in 0..256 {
            let color = match (x, y) {
                (_, 0..=139) => panel(x, y),
                (0..=127, 140..=219) => grip(x, y - 140),
                (_, 140..=219) => panel((x - 128) * 2, (y - 140) * 140 / 80),
                _ => [INK, GOLD, STEEL, [65, 78, 88]][(x / 64) as usize],
            };
            // Fine painted-metal grain, deterministic across process launches.
            let d = (((x * 397) ^ (y * 79) ^ (x * y * 17)) % 11) - 5;
            rgba.extend(color.map(|v| (i32::from(v) + d) as u8));
            rgba.push(255);
        }
    }
    Texture {
        width: 256,
        height: 256,
        rgba,
    }
}

type Rect = [f32; 4];
const FRONT: Rect = [1., 1., 255., 139.];
const GRIP: Rect = [1., 141., 127., 219.];
const LID: Rect = [129., 141., 255., 219.];
const RUBBER: Rect = [1., 221., 63., 255.];
const ENAMEL: Rect = [65., 221., 127., 255.];
const METAL: Rect = [129., 221., 191., 255.];
const RIM: Rect = [193., 221., 255., 255.];

fn block(mesh: &mut Prop, min: [f32; 3], max: [f32; 3], faces: [Rect; 6]) {
    let [x, y, z] = min;
    let [u, v, w] = max;
    let corners = [
        [x, y, z],
        [u, y, z],
        [u, v, z],
        [x, v, z],
        [x, y, w],
        [u, y, w],
        [u, v, w],
        [x, v, w],
    ];
    // Left-to-right, bottom-to-top as viewed from the outside.
    for ([a, b, c, d], [l, t, r, bottom]) in [
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
        [1, 2, 6, 5],
        [4, 5, 6, 7],
        [3, 2, 1, 0],
    ]
    .into_iter()
    .zip(faces)
    {
        let idx = mesh.vertices.len() as u16;
        for (point, uv) in [(a, [l, bottom]), (b, [r, bottom]), (c, [r, t]), (d, [l, t])] {
            mesh.vertices.push(Vertex {
                position: corners[point],
                uv: uv.map(|n| n / 256.),
            });
        }
        mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|n| idx + n));
    }
}

fn shell() -> Prop {
    let mut p = Prop {
        texture: ATLAS.into(),
        vertices: vec![],
        indices: vec![],
    };
    block(
        &mut p,
        [-0.65, -0.44, 0.09],
        [0.65, 0.44, 0.77],
        [FRONT, FRONT, GRIP, GRIP, ENAMEL, RUBBER],
    );
    block(
        &mut p,
        [-0.666, -0.456, 0.035],
        [0.666, 0.456, 0.11],
        [RIM; 6],
    );
    block(
        &mut p,
        [-0.665, -0.455, 0.735],
        [0.665, 0.455, 0.80],
        [RUBBER; 6],
    );
    block(
        &mut p,
        [-0.66, -0.45, 0.79],
        [0.66, 0.45, 0.90],
        [ENAMEL, ENAMEL, ENAMEL, ENAMEL, LID, RUBBER],
    );
    for x in [-0.61, 0.61] {
        for y in [-0.395, 0.395] {
            block(
                &mut p,
                [x - 0.07, y - 0.074, 0.],
                [x + 0.07, y + 0.074, 0.93],
                [RUBBER; 6],
            );
        }
    }
    for x in [-0.44, 0.44] {
        for y in [-0.45, 0.45] {
            block(
                &mut p,
                [x - 0.062, y - 0.03, 0.635],
                [x + 0.062, y + 0.03, 0.87],
                [METAL; 6],
            );
            block(
                &mut p,
                [x - 0.04, y - 0.038, 0.68],
                [x + 0.04, y + 0.038, 0.78],
                [RIM; 6],
            );
        }
    }
    p
}

pub(super) fn mount(c: &mut Catalog) -> Result<Provider, Error> {
    c.mount(
        "six_playground",
        [
            (ASSET.into(), Asset::Prop(shell())),
            (ATLAS.into(), Asset::Texture(atlas())),
        ],
    )
}
