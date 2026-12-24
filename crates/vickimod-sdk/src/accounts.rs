//! Optional read-only account snapshot. Does not require F11 or enable writes.
//! All amounts are signed whole units. Negative values denote unavailable data.
pub const UNVERIFIED: u32 = 0;
pub const CHARACTER: u32 = 1;
pub const SHARED: u32 = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Account {
    pub path: u32,
    /// CHARACTER belongs to the snapshot's actor. SHARED spans protagonists.
    pub ownership: u32,
    pub balance: i64,
    pub capacity: i64,
    /// Arithmetic room, not permission to deposit or withdraw.
    pub available_space: i64,
}
impl Account {
    pub fn new(path: u32, ownership: u32, balance: Option<i64>, capacity: Option<i64>) -> Self {
        let balance = balance.filter(|n| *n >= 0).unwrap_or(-1);
        let capacity = capacity.filter(|n| *n >= 0).unwrap_or(-1);
        let available_space = if balance < 0 || capacity < 0 {
            -1
        } else {
            (capacity - balance).max(0)
        };
        Self {
            path,
            ownership,
            balance,
            capacity,
            available_space,
        }
    }
}
impl Default for Account {
    fn default() -> Self {
        Self::new(0, UNVERIFIED, None, None)
    }
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// Zero means waiting for a fresh confirmed sample.
    pub inventory: u32,
    /// OwnerId numeric value. Only meaningful when inventory is nonzero.
    pub actor: u32,
    pub cash: Account,
    pub chequing: Account,
    pub savings: Account,
}

#[repr(C)]
pub struct AccountsApiV1 {
    pub size: u32,
    pub version: u32,
    pub read: extern "system" fn() -> Snapshot,
}

#[cfg(windows)]
pub fn resolve() -> Option<&'static AccountsApiV1> {
    // SAFETY: this versioned getter returns a resident AccountsApiV1 table.
    unsafe {
        crate::extension::table(
            c"vickimod_core_accounts_v1",
            1,
            crate::extension::Layout::Prefix,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capacity_is_live_and_missing_is_distinct_from_full() {
        let space = |n, c| Account::new(1, SHARED, n, c).available_space;
        assert_eq!(space(Some(489740), Some(2_000_000)), 1_510_260);
        assert_eq!(space(Some(489740), Some(500_000)), 10_260);
        assert_eq!(space(Some(1_000_000), Some(1_000_000)), 0);
        assert_eq!(space(Some(12), Some(1)), 0);
        assert_eq!(space(Some(0), None), -1);
        assert_eq!(space(None, Some(0)), -1);
        assert_eq!(space(Some(-1), Some(i64::MAX)), -1);
        assert_eq!(Snapshot::default().cash.balance, -1);
        assert_eq!(size_of::<Snapshot>(), 104);
    }
}
