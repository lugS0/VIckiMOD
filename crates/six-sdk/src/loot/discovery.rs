//! Diagnostic observations of the current player's inventory. Empty
//! containers and ordinary equipment may look identical. Never infer a
//! storage capacity, a writable destination or an award from these rows.
pub const MAX_ROWS: usize = 96;
/// Direct child of the equipment node.
pub const EQUIPMENT: u32 = 1;
/// At least one linked child, independent of item or slot identity.
pub const CONTAINER: u32 = 2;
/// Recognized carry slot on a direct equipment child.
pub const CARRY: u32 = 4;
/// Nested below an equipment child.
pub const CONTENT: u32 = 8;
/// Indexed inventory entry with no verified path to an equipment root.
pub const INDEXED: u32 = 16;

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize)]
pub struct Row {
    /// Immediate parent item and its slot. Zero for index-only records.
    pub parent: u32,
    pub parent_slot: u32,
    pub item: u32,
    pub slot: u32,
    /// Number of observed edges from an owned root. Zero for index-only rows.
    pub depth: u32,
    /// Direct children observed before output truncation, zero if indexed only.
    pub children: u32,
    pub class_tag: u32,
    pub flags: u32,
    pub count: i64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub actor: u32,
    /// Zero if no fresh traced observation exists.
    pub inventory: u32,
    /// Nonzero when some entries were unavailable or omitted.
    pub partial: u32,
    pub len: u32,
    pub entries: [Row; MAX_ROWS],
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            actor: 0,
            inventory: 0,
            partial: 0,
            len: 0,
            entries: [Row::default(); MAX_ROWS],
        }
    }
}
impl Snapshot {
    pub fn rows(&self) -> &[Row] {
        if self.inventory == 0 || self.actor > 1 {
            return &[];
        }
        self.entries.get(..self.len as usize).unwrap_or_default()
    }
}
#[repr(C)]
pub struct DiscoveryV1 {
    pub size: u32,
    pub version: u32,
    pub read: extern "system" fn() -> Snapshot,
}
#[cfg(windows)]
pub fn resolve() -> Option<&'static DiscoveryV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Resolve the versioned getter on resident Core, then validate its prefix.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_loot_discovery_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const DiscoveryV1,
        >(sym);
        let raw = get();
        if raw.is_null() || raw.cast::<u32>().read() < size_of::<DiscoveryV1>() as u32 {
            return None;
        }
        ((*raw).version == 1).then_some(&*raw)
    }
}

/// Optional read-only inventory label lookup. The name may be shared by
/// different items. It conveys no permission to grant or remove an item.
pub type NameLookup = extern "system" fn(u32) -> super::Item;
#[cfg(windows)]
pub fn names() -> Option<NameLookup> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<u16> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: versioned export from the resident Six Core, returning a copied item.
    unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_inventory_name_v1".as_ptr().cast())?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            NameLookup,
        >(sym))
    }
}
#[cfg(not(windows))]
pub fn names() -> Option<NameLookup> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_metadata_never_exposes_entries() {
        let mut s = Snapshot {
            len: 1,
            ..Default::default()
        };
        assert!(s.rows().is_empty());
        s.inventory = 0xc0000002;
        assert_eq!(s.rows().len(), 1);
        s.len = MAX_ROWS as u32 + 1;
        assert!(s.rows().is_empty());
    }
}
