//! VIcki's Windows x64 plugin interface. See `docs/examples/host_plugin.rs`.
//! Output lengths are UTF-8 bytes without a trailing NUL. A null buffer with
//! zero capacity requests the required length and returns [BUFFER_TOO_SMALL].
//! Callbacks must never unwind across the ABI.
#![no_std]

pub mod native_assets;

use core::{ffi::c_void, mem::size_of, ptr};

pub const ABI_VERSION: u32 = 1;

pub const OK: i32 = 0;
pub const UNAVAILABLE: i32 = 1;
pub const INCOMPATIBLE: i32 = 2;
pub const INVALID: i32 = 3;
pub const BUFFER_TOO_SMALL: i32 = 4;
pub const IO_ERROR: i32 = 5;
pub const LIMIT: i32 = 6;

/// Synchronous byte sink. Its arguments remain valid only for the call.
pub type SaveEmit = unsafe extern "system" fn(*mut c_void, *const u8, usize) -> bool;
/// Called on a worker. The destination slot is exactly eight ASCII bytes.
pub type SaveCapture =
    unsafe extern "system" fn(*mut c_void, *const u8, SaveEmit, *mut c_void) -> bool;

/// Experimental, opt-in save participants. See docs/mod-saves.md.
#[repr(C)]
pub struct ModSavesV1 {
    pub size: u32,
    pub abi_version: u32,
    pub register:
        unsafe extern "system" fn(*mut c_void, u32, Option<SaveCapture>, *mut c_void) -> i32,
    pub read: unsafe extern "system" fn(
        *mut c_void,
        u64,
        *const u8,
        u64,
        Option<SaveEmit>,
        *mut c_void,
    ) -> i32,
}

pub const PATH_PACKAGE: u32 = 1;
pub const PATH_DATA: u32 = 2;
pub const READY: u32 = 1;
pub const SHUTDOWN: u32 = 2;
/// A completed game update. Subscribe through [GameEventsV1] at [READY].
pub const TICK: u32 = 1;
/// Reserved game-event bit. Hosts without a verified slot source reject it.
pub const SLOT: u32 = 2;
/// Experimental load snapshot and transitions. See [SLOT_UNKNOWN] and [SLOT_INFERRED].
pub const LOAD_OBSERVED: u32 = 4;
/// Experimental destination of a successful game-data write. No history replay.
pub const SAVE_COMMITTED: u32 = 8;
/// Successful removal of a save container. No historical replay.
/// [SLOT_UNKNOWN] on this channel signals a history gap, never a deletion.
pub const SAVE_DELETED: u32 = 16;

/// No load identity. Suspend work tied to any previous observation.
pub const SLOT_UNKNOWN: u32 = 0;
// State 1 is reserved for a verified active slot.
/// Reads matched a clock load. The game may still reject the load.
pub const SLOT_INFERRED: u32 = 2;
/// The destination of a write, independent of the inferred load.
pub const SLOT_COMMITTED: u32 = 3;
/// A previously present save container was removed.
pub const SLOT_DELETED: u32 = 4;

/// Last completed outer update is less than two seconds old.
pub const STATE_FRESH: u32 = 1;
/// There were two successive observations less than two seconds apart.
pub const STATE_INTERVAL: u32 = 2;

/// The host update clock. Read the flags before using a snapshot. A fresh
/// update alone never proves that a game world, actor or save slot is ready.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameStateSnapshotV1 {
    pub size: u32,
    pub flags: u32,
    pub sequence: u64,
    pub age_ms: u64,
    pub interval_us: u64,
}

/// Read from any thread after [READY]. Pass the original plugin context,
/// a writable aligned snapshot and its capacity in bytes.
#[repr(C)]
pub struct GameStateV1 {
    pub size: u32,
    pub abi_version: u32,
    pub read: unsafe extern "system" fn(*mut c_void, *mut GameStateSnapshotV1, u32) -> i32,
}

pub const LOG_INFO: u32 = 1;
pub const LOG_WARN: u32 = 2;
pub const LOG_ERROR: u32 = 3;

#[repr(C)]
pub struct HostV1 {
    pub size: u32,
    pub abi_version: u32,
    pub context: *mut c_void,
    pub log_utf8: unsafe extern "system" fn(*mut c_void, u32, *const u8, usize) -> i32,
    pub query: unsafe extern "system" fn(
        *mut c_void,
        *const u8,
        usize,
        u32,
        u32,
        *mut *const c_void,
    ) -> i32,
}

#[repr(C)]
pub struct PathsV1 {
    pub size: u32,
    pub abi_version: u32,
    pub get: unsafe extern "system" fn(*mut c_void, u32, *mut u8, usize, *mut usize) -> i32,
}

#[repr(C)]
pub struct SettingsV1 {
    pub size: u32,
    pub abi_version: u32,
    pub get:
        unsafe extern "system" fn(*mut c_void, *const u8, usize, *mut u8, usize, *mut usize) -> i32,
    pub set: unsafe extern "system" fn(*mut c_void, *const u8, usize, *const u8, usize) -> i32,
}

/// Callback and user data must be thread-safe and valid until process exit.
/// Unsubscribe affects future snapshots only. Shutdown is best effort on a
/// worker thread and can arrive without READY after startup failure.
pub type EventCallback = unsafe extern "system" fn(user: *mut c_void, event: u32);

#[repr(C)]
pub struct LifecycleV1 {
    pub size: u32,
    pub abi_version: u32,
    pub subscribe: unsafe extern "system" fn(
        *mut c_void,
        u32,
        Option<EventCallback>,
        *mut c_void,
        *mut u64,
    ) -> i32,
    pub unsubscribe: unsafe extern "system" fn(*mut c_void, u64) -> i32,
}

/// A borrowed update notification. Experimental save events leave ticks unchanged.
/// Never use an inferred identity to select files for persistence.
#[repr(C)]
pub struct GameEventV1 {
    pub size: u32,
    pub kind: u32,
    /// Starts at one and is shared by every listener for the same update.
    pub sequence: u64,
    /// Load revision starting at one for save events. A commit carries the
    /// revision at the write and does not advance it.
    pub generation: u64,
    /// Process-local provider label. Zero for unknown identity.
    pub scope: u64,
    /// [SLOT_UNKNOWN], [SLOT_INFERRED], [SLOT_COMMITTED] or [SLOT_DELETED] on save events.
    pub slot_state: u32,
    pub reserved: u32,
    /// Eight ASCII bytes (SARC and four digits), or all zero for unknown.
    pub slot: [u8; 8],
}

impl GameEventV1 {
    /// # Safety
    /// A non-null pointer must have a readable, aligned size prefix. If large
    /// enough, the event must be valid and immutable for the returned borrow.
    /// Limit that borrow to this callback.
    pub unsafe fn from_raw<'a>(raw: *const Self) -> Result<&'a Self, i32> {
        if raw.is_null() {
            return Err(INVALID);
        }
        if unsafe { raw.cast::<u32>().read() } < size_of::<Self>() as u32 {
            return Err(INCOMPATIBLE);
        }
        Ok(unsafe { &*raw })
    }
}

/// Runs on the update thread. Keep the callback brief and never retain event.
/// Code and user data must be thread-safe and live until process exit.
pub type GameEventCallback =
    unsafe extern "system" fn(user: *mut c_void, event: *const GameEventV1);

/// Subscription edits affect future updates only. Tokens belong to one plugin
/// and service. Use only bits advertised by capabilities. Subscribe at READY
/// when possible. After startup a callback can precede the return from
/// subscribe. Publish user state first and synchronize token access.
#[repr(C)]
pub struct GameEventsV1 {
    pub size: u32,
    pub abi_version: u32,
    pub capabilities: u32,
    pub reserved: u32,
    pub subscribe: unsafe extern "system" fn(
        *mut c_void,
        u32,
        Option<GameEventCallback>,
        *mut c_void,
        *mut u64,
    ) -> i32,
    pub unsubscribe: unsafe extern "system" fn(*mut c_void, u64) -> i32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<ModSavesV1>() == 24);
    assert!(offset_of!(ModSavesV1, read) == 16);
    assert!(size_of::<GameStateV1>() == 16);
    assert!(offset_of!(GameStateV1, read) == 8);
    assert!(size_of::<GameStateSnapshotV1>() == 32);
    assert!(offset_of!(GameStateSnapshotV1, flags) == 4);
    assert!(offset_of!(GameStateSnapshotV1, sequence) == 8);
    assert!(offset_of!(GameStateSnapshotV1, age_ms) == 16);
    assert!(offset_of!(GameStateSnapshotV1, interval_us) == 24);
    assert!(size_of::<GameEventsV1>() == 32);
    assert!(offset_of!(GameEventsV1, size) == 0);
    assert!(offset_of!(GameEventsV1, abi_version) == 4);
    assert!(offset_of!(GameEventsV1, capabilities) == 8);
    assert!(offset_of!(GameEventsV1, reserved) == 12);
    assert!(offset_of!(GameEventsV1, subscribe) == 16);
    assert!(offset_of!(GameEventsV1, unsubscribe) == 24);
    assert!(size_of::<GameEventV1>() == 48);
    assert!(offset_of!(GameEventV1, size) == 0);
    assert!(offset_of!(GameEventV1, kind) == 4);
    assert!(offset_of!(GameEventV1, sequence) == 8);
    assert!(offset_of!(GameEventV1, generation) == 16);
    assert!(offset_of!(GameEventV1, scope) == 24);
    assert!(offset_of!(GameEventV1, slot_state) == 32);
    assert!(offset_of!(GameEventV1, reserved) == 36);
    assert!(offset_of!(GameEventV1, slot) == 40);
};

// Read just the prefix before forming a reference to a possibly shorter table.
// The caller pairs T with its own service and guarantees the host contract.
unsafe fn checked<'a, T>(raw: *const c_void) -> Result<&'a T, i32> {
    if raw.is_null() {
        return Err(INVALID);
    }
    let prefix = raw.cast::<u32>();
    if unsafe { prefix.read() } < size_of::<T>() as u32
        || unsafe { prefix.add(1).read() } != ABI_VERSION
    {
        return Err(INCOMPATIBLE);
    }
    Ok(unsafe { &*raw.cast::<T>() })
}

/// Embeds a launcher mod-options schema (UTF-8 JSON, schema v1) in a dedicated
/// read-only `.vickopt` PE section so the launcher can discover options without
/// loading or executing the DLL/ASI.
#[macro_export]
macro_rules! mod_options_json {
    ($json:literal) => {
        #[used]
        #[unsafe(no_mangle)]
        #[unsafe(link_section = ".vickopt")]
        pub static vicki_mod_options_v1: [u8; $json.len()] = {
            let src = $json.as_bytes();
            let mut out = [0u8; $json.len()];
            let mut i = 0;
            while i < src.len() {
                out[i] = src[i];
                i += 1;
            }
            out
        };
    };
}

/// A validated host borrowed from the plugin's initialization call.
pub struct Host<'a>(&'a HostV1);

impl<'a> Host<'a> {
    /// # Safety
    /// Non-null host and service pointers must have readable, accurate size
    /// and version prefixes. Compatible tables must be aligned, immutable and
    /// valid for `'a`, with live context and callbacks honoring the v1 ABI.
    pub unsafe fn from_raw(raw: *const HostV1) -> Result<Self, i32> {
        unsafe { checked(raw.cast()) }.map(Self)
    }

    pub fn context(&self) -> *mut c_void {
        self.0.context
    }

    pub fn log(&self, level: u32, message: &str) -> i32 {
        unsafe { (self.0.log_utf8)(self.context(), level, message.as_ptr(), message.len()) }
    }

    // Only the named methods below may choose the matching table type.
    unsafe fn query<T>(&self, name: &[u8]) -> Result<&'a T, i32> {
        let mut table = ptr::null();
        let status = unsafe {
            (self.0.query)(
                self.context(),
                name.as_ptr(),
                name.len(),
                ABI_VERSION,
                size_of::<T>() as u32,
                &mut table,
            )
        };
        if status != OK {
            return Err(status);
        }
        unsafe { checked(table) }
    }

    pub fn paths(&self) -> Result<&'a PathsV1, i32> {
        unsafe { self.query(b"paths") }
    }

    pub fn settings(&self) -> Result<&'a SettingsV1, i32> {
        unsafe { self.query(b"settings") }
    }

    pub fn lifecycle(&self) -> Result<&'a LifecycleV1, i32> {
        unsafe { self.query(b"lifecycle") }
    }

    /// Available only with synchronized snapshots enabled. Register at [READY].
    pub fn mod_saves(&self) -> Result<&'a ModSavesV1, i32> {
        unsafe { self.query(b"mod_saves") }
    }

    /// Query from [READY]. Unavailable before startup completes, on unsupported
    /// builds and after closing begins. See `docs/examples/tick_plugin.rs`.
    pub fn game_events(&self) -> Result<&'a GameEventsV1, i32> {
        unsafe { self.query(b"game_events") }
    }

    /// Query from [READY]. This opts into observation without a subscription.
    pub fn game_state(&self) -> Result<&'a GameStateV1, i32> {
        unsafe { self.query(b"game_state") }
    }

    /// Reads a raw JSON setting value into `out`, returning the byte length written.
    pub fn setting_raw(&self, settings: &SettingsV1, key: &str, out: &mut [u8]) -> Result<usize, i32> {
        let mut required = 0usize;
        let status = unsafe {
            (settings.get)(
                self.context(),
                key.as_ptr(),
                key.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut required,
            )
        };
        if status == OK {
            Ok(required)
        } else {
            Err(status)
        }
    }

    /// Reads a boolean setting value (`true` / `false`).
    pub fn setting_bool(&self, settings: &SettingsV1, key: &str) -> Result<bool, i32> {
        let mut buf = [0u8; 5];
        let len = self.setting_raw(settings, key, &mut buf)?;
        match buf.get(..len) {
            Some(b"true") => Ok(true),
            Some(b"false") => Ok(false),
            _ => Err(INVALID),
        }
    }

    /// Reads a signed 64-bit integer setting value.
    pub fn setting_i64(&self, settings: &SettingsV1, key: &str) -> Result<i64, i32> {
        let mut buf = [0u8; 32];
        let len = self.setting_raw(settings, key, &mut buf)?;
        core::str::from_utf8(buf.get(..len).ok_or(INVALID)?)
            .map_err(|_| INVALID)?
            .trim()
            .parse::<i64>()
            .map_err(|_| INVALID)
    }

    /// Reads a finite 64-bit floating-point setting value.
    pub fn setting_f64(&self, settings: &SettingsV1, key: &str) -> Result<f64, i32> {
        let mut buf = [0u8; 64];
        let len = self.setting_raw(settings, key, &mut buf)?;
        let value = core::str::from_utf8(buf.get(..len).ok_or(INVALID)?)
            .map_err(|_| INVALID)?
            .trim()
            .parse::<f64>()
            .map_err(|_| INVALID)?;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(INVALID)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "system" fn log(_: *mut c_void, _: u32, _: *const u8, _: usize) -> i32 {
        OK
    }

    unsafe extern "system" fn get(
        _: *mut c_void,
        _: u32,
        _: *mut u8,
        _: usize,
        _: *mut usize,
    ) -> i32 {
        UNAVAILABLE
    }

    unsafe extern "system" fn query(
        context: *mut c_void,
        name: *const u8,
        len: usize,
        major: u32,
        min: u32,
        table: *mut *const c_void,
    ) -> i32 {
        unsafe { *table = ptr::null() };
        if unsafe { core::slice::from_raw_parts(name, len) } != b"paths" {
            return UNAVAILABLE;
        }
        if major != ABI_VERSION || min != size_of::<PathsV1>() as u32 {
            return INVALID;
        }
        // Deliberately return success even for short, null or mismatched tables.
        unsafe { *table = context };
        OK
    }

    fn mock<T>(paths: &T) -> HostV1 {
        HostV1 {
            size: size_of::<HostV1>() as u32,
            abi_version: ABI_VERSION,
            context: ptr::from_ref(paths).cast_mut().cast(),
            log_utf8: log,
            query,
        }
    }

    #[test]
    fn rejects_short_tables_wrong_majors_and_missing_services() {
        let short = [8u32, ABI_VERSION];
        let host = short.as_ptr().cast();
        assert!(matches!(unsafe { Host::from_raw(host) }, Err(INCOMPATIBLE)));
        let raw = mock(&short);
        let host = unsafe { Host::from_raw(&raw) }.unwrap();
        assert!(matches!(host.paths(), Err(INCOMPATIBLE)));
        assert!(matches!(host.settings(), Err(UNAVAILABLE)));
        assert!(matches!(host.game_events(), Err(UNAVAILABLE)));
        assert!(matches!(host.game_state(), Err(UNAVAILABLE)));

        let wrong = PathsV1 {
            size: size_of::<PathsV1>() as u32,
            abi_version: 2,
            get,
        };
        let mut raw = mock(&wrong);
        assert!(matches!(
            unsafe { Host::from_raw(&raw) }.unwrap().paths(),
            Err(INCOMPATIBLE)
        ));
        raw.context = ptr::null_mut();
        assert!(matches!(
            unsafe { Host::from_raw(&raw) }.unwrap().paths(),
            Err(INVALID)
        ));
    }

    #[test]
    fn game_events_queries_the_exact_service_and_checks_the_prefix() {
        unsafe extern "system" fn subscribe(
            _: *mut c_void,
            _: u32,
            _: Option<GameEventCallback>,
            _: *mut c_void,
            _: *mut u64,
        ) -> i32 {
            UNAVAILABLE
        }
        unsafe extern "system" fn unsubscribe(_: *mut c_void, _: u64) -> i32 {
            UNAVAILABLE
        }
        unsafe extern "system" fn events_query(
            context: *mut c_void,
            name: *const u8,
            len: usize,
            major: u32,
            min: u32,
            table: *mut *const c_void,
        ) -> i32 {
            if unsafe { core::slice::from_raw_parts(name, len) } != b"game_events"
                || major != ABI_VERSION
                || min != size_of::<GameEventsV1>() as u32
            {
                return INVALID;
            }
            unsafe { *table = context };
            OK
        }
        let mut events = GameEventsV1 {
            size: size_of::<GameEventsV1>() as u32,
            abi_version: ABI_VERSION,
            capabilities: TICK,
            reserved: 0,
            subscribe,
            unsubscribe,
        };
        let raw = HostV1 {
            query: events_query,
            ..mock(&events)
        };
        let host = unsafe { Host::from_raw(&raw) }.unwrap();
        assert_eq!(host.game_events().unwrap().capabilities, TICK);
        events.size -= 1;
        let raw = HostV1 {
            query: events_query,
            ..mock(&events)
        };
        assert!(matches!(
            unsafe { Host::from_raw(&raw) }.unwrap().game_events(),
            Err(INCOMPATIBLE)
        ));
    }

    #[test]
    fn experimental_save_events_use_the_v1_prefix() {
        assert_eq!(
            [TICK, SLOT, LOAD_OBSERVED, SAVE_COMMITTED, SAVE_DELETED],
            [1, 2, 4, 8, 16]
        );
        assert_eq!(
            [SLOT_UNKNOWN, SLOT_INFERRED, SLOT_COMMITTED, SLOT_DELETED],
            [0, 2, 3, 4]
        );
        for (kind, state, slot) in [
            (LOAD_OBSERVED, SLOT_UNKNOWN, [0; 8]),
            (LOAD_OBSERVED, SLOT_INFERRED, *b"SARC0000"),
            (SAVE_COMMITTED, SLOT_COMMITTED, *b"SARC0003"),
            (SAVE_DELETED, SLOT_DELETED, *b"SARC0003"),
            (SAVE_DELETED, SLOT_UNKNOWN, [0; 8]),
        ] {
            let raw = GameEventV1 {
                size: 48,
                kind,
                sequence: 1,
                generation: 3,
                scope: u64::from(state != SLOT_UNKNOWN),
                slot_state: state,
                reserved: 0,
                slot,
            };
            let event = unsafe { GameEventV1::from_raw(&raw) }.unwrap();
            assert_eq!(
                (event.kind, event.slot_state, event.slot),
                (kind, state, slot)
            );
        }
    }

    #[test]
    fn game_event_borrows_only_after_validating_size() {
        let short = 4u32;
        assert!(matches!(
            unsafe { GameEventV1::from_raw(ptr::null()) },
            Err(INVALID)
        ));
        assert!(matches!(
            unsafe { GameEventV1::from_raw(ptr::from_ref(&short).cast()) },
            Err(INCOMPATIBLE)
        ));
        let tick = GameEventV1 {
            size: size_of::<GameEventV1>() as u32,
            kind: TICK,
            sequence: 1,
            generation: 0,
            scope: 0,
            slot_state: 0,
            reserved: 0,
            slot: [0; 8],
        };
        assert!(ptr::eq(
            unsafe { GameEventV1::from_raw(&tick) }.unwrap(),
            &tick
        ));
    }

    #[test]
    fn setting_helpers_parse_scalars_and_propagate_errors() {
        unsafe extern "system" fn mock_get(
            _ctx: *mut c_void,
            key: *const u8,
            key_len: usize,
            out: *mut u8,
            cap: usize,
            required: *mut usize,
        ) -> i32 {
            let key = unsafe { core::slice::from_raw_parts(key, key_len) };
            let val: &[u8] = match key {
                b"flag_t" => b"true",
                b"flag_f" => b"false",
                b"flag_bad" => b"\"yes\"",
                b"int_ok" => b"-42",
                b"int_bad" => b"3.5",
                b"num_ok" => b"12.5",
                b"num_bad" => b"NaN",
                _ => return UNAVAILABLE,
            };
            unsafe { *required = val.len() };
            if cap < val.len() {
                return BUFFER_TOO_SMALL;
            }
            unsafe { ptr::copy_nonoverlapping(val.as_ptr(), out, val.len()) };
            OK
        }
        unsafe extern "system" fn mock_set(
            _: *mut c_void,
            _: *const u8,
            _: usize,
            _: *const u8,
            _: usize,
        ) -> i32 {
            OK
        }
        let settings = SettingsV1 {
            size: size_of::<SettingsV1>() as u32,
            abi_version: ABI_VERSION,
            get: mock_get,
            set: mock_set,
        };
        let raw = mock(&settings);
        let host = unsafe { Host::from_raw(&raw) }.unwrap();
        assert_eq!(host.setting_bool(&settings, "flag_t"), Ok(true));
        assert_eq!(host.setting_bool(&settings, "flag_f"), Ok(false));
        assert_eq!(host.setting_bool(&settings, "flag_bad"), Err(INVALID));
        assert_eq!(host.setting_bool(&settings, "missing"), Err(UNAVAILABLE));
        assert_eq!(host.setting_i64(&settings, "int_ok"), Ok(-42));
        assert_eq!(host.setting_i64(&settings, "int_bad"), Err(INVALID));
        assert_eq!(host.setting_f64(&settings, "num_ok"), Ok(12.5));
        assert_eq!(host.setting_f64(&settings, "num_bad"), Err(INVALID));
        let mut buf = [0u8; 2];
        assert_eq!(
            host.setting_raw(&settings, "int_ok", &mut buf),
            Err(BUFFER_TOO_SMALL)
        );
    }

    #[test]
    fn accepts_appended_fields() {
        #[repr(C)]
        struct Extended(PathsV1, u64);
        let extended = Extended(
            PathsV1 {
                size: size_of::<Extended>() as u32,
                abi_version: ABI_VERSION,
                get,
            },
            0,
        );
        let raw = mock(&extended);
        let host = unsafe { Host::from_raw(&raw) }.unwrap();
        assert!(ptr::eq(host.paths().unwrap(), &extended.0));
    }
}
