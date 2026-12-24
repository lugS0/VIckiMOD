//! Independent RAGE drawable and archetype registration for native plugins.
//! Export `vicki_native_assets_v1` with the [Query] signature. The host
//! copies each row synchronously before startup. Never retain ctx or emit.
//! See docs/native-streaming.md for the opt-in and resource requirements.
use core::ffi::c_void;
pub const MAX_ASSETS: usize = 32;
pub const MAX_PER_PROVIDER: usize = 8;
pub const UNAVAILABLE: u32 = 0;
pub const VERIFIED: u32 = 1;
pub const REQUESTED: u32 = 2;
pub const LOADED: u32 = 3;
pub const REJECTED: u32 = 4;
pub type Emit = unsafe extern "system" fn(*mut c_void, *const AssetV1) -> bool;
pub type Query = unsafe extern "system" fn(*mut c_void, Emit) -> bool;
/// Optional executable export `vicki_native_asset_status_v1`. Query by model.
/// LOADED confirms the type store. The game must still stream the drawable.
pub type Status = extern "system" fn(u64) -> u32;

/// The host derives both paths from the loaded plugin stem and this name.
/// Both digests contain the raw SHA-256 bytes of the complete files.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetV1 {
    pub size: u32,
    pub version: u32,
    pub model: u64,
    pub short: u32,
    pub name_len: u32,
    pub name: [u8; 64],
    pub drawable: [u8; 32],
    pub archetype: [u8; 32],
}

fn identifier(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !s.ends_with('_')
        && !s.contains("__")
}
impl AssetV1 {
    /// Accept a model named `<plugin>_<local>`. Neither component is a path.
    pub fn new(
        provider: &str,
        name: &str,
        drawable: [u8; 32],
        archetype: [u8; 32],
    ) -> Option<Self> {
        let local = name.strip_prefix(provider)?.strip_prefix('_')?;
        if !identifier(provider)
            || !identifier(local)
            || name.len() > 63
            || drawable == [0; 32]
            || archetype == [0; 32]
            || drawable == archetype
        {
            return None;
        }
        let short = joaat(name.as_bytes());
        let model = murmur3_x64_64_bytes(name.as_bytes(), 0);
        if matches!(short, 0 | u32::MAX) || matches!(model, 0 | u64::MAX) {
            return None;
        }
        let mut bytes = [0; 64];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            size: size_of::<Self>() as u32,
            version: 1,
            model,
            short,
            name_len: name.len() as u32,
            name: bytes,
            drawable,
            archetype,
        })
    }
    /// Check the entire wire record, including all unused bytes and both keys.
    pub fn validate(&self, provider: &str) -> Option<&str> {
        let name = core::str::from_utf8(self.name.get(..self.name_len as usize)?).ok()?;
        (Self::new(provider, name, self.drawable, self.archetype)? == *self).then_some(name)
    }
}

fn joaat(bytes: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in bytes {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    k ^= k >> 33;
    k = k.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    k ^ (k >> 33)
}

fn murmur3_x64_64_bytes(data: &[u8], seed: u64) -> u64 {
    const C1: u64 = 0x87C3_7B91_1142_53D5;
    const C2: u64 = 0x4CF5_AD43_2745_937F;

    let mut h1 = seed;
    let mut h2 = seed;
    let nblocks = data.len() / 16;

    for i in 0..nblocks {
        let off = i * 16;
        let mut k1 = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
        let mut k2 = u64::from_le_bytes(data[off + 8..off + 16].try_into().unwrap());

        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52DC_E729);

        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5AB5);
    }

    let tail = &data[nblocks * 16..];
    let mut k1 = 0u64;
    let mut k2 = 0u64;

    for (idx, &b) in tail.iter().enumerate() {
        if idx < 8 {
            k1 |= u64::from(b) << (idx * 8);
        } else {
            k2 |= u64::from(b) << ((idx - 8) * 8);
        }
    }
    if tail.len() > 8 {
        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
    }
    if !tail.is_empty() {
        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
    }

    let len = data.len() as u64;
    h1 ^= len;
    h2 ^= len;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1.wrapping_add(h2)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_layout_and_identity() {
        assert_eq!(size_of::<AssetV1>(), 152);
        for (name, key, model) in [
            ("vickimod_playground_case", 0xdf2f0722, 0xa73f5e1978af7aeb),
            ("vickimod_playground_kit", 0x343952cf, 0x6c97c05652d8fb44),
        ] {
            let a = AssetV1::new("vickimod_playground", name, [1; 32], [2; 32]).unwrap();
            assert_eq!((a.short, a.model), (key, model));
            assert_eq!(a.validate("vickimod_playground"), Some(name));
            assert_eq!(a.validate("other"), None);
            let mut bad = a;
            bad.name[63] = 1;
            for row in [
                bad,
                AssetV1 { version: 2, ..a },
                AssetV1 { model: 2, ..a },
                AssetV1 {
                    name_len: u32::MAX,
                    ..a
                },
                AssetV1 { short: 1, ..a },
                AssetV1 { size: 0, ..a },
            ] {
                assert_eq!(row.validate("vickimod_playground"), None);
            }
        }
    }
    #[test]
    fn reject_paths_and_unpinned_files() {
        for name in [
            "demo",
            "demo_",
            "demo__x",
            "demo_../a",
            "demo_b.c",
            "demo_a:b",
            "demo_z/abc",
            "demo_b\\a",
            "demo_CASE",
            "other_case",
            "demo_a\0b",
            "demo_é",
        ] {
            assert!(AssetV1::new("demo", name, [1; 32], [2; 32]).is_none());
        }
        assert!(AssetV1::new("demo", "demo_case", [0; 32], [2; 32]).is_none());
        assert!(AssetV1::new("demo", "demo_case", [1; 32], [1; 32]).is_none());
        assert!(AssetV1::new("demo", "demo_case", [1; 32], [2; 32]).is_some());
    }
}
