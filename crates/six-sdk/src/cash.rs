//! Optional Six Core wallet service. All amounts are whole game units.
//! A request opens a confirmation prompt. Only OBSERVED reports a measured
//! change. Never retry a submitted request on a missing or uncertain receipt.

pub const UNKNOWN: u32 = 0;
pub const QUEUED: u32 = 1;
pub const CONFIRMING: u32 = 2;
pub const SUBMITTED: u32 = 3;
pub const OBSERVED: u32 = 4;
pub const CANCELLED: u32 = 5;
pub const UNCERTAIN: u32 = 6;

/// Token zero means no fresh writable quote. Actor uses OwnerId's numeric value.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Quote {
    pub token: u64,
    pub cash: i64,
    pub limit: i64,
    pub max_change: i64,
    pub actor: u32,
    pub inventory: u32,
}

impl Quote {
    /// Check both the per-request policy and the game's current capacity.
    pub fn resulting_cash(self, delta: i64) -> Option<i64> {
        if self.token == 0
            || self.max_change <= 0
            || delta == 0
            || delta.checked_abs()? > self.max_change
            || !(0..=self.limit).contains(&self.cash)
        {
            return None;
        }
        self.cash
            .checked_add(delta)
            .filter(|n| (0..=self.limit).contains(n))
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Receipt {
    pub ticket: u64,
    pub delta: i64,
    pub status: u32,
    /// Valid for SUBMITTED and OBSERVED. This is an inventory transaction.
    pub native_id: u32,
}

#[repr(C)]
pub struct CashApiV1 {
    pub size: u32,
    pub version: u32,
    pub quote: extern "system" fn() -> Quote,
    /// Positive for credit and negative for debit. Zero return means rejected.
    pub request: extern "system" fn(token: u64, delta: i64) -> u64,
    pub poll: extern "system" fn(ticket: u64) -> Receipt,
}

/// Resolve after Core loads. As with the main ABI, Core must remain loaded.
#[cfg(windows)]
pub fn resolve() -> Option<&'static CashApiV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<u16> = "six_core.dll".encode_utf16().chain([0]).collect();
    // SAFETY: resolve only the versioned export on the resident Core module.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let symbol = GetProcAddress(module, c"six_core_cash_v1".as_ptr().cast())?;
        let load = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const CashApiV1,
        >(symbol);
        let api = load().as_ref()?;
        (api.version == 1 && api.size as usize >= size_of::<CashApiV1>()).then_some(api)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quote_guards_zero_overflow_and_bounds() {
        let q = Quote {
            token: 1,
            limit: 20000,
            cash: 25,
            max_change: 100,
            ..Default::default()
        };
        assert_eq!(q.resulting_cash(-25), Some(0));
        assert_eq!(q.resulting_cash(100), Some(125));
        for n in [0, -26, 101, i64::MAX, i64::MIN] {
            assert_eq!(q.resulting_cash(n), None);
        }
        assert_eq!(Quote { token: 0, ..q }.resulting_cash(1), None);
        assert_eq!(Quote { cash: 19999, ..q }.resulting_cash(2), None);
        assert_eq!(
            Quote {
                cash: i64::MAX,
                limit: i64::MAX,
                ..q
            }
            .resulting_cash(1),
            None
        );
        assert_eq!(size_of::<Quote>(), 40);
        assert_eq!(size_of::<Receipt>(), 24);
    }
}
