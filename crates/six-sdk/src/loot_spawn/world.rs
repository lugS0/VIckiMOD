//! Isolated world pickup preview. A request queues one temporary, zero-amount
//! pickup on the script lane. Pickup archetypes must resolve in the game.
//! A successful request is neither proof of creation nor a collection receipt.
use crate::math::Vec3;
pub mod physical;
#[repr(C)]
pub struct ApiV1 {
    pub size: u32,
    pub version: u32,
    pub request: extern "system" fn(u32, Vec3) -> bool,
    pub cancel: extern "system" fn(),
    pub state: extern "system" fn() -> u32,
}

pub const OFF: u32 = 0;
pub const READY: u32 = 1;
pub const WAITING: u32 = 2;
pub const UNSUPPORTED: u32 = 3;
pub const REFUSED: u32 = 4;
pub const PLACED: u32 = 5;
pub const VISIBLE: u32 = 6;
pub const REMOVING: u32 = 7;
pub const REMOVED: u32 = 8;
pub const CANCELLED: u32 = 9;
pub const EXPIRED: u32 = 11;
pub const UNCERTAIN: u32 = 12;
pub const RANGE: u32 = 13;
pub const NO_MODEL: u32 = 14;

/// Latest validation attempt, including a failed lookup or completed cleanup.
/// A proxy pairs a generic pickup with a candidate visual model only.
/// `model` is the requested override. It cannot confirm the rendered asset.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[repr(C)]
pub struct Resolution {
    pub serial: u64,
    pub model: u64,
    pub item: u32,
    pub status: u32,
    /// Matching item keys before the optional generic fallback.
    pub direct_matches: u32,
    /// Unreadable or inconsistent payloads and ambiguous resolver matches.
    pub conflicts: u32,
    /// Zero until a unique pickup definition has been selected.
    pub definition: u32,
    pub proxy: bool,
    pub model_previews: bool,
}

/// No attempt is available before the first accepted request or on older Core builds.
#[cfg(windows)]
pub fn resolution() -> Option<Resolution> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: the resident Core export returns this versioned record by value.
    let record = unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_loot_world_resolution_v1".as_ptr().cast())?;
        let read = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> Resolution,
        >(sym);
        read()
    };
    (record.serial != 0).then_some(record)
}
#[cfg(not(windows))]
pub fn resolution() -> Option<Resolution> {
    None
}

#[cfg(windows)]
fn resolve() -> Option<&'static ApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: only the versioned preview export from the resident Core.
    let api = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_loot_world_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const ApiV1,
        >(sym);
        get().as_ref()?
    };
    (api.version == 1 && api.size as usize >= size_of::<ApiV1>()).then_some(api)
}
#[cfg(not(windows))]
fn resolve() -> Option<&'static ApiV1> {
    None
}

/// Validation only, following explicit confirmation or a named Playground preview.
/// Stand within 2 to 8 m of the point.
pub fn request(item: u32, at: Vec3) -> bool {
    resolve().is_some_and(|a| (a.request)(item, at))
}
/// Cancel pending placement or ask the originating script to remove its pickup.
pub fn cancel() {
    if let Some(a) = resolve() {
        (a.cancel)()
    }
}
pub fn state() -> u32 {
    resolve().map_or(OFF, |a| (a.state)())
}
pub fn active() -> bool {
    matches!(state(), WAITING | PLACED | VISIBLE | REMOVING)
}
pub fn status() -> &'static str {
    text(state())
}
pub fn text(state: u32) -> &'static str {
    match state {
        READY => "Ready for temporary preview",
        WAITING => "Waiting for script",
        UNSUPPORTED => "No unique pickup match. Nothing spawned",
        REFUSED => "Native preview refused",
        PLACED => "Waiting for pickup object",
        VISIBLE => "Pickup object present - stay back",
        REMOVING => "Removing temporary pickup",
        REMOVED => "Pickup removed",
        CANCELLED => "Preview cancelled",
        EXPIRED => "Request expired",
        UNCERTAIN => "Cleanup unverified - preview locked",
        RANGE => "Stand 2 to 8 m from marker",
        NO_MODEL => "No object observed - pickup removed",
        _ => "World preview off",
    }
}

/// Bounded, diagnostic-only table snapshot. Run on a worker. Each entry is
/// (key, flags). The low byte is 0 unreadable, 1 inactive, 2 loaded,
/// 3 mismatch, 4 fallback. Bits 8..13 flag possible inventory ID references
/// in trial item order. They do not establish the purpose of the field.
#[cfg(windows)]
pub fn survey() -> Vec<(u32, u32)> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<u16> = "six_core.dll".encode_utf16().chain([0]).collect();
    let mut rows = vec![0u64; 8192];
    // SAFETY: versioned export copies at most the supplied capacity.
    let n = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return vec![];
        }
        let Some(p) = GetProcAddress(m, c"six_core_pickup_survey_v1".as_ptr().cast()) else {
            return vec![];
        };
        let read: unsafe extern "system" fn(*mut u64, usize) -> usize = std::mem::transmute(p);
        read(rows.as_mut_ptr(), rows.len())
    };
    rows.into_iter()
        .take(n)
        .map(|r| (r as u32, (r >> 32) as u32))
        .collect()
}
#[cfg(not(windows))]
pub fn survey() -> Vec<(u32, u32)> {
    vec![]
}
