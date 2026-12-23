//! Local, validation-only BuckMe requests. Nothing here confirms a payment.
//!
//! The validation profile permits one submission in each direction, shared
//! with the manual F11 tests. The normal preset is $1. Enabling
//! `SIX_BUCKME_PRESETS=1` also permits $5 and $25. A request waits up to
//! 30 seconds for the BuckMe tab, then up to 8 seconds for the player's
//! confirmation. A changed save, actor, or account invalidates the preview.
//! Treat `UNCERTAIN` as possibly spent. Never retry it with a fresh key.
use super::Trial;

/// Waiting for the player to open the F11 BuckMe tab.
pub const QUEUED: u32 = 7;

pub const SIX_CORE: u32 = 1;
pub const SIX_PLAYGROUND: u32 = 2;
pub const SIX_PROPERTIES: u32 = 3;
pub const SIX_INTERIORS: u32 = 4;
pub const SIX_VEHICLES: u32 = 5;
pub const ICON_DEFAULT: u32 = 0;
pub const ICON_STOREFRONT: u32 = 1;
pub const ICON_PAYMENT: u32 = 2;
pub const ICON_GARAGE: u32 = 3;

/// A display label, icon and memo describe a local receipt only. They do
/// not authenticate a caller or set a name or image on the in-game phone.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// Nonzero idempotency key, scoped to this label for the Core session.
    pub key: u64,
    pub actor: u32,
    pub label: u32,
    /// Signed whole dollars. Positive credits checking, negative debits it.
    pub delta: i64,
    pub icon: u32,
    memo: [u8; 64],
}
impl Default for Request {
    fn default() -> Self {
        Self {
            key: 0,
            actor: 0,
            label: 0,
            delta: 0,
            icon: 0,
            memo: [0; 64],
        }
    }
}

impl Request {
    /// Use an empty memo for none. Memos accept up to 63 printable ASCII
    /// bytes without formatting escapes. Core decides which amounts it permits.
    pub fn new(
        key: u64,
        actor: u32,
        delta: i64,
        label: u32,
        memo: &str,
        icon: u32,
    ) -> Option<Self> {
        let mut r = Self {
            key,
            actor,
            delta,
            label,
            icon,
            ..Default::default()
        };
        r.memo
            .get_mut(..memo.len())?
            .copy_from_slice(memo.as_bytes());
        (!memo.contains('\0') && r.valid()).then_some(r)
    }
    pub fn label_name(&self) -> Option<&'static str> {
        match self.label {
            SIX_CORE => Some("Six Core"),
            SIX_PLAYGROUND => Some("Six Playground"),
            SIX_PROPERTIES => Some("Six Properties"),
            SIX_INTERIORS => Some("Six Interiors"),
            SIX_VEHICLES => Some("Six Vehicles"),
            _ => None,
        }
    }
    fn checked_memo(&self) -> Option<&str> {
        let end = self.memo.iter().position(|&b| b == 0)?;
        if self.memo[end..].iter().any(|&b| b != 0)
            || !self.memo[..end].iter().all(|&b| (b' '..=b'}').contains(&b))
        {
            return None;
        }
        std::str::from_utf8(&self.memo[..end]).ok()
    }
    pub fn memo(&self) -> Option<&str> {
        self.checked_memo().filter(|s| !s.is_empty())
    }
    pub fn valid(&self) -> bool {
        self.valid_fields() && (self.label_name().is_some() || self.registered().is_some())
    }
    /// Structural validation only. The receiver must verify the
    /// assigned label and icon against its own immutable registry.
    pub fn valid_fields(&self) -> bool {
        self.key != 0
            && self.actor <= 1
            && self.delta != 0
            && self.delta.checked_abs().is_some()
            && self.icon <= ICON_GARAGE
            && self.checked_memo().is_some()
    }
}

/// Poll the token until a terminal trial status. MATCHED requires a native
/// submission, matching inventory report and observed balances. It neither
/// proves a phone entry nor persists the change across a reload.
#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub token: u64,
    pub request: Request,
    pub trial: Trial,
    pub submitted: u32,
    pub report: u32,
}

#[repr(C)]
pub struct RequestsV1 {
    pub size: u32,
    pub version: u32,
    /// Queue a preview. Returns zero on rejection or contention. An identical
    /// replay returns the original token, even for a cancelled request.
    pub request: extern "system" fn(Request) -> u64,
    /// Token zero in the result means unavailable. Never resubmit on ambiguity.
    pub poll: extern "system" fn(u64) -> Receipt,
    pub latest: extern "system" fn() -> Receipt,
}

/// Optional agent-only entry points for the copied Playground profile.
/// Offers and receipts use the same service and submission budget as RequestsV1.
/// Approval applies only to the given token and preview sequence. Passing
/// sequence zero withdraws the request before submission.
#[repr(C)]
pub struct PlaygroundV1 {
    pub size: u32,
    pub version: u32,
    pub request: extern "system" fn(Request) -> u64,
    pub review: extern "system" fn(u64, u64) -> bool,
}
#[cfg(windows)]
pub fn playground() -> Option<&'static PlaygroundV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Optional typed export in the resident Core DLL. Only the validation
    // installation with a live Playground session publishes this table.
    unsafe {
        let m = GetModuleHandleW(name.as_ptr());
        if m.is_null() {
            return None;
        }
        let sym = GetProcAddress(m, c"six_core_playground_payment_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const PlaygroundV1,
        >(sym);
        let raw = get();
        if raw.is_null() || raw.cast::<u32>().read() < size_of::<PlaygroundV1>() as u32 {
            return None;
        }
        ((*raw).version == 1).then_some(&*raw)
    }
}
#[cfg(not(windows))]
pub fn playground() -> Option<&'static PlaygroundV1> {
    None
}

#[cfg(windows)]
pub fn requests() -> Option<&'static RequestsV1> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    let name: Vec<_> = "six_core.dll\0".encode_utf16().collect();
    // SAFETY: Resolve the versioned getter on resident Core, then validate its prefix.
    unsafe {
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"six_core_buckme_requests_v1".as_ptr().cast())?;
        let get = std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn() -> *const RequestsV1,
        >(sym);
        let raw = get();
        if raw.is_null() || raw.cast::<u32>().read() < size_of::<RequestsV1>() as u32 {
            return None;
        }
        ((*raw).version == 1).then_some(&*raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn check_raw_requests_and_canonical_memos() {
        for label in SIX_CORE..=SIX_VEHICLES {
            for icon in ICON_DEFAULT..=ICON_GARAGE {
                let r = Request::new(1, 0, 5, label, "Test", icon).unwrap();
                assert_eq!(r.memo(), Some("Test"));
                assert!(r.label_name().is_some());
            }
        }
        let make = |m: &str| Request::new(1, 1, -25, SIX_PLAYGROUND, m, 0);
        assert_eq!(make("").unwrap().memo(), None);
        assert!(make(&"x".repeat(63)).is_some());
        for m in ["\0", "~r~", "a\nb", &"x".repeat(64)] {
            assert!(make(m).is_none());
        }
        for i in 0..8 {
            let mut r = make("").unwrap();
            match i {
                0 => r.key = 0,
                1 => r.actor = 2,
                2 => r.delta = 0,
                3 => r.delta = i64::MIN,
                4 => r.label = 0,
                5 => r.icon = 4,
                6 => r.memo[4] = 1,
                _ => r.memo.fill(b'a'),
            }
            assert!(!r.valid());
        }
    }
}
