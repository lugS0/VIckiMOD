//! Minimal bindings for VIcki's optional native resource provider.
//! The base host dependency is pinned to an older ABI. This standalone
//! extension only exchanges fixed-size data with a supporting host.
use crate::hash::{joaat_ci, murmur3_x64_64_ci};
use std::ffi::c_void;

pub const LOADED: u32 = 3;
pub type Emit = unsafe extern "system" fn(*mut c_void, *const AssetV1) -> bool;
/// Binary layout of vicki_mod_api::native_assets::AssetV1.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AssetV1 {
    size: u32,
    version: u32,
    pub model: u64,
    short: u32,
    name_len: u32,
    name: [u8; 64],
    drawable: [u8; 32],
    archetype: [u8; 32],
}
fn id(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !value.ends_with('_')
        && !value.contains("__")
}
fn digest(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    (bytes != [0; 32]).then_some(bytes)
}
impl AssetV1 {
    /// The name includes the provider stem. Supply trusted whole-file digest pins.
    pub fn new(provider: &str, name: &str, zdr: &str, ztyp: &str) -> Option<Self> {
        if name.len() > 63
            || !id(provider)
            || !id(name.strip_prefix(provider)?.strip_prefix('_')?)
        {
            return None;
        }
        let drawable = digest(zdr)?;
        let archetype = digest(ztyp)?;
        let short = joaat_ci(name);
        let model = murmur3_x64_64_ci(name);
        if drawable == archetype || matches!(short, 0 | u32::MAX) || matches!(model, 0 | u64::MAX) {
            return None;
        }
        let mut buf = [0; 64];
        buf[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            size: size_of::<Self>() as u32,
            version: 1,
            model,
            short,
            name_len: name.len() as u32,
            name: buf,
            drawable,
            archetype,
        })
    }
}
#[cfg(windows)]
type Query = extern "system" fn(u64) -> u32;

#[cfg(windows)]
pub(crate) fn query() -> Option<Query> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    static QUERY: std::sync::OnceLock<Option<Query>> = std::sync::OnceLock::new();
    // SAFETY: the versioned status export is part of the process image.
    *QUERY.get_or_init(|| unsafe {
        let f = GetProcAddress(
            GetModuleHandleW(std::ptr::null()),
            c"vicki_native_asset_status_v1".as_ptr().cast(),
        )?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            Query,
        >(f))
    })
}
/// Ask the running host about this exact key. Unknown and older hosts return zero.
#[cfg(windows)]
pub fn status(model: u64) -> u32 {
    query().map_or(0, |get| get(model))
}
#[cfg(not(windows))]
pub fn status(_: u64) -> u32 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_layout_and_guards() {
        assert_eq!(size_of::<AssetV1>(), 152);
        assert_eq!(std::mem::offset_of!(AssetV1, drawable), 88);
        let a = "01".repeat(32);
        let b = "02".repeat(32);
        let row = AssetV1::new("vickimod_playground", "vickimod_playground_case", &a, &b).unwrap();
        assert_eq!((row.short, row.model), (0xdf2f0722, 0xa73f5e1978af7aeb));
        for name in ["demo", "demo_../b", "demo_A", "other_foo", "demo_a__b"] {
            assert!(AssetV1::new("demo", name, &a, &b).is_none());
        }
        assert!(AssetV1::new("demo", "demo_tool", &a, "bad").is_none());
    }
}
