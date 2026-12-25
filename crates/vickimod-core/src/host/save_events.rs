//! VIcki owns synchronized storage. The older validation mode writes only
//! into an explicit test profile. Neither mode reads live sidecars.
mod synchronized;
use super::{PluginVTableV1, SidecarSaveFile, with_host};
use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::{CString, c_void};
use std::path::{Path, PathBuf};
use std::sync::{
    LazyLock, OnceLock,
    atomic::{AtomicBool, AtomicU64, Ordering::*},
    mpsc::{SyncSender, sync_channel},
};
use vicki_mod_api::{
    GameEventV1, Host, HostV1, LOAD_OBSERVED, LOG_WARN, OK, READY, SAVE_COMMITTED, SAVE_DELETED,
    SHUTDOWN, SLOT_COMMITTED, SLOT_DELETED, SLOT_INFERRED, SLOT_UNKNOWN,
};
use vickimod_sdk::save_events::{Restore, Snapshot, profile};
pub(super) use vickimod_sdk::save_events::{requested, synchronized};

const MASK: u32 = LOAD_OBSERVED | SAVE_COMMITTED | SAVE_DELETED;
static QUEUE: OnceLock<SyncSender<Job>> = OnceLock::new();
static FAILED: AtomicBool = AtomicBool::new(false);
static WAITING_FOR_LOAD: AtomicBool = AtomicBool::new(false);
static CLOSING: AtomicBool = AtomicBool::new(false);
static ISSUED: AtomicU64 = AtomicU64::new(1);
static APPLIED: AtomicU64 = AtomicU64::new(0);
static HANDOFF: LazyLock<Mutex<Session>> = LazyLock::new(Default::default);

pub(super) fn tick_permit() -> Option<MutexGuard<'static, Session>> {
    let guard = HANDOFF.try_lock()?;
    current().then_some(guard)
}

pub(super) fn revision() -> u64 {
    APPLIED.load(Acquire)
}

pub(super) fn current() -> bool {
    !FAILED.load(Acquire)
        && !CLOSING.load(Acquire)
        && !WAITING_FOR_LOAD.load(Acquire)
        && ISSUED.load(Acquire) == APPLIED.load(Acquire)
}

pub(super) fn loading() {
    // Close admission immediately, even before VIcki resumes updates.
    if requested() {
        WAITING_FOR_LOAD.store(true, Release);
    }
}

#[derive(Clone)]
pub(super) struct Participant {
    name: String,
    restore: Restore,
    snapshot: Snapshot,
}

/// # Safety
/// The plugin supplies a valid v7 table and resident callbacks which
/// synchronously copy data. The host never holds its state lock across them.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vickimod_core_save_plugin_v1(
    table: *const PluginVTableV1,
    restore: Restore,
    snapshot: Snapshot,
) -> bool {
    if !requested() || table.is_null() {
        return false;
    }
    let mut vt = unsafe { *table };
    vt.on_save_slot_changed = None;
    let registered = with_host(|h| {
        if h.validation_started || !h.register_plugin(vt) {
            return false;
        }
        let name = h.plugins.last().unwrap().name.clone();
        h.participants.push(Participant {
            name,
            restore,
            snapshot,
        });
        true
    });
    if !registered {
        reject_registration();
    }
    registered
}

pub(super) fn reject_registration() {
    FAILED.store(true, Release);
    with_host(|h| {
        h.log(
            0,
            "save validation paused: incompatible or late plugin registration",
        )
    });
}

/// # Safety
/// The Windows loader supplies its immutable process-lifetime host table.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_plugin_init_v1(raw: *const HostV1) -> bool {
    if let Ok(host) = unsafe { Host::from_raw(raw) } {
        crate::options::init_from_host(&host);
    }
    if !requested() {
        return true;
    }
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    let mut token = 0;
    let subscribed = host.lifecycle().is_ok_and(|service| unsafe {
        (service.subscribe)(
            host.context(),
            READY | SHUTDOWN,
            Some(lifecycle),
            raw.cast_mut().cast(),
            &mut token,
        ) == OK
            && token != 0
    });
    if !subscribed {
        FAILED.store(true, Release);
        host.log(
            LOG_WARN,
            "VIckiMOD save validation paused: lifecycle unavailable",
        );
    }
    true
}

unsafe extern "system" fn lifecycle(raw: *mut c_void, kind: u32) {
    if kind == SHUTDOWN {
        CLOSING.store(true, Release);
        if let Some(queue) = QUEUE.get() {
            let _ = queue.try_send(Job::Stop);
        }
        return;
    }
    if CLOSING.load(Acquire) || kind != READY || QUEUE.get().is_some() {
        return;
    }
    let Ok(host) = (unsafe { Host::from_raw(raw.cast()) }) else {
        return;
    };
    crate::game_thread::indicators::connect(unsafe { &*raw.cast::<HostV1>() });
    if let Err(reason) = start(&host, unsafe { &*raw.cast::<HostV1>() }) {
        FAILED.store(true, Release);
        host.log(LOG_WARN, reason);
    }
}

fn profile_dir(root: &Path, name: &str) -> Result<PathBuf, &'static str> {
    if name.is_empty()
        || name.len() > 48
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("VIckiMOD save validation paused: invalid profile name");
    }
    Ok(root.join("save-validation").join(format!("profile-{name}")))
}

enum Backend {
    Validation(PathBuf),
    Managed(synchronized::Service),
}

fn start(host: &Host<'_>, raw: &'static HostV1) -> Result<(), &'static str> {
    let backend = if synchronized() {
        Backend::Managed(synchronized::Service::register(raw)?)
    } else {
        let root = with_host(|h| h.mods_root.join("vickimod"));
        Backend::Validation(profile_dir(&root, profile().unwrap_or_default())?)
    };
    let service = host
        .game_events()
        .map_err(|_| "VIckiMOD save validation paused: no game events")?;
    if service.capabilities & MASK != MASK {
        return Err("VIckiMOD save validation paused: missing event capabilities");
    }
    let (tx, rx) = sync_channel(64);
    QUEUE
        .set(tx)
        .map_err(|_| "Duplicate VIckiMOD save validation registration")?;
    let mut token = 0;
    if unsafe {
        (service.subscribe)(
            host.context(),
            MASK,
            Some(observe),
            std::ptr::null_mut(),
            &mut token,
        )
    } != OK
        || token == 0
    {
        return Err("VIckiMOD save validation paused: subscription failed");
    }
    std::thread::Builder::new()
        .name("vickimod-save-validation".into())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                let Job::Observe(ticket, event) = job else {
                    if matches!(job, Job::Invalid) {
                        with_host(|h| h.log(0, "save validation paused: lost history or invalid event"));
                    }
                    break;
                };
                let mut session = HANDOFF.lock();
                if CLOSING.load(Acquire) {
                    break;
                }
                if FAILED.load(Acquire) || process(&mut session, &backend, event).is_err() {
                    FAILED.store(true, Release);
                    with_host(|h| h.log(0, &format!(
                        "save validation paused at {:?} generation={} update={} (check event continuity, profile and snapshots)",
                        event.kind, event.generation, event.sequence
                    )));
                    break;
                }
                session.publish_ticks(ticket);
            }
        })
        .map_err(|_| "VIckiMOD save validation paused: worker unavailable")?;
    Ok(())
}

enum Job {
    Observe(u64, Event),
    Stop,
    Invalid,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    sequence: u64,
    generation: u64,
    scope: u64,
    name: [u8; 8],
    kind: Kind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Unknown,
    Loading,
    Load,
    Save,
    Delete,
}

impl Event {
    fn parse(e: &GameEventV1) -> Option<Self> {
        if e.sequence == 0 || e.generation == 0 || e.reserved != 0 {
            return None;
        }
        let kind = match (e.kind, e.slot_state) {
            (LOAD_OBSERVED, SLOT_UNKNOWN) if e.scope == 0 && e.slot == [0; 8] => Kind::Unknown,
            (LOAD_OBSERVED, SLOT_INFERRED) => Kind::Load,
            (SAVE_COMMITTED, SLOT_COMMITTED) => Kind::Save,
            // SAVE_DELETED with SLOT_UNKNOWN signals lost history. Treat it
            // as a fatal gap, never as permission to archive anything.
            (SAVE_DELETED, SLOT_DELETED) => Kind::Delete,
            _ => return None,
        };
        if kind != Kind::Unknown
            && (e.scope == 0
                || !e.slot.starts_with(b"SARC")
                || !e.slot[4..].iter().all(u8::is_ascii_digit))
        {
            return None;
        }
        Some(Self {
            sequence: e.sequence,
            generation: e.generation,
            scope: e.scope,
            name: e.slot,
            kind,
        })
    }
}

// No host locks, plugin callbacks, allocation or disk I/O on VIcki's update thread.
unsafe extern "system" fn observe(_: *mut c_void, raw: *const GameEventV1) {
    if FAILED.load(Acquire) || CLOSING.load(Acquire) {
        return;
    }
    let ticket = ISSUED.fetch_add(1, AcqRel) + 1;
    let mut event = unsafe { GameEventV1::from_raw(raw) }
        .ok()
        .and_then(Event::parse);
    if let Some(e) = &mut event
        && matches!(e.kind, Kind::Load | Kind::Unknown)
    {
        // A real clock load takes precedence over a coincident storage deletion.
        let loading = WAITING_FOR_LOAD.swap(false, AcqRel);
        if loading && e.kind == Kind::Unknown {
            e.kind = Kind::Loading;
        }
    }
    if let (Some(event), Some(queue)) = (event, QUEUE.get())
        && queue.try_send(Job::Observe(ticket, event)).is_ok()
    {
        return;
    }
    FAILED.store(true, Release);
    if let Some(queue) = QUEUE.get() {
        let _ = queue.try_send(Job::Invalid);
    }
}

// The slot that supplied the live state can disappear while the world keeps
// running. Keep its name only for checking the in-memory sidecar's provenance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum World {
    #[default]
    Unknown,
    Loaded([u8; 8]),
    PendingDeletion([u8; 8]),
    Detached([u8; 8]),
}

impl World {
    fn source(self) -> Option<[u8; 8]> {
        match self {
            Self::Loaded(name) | Self::Detached(name) => Some(name),
            Self::Unknown | Self::PendingDeletion(_) => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Session {
    sequence: u64,
    generation: u64,
    scope: Option<u64>,
    world: World,
    // Preserve components from the loaded world for plugins disabled this session.
    inactive: BTreeMap<String, Value>,
}

impl Session {
    fn snapshot(&self, name: &str, plugins: BTreeMap<String, Value>) -> Result<Bundle, ()> {
        let (mut core, participants) = with_host(|h| (h.sidecar.clone(), h.participants.clone()));
        if core.slot_name.as_bytes() != self.world.source().ok_or(())? {
            return Err(());
        }
        name.clone_into(&mut core.slot_name);
        let mut bundle = Bundle { core, plugins };
        bundle.capture(&participants)?;
        Ok(bundle)
    }

    // Publish only after process() completes (including any archive or snapshot).
    // Newer queued tickets keep the tick gate closed until they too are handled.
    fn publish_ticks(&self, ticket: u64) {
        if self.world.source().is_some() {
            APPLIED.store(ticket, Release);
        }
    }

    fn accept(&mut self, event: Event) -> Result<bool, ()> {
        if event.sequence < self.sequence
            || self
                .scope
                .is_some_and(|s| event.scope != 0 && s != event.scope)
        {
            return Err(());
        }
        // VIcki emits the invalidation and deletion together, in that order,
        // in the same update. Nothing else can revive an invalidated world.
        if let World::PendingDeletion(name) = self.world {
            self.world = if event.kind == Kind::Delete
                && event.name == name
                && event.sequence == self.sequence
                && event.generation == self.generation
            {
                World::Detached(name)
            } else {
                World::Unknown
            };
        }
        self.sequence = event.sequence;
        if event.scope != 0 {
            self.scope = Some(event.scope);
        }
        if event.kind == Kind::Delete {
            return (self.generation == event.generation
                && self.world != World::Loaded(event.name))
            .then_some(true)
            .ok_or(());
        }
        if event.kind == Kind::Save {
            if self.generation != 0 && event.generation != self.generation {
                return Err(());
            }
            return Ok(self.world.source().is_some());
        }
        if self.generation != 0 && self.generation.checked_add(1) != Some(event.generation) {
            return Err(());
        }
        self.generation = event.generation;
        self.world = match (event.kind, self.world) {
            (Kind::Load, World::Loaded(_)) => return Err(()),
            (Kind::Load, _) => World::Loaded(event.name),
            (Kind::Unknown, World::Loaded(name)) => World::PendingDeletion(name),
            _ => World::Unknown,
        };
        Ok(true)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    core: SidecarSaveFile,
    plugins: BTreeMap<String, Value>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, ()> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

// A partially moved bundle must never fall back to a seed on restart.
// Only this validation profile's fixed filenames can enter the archive.
fn pending(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.deleting"))
}

fn plain_dir(meta: &std::fs::Metadata) -> bool {
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions can redirect seed moves into the normal saves directory.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}

fn ensure_available(dir: &Path, name: &str) -> Result<(), ()> {
    for path in dir.ancestors().take(2) {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if plain_dir(&meta) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(()),
        }
    }
    match std::fs::symlink_metadata(pending(dir, name)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(()),
    }
}

fn archive(dir: &Path, name: &str) -> Result<Option<PathBuf>, ()> {
    use std::fs;
    ensure_available(dir, name)?;
    let mut files = Vec::new();
    for suffix in [
        "validation.json",
        "vickimod.json",
        "interiors.json",
        "properties.json",
    ] {
        let file = format!("{name}.{suffix}");
        match fs::symlink_metadata(dir.join(&file)) {
            Ok(meta) if meta.is_file() => files.push(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(()),
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let staging = pending(dir, name);
    fs::create_dir(&staging).map_err(|_| ())?;
    let archives = dir.join("orphaned");
    match fs::create_dir(&archives) {
        Ok(()) => {}
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(&archives).is_ok_and(|m| plain_dir(&m)) => {}
        _ => return Err(()),
    }
    for file in files {
        fs::rename(dir.join(&file), staging.join(file)).map_err(|_| ())?;
    }
    // Never overwrite an earlier incarnation, including after a restart.
    for n in 1..=u32::MAX {
        let dest = archives.join(format!("{name}-{n}"));
        match fs::symlink_metadata(&dest) {
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(()),
        }
        fs::rename(&staging, &dest).map_err(|_| ())?;
        return Ok(Some(dest));
    }
    Err(())
}

impl Bundle {
    fn read(dir: &Path, name: &str) -> Result<Self, ()> {
        ensure_available(dir, name)?;
        let loaded = read_json::<Self>(&dir.join(format!("{name}.validation.json")))?;
        let bundle = if let Some(bundle) = loaded {
            bundle
        } else {
            // Optional copies of old files seed a disposable test profile.
            let core = read_json(&dir.join(format!("{name}.vickimod.json")))?
                .unwrap_or_else(|| SidecarSaveFile::new(name));
            let mut plugins = BTreeMap::new();
            for key in ["interiors", "properties"] {
                if let Some(value) = read_json(&dir.join(format!("{name}.{key}.json")))? {
                    plugins.insert(format!("vickimod_{key}"), value);
                }
            }
            Self { core, plugins }
        };
        if bundle.core.slot_name != name || bundle.core.schema_version != 1 {
            return Err(());
        }
        Ok(bundle)
    }

    fn write(&self, dir: &Path) -> Result<(), ()> {
        ensure_available(dir, &self.core.slot_name)?;
        vickimod_sdk::state::write_json_atomic(
            &dir.join(format!("{}.validation.json", self.core.slot_name)),
            self,
        )
        .map_err(|_| ())
    }

    fn capture(&mut self, participants: &[Participant]) -> Result<(), ()> {
        #[derive(Default)]
        struct Payload {
            called: bool,
            value: Option<Value>,
        }
        unsafe extern "system" fn receive(ctx: *mut c_void, data: *const u8, len: usize) -> bool {
            let result = unsafe { &mut *ctx.cast::<Payload>() };
            // A participant cannot turn an invalid emission into success by
            // retrying, or by ignoring the sink's return value.
            if std::mem::replace(&mut result.called, true) || data.is_null() || len == 0 {
                result.value = None;
                return false;
            }
            result.value =
                serde_json::from_slice(unsafe { std::slice::from_raw_parts(data, len) }).ok();
            result.value.is_some()
        }
        for plugin in participants {
            let mut payload = Payload::default();
            if !unsafe { (plugin.snapshot)(receive, (&raw mut payload).cast()) } {
                return Err(());
            }
            self.plugins
                .insert(plugin.name.clone(), payload.value.ok_or(())?);
        }
        Ok(())
    }
}

fn process(session: &mut Session, backend: &Backend, event: Event) -> Result<(), ()> {
    if !session.accept(event)? || matches!(event.kind, Kind::Unknown | Kind::Loading) {
        return Ok(());
    }
    let name = std::str::from_utf8(&event.name).map_err(|_| ())?;
    if event.kind == Kind::Delete {
        let archived = match backend {
            Backend::Validation(dir) => archive(dir, name)?.is_some(),
            Backend::Managed(_) => false,
        };
        with_host(|h| {
            h.log(
                2,
                &format!(
                    "save validation deleted {name} generation={} archived={archived} detached={}",
                    event.generation,
                    matches!(session.world, World::Detached(_))
                ),
            )
        });
        return Ok(());
    }
    if event.kind == Kind::Save {
        // A managed commit is a notification only. VIcki requested the
        // snapshot before committing the game data.
        if let Backend::Validation(dir) = backend {
            let plugins = Bundle::read(dir, name)?.plugins;
            let bundle = session.snapshot(name, plugins)?;
            if FAILED.load(Acquire) || CLOSING.load(Acquire) {
                return Err(());
            }
            bundle.write(dir)?;
        }
        with_host(|h| {
            h.log(
                2,
                &format!(
                    "save validation committed {name} generation={} detached={}",
                    event.generation,
                    matches!(session.world, World::Detached(_))
                ),
            )
        });
    } else {
        let mut bundle = match backend {
            Backend::Validation(dir) => Bundle::read(dir, name)?,
            Backend::Managed(service) => service.read(event, name)?,
        };
        let slot = CString::new(name).map_err(|_| ())?;
        let (plugins, participants) = with_host(|h| {
            h.validation_started = true;
            h.install_sidecar(name, bundle.core);
            (
                h.plugins.iter().map(|p| p.vtable).collect::<Vec<_>>(),
                h.participants.clone(),
            )
        });
        for participant in participants {
            let bytes = bundle
                .plugins
                .remove(&participant.name)
                .as_ref()
                .map(serde_json::to_vec)
                .transpose()
                .map_err(|_| ())?
                .unwrap_or_default();
            if !unsafe { (participant.restore)(slot.as_ptr(), bytes.as_ptr(), bytes.len()) } {
                return Err(());
            }
        }
        session.inactive = bundle.plugins;
        for vt in plugins {
            if let Some(cb) = vt.on_save_slot_changed {
                unsafe { cb(vt.user_data, slot.as_ptr()) };
            }
        }
        with_host(|h| {
            h.log(
                2,
                &format!(
                    "save validation loaded {name} generation={}",
                    event.generation
                ),
            )
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOAD: Event = Event {
        sequence: 10,
        generation: 3,
        scope: 11,
        name: *b"SARC0002",
        kind: Kind::Load,
    };
    const SAVE: Event = Event {
        name: *b"SARC0003",
        kind: Kind::Save,
        ..LOAD
    };
    const UNKNOWN: Event = Event {
        scope: 0,
        generation: 4,
        name: [0; 8],
        kind: Kind::Unknown,
        ..LOAD
    };

    #[test]
    fn participant_must_emit_exactly_one_valid_component() {
        use vickimod_sdk::save_events::Emit;
        unsafe extern "system" fn restore(
            _: *const std::ffi::c_char,
            _: *const u8,
            _: usize,
        ) -> bool {
            true
        }
        unsafe extern "system" fn duplicate(emit: Emit, ctx: *mut c_void) -> bool {
            unsafe {
                emit(ctx, b"{}".as_ptr(), 2);
                emit(ctx, b"{}".as_ptr(), 2);
            }
            true
        }
        unsafe extern "system" fn invalid(emit: Emit, ctx: *mut c_void) -> bool {
            unsafe { emit(ctx, b"{".as_ptr(), 1) };
            true
        }
        unsafe extern "system" fn missing(_: Emit, _: *mut c_void) -> bool {
            true
        }
        for snapshot in [duplicate as Snapshot, invalid, missing] {
            let mut bundle = Bundle {
                core: SidecarSaveFile::new("SARC0001"),
                plugins: Default::default(),
            };
            assert!(
                bundle
                    .capture(&[Participant {
                        name: "broken".to_owned(),
                        restore,
                        snapshot
                    }])
                    .is_err()
            );
        }
    }

    #[test]
    fn late_snapshot_and_repeated_writes_do_not_retarget_the_load() {
        let mut session = Session::default();
        assert!(!session.accept(SAVE).unwrap());
        assert!(session.accept(LOAD).unwrap());
        for _ in 0..2 {
            assert!(session.accept(SAVE).unwrap());
            assert_eq!(session.world, World::Loaded(LOAD.name));
        }
        session.accept(UNKNOWN).unwrap();
        assert!(
            !session
                .accept(Event {
                    generation: 4,
                    ..SAVE
                })
                .unwrap()
        );
        assert!(session.world.source().is_none());
        assert!(
            session
                .accept(Event {
                    generation: 5,
                    ..LOAD
                })
                .unwrap()
        );
    }

    #[test]
    fn loaded_deletion_keeps_ticks_manual_save_and_autosave_in_the_same_world() {
        let mut s = Session::default();
        // No validation worker runs in the unit-test process. Exercise the
        // actual gate used by record_frame_and_dispatch_tick on each event.
        let original = APPLIED.load(Acquire);
        let ticket = ISSUED.load(Acquire);
        let loaded = Event {
            name: *b"SARC0004",
            ..LOAD
        };
        s.accept(loaded).unwrap();
        s.accept(UNKNOWN).unwrap();
        s.publish_ticks(ticket);
        assert!(tick_permit().is_none());
        s.accept(Event {
            kind: Kind::Delete,
            generation: 4,
            ..loaded
        })
        .unwrap();
        assert_eq!(s.world, World::Detached(loaded.name));
        s.publish_ticks(ticket - 1);
        assert!(tick_permit().is_none());
        s.publish_ticks(ticket);
        assert!(tick_permit().is_some());
        for (sequence, name) in [(11, *b"SARC0003"), (12, *b"SARC0015")] {
            assert!(
                s.accept(Event {
                    name,
                    generation: 4,
                    sequence,
                    ..SAVE
                })
                .unwrap()
            );
            assert_eq!(s.world.source(), Some(loaded.name));
        }
        APPLIED.store(original, Release);
    }

    #[test]
    fn ambiguous_invalidations_never_resume_ticks_or_snapshot_the_old_world() {
        let deleted = Event {
            kind: Kind::Delete,
            generation: 4,
            ..LOAD
        };
        let commit = Event {
            generation: 4,
            sequence: 12,
            ..SAVE
        };
        for events in [
            vec![
                UNKNOWN,
                Event {
                    sequence: 11,
                    ..deleted
                },
            ],
            vec![
                UNKNOWN,
                Event {
                    name: SAVE.name,
                    ..deleted
                },
                deleted,
            ],
            vec![
                UNKNOWN,
                Event {
                    generation: 4,
                    ..SAVE
                },
                deleted,
            ],
            vec![
                Event {
                    kind: Kind::Loading,
                    ..UNKNOWN
                },
                deleted,
            ],
            vec![UNKNOWN],
        ] {
            let mut s = Session::default();
            s.accept(LOAD).unwrap();
            for event in events {
                s.accept(event).unwrap();
                assert!(s.world.source().is_none());
            }
            assert!(!s.accept(commit).unwrap());
        }
        let mut s = Session::default();
        s.accept(LOAD).unwrap();
        s.accept(UNKNOWN).unwrap();
        s.accept(deleted).unwrap();
        s.accept(Event {
            generation: 5,
            ..UNKNOWN
        })
        .unwrap();
        assert!(s.world.source().is_none());
        assert!(
            !s.accept(Event {
                generation: 5,
                ..commit
            })
            .unwrap()
        );
    }

    #[test]
    fn reject_regressions_resync_gaps_and_cross_profile_writes() {
        for invalid in [
            Event { scope: 12, ..SAVE },
            Event {
                sequence: 9,
                ..SAVE
            },
            Event {
                generation: 2,
                ..SAVE
            },
            Event {
                generation: 5,
                ..UNKNOWN
            },
            Event {
                generation: 4,
                ..LOAD
            },
            LOAD,
        ] {
            let mut session = Session::default();
            session.accept(LOAD).unwrap();
            assert!(session.accept(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn reject_malformed_kinds_and_unsafe_slot_names() {
        let mut e = GameEventV1 {
            size: size_of::<GameEventV1>() as u32,
            kind: SAVE_COMMITTED,
            sequence: 1,
            generation: 1,
            scope: 1,
            slot_state: SLOT_COMMITTED,
            reserved: 0,
            slot: *b"SARC0015",
        };
        assert_eq!(Event::parse(&e).unwrap().kind, Kind::Save);
        e.slot_state = SLOT_INFERRED;
        assert!(Event::parse(&e).is_none());
        e.kind = LOAD_OBSERVED;
        for name in [*b"SARC../1", *b"sarc0001", *b"SARC001x", [0; 8]] {
            e.slot = name;
            assert!(Event::parse(&e).is_none());
        }
        e.slot_state = SLOT_UNKNOWN;
        assert!(Event::parse(&e).is_none());
        e.scope = 0;
        assert_eq!(Event::parse(&e).unwrap().kind, Kind::Unknown);
        e.kind = SAVE_DELETED;
        assert!(Event::parse(&e).is_none());
        e.slot_state = SLOT_DELETED;
        e.scope = 11;
        e.slot = LOAD.name;
        assert_eq!(Event::parse(&e).unwrap().kind, Kind::Delete);
        e.reserved = 1;
        assert!(Event::parse(&e).is_none());
    }

    #[test]
    fn validation_profiles_are_single_components() {
        for name in ["", "..", "a/b", "a.b", "C:", "a b", &"a".repeat(49)] {
            assert!(profile_dir(Path::new("root"), name).is_err());
        }
        assert_eq!(
            profile_dir(Path::new("root"), "test_1-A").unwrap(),
            Path::new("root/save-validation/profile-test_1-A")
        );
    }

    #[test]
    fn deletion_requires_matching_scope_and_invalidation_of_the_active_slot() {
        let mut s = Session::default();
        s.accept(LOAD).unwrap();
        let delete = Event {
            kind: Kind::Delete,
            ..SAVE
        };
        assert!(s.accept(delete).unwrap());
        assert_eq!(s.world, World::Loaded(LOAD.name));
        assert!(s.accept(Event { scope: 2, ..delete }).is_err());
        assert!(
            s.accept(Event {
                generation: 4,
                ..delete
            })
            .is_err()
        );
        assert!(
            s.accept(Event {
                name: LOAD.name,
                ..delete
            })
            .is_err()
        );
        s.accept(UNKNOWN).unwrap();
        assert!(
            s.accept(Event {
                name: LOAD.name,
                generation: 4,
                ..delete
            })
            .unwrap()
        );
        assert!(
            s.accept(Event {
                generation: 4,
                ..SAVE
            })
            .unwrap()
        );
    }

    #[test]
    fn archived_seeds_never_reappear_and_partial_archives_block_reuse() {
        let root = std::env::temp_dir().join(format!("vickimod-archive-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let slot = "SARC0003";
        let b = Bundle::read(&root, slot).unwrap();
        b.write(&root).unwrap();
        for suffix in ["vickimod.json", "interiors.json", "properties.json"] {
            std::fs::write(root.join(format!("{slot}.{suffix}")), b"old").unwrap();
        }
        let first = archive(&root, slot).unwrap().unwrap();
        assert_eq!(std::fs::read_dir(&first).unwrap().count(), 4);
        assert!(archive(&root, slot).unwrap().is_none());
        assert!(Bundle::read(&root, slot).unwrap().plugins.is_empty());
        b.write(&root).unwrap();
        assert_ne!(archive(&root, slot).unwrap().unwrap(), first);
        assert_eq!(std::fs::read_dir(first).unwrap().count(), 4);
        std::fs::create_dir(pending(&root, slot)).unwrap();
        assert!(Bundle::read(&root, slot).is_err());
        assert!(b.write(&root).is_err());
        assert!(archive(&root, slot).is_err());
        assert!(Bundle::read(&root, "SARC0004").is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_or_mismatched_snapshots_do_not_fall_back_to_seed_files() {
        let root = std::env::temp_dir().join(format!("vickimod-bundle-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("SARC0002.validation.json");
        let mut b = Bundle::read(&root, "SARC0002").unwrap();
        b.core
            .save_atomic(&root.join("SARC0002.vickimod.json"))
            .unwrap();
        std::fs::write(&path, b"{").unwrap();
        assert!(Bundle::read(&root, "SARC0002").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
        b.core.slot_name = "SARC0004".into();
        std::fs::write(&path, serde_json::to_vec(&b).unwrap()).unwrap();
        assert!(Bundle::read(&root, "SARC0002").is_err());
        b.core.slot_name = "SARC0002".into();
        b.core.schema_version = 2;
        b.write(&root).unwrap();
        assert!(Bundle::read(&root, "SARC0002").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
