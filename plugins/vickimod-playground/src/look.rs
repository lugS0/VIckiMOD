//! Optional host support for four fixed pad gestures in managed validation.
#[cfg(windows)]
pub(super) fn pulse(direction: u32) -> Option<u32> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // SAFETY: the executable stays mapped for the process lifetime. Only
    // the optional versioned host export with this exact ABI is called.
    unsafe {
        let host = GetModuleHandleW(std::ptr::null());
        if host.is_null() {
            return None;
        }
        let sym = GetProcAddress(host, c"vicki_playground_look_v1".as_ptr().cast())?;
        let call = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "C" fn(u32) -> u32,
        >(sym);
        let value = call(direction);
        (value != u32::MAX).then_some(value)
    }
}

#[cfg(not(windows))]
pub(super) fn pulse(_: u32) -> Option<u32> {
    None
}

pub(super) fn request(direction: u32) -> &'static str {
    match pulse(direction) {
        Some(0) => "Camera busy or trial limit reached",
        Some(_) => "Camera gesture queued",
        None => "No validation camera support",
    }
}
