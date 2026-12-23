//! Read-only view of the latest UI submissions. Reading does not consume
//! input or establish that a marker was rendered or an action succeeded.
use crate::abi::{DoorIndicatorV1, WatchedActionV1};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Channel {
    pub id: u32,
    pub actions: [WatchedActionV1; 4],
    pub markers: [DoorIndicatorV1; 4],
    pub action_count: u8,
    pub marker_count: u8,
    pub prompt_bytes: u8,
    pub truncated: bool,
    pub text: [u8; 160],
}

impl Channel {
    pub fn new(
        id: u32,
        prompt: &str,
        actions: &[WatchedActionV1],
        markers: &[DoorIndicatorV1],
    ) -> Self {
        let mut row = Self {
            id,
            actions: Default::default(),
            markers: Default::default(),
            text: [0; 160],
            action_count: 0,
            marker_count: 0,
            prompt_bytes: 0,
            truncated: false,
        };
        let end = prompt.floor_char_boundary(row.text.len());
        let a = actions.len().min(row.actions.len());
        let m = markers.len().min(row.markers.len());
        row.text[..end].copy_from_slice(&prompt.as_bytes()[..end]);
        row.actions[..a].copy_from_slice(&actions[..a]);
        row.markers[..m].copy_from_slice(&markers[..m]);
        row.action_count = a as u8;
        row.marker_count = m as u8;
        row.prompt_bytes = end as u8;
        row.truncated = end != prompt.len() || a != actions.len() || m != markers.len();
        row
    }
    pub fn prompt(&self) -> Option<&str> {
        str::from_utf8(self.text.get(..self.prompt_bytes as usize)?).ok()
    }
    pub fn actions(&self) -> &[WatchedActionV1] {
        self.actions
            .get(..self.action_count as usize)
            .unwrap_or_default()
    }
    pub fn markers(&self) -> &[DoorIndicatorV1] {
        self.markers
            .get(..self.marker_count as usize)
            .unwrap_or_default()
    }
}

#[repr(C)]
pub struct Snapshot {
    pub len: u32,
    pub partial: bool,
    pub rows: [Channel; 8],
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            len: 0,
            partial: false,
            rows: [Channel::new(0, "", &[], &[]); 8],
        }
    }
}

impl Snapshot {
    pub fn channels(&self) -> &[Channel] {
        self.rows.get(..self.len as usize).unwrap_or_default()
    }
}

pub type Read = extern "system" fn() -> Snapshot;

#[cfg(windows)]
pub fn read() -> Option<Snapshot> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    static READER: std::sync::OnceLock<Option<Read>> = std::sync::OnceLock::new();
    let reader = READER.get_or_init(|| {
        let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
        // SAFETY: optional versioned function in the resident Six Core.
        unsafe {
            let module = GetModuleHandleW(name.as_ptr());
            if module.is_null() {
                return None;
            }
            let addr = GetProcAddress(module, c"six_core_interactions_v1".as_ptr().cast())?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Read,
            >(addr))
        }
    });
    reader.map(|get| get())
}
#[cfg(not(windows))]
pub fn read() -> Option<Snapshot> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_snapshot_preserves_unicode_and_marks_partial_lists() {
        let label = format!("{}🚗", "A".repeat(159));
        let mut row = Channel::new(1, &label, &[WatchedActionV1::default(); 6], &[]);
        assert!(row.truncated);
        assert_eq!(row.prompt().unwrap().len(), 159);
        assert_eq!(row.actions().len(), 4);
        assert!(row.markers().is_empty());
        row.marker_count = 255;
        assert!(row.markers().is_empty());
    }
}
