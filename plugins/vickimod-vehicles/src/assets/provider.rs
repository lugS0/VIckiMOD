//! The host supplies the stock resource's flags at mount. Derive the loose
//! RSC8 wrapper from them. Do not change any byte inside either section.
use super::*;
use crate::host::Provider;
use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};
use vickimod_sdk::hash::{joaat_ci, murmur3_x64_64_ci};

type Resolve = unsafe extern "system" fn(u32, u64, u32, u32, u32, *mut u8, usize) -> usize;
type Stream = unsafe extern "system" fn(*mut c_void, u32, Option<Resolve>) -> bool;
type Block = unsafe extern "system" fn(
    *mut c_void,
    *const u8,
    usize,
    u64,
    u64,
    u32,
    *const u8,
    *const u8,
    usize,
) -> bool;
static MODELS: OnceLock<(PathBuf, BTreeMap<u32, Asset>)> = OnceLock::new();

type Text = unsafe extern "system" fn(*mut c_void, u32, *const u8, usize, *const u8, usize) -> bool;
type Loose = unsafe extern "system" fn(
    *mut c_void,
    *const u8,
    usize,
    *const u8,
    usize,
    *const u8,
    usize,
) -> bool;

fn location() -> io::Result<PathBuf> {
    Ok(vickimod_sdk::loaded_mods_root("vickimod_vehicles.asi")
        .ok_or(io::ErrorKind::NotFound)?
        .join("vickimod/vehicle-assets"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let mut buf = Vec::new();
    File::open(path)?
        .take((4 << 20) + 1)
        .read_to_end(&mut buf)?;
    require(buf.len() <= 4 << 20, "oversized catalog")?;
    Ok(serde_json::from_slice(&buf)?)
}

/// # Safety
/// Host copies both UTF-8 spans before returning from each call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_text_v1(ctx: *mut c_void, emit: Text) -> bool {
    // SAFETY: the provider only calls emit synchronously.
    Provider::Text.offer(|| unsafe { offer_text(ctx, emit) })
}

unsafe fn offer_text(ctx: *mut c_void, emit: Text) -> bool {
    let Ok(labels) = location().and_then(|dir| {
        read_json::<Vec<vickimod_core_assets::labels::Label>>(&dir.join("labels.json"))
    }) else {
        return false;
    };
    !labels.is_empty()
        && labels.len() <= 32768
        && labels.iter().all(|l| {
            let (a, b) = (&l.original, &l.replacement);
            // SAFETY: spans are borrowed from labels for this synchronous call.
            unsafe { emit(ctx, l.key, a.as_ptr(), a.len(), b.as_ptr(), b.len()) }
        })
}

/// # Safety
/// Host copies the archive, filename and path before returning.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_loose_v1(ctx: *mut c_void, emit: Loose) -> bool {
    // SAFETY: all paths stay live through the synchronous offer.
    Provider::Loose.offer(|| unsafe { offer_loose(ctx, emit) })
}

unsafe fn offer_loose(ctx: *mut c_void, emit: Loose) -> bool {
    fn verified() -> io::Result<PathBuf> {
        let dir = location()?;
        let c: Catalog = read_json(&dir.join("catalog.json"))?;
        let a = c.resized.ok_or(io::ErrorKind::NotFound)?;
        require(
            a.name == SPORT_META
                && a.system.is_none()
                && a.original == "8f69360fa21b4e824068da1f5a438c26d424a47aef5dfdc2113bdd62aeaa7613"
                && a.target == "e9feac517492196e25be748a0a6e1e4ad1d4b5e568695aff948deaee3dd6155e",
            "unknown metadata",
        )?;
        // Never offer a partial decoded block for a growing file.
        bytes(&dir, &a.original)?;
        let path = dir.join(SPORT_META);
        require(
            path.metadata()?.len() == 354544 && digest(&fs::read(&path)?) == a.target,
            "wrong metadata body",
        )?;
        Ok(path)
    }
    let Ok(file) = verified() else { return false };
    let Some(path) = file.to_str() else {
        return false;
    };
    let archive = "vehicles_cars_sport.rpf";
    // SAFETY: path is alive for this call, names are static.
    unsafe {
        emit(
            ctx,
            archive.as_ptr(),
            archive.len(),
            SPORT_META.as_ptr(),
            SPORT_META.len(),
            path.as_ptr(),
            path.len(),
        )
    }
}

fn bytes(root: &Path, hash: &str) -> io::Result<Vec<u8>> {
    require(hex(hash), "invalid body name")?;
    let mut b = Vec::new();
    File::open(root.join(hash))?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut b)?;
    require(
        b.len() <= LIMIT && digest(&b) == hash,
        "body verification failed",
    )?;
    Ok(b)
}
fn wrap(body: &[u8], system: usize, sys: u32, gfx: u32) -> io::Result<Vec<u8>> {
    require(
        system > 0 && system < body.len() && body.len() <= LIMIT,
        "invalid section split",
    )?;
    let padded = |n: usize| n.next_multiple_of(if n > 65536 { 65536 } else { 16 });
    let a = padded(system);
    let b = padded(body.len() - system);
    let mut out = Vec::with_capacity(16 + a + b);
    out.extend_from_slice(b"RSC8");
    let version = 0x1f00 | ((sys & 15) << 4) | (gfx & 15);
    for v in [
        version,
        (sys & 0x8000000f) | a as u32,
        (gfx & 15) | b as u32,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&body[..system]);
    out.resize(16 + a, 0);
    out.extend_from_slice(&body[system..]);
    out.resize(16 + a + b, 0);
    Ok(out)
}
fn loose(root: &Path, asset: &Asset, sys: u32, gfx: u32) -> io::Result<PathBuf> {
    let system = asset.system.ok_or(io::ErrorKind::InvalidData)?;
    require(
        (sys & 0x7ffffff0) as usize == system
            && (gfx & 0xfffffff0) as usize == asset.source_len - system,
        "stock page sizes differ",
    )?;
    let file = wrap(&bytes(root, &asset.target)?, system, sys, gfx)?;
    let dir = root.join("stream");
    fs::create_dir_all(&dir)?;
    cached_stream(&dir, &asset.name, &file)
}

fn cached_stream(dir: &Path, name: &str, file: &[u8]) -> io::Result<PathBuf> {
    static WRITER: Mutex<()> = Mutex::new(());
    let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let matches = |dest: &Path| -> io::Result<bool> {
        let mut saved = Vec::new();
        File::open(dest)?
            .take(file.len() as u64 + 1)
            .read_to_end(&mut saved)?;
        Ok(saved == file)
    };
    let dest = dir.join(name);
    // Managed updates preserve the stream cache. Keep older wrappers intact
    // for rollback and give changed models their own path with the same stem.
    if !dest.try_exists()? {
        write(&dest, file)?;
        return Ok(dest);
    }
    if matches(&dest)? {
        return Ok(dest);
    }
    let alternate = dir.join(&digest(file)[..16]);
    fs::create_dir_all(&alternate)?;
    let dest = alternate.join(name);
    if dest.try_exists()? {
        require(matches(&dest)?, "stale stream file")?;
    } else {
        write(&dest, file)?;
    }
    Ok(dest)
}

/// VIcki asks for the alternate name after registering this plugin's streams.
/// Some collections expose only their full-width filename stem.
#[unsafe(no_mangle)]
pub extern "system" fn vicki_asset_key64_v1(key: u32) -> u64 {
    MODELS
        .get()
        .and_then(|(_, models)| models.get(&key))
        .and_then(|a| a.name.split_once('.'))
        .map_or(0, |(stem, _)| murmur3_x64_64_ci(stem))
}

unsafe extern "system" fn resolve(
    key: u32,
    long: u64,
    _kind: u32,
    sys: u32,
    gfx: u32,
    out: *mut u8,
    cap: usize,
) -> usize {
    let Some((root, models)) = MODELS.get() else {
        return 0;
    };
    let Some(asset) = models.get(&key) else {
        return 0;
    };
    if long != 0 && vicki_asset_key64_v1(key) != long {
        return 0;
    }
    let Ok(p) = loose(root, asset, sys, gfx) else {
        return 0;
    };
    let Some(path) = p.to_str() else { return 0 };
    if !path.is_ascii() || out.is_null() || path.len() > cap {
        return 0;
    }
    // SAFETY: the caller supplies cap writable bytes for this call.
    unsafe { std::ptr::copy_nonoverlapping(path.as_ptr(), out, path.len()) };
    path.len()
}

/// # Safety
/// Called synchronously by VIcki v1. Both callbacks copy the borrowed spans
/// before returning. A declined batch is discarded by the host.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_assets_v1(
    ctx: *mut c_void,
    stream: Stream,
    block: Block,
) -> bool {
    Provider::Assets.offer(|| {
        let Ok(dir) = location() else { return false };
        // SAFETY: the host lends the context and callbacks for this call.
        unsafe { offer(dir, ctx, stream, block) }.is_ok()
    })
}

unsafe fn offer(root: PathBuf, ctx: *mut c_void, stream: Stream, block: Block) -> io::Result<()> {
    let catalog: Catalog = read_json(&root.join("catalog.json"))?;
    require(
        !catalog.assets.is_empty() && catalog.assets.len() <= 4096,
        "empty or oversized catalog",
    )?;
    let mut models = BTreeMap::new();
    for asset in catalog.assets {
        require(
            valid(&asset.name, asset.system) && hex(&asset.original) && asset.source_len <= LIMIT,
            "unrecognized asset",
        )?;
        if let Some(sys) = asset.system {
            // The full digest is checked inside loose() before the first
            // write. Avoid reading several GiB during ASI registration.
            require(hex(&asset.target), "invalid model digest")?;
            let len = root.join(&asset.target).metadata()?.len() as usize;
            require(
                sys < asset.source_len && sys < len && len <= LIMIT,
                "invalid model split",
            )?;
            let key = joaat_ci(asset.name.split('.').next().unwrap_or_default());
            require(models.insert(key, asset).is_none(), "duplicate stream")?;
        } else {
            let body = bytes(&root, &asset.target)?;
            let old = bytes(&root, &asset.original)?;
            require(
                old.len() == body.len() && !asset.pieces.is_empty(),
                "invalid metadata block",
            )?;
            let (archive, size) = if asset.name == SPORT_META {
                ("levels.rpf", LEVELS)
            } else {
                ("packs.rpf", PACKS)
            };
            let mut start = 0;
            for piece in asset.pieces {
                require(
                    piece.len > 0 && piece.len <= old.len() - start,
                    "bad metadata span",
                )?;
                let end = start + piece.len;
                if old[start..end] != body[start..end] {
                    require(piece.encoded != 0, "raw tail must remain stock")?;
                    // SAFETY: data stays alive throughout the synchronous emit.
                    require(
                        unsafe {
                            block(
                                ctx,
                                archive.as_ptr(),
                                archive.len(),
                                size,
                                piece.offset,
                                piece.encoded,
                                old[start..].as_ptr(),
                                body[start..].as_ptr(),
                                piece.len,
                            )
                        },
                        "block declined",
                    )?;
                }
                start = end;
            }
            require(start == old.len(), "incomplete metadata")?;
        }
    }
    for asset in models.values() {
        if PARTS.contains(&asset.name.as_str()) {
            continue;
        }
        let other = pair(&asset.name).ok_or(io::ErrorKind::InvalidData)?;
        let key = joaat_ci(other.split('.').next().unwrap_or_default());
        require(
            models.get(&key).is_some_and(|a| a.name == other),
            "missing LOD pair",
        )?;
    }
    for &key in models.keys() {
        require(
            unsafe { stream(ctx, key, Some(resolve)) },
            "stream declined",
        )?;
    }
    require(MODELS.set((root, models)).is_ok(), "already installed")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_models_coexist_with_previous_streams() {
        let dir = std::env::temp_dir().join(format!(
            "vickimod-stream-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let cache = |data| cached_stream(&dir, "stanier55_hi.zft", data).unwrap();
        let old = cache(b"old");
        let new = cache(b"new");
        assert_eq!(cache(b"new"), new);
        assert_eq!(cache(b"old"), old);
        assert_eq!(new.file_name(), old.file_name());
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert_eq!(fs::read(new).unwrap(), b"new");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn known_model_hashes() {
        assert_eq!(murmur3_x64_64_ci("coquette4"), 0x96f79e5e3405b7e9);
        assert_eq!(murmur3_x64_64_ci("tempesta"), 0xc5dfeb180225a12a);
    }
    #[test]
    fn header_retains_version_and_payload() {
        let original = vec![42; 65552 + 48];
        let r = wrap(&original, 65552, 0x80010013, 0x32).unwrap();
        assert_eq!(&r[..8], b"RSC82\x1f\0\0");
        assert_eq!(&r[8..12], &0x80020003u32.to_le_bytes());
        assert_eq!(&r[16..16 + 65552], &original[..65552]);
        assert!(r[16 + 65552..16 + 131072].iter().all(|b| *b == 0));
        assert_eq!(&r[16 + 131072..], &original[65552..]);
        assert!(wrap(&original, 0, 3, 2).is_err());
    }
}
