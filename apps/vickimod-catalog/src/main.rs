//! Native offline VIckiMOD Interiors catalog generator. The launcher supplies fixed
//! arguments; the other input modes support developer fixtures and upgrades.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use vickimod_interior_catalog::{generate, profiles, refresh};

const USAGE: &str = "vickimod-catalog generate (--game-dir DIR [--jobs N] [--start OFFSET] [--limit BYTES] | --summary-json FILE | --enrich-existing FILE [--refresh-locations COMMON.RPF]) --out FILE";

fn publish(path: &Path, value: &Value) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    {
        let mut out = BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer_pretty(&mut out, value)?;
        out.flush()?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn number(arg: &Path) -> Result<u64> {
    let text = arg
        .to_str()
        .context("Expected a decimal or hexadecimal number")?;
    Ok(
        match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            Some(hex) => u64::from_str_radix(hex, 16)?,
            None => text.parse()?,
        },
    )
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    if command.as_deref() == Some("--help".as_ref()) {
        println!("{USAGE}");
        return Ok(());
    }
    ensure!(command.as_deref() == Some("generate".as_ref()), "{USAGE}");
    let (mut game, mut summary, mut existing, mut common, mut output) =
        (None, None, None, None, None);
    let (mut start, mut limit, mut jobs) = (None, None, None);
    while let Some(flag) = args.next() {
        let arg = PathBuf::from(args.next().context(USAGE)?);
        match flag.to_str() {
            Some("--game-dir") if game.is_none() => game = Some(arg),
            Some("--summary-json") if summary.is_none() => summary = Some(arg),
            Some("--enrich-existing") if existing.is_none() => existing = Some(arg),
            Some("--refresh-locations") if common.is_none() => common = Some(arg),
            Some("--out") if output.is_none() => output = Some(arg),
            Some("--start") if start.is_none() => start = Some(number(&arg)?),
            Some("--limit") if limit.is_none() => limit = Some(number(&arg)?),
            Some("--jobs") if jobs.is_none() => jobs = Some(usize::try_from(number(&arg)?)?),
            _ => bail!("{USAGE}"),
        }
    }
    let path = output.context(USAGE)?;
    let review_path = path.with_extension("review.json");
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "Expected a JSON destination"
    );
    ensure!(
        game.is_some() || (start.is_none() && limit.is_none() && jobs.is_none()),
        "{USAGE}"
    );
    ensure!(existing.is_some() || common.is_none(), "{USAGE}");
    let catalog = match (game, summary, existing) {
        (Some(folder), None, None) => generate(&folder, jobs.unwrap_or(4), start, limit)?,
        (None, Some(input), None) => profiles::build(&serde_json::from_slice(&fs::read(input)?)?)?,
        (None, None, Some(input)) => {
            let mut value = serde_json::from_slice(&fs::read(input)?)?;
            if let Some(file) = common {
                refresh(&mut value, &file)?;
            } else {
                profiles::enrich(&mut value, false)?;
            }
            value
        }
        _ => bail!("{USAGE}"),
    };
    let review = profiles::review(&catalog)?;
    publish(&review_path, &review)?;
    publish(&path, &catalog)?;
    println!(
        "Wrote {} placements and {} review entries",
        catalog["interiors"]
            .as_array()
            .context("Missing placements")?
            .len(),
        review.as_array().context("Missing review")?.len()
    );
    Ok(())
}
