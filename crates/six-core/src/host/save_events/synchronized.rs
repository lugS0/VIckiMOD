//! Adapter for VODKA's optional mod_saves v1 service. The pinned SDK predates
//! this table, so query its versioned prefix without changing the host ABI.
use super::{Bundle, CLOSING, Event, FAILED, HANDOFF, SidecarSaveFile, current};
use six_sdk::save_events::Emit;
use std::ffi::c_void;
use std::sync::atomic::Ordering::Acquire;
use std::time::{Duration, Instant};
use vodka_mod_api::{ABI_VERSION, HostV1, OK};

type Capture = unsafe extern "system" fn(*mut c_void, *const u8, Emit, *mut c_void) -> bool;

#[repr(C)]
struct ModSavesV1 {
    size: u32,
    abi_version: u32,
    register: unsafe extern "system" fn(*mut c_void, u32, Option<Capture>, *mut c_void) -> i32,
    read: unsafe extern "system" fn(
        *mut c_void,
        u64,
        *const u8,
        u64,
        Option<Emit>,
        *mut c_void,
    ) -> i32,
}

pub(super) struct Service {
    context: *mut c_void,
    table: &'static ModSavesV1,
}

// SAFETY: VODKA supplies an immutable process-lifetime table and a context
// that supports read from the plugin's save worker.
unsafe impl Send for Service {}

impl Service {
    pub(super) fn register(host: &'static HostV1) -> Result<Self, &'static str> {
        const NAME: &[u8] = b"mod_saves";
        const SIZE: u32 = size_of::<ModSavesV1>() as u32;
        let mut raw = std::ptr::null();
        let status = unsafe {
            (host.query)(
                host.context,
                NAME.as_ptr(),
                NAME.len(),
                ABI_VERSION,
                SIZE,
                &mut raw,
            )
        };
        let prefix = raw.cast::<u32>();
        if status != OK
            || raw.is_null()
            || unsafe { prefix.read() } < SIZE
            || unsafe { prefix.add(1).read() } != ABI_VERSION
        {
            return Err("Six save validation paused: mod_saves v1 unavailable");
        }
        let table = unsafe { &*raw.cast::<ModSavesV1>() };
        if unsafe { (table.register)(host.context, 1, Some(capture), std::ptr::null_mut()) } != OK {
            return Err("Six save validation paused: mod_saves registration failed");
        }
        Ok(Self {
            context: host.context,
            table,
        })
    }

    pub(super) fn read(&self, event: Event, name: &str) -> Result<Bundle, ()> {
        // An explicit empty emission is the only signal for a fresh slot.
        // An absent or failed response must never reset a damaged save.
        let mut payload: Option<Vec<u8>> = None;
        let status = unsafe {
            (self.table.read)(
                self.context,
                event.scope,
                event.name.as_ptr(),
                event.generation,
                Some(receive),
                (&raw mut payload).cast(),
            )
        };
        if status != OK {
            return Err(());
        }
        let bytes = payload.ok_or(())?;
        let mut bundle = if bytes.is_empty() {
            Bundle {
                core: SidecarSaveFile::new(name),
                plugins: Default::default(),
            }
        } else {
            serde_json::from_slice::<Bundle>(&bytes).map_err(|_| ())?
        };
        if bundle.core.slot_name != name || bundle.core.schema_version != 1 {
            return Err(());
        }
        // No currency conversion or import. Real balances belong to the game.
        bundle.core.wallets.clear();
        Ok(bundle)
    }
}

unsafe extern "system" fn receive(ctx: *mut c_void, data: *const u8, len: usize) -> bool {
    let payload = unsafe { &mut *ctx.cast::<Option<Vec<u8>>>() };
    if payload.is_some() || (data.is_null() && len != 0) {
        return false;
    }
    *payload = Some(if len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data, len) }.to_vec()
    });
    true
}

// Runs on VODKA's capture worker. Never read a file, call game natives or
// wait a full host deadline. A busy tick or queued deletion can finish first.
unsafe extern "system" fn capture(
    _: *mut c_void,
    slot: *const u8,
    emit: Emit,
    ctx: *mut c_void,
) -> bool {
    if slot.is_null() {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(slot, 8) };
    if !bytes.starts_with(b"SARC") || !bytes[4..].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let Ok(name) = std::str::from_utf8(bytes) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < deadline && !FAILED.load(Acquire) && !CLOSING.load(Acquire) {
        let Some(session) = HANDOFF.try_lock_until(deadline) else {
            return false;
        };
        if !current() {
            drop(session);
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let Ok(mut bundle) = session.snapshot(name, session.inactive.clone()) else {
            return false;
        };
        bundle.core.wallets.clear();
        let Ok(bytes) = serde_json::to_vec(&bundle) else {
            return false;
        };
        return current() && unsafe { emit(ctx, bytes.as_ptr(), bytes.len()) };
    }
    false
}
