//! Optional save handoff. The original v7 tables do not change.
use crate::abi::PluginVTableV1;
use std::ffi::{c_char, c_void};
use std::sync::LazyLock;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub type Emit = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> bool;
pub type Snapshot = unsafe extern "system" fn(Emit, *mut c_void) -> bool;
pub type Restore = unsafe extern "system" fn(*const c_char, *const u8, usize) -> bool;
pub type Register = unsafe extern "system" fn(*const PluginVTableV1, Restore, Snapshot) -> bool;

/// VIcki owns persistence in this mode. Never fall back to live sidecars
/// when a required host service or participant is unavailable.
pub fn synchronized() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var("VICKI_MOD_SAVES").as_deref() == Ok("1"));
    *ENABLED
}

/// Stateful plugins must register for restore/capture and keep changes in
/// memory, including across shutdown and slot switches.
pub fn requested() -> bool {
    synchronized() || profile().is_some()
}

/// An explicit local test profile supplies stable storage. VIcki scope
/// numbers are transient and must never become directory names.
pub fn profile() -> Option<&'static str> {
    static PROFILE: LazyLock<Option<String>> = LazyLock::new(|| {
        if std::env::var("VICKI_EXPERIMENTAL_SAVE_EVENTS").as_deref() != Ok("1") {
            return None;
        }
        std::env::var("VICKIMOD_CORE_SAVE_PROFILE")
            .ok()
            .filter(|s| !s.is_empty())
    });
    PROFILE.as_deref()
}

/// Resolve only when requested and a matching Core is present. The
/// registration copies v7 and both callbacks for the process lifetime.
pub fn registration() -> Option<Register> {
    if !requested() {
        return None;
    }
    let name: Vec<u16> = "vickimod_core.dll".encode_utf16().chain([0]).collect();
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let symbol =
        unsafe { GetProcAddress(module, c"vickimod_core_save_plugin_v1".as_ptr().cast()) }?;
    // SAFETY: this versioned export has exactly the Register signature.
    Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Register>(symbol) })
}

/// # Safety
/// The input is borrowed JSON from Core for this call only. An empty
/// slice means there is no saved component for this slot yet.
pub unsafe fn decode<T: serde::de::DeserializeOwned + Default>(
    data: *const u8,
    len: usize,
) -> Option<T> {
    if len == 0 {
        return Some(T::default());
    }
    if data.is_null() {
        return None;
    }
    serde_json::from_slice(unsafe { std::slice::from_raw_parts(data, len) }).ok()
}

/// # Safety
/// The caller supplies Core's synchronous receiver and matching context.
/// Core copies the bytes before returning. No allocator crosses the ABI.
pub unsafe fn encode<T: serde::Serialize>(state: &T, emit: Emit, ctx: *mut c_void) -> bool {
    let Ok(bytes) = serde_json::to_vec(state) else {
        return false;
    };
    unsafe { emit(ctx, bytes.as_ptr(), bytes.len()) }
}
