//! Windows smoke test with actual plugin binaries and synthetic VODKA callbacks.
//! See docs/save-validation.md for the prerequisite cargo build.
#![cfg(windows)]
use six_sdk::save_events::Emit;
use six_sdk::state::{InteriorSaveRecord, OwnerId, SidecarSaveFile};
use std::{
    env,
    ffi::c_void,
    fs,
    os::windows::ffi::OsStrExt,
    path::Path,
    process::Command,
    ptr,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use vodka_mod_api::*;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

static LIFE: OnceLock<(EventCallback, usize)> = OnceLock::new();
static EVENTS: OnceLock<GameEventCallback> = OnceLock::new();
const MASK: u32 = LOAD_OBSERVED | SAVE_COMMITTED | SAVE_DELETED;

type Capture = unsafe extern "system" fn(*mut c_void, *const u8, Emit, *mut c_void) -> bool;
static CAPTURE: OnceLock<Capture> = OnceLock::new();
static COMMITTED: OnceLock<Vec<u8>> = OnceLock::new();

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

unsafe extern "system" fn register(
    _: *mut c_void,
    schema: u32,
    cb: Option<Capture>,
    user: *mut c_void,
) -> i32 {
    if schema != 1 || !user.is_null() || !cb.is_some_and(|f| CAPTURE.set(f).is_ok()) {
        return INVALID;
    }
    OK
}

unsafe extern "system" fn read(
    _: *mut c_void,
    scope: u64,
    slot: *const u8,
    generation: u64,
    emit: Option<Emit>,
    ctx: *mut c_void,
) -> i32 {
    let Some(emit) = emit else { return INVALID };
    if scope != 1 || slot.is_null() {
        return INVALID;
    }
    let slot = unsafe { std::slice::from_raw_parts(slot, 8) };
    let bytes = match (slot, generation) {
        (b"SARC0002", 3) => &[][..],
        (b"SARC0003", 5) => COMMITTED.get().map(Vec::as_slice).unwrap_or_default(),
        (b"SARC0004", 8) => return IO_ERROR,
        _ => return INVALID,
    };
    if unsafe { emit(ctx, bytes.as_ptr(), bytes.len()) } {
        OK
    } else {
        INVALID
    }
}

fn capture(slot: &[u8; 8]) -> Option<serde_json::Value> {
    unsafe extern "system" fn receive(ctx: *mut c_void, bytes: *const u8, len: usize) -> bool {
        let payload = unsafe { &mut *ctx.cast::<Option<serde_json::Value>>() };
        *payload = serde_json::from_slice(unsafe { std::slice::from_raw_parts(bytes, len) }).ok();
        payload.is_some()
    }
    let mut value = None;
    let captured = unsafe {
        CAPTURE.get().unwrap()(
            ptr::null_mut(),
            slot.as_ptr(),
            receive,
            (&raw mut value).cast(),
        )
    };
    assert_eq!(captured, value.is_some());
    value
}

unsafe extern "system" fn lifecycle(
    _: *mut c_void,
    mask: u32,
    cb: Option<EventCallback>,
    user: *mut c_void,
    token: *mut u64,
) -> i32 {
    if mask != READY | SHUTDOWN || cb.is_none() || token.is_null() {
        return INVALID;
    }
    if LIFE.set((cb.unwrap(), user as usize)).is_err() {
        return INVALID;
    }
    unsafe { *token = 1 };
    OK
}
unsafe extern "system" fn subscribe(
    _: *mut c_void,
    mask: u32,
    cb: Option<GameEventCallback>,
    user: *mut c_void,
    token: *mut u64,
) -> i32 {
    if mask != MASK || cb.is_none() || !user.is_null() || token.is_null() {
        return INVALID;
    }
    if EVENTS.set(cb.unwrap()).is_err() {
        return INVALID;
    }
    unsafe { *token = 2 };
    OK
}
unsafe extern "system" fn unsubscribe(_: *mut c_void, _: u64) -> i32 {
    OK
}
unsafe extern "system" fn log(_: *mut c_void, _: u32, _: *const u8, _: usize) -> i32 {
    OK
}
unsafe extern "system" fn query(
    _: *mut c_void,
    name: *const u8,
    len: usize,
    _: u32,
    _: u32,
    out: *mut *const c_void,
) -> i32 {
    static L: LifecycleV1 = LifecycleV1 {
        size: size_of::<LifecycleV1>() as u32,
        abi_version: ABI_VERSION,
        subscribe: lifecycle,
        unsubscribe,
    };
    static E: GameEventsV1 = GameEventsV1 {
        size: size_of::<GameEventsV1>() as u32,
        abi_version: ABI_VERSION,
        capabilities: MASK,
        reserved: 0,
        subscribe,
        unsubscribe,
    };
    static PRE_DELETE: GameEventsV1 = GameEventsV1 {
        capabilities: LOAD_OBSERVED | SAVE_COMMITTED,
        ..E
    };
    static M: ModSavesV1 = ModSavesV1 {
        size: size_of::<ModSavesV1>() as u32,
        abi_version: ABI_VERSION,
        register,
        read,
    };
    let table = match unsafe { std::slice::from_raw_parts(name, len) } {
        b"lifecycle" => (&raw const L).cast(),
        b"game_events" if env::var("SIX_TEST_NO_EVENTS").as_deref() == Ok("old") => {
            (&raw const PRE_DELETE).cast()
        }
        b"game_events" if env::var_os("SIX_TEST_NO_EVENTS").is_some() => return UNAVAILABLE,
        b"game_events" => (&raw const E).cast(),
        b"mod_saves" if env::var_os("SIX_TEST_NO_EVENTS").is_none() => (&raw const M).cast(),
        _ => return UNAVAILABLE,
    };
    unsafe { *out = table };
    OK
}

fn send(generation: u64, scope: u64, slot_state: u32, slot: [u8; 8]) {
    let event = GameEventV1 {
        size: size_of::<GameEventV1>() as u32,
        kind: match slot_state {
            SLOT_COMMITTED => SAVE_COMMITTED,
            SLOT_DELETED => SAVE_DELETED,
            _ => LOAD_OBSERVED,
        },
        sequence: generation,
        generation,
        scope,
        slot_state,
        reserved: 0,
        slot,
    };
    unsafe { EVENTS.get().unwrap()(ptr::null_mut(), &event) }
}

fn run_child(root: &Path) {
    let managed = env::var("VODKA_MOD_SAVES").as_deref() == Ok("1");
    let mods = root.join(if managed { "validation-mods" } else { "mods" });
    let data = mods.join("six_mods");
    let live = data.join("saves");
    let dir = data.join("save-validation/profile-smoke");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&live).unwrap();
    let catalog = data.join("catalog/properties");
    fs::create_dir_all(&catalog).unwrap();
    fs::write(
        catalog.join("leonida_properties.json"),
        include_bytes!("../../../catalog/properties/leonida_properties.json"),
    )
    .unwrap();
    let sentinel = live.join("SARC0002.six-mods.json");
    fs::write(&sentinel, b"untouched").unwrap();
    let mut a = SidecarSaveFile::new("SARC0002");
    a.wallets.get_mut(&OwnerId::Lucia).unwrap().dirty_cash = 123;
    let seed = serde_json::to_vec(&a).unwrap();
    let path = dir.join("SARC0002.six-mods.json");
    fs::write(&path, &seed).unwrap();
    let record = InteriorSaveRecord {
        discovered: true,
        ..Default::default()
    };
    fs::write(
        dir.join("SARC0002.interiors.json"),
        serde_json::to_vec(&serde_json::json!({"42":record})).unwrap(),
    )
    .unwrap();

    let wait = |needle: &str| {
        let start = Instant::now();
        loop {
            let lines = fs::read_to_string(data.join("logs/six_core.log")).unwrap_or_default();
            if lines.contains(needle) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "waiting for {needle} in {lines}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    let load = |name: &str| {
        let wide: Vec<u16> = mods
            .join(name)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
        assert!(
            !handle.is_null(),
            "loading {name} failed: {}",
            std::io::Error::last_os_error()
        );
        handle
    };
    let module = load("six_core.dll");
    let economy = six_sdk::economy::Economy::resolve().expect("economy facade");
    assert!(economy.snapshot().is_none());
    assert!(economy.item(0).is_none());
    assert!(economy.cash_quote().is_none());
    let payments = six_sdk::payments::resolve().expect("payments export");
    assert_eq!((payments.last_debit)(), six_sdk::payments::Debit::default());
    assert!(economy.last_debit().is_none());
    let loot = six_sdk::loot::resolve().expect("loot ABI present");
    assert_eq!((loot.carried)(), six_sdk::loot::Bag::default());
    assert_eq!((loot.lookup)(0), six_sdk::loot::Item::default());
    assert_eq!((loot.at)(u32::MAX), six_sdk::loot::Item::default());
    let accounts = six_sdk::accounts::resolve().expect("account ABI present");
    assert_eq!((accounts.read)(), six_sdk::accounts::Snapshot::default());
    let caps = six_sdk::capabilities::Capabilities::detect();
    assert!(caps.core && caps.accounts && caps.discovery && caps.inventory);
    assert!(!caps.entities && !caps.physical_loot);
    let validation = cfg!(feature = "validation");
    assert_eq!(caps.cash, validation);
    assert_eq!(caps.buckme_requests, validation);
    assert_eq!(caps.bag_trials, validation);
    let marker = unsafe { GetProcAddress(module, c"six_core_validation_build_v1".as_ptr().cast()) };
    assert_eq!(marker.is_some(), validation);
    if validation {
        let wallet = six_sdk::cash::resolve().expect("validation wallet ABI present");
        assert_eq!((wallet.quote)().token, 0);
        assert_eq!((wallet.request)(1, 5), 0);
        assert_eq!((wallet.poll)(1).status, six_sdk::cash::UNKNOWN);
    }
    let host = Box::leak(Box::new(HostV1 {
        size: size_of::<HostV1>() as u32,
        abi_version: ABI_VERSION,
        context: ptr::null_mut(),
        log_utf8: log,
        query,
    }));
    let symbol =
        unsafe { GetProcAddress(module, c"vodka_plugin_init_v1".as_ptr().cast()) }.unwrap();
    let init: unsafe extern "system" fn(*const HostV1) -> bool =
        unsafe { std::mem::transmute(symbol) };
    assert!(unsafe { init(host) });
    let get_api: unsafe extern "system" fn() -> *const six_sdk::abi::SixCoreApiV1 = unsafe {
        std::mem::transmute(GetProcAddress(module, c"six_core_api_v1".as_ptr().cast()).unwrap())
    };
    let api = unsafe { &*get_api() };
    if env::var_os("SIX_CORE_SAVE_PROFILE").is_none()
        || env::var_os("VODKA_EXPERIMENTAL_SAVE_EVENTS").is_none()
    {
        assert!(LIFE.get().is_none());
        unsafe { (api.persist_sidecar_now)() };
        assert!(live.join("SARC0000.six-mods.json").exists());
        return;
    }
    load("six_interiors.asi");
    load("six_properties.asi");
    wait("registered plugin: six_interiors");
    wait("registered plugin: six_properties");
    let &(cb, user) = LIFE.get().unwrap();
    unsafe { cb(user as *mut _, READY) };
    if env::var_os("SIX_TEST_NO_EVENTS").is_some() {
        assert!(EVENTS.get().is_none());
        unsafe { (api.persist_sidecar_now)() };
        assert_eq!(fs::read_dir(live).unwrap().count(), 1);
        unsafe { cb(user as *mut _, SHUTDOWN) };
        return;
    }
    if managed {
        assert!(capture(b"SARC0000").is_none());
    }
    send(1, 0, SLOT_UNKNOWN, [0; 8]);
    send(1, 1, SLOT_COMMITTED, *b"SARC0000");
    send(2, 0, SLOT_UNKNOWN, [0; 8]);
    send(3, 1, SLOT_INFERRED, *b"SARC0002");
    wait("loaded SARC0002 generation=3");
    assert!(!dir.join("SARC0000.validation.json").exists());
    assert!(!dir.join("SARC0002.validation.json").exists());
    if managed {
        assert!(!unsafe { (api.credit_wallet)(OwnerId::Jason as u8, 0, 500) });
        assert!(!unsafe { (api.spend_wallet)(OwnerId::Jason as u8, 1, 1) });
        assert!(capture(b"SARC000x").is_none());
        unsafe {
            (api.set_relationship_mode)(1);
            (api.set_story_gate_override)(1);
            (api.persist_sidecar_now)();
        }
        let mut payload = capture(b"SARC0003").unwrap();
        assert_eq!(payload["core"]["slot_name"], "SARC0003");
        assert!(payload["core"].get("wallets").is_none());
        assert_eq!(payload["plugins"]["six_interiors"], serde_json::json!({}));
        assert!(payload["plugins"]["six_properties"]["market"].is_object());
        // Simulate a plugin being disabled, and state injected by an older wallet.
        payload["plugins"]["disabled"] = serde_json::json!({"answer":42});
        payload["core"]["wallets"] = serde_json::to_value(&a.wallets).unwrap();
        payload["plugins"]["six_interiors"]["42"] = serde_json::to_value(&record).unwrap();
        COMMITTED
            .set(serde_json::to_vec(&payload).unwrap())
            .unwrap();
        unsafe {
            (api.set_relationship_mode)(0);
            (api.set_story_gate_override)(0);
        }
        send(3, 1, SLOT_COMMITTED, *b"SARC0003");
        send(4, 0, SLOT_UNKNOWN, [0; 8]);
        send(5, 1, SLOT_INFERRED, *b"SARC0003");
        wait("loaded SARC0003 generation=5");
        assert_eq!(unsafe { (api.get_relationship_mode)() }, 1);
        assert_eq!(unsafe { (api.get_story_gate_override)() }, 1);
        let mut cash = 99;
        assert!(!unsafe { (api.get_wallet)(OwnerId::Lucia as u8, &mut cash, ptr::null_mut()) });
        assert_eq!(cash, 0);
        send(6, 0, SLOT_UNKNOWN, [0; 8]);
        send(6, 1, SLOT_DELETED, *b"SARC0003");
        let next = capture(b"SARC0015").unwrap();
        assert_eq!(next["core"]["slot_name"], "SARC0015");
        assert_eq!(next["core"]["story_gate_override"], "post_story_endgame");
        assert!(next["core"].get("wallets").is_none());
        assert_eq!(next["plugins"]["six_interiors"]["42"]["discovered"], true);
        assert_eq!(next["plugins"]["disabled"]["answer"], 42);
        send(6, 1, SLOT_COMMITTED, *b"SARC0015");
        wait("committed SARC0015 generation=6 detached=true");
        send(7, 0, SLOT_UNKNOWN, [0; 8]);
        send(8, 1, SLOT_INFERRED, *b"SARC0004");
        wait("save validation paused at Load");
        assert!(capture(b"SARC0004").is_none());
        unsafe { cb(user as *mut _, SHUTDOWN) };
        assert_eq!(fs::read(path).unwrap(), seed);
        assert_eq!(fs::read(sentinel).unwrap(), b"untouched");
        assert_eq!(fs::read_dir(live).unwrap().count(), 1);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
        return;
    }
    assert!(unsafe { (api.credit_wallet)(OwnerId::Lucia as u8, 7, 0) });
    assert!(unsafe { (api.credit_wallet)(OwnerId::Jason as u8, 50_000, 250_000) });
    assert!(unsafe { (api.spend_wallet)(OwnerId::Jason as u8, 1, 85_000) });
    unsafe { (api.persist_sidecar_now)() };
    send(3, 1, SLOT_COMMITTED, *b"SARC0003");
    send(3, 1, SLOT_COMMITTED, *b"SARC0003");
    send(4, 0, SLOT_UNKNOWN, [0; 8]);
    send(4, 1, SLOT_COMMITTED, *b"SARC0004");
    send(5, 1, SLOT_INFERRED, *b"SARC0003");
    wait("loaded SARC0003 generation=5");
    send(5, 1, SLOT_COMMITTED, *b"SARC0005");
    wait("committed SARC0005 generation=5");
    for name in ["SARC0003", "SARC0005"] {
        let bundle: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(format!("{name}.validation.json"))).unwrap())
                .unwrap();
        assert_eq!(bundle["core"]["slot_name"], name);
        assert_eq!(bundle["core"]["wallets"]["lucia"]["dirty_cash"], 130);
        assert_eq!(bundle["core"]["wallets"]["lucia"]["clean_buckme"], 0);
        assert_eq!(bundle["core"]["wallets"]["jason"]["clean_buckme"], 165_000);
        assert_eq!(bundle["plugins"]["six_interiors"]["42"]["discovered"], true);
        assert!(bundle["plugins"]["six_properties"]["market"].is_object());
    }
    // Give the destination a distinct property flag, then reload that slot.
    let saved = dir.join("SARC0005.validation.json");
    let mut b: serde_json::Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    b["plugins"]["six_properties"]["market"]["flags"]["raided_compounds"] = serde_json::json!([42]);
    for (id, buyer) in [(1002, "jason"), (1003, "lucia")] {
        b["plugins"]["six_properties"]["market"]["owned"][id.to_string()] = serde_json::json!({
            "property_id": id, "original_buyer": buyer, "guest_keys_mask": 0,
            "renovation_tier": 0, "entity_set_override": null, "upgrades": [],
            "site_dirty_cash": 0, "hidden_safe_cash": 0, "stock_units": 0,
            "contraband_units": 0, "heat_level": 0
        });
    }
    fs::write(&saved, serde_json::to_vec(&b).unwrap()).unwrap();
    send(6, 0, SLOT_UNKNOWN, [0; 8]);
    send(7, 1, SLOT_INFERRED, *b"SARC0005");
    send(7, 1, SLOT_COMMITTED, *b"SARC0005");
    wait("committed SARC0005 generation=7");
    let restored: serde_json::Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(
        restored["plugins"]["six_properties"]["market"]["flags"]["raided_compounds"],
        serde_json::json!([42])
    );
    assert_eq!(restored["core"]["claims"]["454"]["original_buyer"], "jason");
    assert_eq!(
        restored["core"]["claims"]["1764"]["original_buyer"],
        "lucia"
    );
    // Deleting an inactive slot keeps the source. Reusing its number
    // must not resurrect the destination's old components or seed data.
    send(7, 1, SLOT_DELETED, *b"SARC0003");
    send(7, 1, SLOT_COMMITTED, *b"SARC0003");
    wait("committed SARC0003 generation=7");
    let prior = dir.join("orphaned/SARC0003-1/SARC0003.validation.json");
    assert!(prior.is_file());
    let reused: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("SARC0003.validation.json")).unwrap()).unwrap();
    assert_eq!(
        reused["plugins"]["six_properties"]["market"]["flags"]["raided_compounds"],
        serde_json::json!([42])
    );

    // Deleting the loaded save leaves the world running. Change the live
    // wallet afterwards so a restore from the archive cannot pass this test.
    fs::write(dir.join("SARC0005.six-mods.json"), b"stale seed").unwrap();
    send(8, 0, SLOT_UNKNOWN, [0; 8]);
    send(8, 1, SLOT_DELETED, *b"SARC0005");
    wait("deleted SARC0005 generation=8 archived=true detached=true");
    assert!(!saved.exists());
    assert!(unsafe { (api.credit_wallet)(OwnerId::Jason as u8, 23, 0) });
    send(8, 1, SLOT_COMMITTED, *b"SARC0006");
    wait("committed SARC0006 generation=8 detached=true");
    assert!(unsafe { (api.credit_wallet)(OwnerId::Lucia as u8, 11, 0) });
    send(8, 1, SLOT_COMMITTED, *b"SARC0015");
    wait("committed SARC0015 generation=8 detached=true");
    for (name, lucia_cash) in [("SARC0006", 130), ("SARC0015", 141)] {
        let data = fs::read(dir.join(format!("{name}.validation.json"))).unwrap();
        let carried: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(carried["core"]["slot_name"], name);
        assert_eq!(carried["core"]["wallets"]["jason"]["dirty_cash"], 50_023);
        assert_eq!(
            carried["core"]["wallets"]["lucia"]["dirty_cash"],
            lucia_cash
        );
        assert_eq!(carried["core"]["claims"], restored["core"]["claims"]);
        assert_eq!(carried["plugins"], restored["plugins"]);
    }
    assert!(!saved.exists());
    // A later load of the deleted name must still start clean.
    send(9, 1, SLOT_INFERRED, *b"SARC0005");
    send(9, 1, SLOT_COMMITTED, *b"SARC0005");
    wait("committed SARC0005 generation=9");
    let clean: serde_json::Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    assert_eq!(clean["core"]["wallets"]["lucia"]["dirty_cash"], 0);
    assert_eq!(clean["core"]["wallets"]["jason"]["clean_buckme"], 0);
    assert_eq!(clean["core"]["claims"], serde_json::json!({}));
    assert_eq!(
        clean["plugins"]["six_properties"]["market"]["owned"],
        serde_json::json!({})
    );
    assert_eq!(clean["plugins"]["six_interiors"], serde_json::json!({}));
    assert_eq!(
        clean["plugins"]["six_properties"]["market"]["flags"]["raided_compounds"],
        serde_json::json!([])
    );
    let archived = dir.join("orphaned/SARC0005-1");
    assert_eq!(
        fs::read(archived.join("SARC0005.six-mods.json")).unwrap(),
        b"stale seed"
    );
    let old: serde_json::Value =
        serde_json::from_slice(&fs::read(archived.join("SARC0005.validation.json")).unwrap())
            .unwrap();
    assert_eq!(old, restored);
    send(9, 2, SLOT_DELETED, *b"SARC0005");
    wait("save validation paused");
    assert!(saved.is_file());
    unsafe { cb(user as *mut _, SHUTDOWN) };
    for name in ["SARC0002", "SARC0004"] {
        assert!(!dir.join(format!("{name}.validation.json")).exists());
    }
    assert_eq!(fs::read(path).unwrap(), seed);
    assert_eq!(fs::read(sentinel).unwrap(), b"untouched");
    assert_eq!(fs::read_dir(live).unwrap().count(), 1);
}

#[test]
#[ignore = "build six-core, six-interiors and six-properties DLLs first"]
fn native_handoff() {
    let exe = env::current_exe().unwrap();
    if exe.file_name().unwrap() == "six-save-child.exe" {
        run_child(exe.parent().unwrap());
        return;
    }
    let bin = exe.parent().unwrap().parent().unwrap();
    let root = bin.join(format!("save-smoke-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mods = root.join("mods");
    fs::create_dir(&mods).unwrap();
    let extra = root.join("validation-mods");
    fs::create_dir(&extra).unwrap();
    for (name, ext) in [
        ("six_core", "dll"),
        ("six_interiors", "asi"),
        ("six_properties", "asi"),
    ] {
        for folder in [&mods, &extra] {
            fs::copy(
                bin.join(format!("{name}.dll")),
                folder.join(format!("{name}.{ext}")),
            )
            .unwrap();
        }
    }
    let child = root.join("six-save-child.exe");
    fs::copy(exe, &child).unwrap();
    for (managed, omit, unavailable) in [
        (false, Some("SIX_CORE_SAVE_PROFILE"), None),
        (false, Some("VODKA_EXPERIMENTAL_SAVE_EVENTS"), None),
        (false, None, Some("missing")),
        (false, None, Some("old")),
        (true, None, Some("missing")),
        (true, None, None),
        (false, None, None),
    ] {
        let mut cmd = Command::new(&child);
        cmd.current_dir(&root)
            .env("SIX_CORE_NO_HOOKS", "1")
            .env("SIX_CORE_NO_OVERLAY", "1")
            .env("VODKA_EXPERIMENTAL_SAVE_EVENTS", "1")
            .env("SIX_CORE_SAVE_PROFILE", "smoke");
        cmd.env_remove("SIX_TEST_NO_EVENTS");
        cmd.env_remove("VODKA_MOD_SAVES")
            .env_remove("LARP_MODS_DIR");
        if managed {
            cmd.env("VODKA_MOD_SAVES", "1").env("LARP_MODS_DIR", &extra);
        }
        if let Some(mode) = unavailable {
            cmd.env("SIX_TEST_NO_EVENTS", mode);
        }
        if let Some(var) = omit {
            cmd.env_remove(var);
        }
        let status = cmd
            .args(["--ignored", "--nocapture", "--exact", "native_handoff"])
            .status()
            .unwrap();
        assert!(status.success(), "inspect {}", root.display());
        if omit.is_some() || unavailable.is_some() {
            let folder = if managed { &extra } else { &mods };
            fs::remove_dir_all(folder.join("six_mods")).unwrap();
        }
    }
    fs::remove_dir_all(root).unwrap();
}
