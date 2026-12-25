//! Read only the raw vehicle texture subset of LOGOPAK1 v1.6, v1.7 and v1.9. No archive
//! entries, external paths, DLLs or installer commands are used.
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Seek, SeekFrom, Write};
#[cfg(windows)]
use std::{ffi::c_void, fs::File, os::windows::io::BorrowedHandle, path::PathBuf};

pub const POOLS: [&str; 3] = [
    "data/ttdb/vehicles/ttdb_vehicles.ttpf",
    "data/ttdb/vehicles/ttdb_vehicles_loose_0_1.ttpf",
    "data/ttdb/vehicles/ttdb_vehicles_loose_1_1.ttpf",
];
const LIMIT: usize = 32 * 1024 * 1024;
const MAGIC: &[u8; 8] = b"LOGOPAK1";
// The host can open a texture pool before the ASI's background registration
// thread has connected to VIckiMOD. Resolve the same directory independently.
#[cfg(windows)]
fn pack_path() -> Option<PathBuf> {
    Some(
        vickimod_sdk::loaded_mods_root("vickimod_vehicles.asi")?
            .join("vickimod/vehicle-textures.vickimod"),
    )
}

/// Optional host interface. Synchronously offers checked, owned-by-VIckiMOD ranges
/// while the host is opening a vehicle pool. No callback survives this call.
///
/// # Safety
/// The host supplies a valid UTF-8 path buffer and a readable file handle
/// before any reads begin, and copies each range before returning from emit.
/// On false the host discards all ranges and uses its ordinary file cache.
#[cfg(windows)]
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_texture_ranges_v1(
    name: *const u8,
    len: usize,
    handle: *mut c_void,
    context: *mut c_void,
    emit: unsafe extern "system" fn(*mut c_void, u64, *const u8, usize) -> bool,
) -> bool {
    crate::host::Provider::Textures.offer(|| {
        let Some(path) = pack_path() else {
            return false;
        };
        // SAFETY: all borrowed arguments follow the host's v1 contract.
        unsafe { offer(path, name, len, handle, context, emit) }
    })
}

#[cfg(windows)]
unsafe fn offer(
    path: PathBuf,
    name: *const u8,
    len: usize,
    handle: *mut c_void,
    context: *mut c_void,
    emit: unsafe extern "system" fn(*mut c_void, u64, *const u8, usize) -> bool,
) -> bool {
    if name.is_null() || !(1..=32768).contains(&len) || handle.is_null() || handle as isize == -1 {
        return false;
    }
    let Ok(raw) = std::str::from_utf8(unsafe { std::slice::from_raw_parts(name, len) }) else {
        return false;
    };
    let normalized = raw.replace('\\', "/").to_ascii_lowercase();
    let Some(pool) = POOLS.into_iter().find(|p| {
        normalized
            .strip_suffix(p)
            .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('/'))
    }) else {
        return false;
    };
    let Ok(pack) = File::open(path) else {
        return false;
    };
    let Ok(owned) = (unsafe { BorrowedHandle::borrow_raw(handle) }).try_clone_to_owned() else {
        return false;
    };
    let mut file = File::from(owned);
    let Ok(offset) = file.stream_position() else {
        return false;
    };
    let result = load(pack, pool, &mut file);
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return false;
    }
    let Ok(overlay) = result else { return false };
    overlay
        .0
        .iter()
        .all(|(at, bytes)| unsafe { emit(context, *at, bytes.as_ptr(), bytes.len()) })
}
#[derive(Deserialize, Serialize)]
struct Index {
    patches: Vec<Patch>,
}
#[derive(Deserialize, Serialize)]
struct Patch {
    archive: String,
    size: u64,
    sha: String,
    bytes: usize,
    entries: Vec<Entry>,
    #[serde(default)]
    places: Vec<(u64, usize)>,
}
#[derive(Deserialize, Serialize)]
struct Entry {
    at: u64,
    len: usize,
}

pub(crate) fn require(condition: bool, why: &str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, why.to_owned()))
    }
}
fn read_index(file: &mut impl Read) -> io::Result<Index> {
    read_header(file)
}
pub(crate) fn read_header<T: serde::de::DeserializeOwned>(file: &mut impl Read) -> io::Result<T> {
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    require(&magic == MAGIC, "expected LOGOPAK1")?;
    let mut size = [0; 8];
    file.read_exact(&mut size)?;
    let size = u64::from_le_bytes(size);
    require(size <= 2 * 1024 * 1024, "oversized index")?;
    let mut text = vec![0; size as usize];
    file.read_exact(&mut text)?;
    Ok(serde_json::from_slice(&text)?)
}
fn validate(p: &Patch) -> io::Result<usize> {
    require(
        p.entries.len() == 1 && (1..=4096).contains(&p.places.len()),
        "invalid texture entry",
    )?;
    require(
        (1..=LIMIT).contains(&p.entries[0].len),
        "oversized compressed stream",
    )?;
    let mut last = 0;
    let mut total = 0;
    for &(start, len) in &p.places {
        require(
            len > 0
                && len <= LIMIT - total
                && start >= last
                && start < p.size
                && len as u64 <= p.size - start,
            "overlapping or invalid texture range",
        )?;
        last = start + len as u64;
        total += len;
    }
    require(
        p.bytes == 32 + 32 * p.places.len() + 2 * total,
        "inconsistent texture size",
    )?;
    Ok(total)
}

/// Reduce a local release to the three compressed deltas. Never unpack ZIP paths.
pub fn import(mut file: impl Read) -> io::Result<Vec<u8>> {
    let mut index = read_index(&mut file)?;
    index
        .patches
        .retain(|p| POOLS.contains(&p.archive.as_str()));
    for pool in POOLS {
        require(
            index.patches.iter().filter(|p| p.archive == pool).count() == 1,
            "missing or duplicate texture pool",
        )?;
    }
    index
        .patches
        .sort_by_key(|p| p.entries.first().map(|e| e.at));
    let mut pos = 0;
    let mut body = Vec::new();
    for p in &mut index.patches {
        validate(p)?;
        let e = &mut p.entries[0];
        require(
            e.at >= pos && e.at <= 512 * 1024 * 1024,
            "invalid stream position",
        )?;
        let skip = e.at - pos;
        let copied = io::copy(&mut file.by_ref().take(skip), &mut io::sink())?;
        require(copied == skip, "truncated pack")?;
        pos = e.at + e.len as u64;
        e.at = body.len() as u64;
        body.resize(body.len() + e.len, 0);
        file.read_exact(&mut body[e.at as usize..])?;
    }
    let header = serde_json::to_vec(&index)?;
    let mut out = MAGIC.to_vec();
    out.write_all(&(header.len() as u64).to_le_bytes())?;
    out.extend(header);
    out.extend(body);
    Ok(out)
}
pub struct Overlay(Vec<(u64, Vec<u8>)>);
impl Overlay {
    pub fn ranges(&self) -> usize {
        self.0.len()
    }
}
/// Use the package's documented checksum over both the original and replacement
/// bytes. A changed source or a partial delta invalidates the entire pool.
pub fn load(
    mut file: impl Read + Seek,
    pool: &str,
    mut stock: impl Read + Seek,
) -> io::Result<Overlay> {
    require(POOLS.contains(&pool), "unsupported pool")?;
    let index = read_index(&mut file)?;
    let mut matching = index.patches.iter().filter(|p| p.archive == pool);
    let Some(p) = matching.next() else {
        return Err(io::ErrorKind::NotFound.into());
    };
    require(matching.next().is_none(), "duplicate pool")?;
    let total = validate(p)?;
    require(stock.seek(SeekFrom::End(0))? == p.size, "wrong source size")?;
    let entry = &p.entries[0];
    require(entry.at <= 512 * 1024 * 1024, "invalid stream offset")?;
    file.seek(SeekFrom::Current(entry.at as i64))?;
    let mut data = Vec::with_capacity(total);
    let mut decoder = ZlibDecoder::new(file.take(entry.len as u64));
    decoder
        .by_ref()
        .take(total as u64 + 1)
        .read_to_end(&mut data)?;
    require(
        data.len() == total && decoder.total_in() == entry.len as u64,
        "invalid texture stream",
    )?;
    let mut hash = Sha256::new();
    hash.update(b"CARPATCH");
    for n in [2u32, 0, p.places.len() as u32, 0] {
        hash.update(n.to_le_bytes())
    }
    hash.update(p.size.to_le_bytes());
    let mut offset = 0;
    let mut ranges = Vec::new();
    for &(at, len) in &p.places {
        for n in [at, len as u64, len as u64, 0] {
            hash.update(n.to_le_bytes())
        }
        stock.seek(SeekFrom::Start(at))?;
        let mut bytes = vec![0; len];
        stock.read_exact(&mut bytes)?;
        hash.update(&bytes);
        for (b, diff) in bytes.iter_mut().zip(&data[offset..offset + len]) {
            *b ^= diff
        }
        offset += len;
        hash.update(&bytes);
        ranges.push((at, bytes));
    }
    require(
        format!("{:x}", hash.finalize()) == p.sha,
        "stock or replacement checksum mismatch",
    )?;
    Ok(Overlay(ranges))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    #[ignore = "requires a locally imported 1.6 pack and game directory"]
    fn verify_local_texture_callback() {
        use std::os::windows::io::AsRawHandle;
        unsafe extern "system" fn count(
            ctx: *mut c_void,
            _: u64,
            _: *const u8,
            len: usize,
        ) -> bool {
            let sizes = unsafe { &mut *ctx.cast::<Vec<usize>>() };
            sizes.push(len);
            true
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let path = root.join("target/feature-review/mods/vickimod/vehicle-textures.vickimod");
        for (pool, expected) in POOLS.into_iter().zip([167, 136, 134]) {
            let mut f = File::open(root.join("../GTA6.Xbox.v1.0.2.1").join(pool)).unwrap();
            let mut sizes = Vec::<usize>::new();
            let ctx = (&raw mut sizes).cast();
            let name = format!("G:/{}", pool.to_ascii_uppercase());
            f.seek(SeekFrom::Start(123)).unwrap();
            // SAFETY: the handle and vector live for the whole synchronous call.
            assert!(unsafe {
                offer(
                    path.clone(),
                    name.as_ptr(),
                    name.len(),
                    f.as_raw_handle(),
                    ctx,
                    count,
                )
            });
            assert_eq!(f.stream_position().unwrap(), 123);
            assert_eq!(sizes.len(), expected);
            assert!(!unsafe {
                offer(
                    path.clone(),
                    b"data.rpf".as_ptr(),
                    8,
                    f.as_raw_handle(),
                    ctx,
                    count,
                )
            });
        }
    }
    #[test]
    fn invalid_packs() {
        assert!(import(b"LOGOPAK1\xff\xff\xff\xff\xff\xff\xff\xff".as_slice()).is_err());
        let mut p = Patch {
            archive: POOLS[0].into(),
            size: 10,
            sha: String::new(),
            bytes: 104,
            entries: vec![Entry { at: 0, len: 1 }],
            places: vec![(1, 2), (2, 2)],
        };
        assert!(validate(&p).is_err());
        p.places[1] = (8, 2);
        assert_eq!(validate(&p).unwrap(), 4);
        p.places[1] = (u64::MAX, 2);
        assert!(validate(&p).is_err());
    }
}
