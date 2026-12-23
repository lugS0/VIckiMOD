//! Six-only metadata for the confirmation UI and receipts. Registration
//! neither changes phone history nor grants permission to submit a payment.
use super::{ICON_GARAGE, Request};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransactionType {
    id: [u8; 48],
    name: [u8; 25],
    pub icon: u32,
}
impl Default for TransactionType {
    fn default() -> Self {
        Self {
            id: [0; 48],
            name: [0; 25],
            icon: 0,
        }
    }
}

fn field(bytes: &[u8]) -> Option<&str> {
    let end = bytes.iter().position(|&b| b == 0)?;
    if bytes[end..].iter().any(|&b| b != 0) {
        return None;
    }
    std::str::from_utf8(&bytes[..end]).ok()
}

impl TransactionType {
    /// Stable mod and action (e.g. six_playground.delivery), up to 47 bytes.
    /// Names allow 1-24 ASCII letters, digits, spaces, '-' and apostrophes.
    pub fn new(id: &str, name: &str, icon: u32) -> Option<Self> {
        if id.contains('\0') || name.contains('\0') {
            return None;
        }
        let mut t = Self {
            icon,
            ..Default::default()
        };
        t.id.get_mut(..id.len())?.copy_from_slice(id.as_bytes());
        t.name
            .get_mut(..name.len())?
            .copy_from_slice(name.as_bytes());
        t.valid().then_some(t)
    }
    pub fn id(&self) -> Option<&str> {
        let id = field(&self.id)?;
        let (owner, action) = id.split_once('.')?;
        let valid = |s: &str| {
            s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        (valid(owner) && valid(action)).then_some(id)
    }
    pub fn display_name(&self) -> Option<&str> {
        let s = field(&self.name)?;
        (s.trim() == s
            && s.bytes().any(|b| b.is_ascii_alphanumeric())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'\'')))
        .then_some(s)
    }
    pub fn valid(&self) -> bool {
        self.id().is_some() && self.display_name().is_some() && self.icon <= ICON_GARAGE
    }
}

/// Immutable registry of up to 32 transaction types. Register at startup.
/// Repeating an identical registration returns the same label. Zero means
/// invalid, conflicting, or full. Use the returned label and registered icon
/// in Request::new. Labels do not identify callers.
#[repr(C)]
pub struct TransactionTypesV1 {
    pub size: u32,
    pub version: u32,
    pub register: extern "system" fn(TransactionType) -> u32,
    /// Returns an empty record for unregistered labels.
    pub lookup: extern "system" fn(u32) -> TransactionType,
}

#[cfg(windows)]
pub fn transaction_types() -> Option<&'static TransactionTypesV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Resolve the versioned getter on resident Core, then validate its prefix.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_buckme_types_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const TransactionTypesV1,
        >(sym);
        let raw = get();
        if raw.is_null() || raw.cast::<u32>().read() < size_of::<TransactionTypesV1>() as u32 {
            return None;
        }
        ((*raw).version == 1).then_some(&*raw)
    }
}

#[cfg(not(windows))]
pub fn transaction_types() -> Option<&'static TransactionTypesV1> {
    None
}

impl Request {
    pub(super) fn registered(&self) -> Option<TransactionType> {
        if self.label < 0x8000_0000 {
            return None;
        }
        let t = (transaction_types()?.lookup)(self.label);
        (t.valid() && t.icon == self.icon).then_some(t)
    }
    /// Owned Six UI text with no references to another plugin's memory.
    pub fn display_name(&self) -> Option<String> {
        if let Some(builtin) = self.label_name() {
            return Some(builtin.to_owned());
        }
        Some(self.registered()?.display_name()?.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_type_identifiers_and_receipt_names() {
        let id = "six_playground.delivery";
        let mut t = TransactionType::new(id, "Six Delivery", 2).unwrap();
        assert_eq!(t.id(), Some(id));
        assert_eq!(t.display_name(), Some("Six Delivery"));
        for i in [
            "a",
            "a.",
            "a..b",
            "x.9",
            "_x.y",
            "x.Y",
            "a.!",
            "a.b\0",
            &format!("a.{}", "x".repeat(46)),
        ] {
            assert!(TransactionType::new(i, "Test", 0).is_none());
        }
        for name in [
            "",
            " ---",
            "'",
            "Text ",
            "~x~",
            "a\n",
            "a\0",
            "a%",
            "\u{1f381}",
            &"x".repeat(25),
        ] {
            assert!(TransactionType::new(id, name, 0).is_none());
        }
        assert!(TransactionType::new(id, "Six", 4).is_none());
        t.name[23] = 1;
        assert!(!t.valid());
        t.name.fill(b'a');
        assert!(!t.valid());
    }
}
