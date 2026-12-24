//! World placements, optional loose-unit stations and native visual probes.
//! Save a conservative lock during dispatch, never the live trial or handle.
use super::*;
use std::{ffi::c_char, sync::LazyLock};
use vickimod_sdk::{
    loot::{FILLABLE_BAG, discovery as inv},
    loot_spawn::{content::*, trial::ITEMS, world},
    save_events,
};
mod managed;
mod persistent;
mod physical;
const CHANNEL: u32 = 0xec00_0007;
const INVENTORY: u32 = 0xec00_0008;
const CASE: &str = "playground.case";
const SAMPLE: &str = "playground.sample";
pub fn enabled() -> bool {
    static ACTIVE: LazyLock<bool> =
        LazyLock::new(|| std::env::var("VICKIMOD_CONTENT_TEST").as_deref() == Ok("1"));
    *ACTIVE
}
fn collection_enabled() -> bool {
    static ACTIVE: LazyLock<bool> =
        LazyLock::new(|| std::env::var("VICKIMOD_SITE_COLLECTION_TEST").as_deref() == Ok("1"));
    *ACTIVE
}
#[derive(Default, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    named: Option<placements::Saved>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entities: Option<entities::Placements>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stream_entities: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    object: Option<objects::Placement>,
    #[serde(default, skip_serializing_if = "permit::Saved::empty")]
    permits: permit::Saved,
    site: Option<Site>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    physical: Option<persistent::Placement>,
    #[serde(default, skip_serializing_if = "persistent::extras_empty")]
    extra_sites: persistent::Extras,
    #[serde(default, skip_serializing_if = "Collection::idle")]
    collection: Collection,
}
static SAVED: LazyLock<Mutex<Saved>> = LazyLock::new(Default::default);
static RESTORED: AtomicBool = AtomicBool::new(false);
static ENTITIES_RESTORED: AtomicBool = AtomicBool::new(false);
static NAMED_RESTORED: AtomicBool = AtomicBool::new(false);
pub(super) fn take_named_restore() -> Option<Option<placements::Saved>> {
    let saved = SAVED.lock();
    (!RESTORED.load(Acquire) && NAMED_RESTORED.swap(false, AcqRel)).then(|| saved.named.clone())
}
pub(super) fn with_named<T>(f: impl FnOnce(&mut Option<placements::Saved>) -> T) -> Option<T> {
    let mut saved = SAVED.lock();
    (!RESTORED.load(Acquire) && !NAMED_RESTORED.load(Acquire)).then(|| f(&mut saved.named))
}
// Read the mode and placements from the same completed restore.
pub(super) fn take_entity_restore() -> Option<Option<entities::Placements>> {
    if !ENTITIES_RESTORED.load(Acquire) {
        return None;
    }
    with_entities(|plans, enabled| {
        ENTITIES_RESTORED.store(false, Release);
        if *enabled { *plans } else { None }
    })
}
pub(super) fn with_entities<T>(
    f: impl FnOnce(&mut Option<entities::Placements>, &mut bool) -> T,
) -> Option<T> {
    let mut saved = SAVED.lock();
    let Saved {
        entities,
        stream_entities,
        ..
    } = &mut *saved;
    (!RESTORED.load(Acquire)).then(|| f(entities, stream_entities))
}
pub(super) fn with_object<T>(f: impl FnOnce(&mut Option<objects::Placement>) -> T) -> Option<T> {
    let mut saved = SAVED.lock();
    (!RESTORED.load(Acquire)).then(|| f(&mut saved.object))
}
pub(super) fn with_permits<T>(f: impl FnOnce(&mut permit::Saved) -> T) -> Option<T> {
    let mut saved = SAVED.lock();
    (!RESTORED.load(Acquire)).then(|| f(&mut saved.permits))
}
// SAFETY: VIckiMOD Core borrows the slot component only for the synchronous callback.
pub unsafe extern "system" fn restore(_: *const c_char, data: *const u8, len: usize) -> bool {
    let Some(mut value) = (unsafe { save_events::decode::<Saved>(data, len) }) else {
        return false;
    };
    if value.object.is_some_and(|p| !p.valid())
        || value.entities.is_some_and(|p| !entities::valid(p))
        || value.stream_entities && value.entities.is_none()
        || value.named.as_ref().is_some_and(|s| !s.valid())
        || !value.permits.valid()
        || !value.placements_valid()
        || value.site.as_ref().is_some_and(|v| !v.valid())
        || (!value.collection.idle() && value.site.is_none())
    {
        return false;
    }
    let mut saved = SAVED.lock();
    value.permits.restored();
    *saved = value;
    ENTITIES_RESTORED.store(true, Release);
    NAMED_RESTORED.store(true, Release);
    RESTORED.store(true, Release);
    true
}
pub unsafe extern "system" fn capture(emit: save_events::Emit, ctx: *mut c_void) -> bool {
    // SAFETY: Core copies the bytes synchronously.
    unsafe { save_events::encode(&*SAVED.lock(), emit, ctx) }
}
fn definitions() -> [Definition; 2] {
    [
        Definition {
            id: SAMPLE.into(),
            name: "Sample token".into(),
            native: 0,
            model: None,
            icon: Some("playground.token".into()),
            label: None,
            kind: Kind::Item {
                group: "playground.samples".into(),
            },
        },
        Definition {
            id: CASE.into(),
            name: "Sample case".into(),
            native: 0,
            model: Some("playground.bag_preview".into()),
            label: Some("MOD_VICKIMOD_SAMPLE_CASE".into()),
            icon: Some("playground.case".into()),
            kind: Kind::Container {
                capacity: 12,
                accepts: vec!["vickimod.loot".into(), "playground.samples".into()],
            },
        },
    ]
}
fn item(id: u32) -> String {
    format!("vickimod.loot_{id:08x}")
}
fn make(row: usize, selected: usize, n: u32, p: Vec3) -> Result<Site, Error> {
    let stack = (item(ITEMS[selected].0), n);
    match row {
        0 => Site::new(p, None, [stack]),
        1 => Site::new(p, Some(CASE.into()), []),
        2 => Site::new(p, Some(CASE.into()), [stack, (SAMPLE.into(), 1)]),
        _ => Err(Error::Invalid),
    }
}
// Contents belong to the saved plan. A native model never implies inventory.
fn describe(site: &Site) -> String {
    if site.contents.is_empty() {
        return "Empty case".into();
    }
    site.contents
        .iter()
        .map(|(key, count)| {
            let name = if key == SAMPLE {
                "Sample token"
            } else {
                ITEMS
                    .iter()
                    .find(|(id, _)| item(*id) == *key)
                    .map_or("Item", |(_, name)| name)
            };
            format!("{name} x{count}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
fn target(site: &Site) -> &'static str {
    if site.container.as_deref() == Some(CASE) {
        return "Bag model";
    }
    if site.container.is_none() && site.contents.len() == 1 {
        for (id, name) in ITEMS {
            if site.contents.contains_key(&item(id)) {
                return name;
            }
        }
    }
    "Unbound"
}
fn rows(frame: Option<Frame>) -> Option<inv::Snapshot> {
    let f = frame?;
    let a = (inv::resolve()?.read)();
    (a.inventory != 0 && a.actor == u32::from(f.actor)).then_some(a)
}
pub fn tree(frame: Option<Frame>) -> Option<Value> {
    if !enabled() {
        return None;
    }
    let a = rows(frame)?;
    let lookup = inv::names().or_else(|| vickimod_sdk::loot::resolve().map(|api| api.lookup));
    let mut names = std::collections::BTreeMap::new();
    for row in a.rows() {
        if !names.contains_key(&row.item)
            && let Some(text) = item_name(row.item, lookup)
        {
            names.insert(row.item, text);
        }
    }
    Some(json!({"actor":a.actor,"partial":a.partial!=0,"rows":a.rows(),"names":names}))
}
#[derive(Default)]
struct Browser {
    mode: usize,
    cursor: usize,
}
fn item_name(id: u32, lookup: Option<inv::NameLookup>) -> Option<String> {
    use vickimod_sdk::loot::{BAG, FILLABLE_BAG};
    let label = match id {
        BAG => "Carry bag",
        FILLABLE_BAG => "Fillable bag",
        0xadd53a2d => "Equipment",
        0x7c407083 => "Cash",
        _ => {
            let item = lookup?(id);
            if item.id != id {
                return None;
            }
            return Some(item.name()?.to_owned());
        }
    };
    Some(label.into())
}
fn position(r: &inv::Row) -> &'static str {
    let slot = if r.flags & inv::CONTENT != 0 {
        r.parent_slot
    } else {
        r.slot
    };
    match slot {
        0x2a0de6f6 => "Bag A",
        0x42ed18b0 => "Bag B",
        _ if r.flags & inv::EQUIPMENT != 0 => "Equipped",
        _ if r.flags & inv::INDEXED != 0 => "Indexed",
        _ if r.flags & inv::CONTAINER != 0 => "Group",
        _ => "Item",
    }
}
impl Browser {
    fn format(&self, rows: &[inv::Row], name: impl Fn(u32) -> Option<String>) -> Vec<String> {
        let mut lines = Vec::new();
        for r in rows {
            if self.mode == 2 {
                lines.push(format!(
                    "{:08X} x{}   Slot {:08X}   Parent {:08X}",
                    r.item, r.count, r.slot, r.parent
                ));
                continue;
            }
            let label = match name(r.item) {
                Some(s) => s,
                None if self.mode == 0 => continue,
                None => format!("Unknown [{:08X}]", r.item),
            };
            let context = if r.flags & (inv::CARRY | inv::CONTENT) != 0 {
                position(r).to_owned()
            } else {
                name(r.parent).unwrap_or_else(|| position(r).into())
            };
            let qty = if r.count == 1 {
                String::new()
            } else {
                format!(" x{}", r.count)
            };
            lines.push(format!("{label}{qty}    {context}"));
        }
        lines
    }
    fn browse(&mut self, api: &VickiModCoreApiV1, frame: Option<Frame>, first: bool) {
        let input = tab_input(api, INVENTORY);
        if !first && !tab_active(&input) {
            return;
        }
        if input.nav_left != input.nav_right {
            self.mode = (self.mode + if input.nav_right { 1 } else { 2 }) % 3;
            self.cursor = 0;
        }
        let data = rows(frame);
        let items = data.as_ref().map_or(&[][..], inv::Snapshot::rows);
        let lookup = inv::names().or_else(|| vickimod_sdk::loot::resolve().map(|a| a.lookup));
        let lines = self.format(items, |id| item_name(id, lookup));
        let n = lines.len().max(1);
        if input.nav_down != input.nav_up {
            self.cursor = (self.cursor + if input.nav_down { 1 } else { n - 1 }) % n;
        }
        self.cursor %= n;
        let page = self.cursor / 9 * 9;
        let mode = ["Named", "All", "IDs"][self.mode];
        let status = if items.is_empty() {
            "Waiting for inventory".into()
        } else if lines.is_empty() {
            "No names found. Right shows all entries".into()
        } else {
            format!(
                "{mode}    {} of {} rows{}    Left / Right   View",
                lines.len(),
                items.len(),
                if data.as_ref().is_some_and(|d| d.partial != 0) {
                    " (partial)"
                } else {
                    ""
                }
            )
        };
        publish_tab(
            api,
            INVENTORY,
            "Inventory",
            &status,
            &lines[page..lines.len().min(page + 9)].join("\n"),
            self.cursor - page,
        );
    }
}
fn guidance(player: Frame, site: Vec3) -> String {
    let diff = site - player.position;
    let distance = diff.length();
    if distance <= 2.5 {
        return "Close F11 and use the loot control to inspect".into();
    }
    let angle = ((-diff.x).atan2(diff.y).to_degrees() - player.heading).rem_euclid(360.);
    let direction = match ((angle + 22.5) / 45.) as usize % 8 {
        0 => "ahead",
        1 => "ahead left",
        2 => "left",
        3 => "behind left",
        4 => "behind",
        5 => "behind right",
        6 => "right",
        _ => "ahead right",
    };
    format!("{distance:.1} m {direction}    Approach within 2.5 m")
}
// A temporary plan shadows a saved placement without changing the save component.
struct Temporary {
    plan: Site,
    actor: u8,
    created: Instant,
    collection: Collection,
    result: &'static str,
    reason: &'static str,
}

fn approach_point(player: Vec3, point: Vec3) -> Option<Vec3> {
    let delta = point - player;
    let d = delta.length();
    if !(2.5 < d && d <= 5.0 && delta.z.abs() <= 0.35) {
        return None;
    }
    Some(player + Vec3::new(delta.x, delta.y, 0.).scale(1. - 1.8 / d))
}

#[derive(Default)]
pub(super) struct Lab {
    physical: Option<physical::Object>,
    selected_site: usize,
    materialize: [bool; persistent::SLOTS],
    stationary: Option<(u8, Vec3, Instant)>,
    temporary: Option<Temporary>,
    minute: Option<u64>,
    position: Option<Vec3>,
    approached: bool,
    registry: Option<&'static ApiV1>,
    row: usize,
    item: usize,
    count: usize,
    browser: Browser,
    station: Option<Station>,
    near: bool,
    inspections: u32,
    last_inspection: Option<String>,
    first: bool,
    active: bool,
    armed: Option<(Instant, u8, Vec3, u32)>,
    native: u32,
    watching: bool,
    last_target: Option<&'static str>,
    message: &'static str,
    loaded: bool,
}
impl Lab {
    pub fn new() -> Self {
        if !enabled() {
            return Self::default();
        }
        let registry = registry().filter(|r| {
            definitions()
                .iter()
                .all(|d| r.add(d) && r.lookup(&d.id).as_ref() == Some(d))
        });
        Self {
            registry,
            first: true,
            message: "Stand outdoors. No bag required",
            ..Default::default()
        }
    }
    fn hide(&mut self, api: &VickiModCoreApiV1) {
        self.near = false;
        if let Some(s) = self.station.take() {
            s.clear(api)
        }
        self.armed = None;
    }
    pub(super) fn destination(&self, site: travel::Destination, player: Frame) -> Option<Vec3> {
        use travel::Destination::*;
        let saved = SAVED.lock();
        if !self.loaded || RESTORED.load(Acquire) {
            return None;
        }
        match site {
            DemoVehicle => None,
            PhysicalSite => Some(saved.placement(self.selected_site)?.plan.position),
            LootPlan => Some(
                self.temporary
                    .as_ref()
                    .map(|t| &t.plan)
                    .or(saved.site.as_ref())?
                    .position,
            ),
            Interaction | CurbPermit | GaragePermit => {
                let index = match site {
                    CurbPermit => Some(0),
                    GaragePermit => Some(1),
                    _ => None,
                };
                saved
                    .permits
                    .destination(player.actor, player.position, index)
            }
        }
    }
    fn current_site(&self) -> Option<Site> {
        self.temporary
            .as_ref()
            .map(|t| t.plan.clone())
            .or_else(|| SAVED.lock().site.clone())
    }
    pub(super) fn remove_test(&mut self, api: &VickiModCoreApiV1) -> &'static str {
        if self
            .temporary
            .as_ref()
            .is_some_and(|t| t.collection.state() == CollectionState::Submitted)
        {
            return "Waiting for inventory report";
        }
        if self.temporary.take().is_some() {
            self.hide(api);
            self.message = "Test site cleared";
        }
        "Test site cleared"
    }
    pub(super) fn place_test(
        &mut self,
        api: &VickiModCoreApiV1,
        f: Frame,
        action: Action,
    ) -> &'static str {
        let (case, distance) = match action {
            Action::Placecase => (true, 2.),
            Action::Placeapproach if !self.approached => (true, 3.5),
            Action::Placeapproach => return "Approach already requested this session",
            Action::Placeloose => (false, 2.),
            _ => return "Unsupported placement",
        };
        if !self.loaded || RESTORED.load(Acquire) {
            return "Waiting for a loaded validation save";
        }
        let collectible = !case && collection_enabled();
        let selected = if collectible {
            managed::candidate(
                f.actor,
                vickimod_sdk::loot_spawn::trial::bags().map(|b| (b.inspect)()),
            )
        } else {
            0
        };
        let Ok(mut plan) = make(if case { 2 } else { 0 }, selected, 1, f.ahead(distance)) else {
            return "Invalid placement";
        };
        if collectible {
            plan.respawn = Some(60);
        }
        if self.native_id(&plan).is_none() {
            return "Missing or incompatible definition";
        }
        self.hide(api);
        self.temporary = Some(Temporary {
            plan,
            actor: f.actor,
            created: Instant::now(),
            collection: Collection::default(),
            result: "idle",
            reason: "",
        });
        self.message = "Test site placed";
        self.message
    }
    pub(super) fn approach(&mut self, api: &VickiModCoreApiV1, f: Frame) -> &'static str {
        let Some(p) = self
            .station
            .as_ref()
            .and_then(|s| approach_point(f.position, s.position))
        else {
            return "Need a marker 2.5 to 5 m away on level ground";
        };
        if self.approached {
            return "Approach already requested this session";
        }
        // SAFETY: enqueue one short, horizontal move to a registered marker.
        if unsafe { (api.teleport_player)(p) } {
            self.approached = true;
            "Approach queued"
        } else {
            "Approach unavailable"
        }
    }
    pub(super) fn inspect_test(&mut self, api: &VickiModCoreApiV1, f: Frame) -> &'static str {
        let Some(s) = self.current_site() else {
            return "No site placed";
        };
        if !self.near
            || !self
                .station
                .as_ref()
                .is_some_and(|m| m.position == s.position && m.distance(f.position) <= 2.5)
        {
            return "Approach within 2.5 m";
        }
        self.inspect(api, &s);
        self.message
    }
    fn inspect(&mut self, api: &VickiModCoreApiV1, s: &Site) {
        let result = describe(s);
        let text = format!("Loot plan  {result}");
        // SAFETY: Core copies the UTF-8 text during this call.
        let shown = unsafe { (api.post_hud_notification)(text.as_ptr().cast(), text.len()) };
        self.message = if shown {
            "Loot plan inspected"
        } else {
            "Inspected. HUD unavailable"
        };
        self.inspections = self.inspections.saturating_add(1);
        self.last_inspection = Some(result);
    }
    fn native_id(&self, site: &Site) -> Option<u32> {
        let db = self.registry?;
        site.resolve(|id| db.lookup(id)).ok()?;
        if let Some(key) = site.container.as_ref() {
            let d = db.lookup(key)?;
            return (key == CASE && d.model.as_deref() == Some("playground.bag_preview"))
                .then_some(FILLABLE_BAG);
        }
        let id = db.lookup(site.contents.keys().next()?)?.native;
        ITEMS.iter().any(|s| s.0 == id).then_some(id)
    }
    fn enter(&mut self, api: &VickiModCoreApiV1, f: Frame, now: Instant) -> &'static str {
        if !SAVED.lock().collection.idle() {
            return "Collection unresolved. Site locked";
        }
        if self.row == 4 {
            world::cancel();
            self.hide(api);
            SAVED.lock().site = None;
            return "Site cleared. Native cleanup requested";
        }
        if world::active() {
            return "Wait for cleanup or choose Clear";
        }
        if !self.loaded {
            return "Waiting for a loaded validation save";
        }
        let Some(db) = self.registry else {
            return "Definitions unavailable or conflicting";
        };
        if self.row == 3 {
            let Some(p) = SAVED.lock().site.clone() else {
                return "Place a site first";
            };
            let Some(id) = self.native_id(&p) else {
                return "No registered preview binding";
            };
            let distance = p.position.dist_sq_2d(f.position);
            if !(4.0..=64.).contains(&distance) || (p.position.z - f.position.z).abs() > 3. {
                return "Stand 2 to 8 m from the site";
            }
            if self.armed.take().is_some_and(|(at, actor, pos, key)| {
                actor == f.actor
                    && pos == p.position
                    && id == key
                    && now.duration_since(at) < Duration::from_secs(6)
            }) {
                if world::request(id, p.position) {
                    self.watching = true;
                    self.last_target = Some(target(&p));
                    self.native = world::WAITING;
                    return "Preview queued. Stay back";
                }
                return "Native preview declined";
            }
            self.armed = Some((now, f.actor, p.position, id));
            return "Enter again for a temporary visual. Stay back";
        }
        let Ok(mut plan) = make(self.row, self.item, self.units(), f.ahead(4.)) else {
            return "Invalid placement";
        };
        match plan.resolve(|id| db.lookup(id)) {
            Err(Error::Capacity) => return "Too many units for the sample case",
            Err(_) => return "Missing or incompatible definition",
            Ok(_) => {}
        }
        self.hide(api);
        if collection_enabled() && plan.station_item(|id| db.lookup(id)).is_some() {
            plan.respawn = Some(60);
            SAVED.lock().site = Some(plan);
            return "Approach on foot. Review then collect 1 unit";
        }
        SAVED.lock().site = Some(plan);
        "Close F11 and approach to inspect the plan"
    }
    fn units(&self) -> u32 {
        [1, 2, 5, 10, 12][self.count]
    }
    pub fn tick(
        &mut self,
        api: &VickiModCoreApiV1,
        frame: Option<Frame>,
        epoch_seconds: Option<i64>,
        switched: bool,
        busy: bool,
        another_station: bool,
    ) -> bool {
        if !enabled() {
            return false;
        }
        let restored = RESTORED.swap(false, AcqRel);
        if restored {
            self.selected_site = 0;
            self.materialize.fill(true);
            self.detach_physical(api);
            self.loaded = true
        }
        let f =
            frame.filter(|f| !f.mission && !f.interior && !f.clock_paused && f.vehicle.is_none());
        let first = std::mem::take(&mut self.first);
        self.browser.browse(api, frame, first);
        let input = tab_input(api, CHANNEL);
        let active = tab_active(&input);
        let now = Instant::now();
        let native = world::state();
        let mut changed = first || restored || native != self.native;
        let minute = epoch_seconds
            .and_then(|s| u64::try_from(s).ok())
            .map(|s| s / 60);
        self.minute = minute;
        self.position = f.map(|player| player.position);
        let (stage, stage_changed, mut dormant) = {
            let mut saved = SAVED.lock();
            // Track departures and cooldowns even while moving, in a
            // vehicle or busy. Only spawning requires stable free roam.
            for (i, armed) in self.materialize.iter_mut().enumerate() {
                if let Some(placement) = saved.placement(i) {
                    *armed |= placement.rearm(frame.map(|p| p.position), minute);
                }
            }
            let Saved {
                site, collection, ..
            } = &mut *saved;
            let old = collection.state();
            if switched
                || restored
                || f.is_none()
                || input.inspector_open
                || input.f10_menu_open
                || another_station
                || f.is_some_and(|player| {
                    player.wanted != 0
                        || site
                            .as_ref()
                            .is_some_and(|s| (s.position - player.position).length() > 2.5)
                })
            {
                collection.abandon();
            }
            if let (Some(s), Some(m)) = (site.as_mut(), minute)
                && collection.poll(s, m)
            {
                self.message = "Collection verified. Returns after 60 game minutes";
            } else if old != collection.state() {
                self.message = match collection.state() {
                    CollectionState::Locked => "Uncertain result. Collection locked",
                    CollectionState::Ready(_) => "Route ready. Use loot again to confirm",
                    _ => "No collection confirmed",
                };
            }
            let stage = collection.state();
            changed |= old != stage;
            (
                stage,
                old != stage,
                matches!(stage, CollectionState::Submitted | CollectionState::Locked)
                    || site.as_ref().is_some_and(|s| {
                        s.collected_at.is_some() && minute.is_none_or(|m| !s.available(m))
                    }),
            )
        };
        if !self.physical_active()
            && !switched
            && !restored
            && !busy
            && !another_station
            && !input.inspector_open
            && !input.f10_menu_open
            && stage == CollectionState::Idle
            && let Some(player) = f.filter(|p| experiments::safe(*p))
        {
            // During load the game can report a standing actor briefly before
            // resolving the vehicle. Wait for stable outdoor observations.
            if self.stable_on_foot(player.actor, player.position, now) {
                self.restore_physical(api, player);
            }
        } else {
            self.stationary = None;
        }
        if self.physical_active() {
            let eligible = !switched
                && !restored
                && !another_station
                && !input.inspector_open
                && !input.f10_menu_open
                && stage == CollectionState::Idle;
            self.tick_physical(api, f, eligible);
            self.native = world::state();
            self.active = false;
            return changed;
        }
        if let Some(t) = self.temporary.as_mut() {
            let eligible = !switched
                && !restored
                && !RESTORED.load(Acquire)
                && !input.inspector_open
                && !input.f10_menu_open
                && !another_station
                && !world::active()
                && native != world::UNCERTAIN
                && t.created.elapsed() < Duration::from_secs(60)
                && self.near
                && f.is_some_and(|p| {
                    p.actor == t.actor
                        && experiments::safe(p)
                        && (p.position - t.plan.position).length() <= 2.5
                });
            if t.advance(eligible, minute) {
                self.message = t.reason;
                changed = true;
            }
            dormant = matches!(
                t.collection.state(),
                CollectionState::Submitted | CollectionState::Locked
            ) || t.plan.collected_at.is_some()
                && minute.is_none_or(|m| !t.plan.available(m));
        }
        // Loot Lab also sees the Core trial. Only our matching sequence
        // can keep the placement prompt active while that service is busy.
        let current_stage = self
            .temporary
            .as_ref()
            .map_or(stage, |t| t.collection.state());
        let busy = busy
            && !matches!(
                current_stage,
                CollectionState::Checking | CollectionState::Ready(_)
            );
        if self.temporary.as_ref().is_some_and(|t| {
            switched
                || restored
                || active
                || f.is_none_or(|p| p.actor != t.actor)
                || t.created.elapsed() >= Duration::from_secs(60)
        }) {
            self.remove_test(api);
            changed = true;
        }
        self.native = native;
        // A request can finish on the script thread between two UI ticks.
        // Settle every submission, including consecutive identical refusals.
        if self.watching {
            self.message = world::text(native);
            self.watching = matches!(
                native,
                world::WAITING | world::PLACED | world::VISIBLE | world::REMOVING
            );
            changed |= !self.watching;
        }
        if switched || restored {
            self.last_inspection = None;
        }
        if switched || restored || f.is_none() || busy {
            if world::active() {
                world::cancel()
            }
            self.hide(api);
            if switched || restored {
                self.message = "World changed. Check the loaded site"
            }
        }
        if (!active
            || input.nav_back
            || self
                .armed
                .is_some_and(|(at, ..)| now.duration_since(at) >= Duration::from_secs(6)))
            && self.armed.take().is_some()
        {
            self.message = "Visual preview cancelled";
            changed = true;
        }
        if active && self.active && !switched && !restored {
            if input.nav_up != input.nav_down || input.nav_left != input.nav_right {
                self.armed = None;
                if input.nav_down != input.nav_up {
                    self.row = (self.row + if input.nav_down { 1 } else { 4 }) % 5
                } else if self.row == 0 {
                    self.item = (self.item + if input.nav_right { 1 } else { ITEMS.len() - 1 })
                        % ITEMS.len()
                } else if self.row == 2 {
                    self.count = (self.count + if input.nav_right { 1 } else { 4 }) % 5
                }
                self.message = "Enter to select. Left / Right to change";
                changed = true;
            } else if only_confirm(&input) {
                self.message = if busy {
                    "Finish Loot Lab first"
                } else if let Some(f) = f {
                    self.enter(api, f, now)
                } else {
                    "Stand outdoors on foot in free roam"
                };
                changed = true;
            }
        }
        self.active = active;
        let site = self.current_site();
        if world::active() || dormant {
            self.hide(api);
        } else if !busy && let (Some(f), Some(s)) = (f, &site) {
            if (f.position - s.position).length() <= 60. {
                if self.station.is_none() && self.native_id(s).is_some() {
                    self.station = Station::new(CHANNEL, 1, s.position)
                }
                if let Some(marker) = &self.station {
                    let near = !another_station
                        && !switched
                        && !restored
                        && !input.inspector_open
                        && !input.f10_menu_open
                        && self.armed.is_none()
                        && marker.distance(f.position) <= 2.5;
                    // Temporary MCP sites and native model probes remain inspection-only.
                    let collect = self.temporary.is_none()
                        && collection_enabled()
                        && s.respawn == Some(60)
                        && self
                            .registry
                            .is_some_and(|db| s.station_item(|id| db.lookup(id)).is_some());
                    let prompt = if collect {
                        let action = match stage {
                            CollectionState::Ready(p)
                                if p == vickimod_sdk::loot_spawn::trial::POSITIONS[0] =>
                            {
                                "Collect into bag A"
                            }
                            CollectionState::Ready(_) => "Collect into bag B",
                            CollectionState::Checking => "Checking destination",
                            _ => "Review pickup",
                        };
                        format!("~INPUT_LOOT~ {action}   {}", describe(s))
                    } else {
                        "~INPUT_LOOT~ Inspect loot plan".into()
                    };
                    let pressed = marker.interact(api, f.position, near, &prompt);
                    if pressed && near && self.near {
                        if collect {
                            let mut saved = SAVED.lock();
                            self.message = match (minute, self.registry) {
                                (Some(m), Some(db))
                                    if !RESTORED.load(Acquire)
                                        && saved.site.as_ref() == Some(s)
                                        && !stage_changed
                                        && native != world::UNCERTAIN
                                        && f.wanted == 0 =>
                                {
                                    match stage {
                                        CollectionState::Idle
                                            if saved.collection.arm(s, db, f.actor.into(), m) =>
                                        {
                                            "Checking destination"
                                        }
                                        CollectionState::Checking => "Wait for destination",
                                        CollectionState::Ready(_)
                                            if saved.collection.confirm(s, f.actor.into(), m) =>
                                        {
                                            "Waiting for collection report"
                                        }
                                        _ => "No verified route. Nothing requested",
                                    }
                                }
                                _ => "Collection unavailable",
                            };
                        } else {
                            self.inspect(api, s);
                        }
                        changed = true;
                    }
                    changed |= near != self.near;
                    self.near = near;
                }
            } else {
                self.hide(api)
            }
        }
        if changed || active {
            let preview = site.as_ref().map_or("Place site first", target);
            let desc = site
                .as_ref()
                .map_or_else(|| "No site placed".to_string(), describe);
            let hint = if dormant && self.temporary.is_none() {
                "Site unavailable. Check collection status".into()
            } else if world::active() {
                "Temporary preview active. Stay back".into()
            } else if let (Some(player), Some(site)) = (f, site.as_ref()) {
                guidance(player, site.position)
            } else {
                "Place a plan outdoors on foot".into()
            };
            let lines = format!(
                "Place loose   L/R {} x{}\nPlace empty case\nPlace case   L/R {} + 1 sample token\nPreview model   {preview} (Enter twice)\nClear site and remove preview\nPlan   {desc}\n{hint}\nModel only    {}",
                ITEMS[self.item].1,
                self.units(),
                self.units(),
                world::text(self.native)
            );
            publish_tab(api, CHANNEL, "World Loot", self.message, &lines, self.row);
        }
        changed
    }
    pub fn armed(&self) -> bool {
        self.armed.is_some()
            || self.temporary.as_ref().is_some_and(|t| {
                matches!(
                    t.collection.state(),
                    CollectionState::Checking
                        | CollectionState::Ready(_)
                        | CollectionState::Submitted
                )
            })
            || matches!(
                SAVED.lock().collection.state(),
                CollectionState::Checking | CollectionState::Ready(_) | CollectionState::Submitted
            )
    }
    pub fn evidence(&self) -> Option<Value> {
        if !enabled() {
            return None;
        }
        let site = self.current_site();
        let temp = self.temporary.as_ref();
        let stage = temp.map_or_else(|| SAVED.lock().collection.state(), |t| t.collection.state());
        let distance = self
            .position
            .zip(site.as_ref())
            .map(|(p, s)| (p - s.position).length());
        Some(json!({
            "site":site, "collection":stage, "collection_enabled":collection_enabled(),
            "temporary":temp.is_some(), "approach_used":self.approached, "state":self.message,
            "collection_result":temp.map(|t|t.result), "collection_reason":temp.map(|t|t.reason),
            "distance_m":distance, "radius_m":2.5, "game_minute":self.minute,
            "respawn_in_minutes":site.as_ref().and_then(|s| managed::respawn(s,self.minute)),
            "native":world::text(self.native), "last_target":self.last_target,
            "watching":self.watching, "marker":self.station.is_some(), "in_range":self.near,
            "inspections":self.inspections, "last_inspection":self.last_inspection,
            "registry":self.registry.is_some(), "label":host::case_label(), "loaded":self.loaded
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approach_is_short_horizontal_and_once_outside_the_prompt() {
        for point in [
            Vec3::ZERO,
            Vec3::new(2.5, 0., 0.),
            Vec3::new(5.1, 0., 0.),
            Vec3::new(3., 0., 0.5),
            Vec3::new(f32::NAN, 0., 0.),
        ] {
            assert_eq!(approach_point(Vec3::ZERO, point), None);
        }
        let target = approach_point(Vec3::ZERO, Vec3::new(4., 0., 0.)).unwrap();
        assert!((target.x - 2.2).abs() < 0.01);
        assert_eq!(target.z, 0.);
    }
    #[test]
    fn named_inventory_preserves_slots_and_exposes_unmapped_in_all() {
        let row = inv::Row {
            item: 6,
            count: 9,
            flags: inv::CONTENT,
            parent_slot: 0x2a0de6f6,
            ..Default::default()
        };
        let rows = [
            row,
            inv::Row {
                parent_slot: 0x42ed18b0,
                ..row
            },
            inv::Row { item: 7, ..row },
        ];
        let name = |id| (id == 6).then(|| "Weed".to_owned());
        let mut b = Browser::default();
        assert_eq!(
            b.format(&rows, name),
            ["Weed x9    Bag A", "Weed x9    Bag B"]
        );
        b.mode = 1;
        assert!(b.format(&rows, name)[2].contains("Unknown [00000007]"));
        b.mode = 2;
        assert!(b.format(&rows, name)[0].contains("00000006"));
        assert_eq!(item_name(7, None), None);
    }
    #[test]
    fn old_placements_stay_manual_and_streaming_roundtrips_without_tickets() {
        let pair = [
            native_provider::Fixture::Case,
            native_provider::Fixture::Supply,
        ];
        let plans = std::array::from_fn(|i| vickimod_sdk::entities::Placement {
            key: i as u64 + 1,
            model: pair[i].model(),
            point: Vec3::new(3. + 3. * i as f32, 3., 1.),
            heading: 90.,
            frozen: true,
            radius: 4.8,
            respawn_ms: (i == 0).then_some(4000),
            consumed: i == 0,
            cooldown_ms: if i == 0 { 1700 } else { 0 },
        });
        for enabled in [false, true] {
            let bytes = serde_json::to_string(&Saved {
                entities: Some(plans),
                stream_entities: enabled,
                ..Default::default()
            })
            .unwrap();
            assert_eq!(bytes.contains("stream_entities"), enabled);
            assert!(!bytes.contains("serial") && !bytes.contains("renewals"));
            let decoded: Saved = serde_json::from_str(&bytes).unwrap();
            assert_eq!(decoded.stream_entities, enabled);
            assert_eq!(decoded.entities, Some(plans));
            assert!(entities::valid(decoded.entities.unwrap()));
        }
    }
    #[test]
    fn site_guidance_is_relative_to_player_heading() {
        let mut f = Frame {
            actor: 1,
            position: Vec3::ZERO,
            heading: 0.,
            velocity: Vec3::ZERO,
            mission: false,
            interior: false,
            vehicle: None,
            wanted: 0,
            clock_paused: false,
            time: [0; 3],
        };
        assert!(guidance(f, f.ahead(4.)).contains("ahead"));
        assert!(guidance(f, Vec3::new(4., 0., 0.)).contains("right"));
        assert!(guidance(f, Vec3::new(1., 0., 0.)).contains("inspect"));
        f.heading = 102.56;
        assert!(guidance(f, Vec3::new(3.27, -0.36, 0.)).contains("behind"));
        assert!(guidance(f, f.ahead(4.)).contains("ahead"));
    }
    #[test]
    fn empty_mixed_and_loose_sites_need_no_player() {
        let get = |id: &str| {
            definitions().into_iter().find(|d| d.id == id).or_else(|| {
                (id == item(ITEMS[0].0)).then(|| Definition {
                    id: id.into(),
                    name: "Weed".into(),
                    model: None,
                    icon: None,
                    label: None,
                    native: ITEMS[0].0,
                    kind: Kind::Item {
                        group: "vickimod.loot".into(),
                    },
                })
            })
        };
        for (row, n) in [(1, 0), (0, 5), (2, 6)] {
            let site = make(row, 0, 5, Vec3::ZERO).unwrap();
            assert_eq!(site.resolve(get), Ok(n));
            let text = describe(&site);
            assert_eq!(text.contains("Weed x5"), row != 1);
            assert_eq!(text.contains("Sample token x1"), row == 2);
            assert_eq!(text == "Empty case", row == 1);
            assert_eq!(target(&site), if row == 0 { "Weed" } else { "Bag model" });
            let save = serde_json::to_vec(&Saved {
                site: Some(site.clone()),
                ..Default::default()
            })
            .unwrap();
            let restored: Saved = serde_json::from_slice(&save).unwrap();
            assert_eq!(restored.site, Some(site));
        }
        assert_eq!(
            make(2, 0, 12, Vec3::ZERO).unwrap().resolve(get),
            Err(Error::Capacity)
        );
    }
}
