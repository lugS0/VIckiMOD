//! Location keys, display names and entry points in common.rpf.
use crate::{archive, profiles};
use anyhow::{Context, Result, ensure};
use flate2::bufread::ZlibDecoder;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{fs::File, io::Read, path::Path};

const MAX: u64 = 64 << 20;
const ROOT: &str = "<GameShape__Data__LocationNameLoopkup";
const END: &str = "</GameShape__Data__LocationNameLoopkup>";

fn lookup_xml(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut cursor = archive::data_start(bytes, bytes.len() as u64)? as usize;
    let mut xml = Vec::new();
    while cursor + 1 < bytes.len() {
        if !archive::zlib(&bytes[cursor..]) {
            cursor += 1;
            continue;
        }
        let mut chunk = Vec::new();
        let mut decoder = ZlibDecoder::new(&bytes[cursor..bytes.len().min(cursor + (8 << 20))]);
        if decoder
            .by_ref()
            .take(MAX + 1)
            .read_to_end(&mut chunk)
            .is_err()
            || decoder.total_in() == 0
        {
            cursor += 2;
            continue;
        }
        cursor += decoder.total_in() as usize;
        if xml.is_empty() && !chunk.windows(ROOT.len()).any(|w| w == ROOT.as_bytes()) {
            continue;
        }
        ensure!(
            (xml.len() + chunk.len()) as u64 <= MAX,
            "Oversized location table"
        );
        let search = xml.len().saturating_sub(END.len());
        xml.extend_from_slice(&chunk);
        if let Some(p) = xml[search..]
            .windows(END.len())
            .position(|w| w == END.as_bytes())
        {
            xml.truncate(search + p + END.len());
            return Ok(xml);
        }
    }
    anyhow::bail!("Missing or incomplete location table in common.rpf")
}

#[derive(Default, Deserialize)]
struct Lookup {
    #[serde(default, rename = "InteriorNames")]
    names: Names,
}
#[derive(Default, Deserialize)]
struct Names {
    #[serde(default, rename = "Item")]
    items: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    #[serde(default, rename = "@key")]
    key: String,
    #[serde(default, rename = "Item")]
    items: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    #[serde(default, rename = "Name")]
    name: Name,
    #[serde(rename = "Pos")]
    pos: Option<Position>,
}
#[derive(Default, Deserialize)]
struct Name {
    #[serde(default, rename = "@value")]
    value: String,
    #[serde(default, rename = "$text")]
    text: String,
}
#[derive(Deserialize)]
struct Position {
    #[serde(default, rename = "@x")]
    x: String,
    #[serde(default, rename = "@y")]
    y: String,
    #[serde(default, rename = "@z")]
    z: String,
}

fn joaat(key: &str) -> u32 {
    let mut hash = 0u32;
    for ch in key.chars().flat_map(char::to_lowercase) {
        hash = hash.wrapping_add(u8::try_from(ch).unwrap_or(b'?') as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

fn parse(xml: &[u8]) -> Result<Value> {
    let xml = xml.strip_prefix(b"\xef\xbb\xbf").unwrap_or(xml);
    let lookup: Lookup = quick_xml::de::from_str(std::str::from_utf8(xml)?)?;
    let mut out = json!({"location_lookup":{}, "key_names":{}, "entry_points_by_hash":{}, "titles_by_hash":{}});
    for entry in lookup.names.items {
        let key = entry.key.trim();
        if key.is_empty() {
            continue;
        }
        let hash = joaat(key).to_string();
        out["key_names"][&hash] = json!(key);
        let mut title = String::new();
        let mut points = Vec::new();
        let mut labels = Vec::new();
        for item in entry.items {
            let name = if item.name.value.is_empty() {
                item.name.text
            } else {
                item.name.value
            };
            let name = name.trim();
            if title.is_empty() {
                title.push_str(name);
            }
            if let Some(pos) = item.pos
                && let [Ok(x), Ok(y), Ok(z)] =
                    [pos.x, pos.y, pos.z].map(|s| s.trim().parse::<f64>())
                && [x, y, z].into_iter().all(f64::is_finite)
            {
                points.push([x, y, z]);
                labels.push(name.to_owned());
            }
        }
        if title.is_empty() {
            title = profiles::humanize(key);
        }
        out["location_lookup"][&hash] = json!(title);
        if !points.is_empty() {
            out["entry_points_by_hash"][&hash] = json!(points);
            out["titles_by_hash"][&hash] = json!(labels);
        }
    }
    Ok(out)
}

pub(crate) fn read(path: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    File::open(path)
        .context("Cannot open common.rpf")?
        .take(MAX + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX, "Oversized common.rpf");
    parse(&lookup_xml(&bytes)?).context("Cannot decode location names")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    #[test]
    fn split_table_preserves_distinct_door_titles() -> Result<()> {
        let mut archive = b"9FPR\x08\0\0\0".to_vec();
        let contents = [
            "other data",
            r#"<GameShape__Data__LocationNameLoopkup><InteriorNames><Item key="Limbo"><Item><Name value="A"/><Pos x="1" y="2" z="3"/></Item>"#,
            r#"<Item><Name>B</Name><Pos x="9" y="8" z="7"/></Item></Item></InteriorNames></GameShape__Data__LocationNameLoopkup>padding"#,
        ];
        for chunk in contents {
            let mut w = ZlibEncoder::new(&mut archive, Compression::best());
            w.write_all(chunk.as_bytes())?;
            w.finish()?;
        }
        let locations = parse(&lookup_xml(&archive)?)?;
        let key = 0xe69e4c84u32.to_string();
        assert_eq!(locations["location_lookup"][&key], "A");
        assert_eq!(locations["titles_by_hash"][&key], json!(["A", "B"]));
        assert_eq!(
            locations["entry_points_by_hash"][&key][1],
            json!([9.0, 8.0, 7.0])
        );
        Ok(())
    }
}
