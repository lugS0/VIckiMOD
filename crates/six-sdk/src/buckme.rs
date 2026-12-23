//! Checking account evidence from the native inventory. Repeated observations
//! describe the same report. They cannot authorize purchases or prove a phone entry.
use crate::accounts::Snapshot;

mod service;
mod types;
pub use service::*;
pub use types::*;

pub const PURCHASE: u32 = 1;
pub const TRANSFER: u32 = 2;
pub const VEHICLE_SALE: u32 = 3;
pub const TEST: u32 = 4;

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Trial {
    pub actor: u32,
    pub sequence: u64,
    pub delta: i64,
    pub before: i64,
    pub expected: i64,
    pub slot: u32,
    pub transaction: u32,
    pub status: u32,
}
pub const UNAVAILABLE: u32 = 0;
pub const BLOCKED: u32 = 1;
pub const PREVIEW: u32 = 2;
pub const PENDING: u32 = 3;
pub const MATCHED: u32 = 4;
pub const UNCERTAIN: u32 = 5;
pub const CANCELLED: u32 = 6;

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Posting {
    pub kind: u32,
    pub actor: u32,
    pub transaction: u32,
    pub companion: u32,
    pub reason: u32,
    pub source_kind: u32,
    /// Telemetry context only. Zero when unknown.
    pub shop: u32,
    pub before: i64,
    pub after: i64,
    /// Signed deltas. The second may be a charge on a gross credit.
    pub parts: [i64; 2],
}
impl Posting {
    /// Recorded shop context on 1.0.2.1. The ledger can display a different name.
    pub fn shop_hint(self) -> Option<&'static str> {
        match self.shop {
            0x4AF2946E => Some("Vice Auto Customs"),
            0x79D515FE => Some("Pay 'n' Spray - Salton"),
            0x1A8A7C2E => Some("Pay 'n' Spray - Balsero"),
            0xC2ED4340 => Some("Zenon's Pawn Shop"),
            _ => None,
        }
    }
    pub fn delta(self) -> Option<i64> {
        let [a, b] = self.parts;
        let amount = a.checked_add(b)?;
        if self.actor > 1
            || matches!(self.transaction, 0 | u32::MAX)
            || self.before < 0
            || self.after < 0
            || self.before.checked_add(amount)? != self.after
        {
            return None;
        }
        match self.kind {
            PURCHASE if a < 0 && b <= 0 => Some(amount),
            TRANSFER if a > 0 && b == 0 => Some(amount),
            VEHICLE_SALE
                if a > 0
                    && b < 0
                    && amount > 0
                    && !matches!(self.companion, 0 | u32::MAX)
                    && self.companion != self.transaction =>
            {
                Some(amount)
            }
            TEST if matches!(a, -1 | 1) && b == 0 => Some(amount),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub actor: u32,
    pub inventory: u32,
    pub before: i64,
    pub after: i64,
}
impl Plan {
    /// Checked preview. Use a fresh account snapshot. Does not submit anything.
    pub fn preview(s: Snapshot, delta: i64) -> Option<Self> {
        let a = s.chequing;
        let after = a.balance.checked_add(delta)?;
        (s.actor <= 1
            && s.inventory != 0
            && a.ownership == crate::accounts::SHARED
            && a.balance >= 0
            && delta != 0
            && after >= 0
            && (delta < 0 || after <= a.capacity))
            .then_some(Self {
                actor: s.actor,
                inventory: s.inventory,
                before: a.balance,
                after,
            })
    }
}
#[repr(C)]
pub struct BuckMeApiV1 {
    pub size: u32,
    pub version: u32,
    pub last: extern "system" fn() -> Posting,
    pub trial: extern "system" fn() -> Trial,
}
#[cfg(windows)]
pub fn resolve() -> Option<&'static BuckMeApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: resolve the versioned getter on the resident Core, then validate its prefix.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_buckme_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const BuckMeApiV1,
        >(sym);
        let raw = get();
        if raw.is_null() || raw.cast::<u32>().read() < size_of::<BuckMeApiV1>() as u32 {
            return None;
        }
        ((*raw).version == 1).then_some(&*raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_checks_overflow_and_chapter_room() {
        let s = Snapshot {
            inventory: 2,
            chequing: crate::accounts::Account::new(
                1,
                crate::accounts::SHARED,
                Some(499999),
                Some(500000),
            ),
            ..Default::default()
        };
        assert_eq!(Plan::preview(s, 1).unwrap().after, 500000);
        assert_eq!(Plan::preview(s, -499999).unwrap().after, 0);
        for n in [0, -500000, 2, i64::MAX, i64::MIN] {
            assert!(Plan::preview(s, n).is_none());
        }
    }
}
