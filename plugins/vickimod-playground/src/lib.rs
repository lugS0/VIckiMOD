//! Validation-only consumer. Only the synchronized save component persists.
mod automation;
mod bridge;
mod collection;
mod controls;
mod entities;
mod experiments;
mod host;
mod lab;
mod look;
mod native_provider;
mod objects;
mod observations;
mod payment;
mod permit;
mod placement_checkout;
mod placements;
mod props;
mod sites;
use serde_json::{Value, json};
mod travel;
mod vehicle;
use bridge::{Action, Worker, utc};
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, Ordering::*},
    time::{Duration, Instant},
};
use vicki_mod_api::{GameEventV1, Host, HostV1, LOAD_OBSERVED, OK, READY, SHUTDOWN};
use vickimod_sdk::{
    abi::*,
    economy::Economy,
    math::Vec3,
    world::{Frame, Station},
};
const CHANNEL: u32 = 0x56494d50;
static LIVE: Mutex<Option<Play>> = Mutex::new(None);
static TRANSITION: AtomicBool = AtomicBool::new(false);
static CLOSED: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Clone)]
struct Ack {
    id: String,
    result: &'static str,
}
#[derive(Serialize)]
struct Sample {
    diagnostics: Value,
    seq: u64,
    utc_ms: u64,
    ready: bool,
    host: Option<host::Clock>,
    frame: Option<Frame>,
    changes: Vec<&'static str>,
    status: &'static str,
    ack: Option<Ack>,
    station: Option<Vec3>,
    label: bool,
    balances: Option<[i64; 3]>,
    debit: Option<(u32, u32, u32, i64, [i64; 2])>,
    bag: Vec<(u32, i64)>,
    route_points: Option<u32>,
    posting: Option<Value>,
    settlement: Option<Value>,
    loot: Option<Vec<Value>>,
    loot_observation: Option<vickimod_sdk::loot_spawn::Observation>,
    experiment: Option<Value>,
    payment: Option<Value>,
    pickup: Option<Value>,
    world_loot: Option<Value>,
    inventory_tree: Option<Value>,
    save: Value,
}
struct Play {
    api: &'static VickiModCoreApiV1,
    worker: Worker,
    observer: Option<host::Observer>,
    economy: Option<Economy>,
    last: Option<Frame>,
    changes: Vec<&'static str>,
    seq: u64,
    next: Instant,
    selected: usize,
    station: Option<Station>,
    focus: controls::Focus,
    demo: vehicle::Demo,
    lab: lab::Lab,
    payments: payment::Payments,
    permit: permit::Booth,
    objects: objects::Scene,
    pair: entities::Pair,
    placements: placements::Lab,
    props: props::Scene,
    collection: collection::Collection,
    travel: travel::Travel,
    sites: sites::Lab,
    tests: experiments::Tests,
    automation: bool,
    // Registry slots survive hide. Reuse one descriptor for the entire run.
    previous_area: Option<vickimod_sdk::native_map::MapArea>,
    menus_open: bool,
    reset_seq: u64,
    status: &'static str,
    ack: Option<Ack>,
}
fn tab_input(api: &VickiModCoreApiV1, channel: u32) -> DevInspectorInputV1 {
    let mut input = DevInspectorInputV1::default();
    // SAFETY: Core copies the current state into caller-owned storage.
    unsafe {
        (api.poll_dev_inspector)(channel, &mut input);
    }
    input
}
fn tab_active(i: &DevInspectorInputV1) -> bool {
    i.inspector_open && i.is_active_tab && !i.f10_menu_open
}
fn only_confirm(i: &DevInspectorInputV1) -> bool {
    i.nav_confirm && !i.nav_up && !i.nav_down && !i.nav_left && !i.nav_right && !i.nav_back
}
fn publish_tab(
    api: &VickiModCoreApiV1,
    channel: u32,
    name: &str,
    status: &str,
    rows: &str,
    selected: usize,
) {
    // SAFETY: the inspector copies these strings before returning.
    unsafe {
        (api.publish_dev_inspector)(
            channel,
            name.as_ptr().cast(),
            name.len(),
            status.as_ptr().cast(),
            status.len(),
            rows.as_ptr().cast(),
            rows.len(),
            selected,
            c"".as_ptr(),
            0,
        );
    }
}

impl Play {
    fn clear(&mut self) {
        self.lab.result = None;
        self.lab.plan = None;
        if let Some(point) = self.station.take() {
            point.clear(self.api);
        }
    }
    fn notify(&self) -> &'static str {
        let msg = host::label().unwrap_or("Playground test");
        if unsafe { (self.api.post_hud_notification)(msg.as_ptr().cast(), msg.len()) } {
            "HUD message queued"
        } else {
            "HUD unavailable"
        }
    }
    fn action(&mut self, act: Action, f: Frame) -> &'static str {
        if self.placements.active()
            && matches!(
                act,
                Action::Spawnpair
                    | Action::Restorepair
                    | Action::Streampair
                    | Action::Spawnobject
                    | Action::Spawncustom
                    | Action::Spawncase
                    | Action::Spawnsupply
                    | Action::Restoreobject
                    | Action::Permitcash
                    | Action::Permitbank
                    | Action::Permitentry
                    | Action::Reviewcash
                    | Action::Reviewbank
            )
        {
            return "Clear named placements first";
        }
        if self.sites.physical_active() && matches!(act, Action::Mark | Action::Bagpreview) {
            return "Finish physical loot first";
        }
        match act {
            Action::ToSite
            | Action::ToCoordinates
            | Action::ToWaypoint
            | Action::SetWaypoint
            | Action::Return => "Missing travel request",
            Action::Ping => "pong",
            Action::Loadplacements
            | Action::Clearplacements
            | Action::Inspectplacement
            | Action::Openplacement => "Missing placement request",
            Action::Survey | Action::Bagpreview => {
                if self.busy() || !experiments::safe(f) {
                    return "Wait for idle outdoor free roam";
                }
                self.tests.act(act, f)
            }
            Action::Spawnobject
            | Action::Spawnpair
            | Action::Streampair
            | Action::Stopstream
            | Action::Inspectleft
            | Action::Inspectright
            | Action::Moveleft
            | Action::Consumeleft
            | Action::Respawnleft
            | Action::Keeppair
            | Action::Restorepair
            | Action::Removepair
            | Action::Forgetpair
            | Action::Spawncustom
            | Action::Spawncase
            | Action::Spawnsupply
            | Action::Moveobject
            | Action::Thawobject
            | Action::Freezeobject
            | Action::Inspectobject
            | Action::Removeobject
            | Action::Openobject
            | Action::Keepobject
            | Action::Restoreobject
            | Action::Forgetobject
            | Action::Spawncrates
            | Action::Permitentry
            | Action::Keepjewels
            | Action::Site1
            | Action::Site2
            | Action::Site3
            | Action::Site4
            | Action::Spawnvehicle
            | Action::Removevehicle
            | Action::Entervehicle
            | Action::Exitvehicle
            | Action::Watchdrop
            | Action::Focus
            | Action::Spawncrate
            | Action::Inspectcrate
            | Action::Clearcrate
            | Action::Reviewcash
            | Action::Reviewbank
            | Action::Permitcash
            | Action::Permitbank
            | Action::Permitcancel
            | Action::Keeppropa
            | Action::Keeppropb
            | Action::Weedpreview
            | Action::Billspreview
            | Action::Previewclear
            | Action::Placeapproach
            | Action::Placecase
            | Action::Placeloose
            | Action::Inspectsite
            | Action::Lookleft
            | Action::Lookright
            | Action::Lookup
            | Action::Lookdown
            | Action::Spawnprop
            | Action::Spawnbag
            | Action::Keepbag
            | Action::Keepprop
            | Action::Showprop
            | Action::Forgetprop
            | Action::Takebag
            | Action::Inspectprop
            | Action::Collectprop
            | Action::Clearprop
            | Action::Collectsite
            | Action::Clearsite
            | Action::Approachsite
            | Action::Addunit
            | Action::Removeunit
            | Action::Credit1
            | Action::Credit5
            | Action::Credit25
            | Action::Debit1
            | Action::Debit5
            | Action::Debit25 => self.automated(act, f),
            Action::Sample => {
                self.changes.push("sample");
                "Sample captured"
            }
            Action::Clear => {
                self.clear();
                "Marker cleared"
            }
            Action::Notify => self.notify(),
            Action::Mark => {
                if self.collection.active_pickup() {
                    return "Finish the pickup first";
                }
                if f.mission || f.interior || f.vehicle.is_some() {
                    return "Stand outdoors on foot in free roam";
                }
                self.clear();
                let Some(p) = Station::new(CHANNEL, 1, f.ahead(6.)) else {
                    return "Invalid placement";
                };
                let area = self
                    .previous_area
                    .map_or_else(|| p.area.show(), |prev| prev.replace(&p.area));
                if matches!(
                    area,
                    vickimod_sdk::native_map::AreaStatus::Created
                        | vickimod_sdk::native_map::AreaStatus::Queued
                ) {
                    self.previous_area = Some(p.area);
                }
                self.station = Some(p);
                match area {
                    vickimod_sdk::native_map::AreaStatus::Created
                    | vickimod_sdk::native_map::AreaStatus::Queued => {
                        "Station placed with map area"
                    }
                    _ => "Station placed, map unavailable",
                }
            }
        }
    }
    fn busy(&self) -> bool {
        self.placements.paying() || self.other_busy()
    }
    fn other_busy(&self) -> bool {
        self.focus.active()
            || self.travel.busy()
            || self.menus_open
            || self.permit.active()
            || self.collection.active_pickup()
            || self.payments.in_progress()
            || self.demo.busy()
            || self.sites.armed()
            || self.sites.physical_busy()
            || self.station.is_some()
            // A pass's own pending bank trial must not cancel its review.
            || !self.placements.paying() && self
                .economy
                .as_ref()
                .and_then(Economy::bank_trial)
                .is_some_and(|t| {
                    matches!(
                        t.status,
                        vickimod_sdk::buckme::PREVIEW | vickimod_sdk::buckme::PENDING
                    )
                })
    }
    fn update(&mut self, clock: GameClockSnapshot) {
        let now = Instant::now();
        let current = Frame::read(self.api, clock);
        let switched = TRANSITION.swap(false, AcqRel);
        if switched || (self.last.is_some() && current.is_none()) {
            self.clear();
            self.demo.reset();
            self.last = None;
            self.changes.clear();
            self.changes.push("world_reset");
            self.status = "Context changed";
            self.ack = None;
        }
        let input = tab_input(self.api, CHANNEL);
        self.menus_open = input.inspector_open || input.f10_menu_open;
        let active = tab_active(&input);
        if switched || current.is_none() {
            self.collection.reset(self.api);
        }
        let mut changed = switched;
        changed |= self.payments.tick(self.api, current, switched);
        changed |= self.collection.tick(self.api, current);
        changed |= self.sites.tick(
            self.api,
            current,
            clock.valid.then_some(clock.epoch_seconds),
            switched,
            self.collection.active_pickup() || self.permit.active() || self.placements.paying(),
            self.station.is_some()
                || self.payments.in_progress()
                || self.permit.active()
                || self.placements.paying(),
        );
        changed |= self.permit.tick(
            self.api,
            current,
            switched,
            input.inspector_open,
            input.f10_menu_open
                || self.placements.active()
                || self.collection.active_pickup()
                || self.payments.in_progress()
                || self.station.is_some()
                || self.sites.physical_active()
                || self.sites.armed(),
        );
        if self.collection.active_pickup() && self.station.is_some() {
            self.clear();
        }
        let invalid = switched
            || self
                .last
                .zip(current)
                .is_some_and(|(a, b)| a.actor != b.actor);
        changed |= self.travel.tick(current, invalid, self.menus_open, now);
        if self.automation {
            changed |= self.object_tick(current, invalid, switched);
            changed |= self.entity_tick(current, invalid, switched, now);
            changed |= self.placement_tick(current, invalid, now);
        }
        changed |= self.props.tick(current, invalid);
        changed |= self.props.interact(
            self.api,
            current,
            !self.busy() && !self.sites.physical_active() && !invalid,
        );
        changed |= self.focus.tick(
            !invalid
                && !self.menus_open
                && !self.permit.active()
                && current.is_some_and(experiments::safe),
            now,
        );
        changed |= self.tests.tick(
            self.api,
            current,
            invalid,
            self.collection.active_pickup() || self.payments.in_progress(),
        );
        let mut invalidate = switched || self.last.is_none();
        if let Some(f) = current {
            if let Some(last) = self.last {
                if last != f && self.changes.len() < 24 {
                    self.changes.extend(f.changes(&last));
                }
                if last.actor != f.actor || (!last.mission && f.mission) {
                    invalidate = true;
                    self.clear();
                    self.demo.reset();
                }
            } else {
                self.changes.push("world_ready");
            }
            self.last = Some(f);
            if let Some(status) = self.demo.poll(self.api, f) {
                self.status = status;
                changed = true;
            }
            if !active || input.nav_up || input.nav_down || input.nav_back {
                self.demo.disarm();
            }
            if active {
                if input.nav_up {
                    self.selected = (self.selected + 9) % 10;
                    changed = true;
                }
                if input.nav_down {
                    self.selected = (self.selected + 1) % 10;
                    changed = true;
                }
                if self.selected == 8 && input.nav_left != input.nav_right {
                    self.lab.adjust(input.nav_right);
                    changed = true;
                }
                if input.nav_confirm && !input.nav_left && !input.nav_right && !input.nav_back {
                    changed = true;
                    self.status = match self.selected {
                        0 => self.action(Action::Mark, f),
                        1 => self.action(Action::Clear, f),
                        2 => self.action(Action::Notify, f),
                        3 => self.action(Action::Sample, f),
                        4 => self.demo.create(self.api, f),
                        5 => self.demo.remove(self.api, f),
                        _ => self.experiment(f),
                    };
                }
            }
            if invalidate {
                self.reset_seq = self.seq;
            }
            if let Some(cmd) = self.worker.request(self.seq) {
                let result = if cmd.seq <= self.reset_seq {
                    "World changed"
                } else if cmd
                    .placement
                    .is_some_and(|n| n != self.sites.selected_physical())
                {
                    "Placement changed"
                } else if matches!(
                    cmd.action,
                    Action::Loadplacements
                        | Action::Clearplacements
                        | Action::Inspectplacement
                        | Action::Openplacement
                ) {
                    self.placement_action(cmd.action, cmd.name.as_deref(), f)
                } else if cmd.actor.is_some() {
                    self.request_travel(&cmd, f)
                } else {
                    self.action(cmd.action, f)
                };
                self.ack = Some(Ack { id: cmd.id, result });
                self.status = result;
                changed = true;
            }
            if let Some(p) = &self.station {
                let enabled = !input.inspector_open
                    && !input.f10_menu_open
                    && f.vehicle.is_none()
                    && !f.mission;
                if p.interact(
                    self.api,
                    f.position,
                    enabled,
                    if self.lab.plan.is_some() {
                        "~INPUT_LOOT~ Test loot preview"
                    } else {
                        "~INPUT_LOOT~ Test playground"
                    },
                ) {
                    self.status = self.notify();
                    if self.lab.plan.is_some() {
                        self.changes.push("preview_interaction");
                    }
                    self.changes.push("station_interaction");
                    changed = true;
                }
            }
        }
        if !changed && now < self.next {
            return;
        }
        self.next = now + Duration::from_millis(150);
        self.seq += 1;
        let host = self.observer.as_ref().and_then(|s| s.read());
        let economy = self
            .economy
            .as_ref()
            .and_then(|api| api.snapshot())
            .filter(|v| current.is_some_and(|f| v.accounts.actor == u32::from(f.actor)));
        let balances = economy.map(|v| {
            [
                v.accounts.cash.balance,
                v.accounts.chequing.balance,
                v.accounts.savings.balance,
            ]
        });
        let bag = economy
            .and_then(|v| v.bag)
            .map(|b| {
                b.contents()
                    .unwrap_or_default()
                    .iter()
                    .map(|s| (s.item, s.count))
                    .collect()
            })
            .unwrap_or_default();
        let debit = self
            .economy
            .as_ref()
            .and_then(|api| api.last_debit())
            .filter(|d| current.is_some_and(|f| u32::from(f.actor) == d.actor))
            .and_then(|d| Some((d.transaction, d.method, d.reason, d.amount()?, d.parts)));
        let route_points = vickimod_sdk::features::services().and_then(|svc| {
            let mut line = vickimod_sdk::features::RouteLine::default();
            (svc.route_line)(&mut line).then_some(line.count)
        });
        let posting = self
            .economy
            .as_ref()
            .and_then(Economy::last_posting)
            .filter(|d| {
                economy.is_some_and(|v| {
                    v.accounts.actor == d.actor && v.accounts.chequing.balance == d.after
                })
            })
            .map(lab::posting);
        let settlement=economy.and_then(|v|v.settlement).map(|s|json!({
            "kind":s.kind,"transaction":s.transaction,"before":s.before,"after":s.after,"reports":s.reports
        }));
        let loot=economy.and_then(|v|v.bag).map(|b|b.contents().unwrap_or_default().iter().map(|s|{
            let item=self.economy.as_ref().and_then(|api|api.item(s.item));
            json!({"id":s.item,"count":s.count,"name":item.as_ref().and_then(|v|v.name()),"category":item.map(|v|v.category)})
        }).collect());
        let loot_observation = vickimod_sdk::loot_spawn::observe()
            .filter(|o| current.is_some_and(|f| u32::from(f.actor) == o.actor));
        let mut experiment = self.lab.result.clone();
        if let Some(trial) = self
            .economy
            .as_ref()
            .and_then(Economy::bank_trial)
            .filter(|t| current.is_some_and(|f| u32::from(f.actor) == t.actor))
        {
            let value = json!(trial);
            if let Some(e) = experiment.as_mut() {
                e["bank_trial"] = value;
            } else {
                experiment =
                    Some(json!({"type":"bank_trial","status":trial.status,"details":value}));
            }
        }
        if let (Some(plan), Some(result)) = (&self.lab.plan, &mut experiment) {
            result["matches_carried"] =
                json!(economy.and_then(|v| v.bag).map(|b| plan.matches_bag(&b)));
        }
        let mut diagnostics =
            self.tests
                .evidence(self.busy(), self.payments.merchants(), self.automation);
        if self.automation {
            diagnostics["vehicle_demo"] = self.demo.evidence();
            diagnostics["gesture"] = json!(controls::gesture(0));
            diagnostics["focus"] = self.focus.evidence();
        }
        diagnostics["travel"] = self.travel.evidence();
        if self.automation {
            diagnostics["object"] = self.objects.evidence();
            diagnostics["entities"] = self.pair.evidence();
            diagnostics["placements"] = self.placements.evidence(current);
        }
        diagnostics["props"] = self.props.evidence();
        diagnostics["permit"] = self.permit.evidence();
        diagnostics["physical"] = self.sites.physical_evidence(self.automation);
        diagnostics["input_blocked"] = json!(self.menus_open);
        if let Some(f) = current {
            if self.automation {
                diagnostics["nearby"] = json!(vickimod_sdk::loot::nearby::observe(
                    f.position,
                    u32::from(f.actor)
                ));
                diagnostics["camera"] = json!({
                    "ticket":look::pulse(0),
                    "space":"director_local",
                    "position":vickimod_sdk::loot::nearby::camera(),
                });
            }
            diagnostics["interactions"] = observations::interactions();
            diagnostics["rendering"] = observations::rendering();
        }
        let sample = Sample {
            diagnostics,
            payment: self.payments.evidence(),
            pickup: self.collection.evidence(),
            world_loot: self.sites.evidence(),
            inventory_tree: sites::tree(current),
            save: observations::snapshot(),
            posting,
            settlement,
            loot,
            loot_observation,
            experiment,
            seq: self.seq,
            utc_ms: utc(),
            ready: current.is_some() && host.is_some(),
            frame: current,
            host,
            changes: std::mem::take(&mut self.changes),
            ack: self.ack.clone(),
            status: self.status,
            station: self.station.as_ref().map(|p| p.position),
            label: host::label().is_some(),
            balances,
            bag,
            debit,
            route_points,
        };
        self.publish(&sample);
        self.worker.send(sample);
    }
    fn publish(&self, s: &Sample) {
        let frame = s.frame.map_or_else(
            || "Waiting for player".into(),
            |f| {
                let actor = if f.actor == 0 { "Lucia" } else { "Jason" };
                let mode = if f.vehicle.is_some() {
                    "Vehicle"
                } else if f.interior {
                    "Interior"
                } else {
                    "On foot"
                };
                format!(
                    "{actor}  {mode}  Wanted {}  {:02}:{:02}",
                    f.wanted, f.time[0], f.time[1]
                )
            },
        );
        let distance = self
            .station
            .as_ref()
            .zip(s.frame)
            .map(|(p, f)| format!("  {:.1} m", p.distance(f.position)))
            .unwrap_or_default();
        let count = self.lab.count();
        let rows = format!(
            "Place station 6 m ahead{distance}\nClear station\nShow notification\nCapture sample\nSpawn last vehicle (confirm twice)\nRemove demo vehicle\nPreview weed prop\nPreview empty bag\nPreview bag  L/R  Weed x{count}, bills x1, jewelry x1\nPreview copy of held bag\n{frame}"
        );
        let name = "Playground";
        unsafe {
            (self.api.publish_dev_inspector)(
                CHANNEL,
                name.as_ptr().cast(),
                name.len(),
                self.status.as_ptr().cast(),
                self.status.len(),
                rows.as_ptr().cast(),
                rows.len(),
                self.selected,
                c"".as_ptr(),
                0,
            );
        }
    }
}
unsafe extern "system" fn tick(_: *mut c_void, clock: *const GameClockSnapshot) {
    if CLOSED.load(Acquire) {
        return;
    }
    if let Some(clock) = unsafe { clock.as_ref() }
        && let Some(mut lock) = LIVE.try_lock()
        && let Some(state) = lock.as_mut()
    {
        state.update(*clock);
    }
}
unsafe extern "system" fn transition(_: *mut c_void, raw: *const GameEventV1) {
    // SAFETY: host owns the callback record for this call only.
    if let Ok(event) = unsafe { GameEventV1::from_raw(raw) } {
        observations::record(event);
        if event.kind == LOAD_OBSERVED {
            TRANSITION.store(true, Release);
        }
    }
}
unsafe extern "system" fn lifecycle(raw: *mut c_void, event: u32) {
    if event == SHUTDOWN {
        CLOSED.store(true, Release);
        if let Some(mut p) = LIVE.lock().take() {
            p.tests.clear();
        }
        return;
    }
    if event != READY || CLOSED.load(Acquire) {
        return;
    }
    let Some((dir, session)) = bridge::profile() else {
        return;
    };
    if vickimod_sdk::loaded_mods_root("vickimod_core.dll").and_then(|p| p.canonicalize().ok())
        != dir.parent().map(|p| p.join("mods"))
    {
        return;
    }
    let raw = raw.cast::<HostV1>();
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return;
    };
    let Ok(api) = (unsafe { connect_core_from_plugin(tick as *const () as *const c_void) }) else {
        host.log(3, "Playground needs VIckiMOD Core v7");
        return;
    };
    let Some(worker) = Worker::start(dir, session) else {
        return;
    };
    if let Ok(events) = host.game_events()
        && events.capabilities & LOAD_OBSERVED != 0
    {
        let mut token = 0;
        unsafe {
            (events.subscribe)(
                host.context(),
                events.capabilities & observations::MASK,
                Some(transition),
                std::ptr::null_mut(),
                &mut token,
            );
        }
    }
    let play = Play {
        api,
        worker,
        observer: host::Observer::connect(unsafe { &*raw }),
        economy: Economy::resolve(),
        last: None,
        changes: vec![],
        seq: 0,
        next: Instant::now(),
        selected: 0,
        station: None,
        focus: controls::Focus::default(),
        demo: Default::default(),
        lab: Default::default(),
        payments: payment::Payments::new(),
        permit: permit::Booth::new(),
        objects: Default::default(),
        pair: Default::default(),
        placements: Default::default(),
        props: props::Scene::connect(unsafe { &*raw }),
        collection: Default::default(),
        travel: travel::Travel::default(),
        sites: sites::Lab::new(),
        tests: Default::default(),
        automation: std::env::var("VICKIMOD_PLAYGROUND_AUTOMATION").as_deref() == Ok("1"),
        previous_area: None,
        menus_open: false,
        reset_seq: 0,
        status: "Up / Down and Enter",
        ack: None,
    };
    *LIVE.lock() = Some(play);
    let callbacks = PluginVTableV1 {
        abi_version: VICKIMOD_CORE_ABI_VERSION,
        name_ptr: c"vickimod_playground".as_ptr(),
        user_data: std::ptr::null_mut(),
        on_tick: Some(tick),
        on_save_slot_changed: None,
        on_shutdown: None,
    };
    let ok = if sites::enabled() {
        vickimod_sdk::save_events::registration()
            .is_some_and(|register| unsafe { register(&callbacks, sites::restore, sites::capture) })
    } else {
        unsafe { (api.register_plugin)(&callbacks) }
    };
    if ok {
        host.log(1, "VIckiMOD Playground registered");
    } else {
        LIVE.lock().take();
        host.log(3, "Playground registration failed");
    }
}
/// # Safety
/// Called by VIcki with a process-lifetime immutable host v1 table.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_plugin_init_v1(raw: *const HostV1) -> bool {
    if bridge::profile().is_none() {
        return true;
    }
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    let Ok(events) = host.lifecycle() else {
        return false;
    };
    let mut token = 0;
    unsafe {
        (events.subscribe)(
            host.context(),
            READY | SHUTDOWN,
            Some(lifecycle),
            raw.cast_mut().cast(),
            &mut token,
        ) == OK
    }
}
