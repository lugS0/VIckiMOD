//! Author two original case meshes, then fit their native collision after local
//! export. Run from the VIckiMOD root as described in docs/native-archetypes.md.
use std::{collections::BTreeSet, env, fmt::Write, fs, path::PathBuf};
use vickimod_sdk::{
    assets::archetypes::{fit_box, valid_model_name},
    hash::{joaat_ci, murmur3_x64_64_ci},
};

type Block<'a> = dyn FnMut(&str, [f32; 3], [f32; 3]) + 'a;

fn mesh(design: fn(&mut Block<'_>)) -> String {
    let mut obj = String::new();
    let mut index = 1;
    let mut block = |material: &str, [x, y, z]: [f32; 3], [a, b, c]: [f32; 3]| {
        writeln!(obj, "usemtl {material}").unwrap();
        for h in [z, c] {
            for (u, v) in [(x, y), (a, y), (a, b), (x, b)] {
                writeln!(obj, "v {u:.4} {v:.4} {h:.4}").unwrap();
            }
        }
        for [i, j, k, l] in [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ] {
            writeln!(
                obj,
                "f {} {} {} {}",
                index + i,
                index + j,
                index + k,
                index + l
            )
            .unwrap();
        }
        index += 8;
    };
    design(&mut block);
    obj
}

fn flight_case(block: &mut Block<'_>) {
    block("ink", [-0.65, -0.44, 0.09], [0.65, 0.44, 0.79]);
    block("steel", [-0.666, -0.456, 0.035], [0.666, 0.456, 0.11]);
    block("gold", [-0.66, -0.45, 0.79], [0.66, 0.45, 0.90]);
    for z in [0.21, 0.66] {
        block("gold", [-0.657, -0.452, z], [0.657, 0.452, z + 0.03]);
    }
    for x in [-0.61, 0.61] {
        for y in [-0.395, 0.395] {
            block(
                "ink",
                [x - 0.07, y - 0.085, 0.],
                [x + 0.07, y + 0.085, 0.93],
            );
        }
    }
    for x in [-0.365, 0.365] {
        block(
            "steel",
            [x - 0.048, -0.461, 0.75],
            [x + 0.048, 0.461, 0.916],
        );
        for s in [-1., 1.] {
            block(
                "steel",
                [x - 0.057, 0.45 * s - 0.021, 0.62],
                [x + 0.057, 0.45 * s + 0.021, 0.81],
            );
            block(
                "ink",
                [x - 0.025, 0.47 * s - 0.007, 0.655],
                [x + 0.025, 0.47 * s + 0.007, 0.73],
            );
        }
    }
    // Raised VI monogram on both sides, facing outwards.
    for s in [-1., 1.] {
        let stencil = [
            "1     1 1111",
            "1     1  11 ",
            " 1   1   11 ",
            "  1 1    11 ",
            "   1    1111",
        ];
        for (row, line) in stencil.iter().enumerate() {
            for (col, cell) in line.bytes().enumerate() {
                if cell == b'1' {
                    let x = -s * (col as f32 - 5.5) * 0.055;
                    let z = 0.45 - (row as f32 - 2.) * 0.06;
                    block(
                        "white",
                        [x - 0.027, 0.44 * s - 0.009, z - 0.029],
                        [x + 0.027, 0.44 * s + 0.009, z + 0.029],
                    );
                }
            }
        }
    }
}

fn supply_case(block: &mut Block<'_>) {
    // Wide moulded shell, lid gasket and a pair of runners.
    block("blue", [-0.805, -0.365, 0.03], [0.805, 0.365, 0.35]);
    block("ink", [-0.81, -0.37, 0.35], [0.81, 0.37, 0.37]);
    block("white", [-0.815, -0.375, 0.37], [0.815, 0.375, 0.46]);
    for y in [-0.26, 0.26] {
        block("ink", [-0.765, y - 0.052, 0.], [0.765, y + 0.052, 0.055]);
    }
    for x in [-0.77, 0.77] {
        for y in [-0.33, 0.33] {
            block("ink", [x - 0.07, y - 0.07, 0.], [x + 0.07, y + 0.07, 0.11]);
        }
    }
    // Blue reinforcing ribs on the lid, with a white inset between them.
    for x in [-0.70, -0.56, -0.42, 0.42, 0.56, 0.70] {
        block(
            "blue",
            [x - 0.036, -0.335, 0.452],
            [x + 0.036, 0.335, 0.485],
        );
    }
    block("blue", [-0.32, -0.30, 0.455], [0.32, 0.30, 0.484]);
    // Raised lid symbol and matching smaller marks on both long sides.
    block("white", [-0.217, -0.072, 0.48], [0.217, 0.072, 0.50]);
    for s in [-1., 1.] {
        block(
            "white",
            [-0.072, 0.144 * s - 0.072, 0.48],
            [0.072, 0.144 * s + 0.072, 0.50],
        );
        let y = 0.367 * s;
        block(
            "white",
            [-0.108, y - 0.008, 0.155],
            [0.108, y + 0.008, 0.227],
        );
        for v in [-0.072, 0.072] {
            block(
                "white",
                [-0.036, y - 0.008, 0.155 + v],
                [0.036, y + 0.008, 0.227 + v],
            );
        }
        // Recessed carry grips at the short ends.
        let x = 0.81 * s;
        block("ink", [x - 0.012, -0.165, 0.135], [x + 0.012, 0.165, 0.295]);
        block("steel", [x - 0.03, -0.18, 0.228], [x + 0.03, 0.18, 0.283]);
        for x in [-0.60, 0.60] {
            block(
                "ink",
                [x - 0.07, y - 0.017, 0.226],
                [x + 0.07, y + 0.017, 0.445],
            );
            block(
                "steel",
                [x - 0.046, 0.386 * s - 0.014, 0.27],
                [x + 0.046, 0.386 * s + 0.014, 0.395],
            );
        }
        for x in [-0.405, -0.33, -0.255, 0.255, 0.33, 0.405] {
            block(
                "ink",
                [x - 0.016, y - 0.006, 0.128],
                [x + 0.016, y + 0.006, 0.257],
            );
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let usage = "native_crate mesh <build dir> | fit <build dir> <plugin> <plugin_model>...";
    let [action, dir, names @ ..] = &args[..] else {
        return Err(usage.into());
    };
    let dir = PathBuf::from(dir);
    if action == "mesh" && names.is_empty() {
        fs::create_dir(&dir)?;
        fs::write(dir.join("crate.obj"), mesh(flight_case))?;
        fs::write(dir.join("supply.obj"), mesh(supply_case))?;
    } else if action == "fit" && names.len() >= 2 {
        let provider = names[0].to_str().ok_or(usage)?;
        let input = dir.join("addon");
        let mut shorts = BTreeSet::new();
        let mut models = BTreeSet::new();
        let mut files = Vec::new();
        for stem in &names[1..] {
            let name = stem.to_str().ok_or(usage)?;
            if !valid_model_name(provider, name)
                || !shorts.insert(joaat_ci(name))
                || !models.insert(murmur3_x64_64_ci(name))
            {
                return Err(format!("invalid or duplicate model name {name:?}").into());
            }
            let drawable = format!("{name}.zdr");
            let types = format!("{name}.ztyp");
            let mut dr = fs::read(input.join(&drawable))?;
            let mut typ = fs::read(input.join(&types))?;
            fit_box(name, &mut dr, &mut typ)?;
            files.extend([(drawable, dr), (types, typ)]);
        }
        let out = dir.join("native");
        fs::create_dir(&out)?;
        for (name, data) in files {
            fs::write(out.join(name), data)?;
        }
    } else {
        return Err(usage.into());
    }
    Ok(())
}

#[test]
fn both_samples_have_fitted_corners_and_ground_level_origins() {
    for (obj, [x, y, z]) in [
        (mesh(flight_case), [0.68, 0.48, 0.93]),
        (mesh(supply_case), [0.84, 0.40, 0.50]),
    ] {
        let vertices: Vec<[f32; 3]> = obj
            .lines()
            .filter_map(|line| line.strip_prefix("v "))
            .map(|line| {
                let mut xyz = line.split_whitespace();
                std::array::from_fn(|_| xyz.next().unwrap().parse().unwrap())
            })
            .collect();
        assert!(
            vertices
                .iter()
                .any(|&[u, v, w]| { u.abs() == x && v.abs() == y && (w == 0. || w == z) })
        );
        for (axis, (min, max)) in [(-x, x), (-y, y), (0., z)].into_iter().enumerate() {
            let coords = vertices.iter().map(|v| v[axis]);
            assert_eq!(coords.clone().reduce(f32::min), Some(min));
            assert_eq!(coords.reduce(f32::max), Some(max));
        }
    }
}
