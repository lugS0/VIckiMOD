//! Temporary native pickup experiment on the owning game script.
//! No nearest-object search, entity deletion or model pin. Only a newly
//! initialized bag may receive contents under the validation fill flag.
//! Handles are private to the script and discarded on world invalidation.
mod binding;
mod catalog;
mod handoff;
mod objects;
mod physical_api;
mod sites;
mod survey;
use crate::{
    economy::accounts,
    host,
    memory::peek_val,
    natives::{Natives, call_native},
    script_context::{self, Context, Owner},
};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    sync::LazyLock,
    time::{Duration, Instant},
};
pub(crate) use survey::set_base;
use vickimod_sdk::{loot_spawn::world::*, math::Vec3};

const CREATE: usize = 0x4C12CA0;
const EXISTS: usize = 0x4C12F20;
const OBJECT: usize = 0x4C12F80;
const REMOVE: usize = 0x4C16310;
const BLOCK: usize = 0x4C17810;
const PED: usize = 0x4504480;
const POSITION: usize = 0x3C09D00;
const HANDLERS: &[(u64, usize)] = &[
    (0xC22A05A7045F73AF, CREATE),
    (0x52BF8B2E503E358A, EXISTS),
    (0x0825515C26104924, OBJECT),
    (0x5132D54DCD772753, REMOVE),
    (0x8F449242470AF9DF, BLOCK),
    (crate::natives::PLAYER_PED_ID, PED),
    (crate::natives::GET_ENTITY_COORDS, POSITION),
];
const QUEUE_LIMIT: Duration = Duration::from_secs(12);
const DISPLAY: Duration = Duration::from_secs(8);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
#[derive(Clone, Copy)]
struct Request {
    item: u32,
    point: Vec3,
    epoch: u64,
    revision: u64,
    at: Instant,
}
#[derive(Clone, Copy)]
struct Live {
    owner: Owner,
    handle: [u64; 2],
    at: Instant,
    seen: bool,
    removal: Option<Instant>,
}
#[derive(Default)]
struct State {
    resolution: Resolution,
    physical: physical::Snapshot,
    handoff: handoff::Handoff,
    ensured: bool,
    probed: bool,
    initialized_inventory: Option<u32>,
    cleanup_inventory: Option<u32>,
    fill: crate::economy::native::preflight::Fill,
    observed: Option<(Instant, catalog::Recipe)>,
    recipe: Option<catalog::Recipe>,
    stage: u32,
    serial: usize,
    request: Option<Request>,
    live: Option<Live>,
    next: Option<Instant>,
    logs: VecDeque<String>,
}
impl State {
    fn change(&mut self, stage: u32, note: &str) {
        // Removal is still pending. An offered bag can only be declined
        // safely once cleanup succeeds or the game explicitly refuses it.
        if !matches!(stage, VISIBLE | PLACED | WAITING | REMOVING) {
            self.handoff.close(stage == UNCERTAIN);
        }
        self.resolution.status = stage;
        if self.logs.len() >= 12 {
            self.logs.pop_front();
        }
        self.logs.push_back(format!(
            "native_world_preview seq={} item={:08X} state={} {} {note}",
            self.serial,
            self.request.map_or(0, |q| q.item),
            stage,
            text(stage)
        ));
        self.stage = stage;
        if !matches!(stage, WAITING | VISIBLE | PLACED | REMOVING) {
            self.observed = None;
            self.recipe = None;
            self.request = None;
            self.live = None;
            self.next = None;
        }
    }
    fn begin(&mut self, item: u32, point: Vec3, now: Instant) -> bool {
        if self.request.is_some()
            || matches!(self.stage, OFF | UNCERTAIN)
            || !catalog::allowed(item)
            || !valid(point)
        {
            return false;
        }
        self.serial = self.serial.wrapping_add(1).max(1);
        self.physical = physical::Snapshot::default();
        self.ensured = false;
        self.probed = false;
        self.initialized_inventory = None;
        self.cleanup_inventory = None;
        self.fill = Default::default();
        self.resolution = Resolution {
            serial: self.serial as u64,
            item,
            model_previews: self.resolution.model_previews,
            ..Default::default()
        };
        self.request = Some(Request {
            item,
            point,
            epoch: accounts::epoch(),
            revision: host::economy_revision(),
            at: now,
        });
        self.change(WAITING, "");
        true
    }
    fn cancel(&mut self) {
        if self.handoff.released() {
            return;
        }
        if self.request.is_some() {
            self.change(
                if self.live.is_some() {
                    REMOVING
                } else {
                    CANCELLED
                },
                "manual",
            );
        }
    }
    fn expire(&mut self, now: Instant, epoch: u64, revision: u64) {
        let Some(q) = self.request else { return };
        if self.handoff.released() {
            if epoch != q.epoch || revision != q.revision || self.handoff.expired(now) {
                self.change(
                    UNCERTAIN,
                    "whole bag ownership unconfirmed, cleanup disabled",
                );
            }
            return;
        }
        if epoch != q.epoch {
            self.change(
                if self.live.is_some() {
                    UNCERTAIN
                } else {
                    CANCELLED
                },
                "world changed",
            );
            return;
        }
        if let Some(l) = self.live {
            let age = now.saturating_duration_since(l.at);
            if age > Duration::from_secs(30) {
                self.change(UNCERTAIN, "owner unavailable")
            } else if self.stage != REMOVING
                && (age
                    >= if self.physical.serial == 0 {
                        DISPLAY
                    } else {
                        Duration::from_secs(24)
                    }
                    || q.revision != revision)
            {
                self.change(REMOVING, "timeout or save")
            }
        } else if now.saturating_duration_since(q.at) >= QUEUE_LIMIT || q.revision != revision {
            self.change(EXPIRED, "script unavailable or save changed")
        }
    }
}

pub(crate) fn configure(natives: &Natives, image: &[u8]) {
    // Called only after validation-directory, unit-test and session checks.
    if image.len() == 0xb06d000
        && HANDLERS
            .iter()
            .all(|&(hash, rva)| natives.find(hash) == Some(rva as u32))
        && sites::SITES
            .iter()
            .all(|&(at, v)| image.get(at..at + 16) == Some(&v.to_le_bytes()[..]))
    {
        objects::configure(natives, image);
        binding::configure(natives, image);
        handoff::configure(natives, image);
        let mut s = STATE.lock();
        if s.stage == OFF {
            s.resolution.model_previews =
                std::env::var("VICKIMOD_LOOT_MODEL_PREVIEWS").as_deref() == Ok("1");
            s.change(READY, "1.0.2.1")
        }
    }
}
pub(crate) fn take_log() -> Option<String> {
    STATE.try_lock()?.logs.pop_front()
}
pub(crate) fn tick() {
    objects::tick();
    let Some(mut s) = STATE.try_lock() else {
        return;
    };
    if s.request.is_none() {
        return;
    }
    let now = Instant::now();
    s.expire(now, accounts::epoch(), host::economy_revision());
    if s.request.is_none() || !host::economy_current() || s.next.is_some_and(|t| now < t) {
        return;
    }
    let owner = s.live.map(|l| l.owner).or_else(objects::active_owner);
    script_context::offer(owner, s.serial, service);
}

fn service_child(ctx: &Context) {
    let key = {
        let Some(s) = STATE.try_lock() else { return };
        if s.request.is_none()
            || s.live.is_some_and(|l| l.owner != ctx.owner)
            || s.next.is_some_and(|t| t > Instant::now())
        {
            return;
        }
        s.serial
    };
    service(ctx, key);
}

fn valid(p: Vec3) -> bool {
    p.x.abs() < 50000.0 && p.y.abs() < 50000.0 && p.z.abs() < 5000.0 && p != Vec3::ZERO
}
fn nearby(player: Vec3, point: Vec3) -> bool {
    valid(player)
        && valid(point)
        && (4.0..=64.0).contains(&player.dist_sq_2d(point))
        && (player.z - point.z).abs() <= 3.0
}
fn player(ctx: &Context) -> Option<Vec3> {
    // SAFETY: same two-cell ped and packed position ABI used by game_thread.
    let ped = unsafe { call_native(ctx.base + PED, &[]) };
    if ped[0] == 0 {
        return None;
    }
    let p = unsafe { call_native(ctx.base + POSITION, &[ped[0], ped[1], 1]) };
    Some(Vec3::new(
        f32::from_bits(p[0] as u32),
        f32::from_bits((p[0] >> 32) as u32),
        f32::from_bits(p[1] as u32),
    ))
}
fn args(recipe: catalog::Recipe, p: Vec3) -> [u64; 12] {
    // 0x4C12CD6..0x4C12D37. Packed position, no flags, explicit zero
    // quantity (0x4C20705), local, optional model, no timers, no attached
    // entity or custom metadata. Never ask the game for a positive award.
    [
        recipe.key.into(),
        u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32),
        p.z.to_bits().into(),
        0,
        0,
        0,
        recipe.model,
        0,
        0,
        0,
        0,
        0,
    ]
}

fn service(ctx: &Context, key: usize) {
    let Some(mut s) = STATE.try_lock() else {
        return;
    };
    if key != s.serial || !host::economy_current() {
        return;
    }
    let now = Instant::now();
    let revision = host::economy_revision();
    s.expire(now, accounts::epoch(), revision);
    let Some(q) = s.request else { return };
    if !crate::title_v1021::read_clock_snapshot(ctx.base)
        .is_some_and(|c| c.valid && !c.clock_paused)
    {
        return;
    }
    if !sites::SITES
        .iter()
        .skip(1)
        .all(|&(at, v)| peek_val::<u128>(ctx.base + at) == Some(v))
    {
        let fail = if s.live.is_some() { UNCERTAIN } else { REFUSED };
        s.change(fail, "runtime signature changed");
        return;
    }
    // CREATE is already detoured by Core's validation trace. Its entry
    // signature is checked at configuration before the detour, and the
    // argument copies and all remaining sites are checked on each call.
    host::with_economy_permit(revision, || {
        if q.epoch != accounts::epoch() || !host::economy_current() {
            return;
        }
        if let Some(l) = s.live {
            if l.owner == ctx.owner {
                monitor(ctx, &mut s, l, q, now)
            }
            return;
        }
        if s.stage != WAITING
            || !crate::title_v1021::read_clock_snapshot(ctx.base)
                .is_some_and(|c| c.valid && !c.clock_paused && !c.on_mission)
        {
            s.change(REFUSED, "not free roam");
            return;
        }
        if !player(ctx).is_some_and(|p| nearby(p, q.point)) {
            s.change(RANGE, "");
            return;
        }
        let mut note = String::new();
        let Some(recipe) = catalog::lookup(ctx, &mut s.resolution, &mut note) else {
            s.change(UNSUPPORTED, &note);
            return;
        };
        if s.physical.serial != 0 && (recipe.key != 0x2C014CA6 || recipe.model == 0) {
            s.change(
                UNSUPPORTED,
                "physical objects require a verified zero-quantity model",
            );
            return;
        }
        let detail = format!(
            "definition={:08X} model={:016X}{note}",
            recipe.key, recipe.model
        );
        // SAFETY: validated script context, title-resolved definition, bounded
        // position. Only this call's return may be used by monitor or cleanup.
        let r = unsafe { call_native(ctx.base + CREATE, &args(recipe, q.point)) };
        let handle = [r[0], r[1]];
        if handle == [0; 2] {
            s.change(REFUSED, &detail);
            return;
        }
        let live = Live {
            owner: ctx.owner,
            handle,
            at: now,
            seen: false,
            removal: None,
        };
        s.live = Some(live);
        s.recipe = Some(recipe);
        s.change(PLACED, &detail);
        monitor(ctx, &mut s, live, q, now);
    });
}

fn monitor(ctx: &Context, s: &mut State, mut l: Live, q: Request, now: Instant) {
    if s.handoff.released() {
        handoff::poll(ctx, s, now);
        return;
    }
    let [a, b] = l.handle;
    // SAFETY: full 128-bit returned script handle, same owner and world.
    // DOES_PICKUP_EXIST resolves only a typed pickup (type 6 at 0x5897A3E).
    let exists = || unsafe { call_native(ctx.base + EXISTS, &l.handle)[0] == 1 };
    if !exists() {
        // A missing handle before our explicit remove may be a natural
        // collection. Do not report successful cleanup or allow a retry.
        if l.removal.is_some() {
            s.change(if l.seen { REMOVED } else { NO_MODEL }, "removal verified")
        } else {
            s.change(UNCERTAIN, "pickup lost before removal")
        }
        return;
    }
    if let Some(at) = l.removal {
        if now.saturating_duration_since(at) >= Duration::from_secs(2) {
            s.change(UNCERTAIN, "removal not confirmed")
        }
        return;
    }
    let object = unsafe { call_native(ctx.base + OBJECT, &l.handle)[0] == 1 };
    if s.cleanup_inventory.is_some() && !handoff::detached(ctx, s, l, object) {
        s.change(UNCERTAIN, "bag no longer safely detached, cleanup disabled");
        return;
    }
    s.observed = s.recipe.filter(|_| object).map(|r| (now, r));
    if object {
        // 0x59AC28D resolves the associated object only once it streams in.
        unsafe {
            call_native(ctx.base + BLOCK, &[a, b, 1]);
        }
        if !l.seen {
            l.seen = true;
            s.live = Some(l);
            if s.stage != REMOVING {
                s.change(VISIBLE, "collection block requested")
            }
        }
    }
    if !object && s.stage == VISIBLE && s.initialized_inventory.is_some() {
        s.invalidate_bag();
    }
    if s.physical.serial != 0
        && object
        && q.item == vickimod_sdk::loot::FILLABLE_BAG
        && s.stage == VISIBLE
        && let Some(r) = s.recipe
    {
        let mut ev = binding::observe(ctx, l.handle, r.model);
        if s.initialized_inventory
            .is_some_and(|id| ev.status != binding::VERIFIED || id != ev.inventory)
        {
            s.invalidate_bag();
        }
        if std::env::var("VICKIMOD_PHYSICAL_BAG_PROBE").as_deref() == Ok("1")
            && player(ctx).is_some_and(|p| {
                nearby(p, q.point) || s.physical.bound && handoff::near(p, q.point)
            })
            && crate::title_v1021::read_clock_snapshot(ctx.base)
                .is_some_and(|c| c.valid && !c.clock_paused && !c.on_mission)
        {
            if ev.status == binding::NO_INVENTORY && !s.ensured {
                s.ensured = true;
                ev = binding::ensure_once(ctx, l.handle, r.model);
                if ev.initialized && ev.status == binding::VERIFIED && ev.inventory >> 24 == 0xa3 {
                    s.initialized_inventory = Some(ev.inventory);
                    s.cleanup_inventory = Some(ev.inventory);
                }
                s.logs
                    .push_back(format!("physical_bag component probe status={}", ev.status));
            } else if ev.status == binding::VERIFIED && ev.inventory >> 24 == 0xa3 && !s.probed {
                s.probed = true;
                let diagnostic = crate::economy::native::preflight::probe(
                    ctx,
                    ev.inventory,
                    s.physical.manifest,
                );
                s.logs.push_back(diagnostic);
            } else if s.probed
                && s.initialized_inventory == Some(ev.inventory)
                && s.physical.serial == s.serial as u64
                && ev.status == binding::VERIFIED
            {
                if let Some(note) =
                    s.fill
                        .sample(ctx, ev.inventory, s.physical.manifest, s.physical.serial)
                {
                    if s.logs.len() >= 12 {
                        s.logs.pop_front();
                    }
                    s.logs.push_back(note);
                }
                s.physical.bound = s.fill.verified();
                if s.physical.bound && handoff::release(ctx, s, l, q, now) {
                    return;
                }
            }
        } else if s.initialized_inventory.is_some() {
            s.invalidate_bag();
        }
        if s.physical.binding != ev.status {
            s.physical.binding = ev.status;
            if s.logs.len() < 12 {
                s.logs.push_back(format!(
                    "physical_bag binding={} model={:016X}",
                    ev.status, ev.model
                ));
            }
        }
    }
    let in_range = player(ctx).is_some_and(|p| {
        if s.physical.serial != 0 {
            valid(p)
                && (1.0..=64.).contains(&p.dist_sq_2d(q.point))
                && (p.z - q.point.z).abs() <= 2.
        } else {
            nearby(p, q.point)
        }
    });
    if s.physical.consumed && (!object || !in_range || q.revision != host::economy_revision()) {
        s.physical.consumed = false;
    }
    if s.stage == REMOVING || !in_range {
        unsafe {
            call_native(ctx.base + REMOVE, &l.handle);
        }
        if exists() {
            // Deferred deletion: poll the same owner and handle. Never send
            // a second removal when the first one may be in flight.
            l.removal = Some(now);
            s.live = Some(l);
            s.next = None;
            s.change(REMOVING, "waiting for native removal")
        } else {
            s.change(if l.seen { REMOVED } else { NO_MODEL }, "removal verified")
        }
    } else {
        // Poll on each eligible script frame until a collection block
        // can be requested. Streaming can change object availability.
        s.next = object.then_some(now + Duration::from_millis(100))
    }
}

// Presence is sampled by the existing owner-only monitor. The position and
// optional model are creation arguments. Never publish its pickup handle.
pub(in crate::economy) fn observed(
    epoch: u64,
    revision: u64,
    now: Instant,
) -> Option<vickimod_sdk::loot::nearby::Entry> {
    let s = STATE.try_lock()?;
    let q = s.request?;
    let (at, recipe) = s.observed?;
    let age = now.checked_duration_since(at)?;
    (s.stage == VISIBLE
        && q.epoch == epoch
        && q.revision == revision
        && age < Duration::from_millis(750))
    .then_some(vickimod_sdk::loot::nearby::Entry {
        kind: vickimod_sdk::loot::nearby::PREVIEW,
        definition: recipe.key,
        model: recipe.model,
        position: q.point,
        age_ms: age.as_millis() as u32,
        has_inventory: u32::from(s.physical.binding == binding::VERIFIED),
    })
}
/// Show the requested anchor only while the script still sees the object.
pub(crate) fn display_anchor() -> Option<(Vec3, &'static str)> {
    let s = STATE.try_lock()?;
    let q = s.request?;
    let (at, _) = s.observed?;
    if s.physical.serial != 0
        || s.stage != VISIBLE
        || at.elapsed() >= Duration::from_millis(750)
        || q.epoch != accounts::epoch()
        || q.revision != host::economy_revision()
    {
        return None;
    }
    let label = match q.item {
        vickimod_sdk::loot::FILLABLE_BAG => "Bag preview",
        vickimod_sdk::loot::WEED => "Weed preview",
        0x0e75d177 => "Marked bills preview",
        _ => return None,
    };
    Some((q.point, label))
}

extern "system" fn request(item: u32, at: Vec3) -> bool {
    host::economy_current()
        && STATE
            .try_lock()
            .is_some_and(|mut s| s.begin(item, at, Instant::now()))
}
extern "system" fn cancel() {
    STATE.lock().cancel()
}
extern "system" fn state() -> u32 {
    STATE.lock().stage
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_world_resolution_v1() -> Resolution {
    STATE.lock().resolution
}
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_loot_world_v1() -> *const ApiV1 {
    static API: ApiV1 = ApiV1 {
        size: size_of::<ApiV1>() as u32,
        version: 1,
        request,
        cancel,
        state,
    };
    crate::validation_api(&API)
}

#[cfg(test)]
mod tests;
