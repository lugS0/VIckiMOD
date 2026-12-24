//! Check a local pack or explicitly stage its verified texture deltas.
use std::{
    fs::File,
    io::{Cursor, Write},
    path::PathBuf,
};
use vickimod_vehicles::textures::{POOLS, import, load};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let assets = args.first().is_some_and(|p| p.as_os_str() == "--assets");
    let offline = args.first().is_some_and(|p| p.as_os_str() == "--offline");
    let args = if assets || offline {
        &args[1..]
    } else {
        &args[..]
    };
    if !(if offline || assets { 3..=4 } else { 2..=3 }).contains(&args.len()) {
        return Err(
            "usage: vickimod-logos --offline <pack> <game directory> <new directory> [VEHICLES.md]\n       vickimod-logos <pack> <game directory> [texture file]\n       vickimod-logos --assets <pack> <dstorage cache> <new directory> [decoded models]".into(),
        );
    }
    let mut input = File::open(&args[0])?;
    let prepare = |file: &mut dyn std::io::Read| {
        if offline {
            return vickimod_vehicles::assets::offline::prepare(
                file,
                &args[1],
                &args[2],
                args.get(3).map(|p| p.as_path()),
            );
        }
        vickimod_vehicles::assets::prepare(
            file,
            &args[1],
            &args[2],
            args.get(3).map(|p| p.as_path()),
        )
    };
    let pack = if args[0]
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
    {
        let mut zip = zip::ZipArchive::new(input)?;
        let name = {
            let mut candidates = zip
                .file_names()
                .filter(|name| name.rsplit('/').next() == Some("logos.pak"));
            let name = candidates.next().ok_or("no logos.pak")?.to_owned();
            if candidates.next().is_some() {
                return Err("ambiguous logos.pak".into());
            }
            name
        };
        let mut source = zip.by_name(&name)?;
        if assets || offline {
            return Ok(prepare(&mut source)?);
        }
        import(source)?
    } else {
        if assets || offline {
            return Ok(prepare(&mut input)?);
        }
        import(input)?
    };
    for pool in POOLS {
        let source = File::open(args[1].join(pool))?;
        let overlay = load(Cursor::new(&pack), pool, source)?;
        println!("Verified {} ranges in {pool}", overlay.ranges());
    }
    if let Some(dest) = args.get(2) {
        let mut out = File::create_new(dest)?;
        out.write_all(&pack)?;
        out.sync_all()?;
        println!("Wrote {} bytes to {}", pack.len(), dest.display());
    }
    Ok(())
}
