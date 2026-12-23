//! Read-only observations. These values must never authorize gameplay rewards.
pub mod discovery;
pub mod inventory;
pub mod nearby;
pub const OTHER: u32 = 0;
pub const JEWELRY: u32 = 1;
pub const MARKED_BILLS: u32 = 2;
pub const NARCOTICS: u32 = 3;
pub const CONTAINER: u32 = 4;
pub const CASH: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// Zero denotes no catalog match. Names can be shared by several IDs.
    pub id: u32,
    pub category: u32,
    /// Unadjusted table number, -1 when unavailable. Never a dealer quote.
    pub reference: i64,
    pub label: [u8; 128],
}
impl Default for Item {
    fn default() -> Self {
        Self {
            id: 0,
            category: OTHER,
            reference: -1,
            label: [0; 128],
        }
    }
}
impl Item {
    pub fn name(&self) -> Option<&str> {
        let n = self.label.iter().position(|&c| c == 0)?;
        (n > 0)
            .then(|| std::str::from_utf8(&self.label[..n]).ok())
            .flatten()
    }
}
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stack {
    pub item: u32,
    pub count: i64,
}
/// Container item IDs. These are independent of the world model and inventory handle.
pub const BAG: u32 = 0x970D49AE;
pub const FILLABLE_BAG: u32 = 0x0F8B3AA4;
/// Confirmed by the localized catalog and a ten-unit sale.
pub const WEED: u32 = 0xBEFB879F;
pub const TREE: u32 = 1;
pub const PICKUP: u32 = 2;
/// Quantities reconciled from an observed new bag and subsequent additions.
pub const COLLECTION: u32 = 3;
/// Rows read directly from the carried object's index.
pub const OBJECT: u32 = 4;
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bag {
    /// Nonzero only for a current, single carried bag with observed contents.
    pub inventory: u32,
    pub actor: u32,
    pub source: u32,
    pub len: u32,
    pub stacks: [Stack; 20],
}
impl Bag {
    pub fn contents(&self) -> Option<&[Stack]> {
        if self.inventory == 0 || self.len == 0 {
            return None;
        }
        self.stacks.get(..self.len as usize)
    }
}
#[repr(C)]
pub struct LootApiV1 {
    pub size: u32,
    pub version: u32,
    pub lookup: extern "system" fn(u32) -> Item,
    /// Zero-based enumeration, stop at the first zero item ID.
    pub at: extern "system" fn(u32) -> Item,
    /// Validation only. Zero inventory means unavailable, including ambiguous carriers.
    pub carried: extern "system" fn() -> Bag,
    pub last_settlement: extern "system" fn() -> Settlement,
}

#[cfg(windows)]
pub fn resolve() -> Option<&'static LootApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: the versioned export belongs to the resident Core module.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_loot_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const LootApiV1,
        >(sym);
        let api = get().as_ref()?;
        (api.version == 1 && api.size as usize >= size_of::<LootApiV1>()).then_some(api)
    }
}

pub const PURCHASE: u32 = 1;
pub const SALE: u32 = 2;

/// Last settlement reconciled with live balances in this validation context.
/// This is observational, never an authorization or proof of a history entry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settlement {
    pub kind: u32,
    pub actor: u32,
    pub transaction: u32,
    pub reports: u32,
    pub before: i64,
    pub after: i64,
}
/// Comparisons with one session's observed rates. A negative field means
/// unknown. Values do not imply an unlocked buyer or a guaranteed payout.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimates {
    pub yasmani: i64,
    pub tyrone: i64,
    pub dunk: i64,
}
impl Bag {
    pub fn comparisons(&self) -> Estimates {
        let mut values = Estimates {
            yasmani: -1,
            tyrone: -1,
            dunk: -1,
        };
        let Some(items) = self.contents() else {
            return values;
        };
        let mut counts = [0i64; 3];
        for s in items {
            let i = match s.item {
                0x8F07F1C7 => 0,
                0x961EDE90 => 1,
                0xC7E59BAC => 2,
                _ => return values,
            };
            if s.count <= 0 {
                return values;
            }
            let Some(n) = counts[i].checked_add(s.count) else {
                return values;
            };
            counts[i] = n;
        }
        values.yasmani = counts
            .iter()
            .zip([50i64, 90, 1050])
            .try_fold(0i64, |n, (q, v)| n.checked_add(v.checked_mul(*q)?))
            .unwrap_or(-1);
        // The two other quotes are known only for the entire two-bag lot.
        if counts == [21, 69, 1] {
            values.tyrone = 5730;
            values.dunk = 2790;
        }
        values
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observed_dealer_rates_are_not_universal() {
        let mut b = Bag {
            inventory: 1,
            len: 3,
            ..Default::default()
        };
        for (stack, (item, count)) in
            b.stacks
                .iter_mut()
                .zip([(0x8F07F1C7, 11), (0x961EDE90, 44), (0xC7E59BAC, 1)])
        {
            *stack = Stack { item, count };
        }
        assert_eq!(
            b.comparisons(),
            Estimates {
                yasmani: 5560,
                tyrone: -1,
                dunk: -1
            }
        );
        b.stacks[0].count = 21;
        b.stacks[1].count = 69;
        assert_eq!(
            b.comparisons(),
            Estimates {
                yasmani: 8310,
                tyrone: 5730,
                dunk: 2790
            }
        );
        b.stacks[0].count = i64::MAX;
        assert_eq!(b.comparisons().yasmani, -1);
        b.stacks[0] = Stack { item: 2, count: 5 };
        assert_eq!(b.comparisons().yasmani, -1);
        b.len = 21;
        assert!(b.contents().is_none());
    }
}
