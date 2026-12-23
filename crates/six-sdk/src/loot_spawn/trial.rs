//! Validation profile only. A local test station or a signed quantity request targets one equipped bag.
//! This does not spawn a world entity. Only Core touches native inventory.
//! A successful arm or confirmation queues a check on the title thread.
//! Inspect the subsequent status before drawing conclusions.
use serde::Serialize;

/// Items observed in single-unit credits while looting. The title must
/// approve the destination for each equipped bag and selected item.
pub const ITEMS: [(u32, &str); 6] = [
    (crate::loot::WEED, "Weed"),
    (0x0E75D177, "Marked Bills"),
    (0x961EDE90, "Jewelry 961E"),
    (0xC7E59BAC, "Jewelry C7E5"),
    (0xF0C21B48, "Precious Jewelry"),
    (0x8F9D8CFA, "Pills"),
];
/// Exclusive station input during a local pickup trial.
pub const LOOT_TRIAL_CHANNEL: u32 = 0xec00_0006;
pub const OFF: u32 = 0;
pub const NEED_BAG: u32 = 1;
pub const READY: u32 = 2;
/// A unique route exists. A separate confirmation is required within eight seconds of arming.
pub const ARMED: u32 = 3;
pub const PENDING: u32 = 4;
/// Exact change in the same equipped bag, submission and matching title report.
pub const CONFIRMED: u32 = 5;
pub const REFUSED: u32 = 6;
/// A call may have taken effect. Further attempts are locked for this process.
pub const UNCERTAIN: u32 = 7;
pub const NO_ROUTE: u32 = 8;
pub const CHECKING: u32 = 9;
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Trial {
    pub status: u32,
    pub actor: u32,
    pub item: u32,
    pub before: i64,
    pub after: i64,
    pub transaction: u32,
    pub report: u32,
    pub sequence: u64,
}
#[repr(C)]
pub struct ApiV1 {
    pub size: u32,
    pub version: u32,
    pub read: extern "system" fn() -> Trial,
    pub arm: extern "system" fn(u32, u32) -> bool,
    pub confirm: extern "system" fn(u32, u32, u64) -> bool,
    pub cancel: extern "system" fn(),
}
#[cfg(windows)]
fn resolve() -> Option<&'static ApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: specific versioned export on the resident Core module.
    let api = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_loot_trial_v1".as_ptr().cast())?;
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
/// Separate extension keeps the original one-unit station ABI intact.
/// Direct trials require a local review or the opt-in Playground unit runner.
#[repr(C)]
pub struct DirectV2 {
    pub size: u32,
    pub version: u32,
    pub arm: extern "system" fn(u32, u32, i64) -> u64,
    pub confirm: extern "system" fn(u32, u32, i64, u64) -> bool,
}
pub const PRESETS: [i64; 8] = [1, 2, 5, 10, -1, -2, -5, -10];

#[cfg(windows)]
pub fn direct() -> Option<&'static DirectV2> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: use the specific versioned export on the resident Core module.
    let api = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_loot_direct_v2".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const DirectV2,
        >(sym);
        get().as_ref()?
    };
    (api.version == 2 && api.size as usize >= size_of::<DirectV2>()).then_some(api)
}
#[cfg(not(windows))]
pub fn direct() -> Option<&'static DirectV2> {
    None
}

/// Fixed equipment positions, independent of equip order or the object handle.
/// A zero destination asks the game to choose. Explicit choices constrain its
/// plan. They never force an unsupported route.
pub const POSITIONS: [u32; 2] = [0x2A0DE6F6, 0x42ED18B0];
pub const NO_EQUIPMENT: u32 = 1;
pub const INCOMPLETE: u32 = 2;
pub const WORLD_CHANGED: u32 = 3;
pub const MISSING_SLOT: u32 = 4;
pub const LEAVE_ONE: u32 = 5;
pub const USED: u32 = 6;
pub const BAD_PLAN: u32 = 7;
pub const UNKNOWN_OWNER: u32 = 8;
pub const OTHER_SLOT: u32 = 9;
pub const STACK_CHANGED: u32 = 10;
pub const PLAN_CHANGED: u32 = 11;
pub const CANCELLED: u32 = 12;
pub const SPLIT: u32 = 13;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct BagView {
    pub trial: Trial,
    /// One row per POSITIONS entry. Zero container means absent.
    pub containers: [u32; 2],
    /// Each row follows ITEMS order. Only verified inventory snapshots appear here.
    pub counts: [[i64; 6]; 2],
    pub requested: u32,
    pub routed: u32,
    pub reason: u32,
    /// Bit 0 is add, bit 1 is remove.
    pub spent: u32,
    pub delta: i64,
    /// Both slots, in POSITIONS order. -1 denotes absent or unavailable.
    pub before: [i64; 2],
    pub observed: [i64; 2],
}
#[repr(C)]
pub struct BagsV3 {
    pub size: u32,
    pub version: u32,
    pub inspect: extern "system" fn() -> BagView,
    /// Same review and confirmation protocol as DirectV2, plus a position.
    pub arm: extern "system" fn(u32, u32, i64, u32) -> u64,
}
#[cfg(windows)]
pub fn bags() -> Option<&'static BagsV3> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: use the specific versioned export on the resident Core module.
    let api = unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_loot_bags_v3".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const BagsV3,
        >(sym);
        get().as_ref()?
    };
    (api.version == 3 && api.size as usize >= size_of::<BagsV3>()).then_some(api)
}
#[cfg(not(windows))]
pub fn bags() -> Option<&'static BagsV3> {
    None
}

pub fn read() -> Trial {
    resolve().map(|a| (a.read)()).unwrap_or_default()
}
pub fn arm(item: u32, actor: u32) -> bool {
    resolve().is_some_and(|a| (a.arm)(item, actor))
}
/// Require a second, explicit player action at the station.
pub fn confirm(item: u32, actor: u32, sequence: u64) -> bool {
    resolve().is_some_and(|a| (a.confirm)(item, actor, sequence))
}
/// Withdraw a pending preview or confirmation before dispatch.
pub fn cancel() {
    if let Some(a) = resolve() {
        (a.cancel)()
    }
}
