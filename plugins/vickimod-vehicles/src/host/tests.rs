use super::*;
use std::{ptr, slice, sync::Mutex};
use vicki_mod_api::{ABI_VERSION, EventCallback, IO_ERROR, LifecycleV1};

static LOGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CALLBACK: OnceLock<EventCallback> = OnceLock::new();

unsafe extern "system" fn log(_: *mut c_void, _: u32, msg: *const u8, n: usize) -> i32 {
    let line = String::from_utf8_lossy(unsafe { slice::from_raw_parts(msg, n) });
    LOGS.lock().unwrap().push(line.into_owned());
    OK
}

unsafe extern "system" fn get(
    ctx: *mut c_void,
    key: *const u8,
    n: usize,
    out: *mut u8,
    cap: usize,
    required: *mut usize,
) -> i32 {
    let scenario = unsafe { *ctx.cast::<&str>() };
    let key = unsafe { slice::from_raw_parts(key, n) };
    let value: &[u8] = match (scenario, key) {
        ("invalid", b"models") => b"null",
        ("invalid", b"textures") => return IO_ERROR,
        ("mixed", b"game_text") | ("off", _) => b"false",
        ("mixed", b"textures") => b"true",
        _ => return UNAVAILABLE,
    };
    if value.len() > cap {
        return IO_ERROR;
    }
    unsafe {
        ptr::copy_nonoverlapping(value.as_ptr(), out, value.len());
        required.write(value.len());
    }
    OK
}

unsafe extern "system" fn set(
    _: *mut c_void,
    _: *const u8,
    _: usize,
    _: *const u8,
    _: usize,
) -> i32 {
    IO_ERROR
}
unsafe extern "system" fn subscribe(
    ctx: *mut c_void,
    mask: u32,
    callback: Option<EventCallback>,
    user: *mut c_void,
    token: *mut u64,
) -> i32 {
    if user.is_null()
        || unsafe { (*user.cast::<HostV1>()).context } != ctx
        || mask != READY | SHUTDOWN
    {
        return IO_ERROR;
    }
    let Some(callback) = callback else {
        return IO_ERROR;
    };
    if CALLBACK.set(callback).is_err() {
        return IO_ERROR;
    }
    unsafe { token.write(1) };
    OK
}
unsafe extern "system" fn unsubscribe(_: *mut c_void, _: u64) -> i32 {
    UNAVAILABLE
}

unsafe extern "system" fn query(
    ctx: *mut c_void,
    name: *const u8,
    len: usize,
    _: u32,
    _: u32,
    out: *mut *const c_void,
) -> i32 {
    static SETTINGS: SettingsV1 = SettingsV1 {
        size: size_of::<SettingsV1>() as u32,
        abi_version: ABI_VERSION,
        get,
        set,
    };
    static EVENTS: LifecycleV1 = LifecycleV1 {
        size: size_of::<LifecycleV1>() as u32,
        abi_version: ABI_VERSION,
        subscribe,
        unsubscribe,
    };
    let scenario = unsafe { *ctx.cast::<&str>() };
    let table = match unsafe { slice::from_raw_parts(name, len) } {
        b"settings" if scenario != "missing" => ptr::from_ref(&SETTINGS).cast(),
        b"lifecycle" if scenario != "missing" => ptr::from_ref(&EVENTS).cast(),
        _ => return UNAVAILABLE,
    };
    unsafe { out.write(table) };
    OK
}

#[test]
fn host_profiles() {
    // Process-lifetime state must never be reset between loads in a running game.
    const CASE: &str = "VICKIMOD_TEST_VEHICLE_HOST";
    let Ok(profile) = std::env::var(CASE) else {
        for case in ["legacy", "missing", "defaults", "mixed", "invalid", "off"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "host::tests::host_profiles"])
                .env(CASE, case)
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && report.contains("1 passed"),
                "{case}: {report}"
            );
        }
        return;
    };
    let name: &'static str = profile.leak();
    let raw = Box::into_raw(Box::new(HostV1 {
        size: size_of::<HostV1>() as u32,
        abi_version: ABI_VERSION,
        context: Box::into_raw(Box::new(name)).cast(),
        log_utf8: log,
        query,
    }));
    if name != "legacy" {
        assert_eq!(unsafe { vicki_plugin_init_v1(raw) }, name != "off");
    }
    let enabled = match name {
        "mixed" => [true, true, true, false],
        "invalid" => [false, false, false, true],
        "off" => [false; 4],
        _ => [true; 4],
    };
    for (provider, expected) in [
        Provider::Textures,
        Provider::Assets,
        Provider::Loose,
        Provider::Text,
    ]
    .into_iter()
    .zip(enabled)
    {
        let mut called = false;
        assert_eq!(
            provider.offer(|| {
                called = true;
                true
            }),
            expected
        );
        assert_eq!(called, expected);
    }
    assert!(!Provider::Textures.offer(|| false));
    if matches!(name, "legacy" | "missing" | "off") {
        assert!(CALLBACK.get().is_none());
    } else {
        let callback = *CALLBACK.get().unwrap();
        unsafe {
            callback(raw.cast(), READY);
            callback(raw.cast(), SHUTDOWN);
        }
        assert!(!unsafe { vicki_plugin_init_v1(raw) });
        let logs = LOGS.lock().unwrap();
        for stage in ["ready", "shutdown"] {
            let line = logs.iter().find(|line| line.contains(stage)).unwrap();
            assert!(line.contains(&format!(
                "textures={}, assets={}, loose={}, game_text={}",
                enabled[0] as u8, enabled[1] as u8, enabled[2] as u8, enabled[3] as u8
            )));
        }
        if name == "invalid" {
            assert_eq!(
                logs.iter()
                    .filter(|line| line.contains("leaving it off"))
                    .count(),
                2
            );
        }
    }
}
