//! Zero-race bridge between `vicki_plugin_init_v1` (called synchronously right after
//! `LoadLibraryW`) and plugin background init threads spawned from `DllMain`.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use vicki_mod_api::{BUFFER_TOO_SMALL, Host, HostV1, OK, SettingsV1, UNAVAILABLE};

#[derive(Clone, Copy)]
struct RawHandle {
    host: *const HostV1,
    settings: *const SettingsV1,
}

// SAFETY: Host v1 contract guarantees the host table, context, and service tables
// are immutable and live for the entire process lifetime.
unsafe impl Send for RawHandle {}
unsafe impl Sync for RawHandle {}

/// Borrowed process-lifetime handle to the VIcki Host v1 `SettingsV1` service.
#[derive(Clone, Copy)]
pub struct HostSettings(RawHandle);

impl HostSettings {
    /// Reads the raw JSON value for `key`. Returns `Ok(None)` when missing.
    pub fn get_raw(&self, key: &str) -> Result<Option<String>, String> {
        // SAFETY: validated on registration and immutable for process lifetime.
        let host = unsafe { Host::from_raw(self.0.host) }
            .map_err(|code| format!("host unavailable ({code})"))?;
        let settings = unsafe { &*self.0.settings };
        let mut required = 0usize;
        let status = unsafe {
            (settings.get)(
                host.context(),
                key.as_ptr(),
                key.len(),
                std::ptr::null_mut(),
                0,
                &mut required,
            )
        };
        match status {
            UNAVAILABLE => Ok(None),
            OK if required == 0 => Ok(Some(String::new())),
            BUFFER_TOO_SMALL | OK => {
                let mut buf = vec![0u8; required];
                let mut actual = 0usize;
                let st = unsafe {
                    (settings.get)(
                        host.context(),
                        key.as_ptr(),
                        key.len(),
                        buf.as_mut_ptr(),
                        buf.len(),
                        &mut actual,
                    )
                };
                if st != OK {
                    return Err(format!("settings get failed ({st})"));
                }
                buf.truncate(actual);
                String::from_utf8(buf)
                    .map(Some)
                    .map_err(|e| format!("invalid utf8 setting: {e}"))
            }
            code => Err(format!("settings get failed ({code})")),
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        let raw = self.get_raw(key).ok()??;
        serde_json::from_str::<bool>(&raw).ok()
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        let raw = self.get_raw(key).ok()??;
        serde_json::from_str::<String>(&raw).ok()
    }

    pub fn get_f32(&self, key: &str) -> Option<f32> {
        let raw = self.get_raw(key).ok()??;
        serde_json::from_str::<f64>(&raw)
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v as f32)
    }

    pub fn get_u32(&self, key: &str) -> Option<u32> {
        let raw = self.get_raw(key).ok()??;
        serde_json::from_str::<u32>(&raw).ok()
    }

    pub fn get_string_vec(&self, key: &str) -> Option<Vec<String>> {
        let raw = self.get_raw(key).ok()??;
        serde_json::from_str::<Vec<String>>(&raw).ok()
    }
}

static STATE: (Mutex<(bool, Option<RawHandle>)>, Condvar) = (Mutex::new((false, None)), Condvar::new());

/// Registers the host `SettingsV1` table from `vicki_plugin_init_v1`.
///
/// # Safety
/// `raw` must be the immutable process-lifetime `HostV1` supplied by VIcki.
pub unsafe fn register_from_host(raw: *const HostV1) -> bool {
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    let handle = host.settings().ok().map(|settings| RawHandle {
        host: raw,
        settings,
    });
    let (lock, cvar) = &STATE;
    if let Ok(mut guard) = lock.lock() {
        *guard = (true, handle);
        cvar.notify_all();
    }
    true
}

/// Waits up to `timeout` for `vicki_plugin_init_v1` to complete, then returns
/// the registered `HostSettings` handle if available.
pub fn wait_for_settings(timeout: Duration) -> Option<HostSettings> {
    let (lock, cvar) = &STATE;
    let guard = lock.lock().ok()?;
    if guard.0 {
        return guard.1.map(HostSettings);
    }
    let (guard, _) = cvar.wait_timeout_while(guard, timeout, |st| !st.0).ok()?;
    guard.1.map(HostSettings)
}
