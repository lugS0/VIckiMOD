//! Internal loader for optional Core tables. Legacy unheadered functions
//! and host exports use different contracts.
use std::ffi::CStr;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

pub(crate) enum Layout {
    /// A newer provider may append callbacks without moving earlier slots.
    Prefix,
    /// Object services require an exact match.
    Exact,
}

pub(crate) fn symbol(name: &CStr) -> Option<unsafe extern "system" fn() -> isize> {
    // SAFETY: only consult the already loaded, process-lifetime Core DLL.
    unsafe {
        let module = GetModuleHandleW(windows_sys::w!("vickimod_core.dll"));
        if module.is_null() {
            return None;
        }
        GetProcAddress(module, name.as_ptr().cast())
    }
}

/// # Safety
/// The export must be the resident getter for T, a repr(C) size/version
/// header followed only by required function pointers. A provider must
/// return null or immutable storage with at least a readable size word,
/// the advertised extent and correct signatures for the matching version.
pub(crate) unsafe fn table<T>(name: &CStr, version: u32, layout: Layout) -> Option<&'static T> {
    let address = symbol(name)?;
    // SAFETY: the caller pairs each fixed export with its table type.
    unsafe {
        let getter: unsafe extern "system" fn() -> *const T = std::mem::transmute(address);
        checked(getter(), version, layout)
    }
}

// Same storage contract as table(). Read only the size until the provider
// has advertised enough space. Never make a T reference to an older prefix.
unsafe fn checked<'a, T>(ptr: *const T, version: u32, layout: Layout) -> Option<&'a T> {
    if ptr.is_null() || !ptr.is_aligned() {
        return None;
    }
    let words = ptr.cast::<u32>();
    // SAFETY: the getter provides at least the size word.
    let bytes = unsafe { words.read() } as usize;
    if bytes < size_of::<T>() || (matches!(layout, Layout::Exact) && bytes != size_of::<T>()) {
        return None;
    }
    // SAFETY: all bytes through T are now available. Check callback slots
    // as raw pointers first because a Rust function pointer cannot be null.
    unsafe {
        if words.add(1).read() != version {
            return None;
        }
        let slots = words.add(2).cast::<*const ()>();
        for index in 0..(size_of::<T>() - 8) / size_of::<*const ()>() {
            if slots.add(index).read().is_null() {
                return None;
            }
        }
        ptr.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::{AccountsApiV1, Snapshot};
    use std::ptr;

    extern "system" fn read() -> Snapshot {
        Snapshot::default()
    }

    #[test]
    fn reject_missing_short_misaligned_and_null_callback_tables() {
        let short = [4_u64];
        let header_only = [8_u64 | (1 << 32)];
        let no_callback = [16_u64 | (1 << 32), 0];
        for raw in [
            ptr::null(),
            short.as_ptr(),
            header_only.as_ptr(),
            no_callback.as_ptr(),
            no_callback.as_ptr().wrapping_byte_add(1),
        ] {
            // SAFETY: local storage supplies each declared prefix. A null
            // or unaligned address must be rejected before any read.
            assert!(unsafe { checked::<AccountsApiV1>(raw.cast(), 1, Layout::Prefix) }.is_none());
        }
    }

    #[test]
    fn version_must_match_and_only_prefix_tables_accept_trailing_slots() {
        #[repr(C)]
        struct Extended(AccountsApiV1, extern "system" fn() -> Snapshot);
        let mut api = Extended(
            AccountsApiV1 {
                size: size_of::<Extended>() as u32,
                version: 1,
                read,
            },
            read,
        );
        // SAFETY: a real table at offset zero backs every read.
        unsafe {
            assert!(checked(&api.0, 2, Layout::Prefix).is_none());
            assert!(checked(&api.0, 1, Layout::Exact).is_none());
            let prefix = checked(&api.0, 1, Layout::Prefix).unwrap();
            assert_eq!((prefix.read)(), Snapshot::default());
            api.0.size = size_of::<AccountsApiV1>() as u32;
            assert!(checked(&api.0, 1, Layout::Exact).is_some());
        }
    }
}
