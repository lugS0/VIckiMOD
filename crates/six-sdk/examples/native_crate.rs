//! Author an original crate mesh, then fit its native collision after local
//! export. Run from six-mods as described in docs/native-archetypes.md.
use six_sdk::assets::archetypes::fit_box;
use std::{env, fmt::Write, fs, path::PathBuf};

const MODEL: &str = "six_7u_crate";

fn mesh() -> String {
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
    // Raised SIX lettering on both sides, facing outwards.
    for s in [-1., 1.] {
        let stencil = [
            "111 111 1  1",
            "1    1   11 ",
            "111  1   11 ",
            "  1  1   11 ",
            "111 111 1  1",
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
    obj
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let usage = "native_crate <mesh|fit> <local build directory>";
    let [action, dir] = &args[..] else {
        return Err(usage.into());
    };
    let dir = PathBuf::from(dir);
    if action == "mesh" {
        fs::create_dir(&dir)?;
        fs::write(dir.join("crate.obj"), mesh())?;
    } else if action == "fit" {
        let drawable = format!("{MODEL}.zdr");
        let types = format!("{MODEL}.ztyp");
        let input = dir.join("addon");
        let mut dr = fs::read(input.join(&drawable))?;
        let mut typ = fs::read(input.join(&types))?;
        fit_box(MODEL, &mut dr, &mut typ)?;
        let out = dir.join("native");
        fs::create_dir(&out)?;
        fs::write(out.join(drawable), dr)?;
        fs::write(out.join(types), typ)?;
    } else {
        return Err(usage.into());
    }
    Ok(())
}
