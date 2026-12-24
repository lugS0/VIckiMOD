//! VIcki lifecycle and synchronized saves. No private Core entry points.
use super::*;
use std::{
    ffi::{c_char, c_void},
    sync::Mutex,
    time::Instant,
};
use vicki_mod_api::{Host, HostV1, OK, READY, SHUTDOWN};
use vickimod_sdk::{
    abi::{self, DevInspectorInputV1, GameClockSnapshot, PluginVTableV1, VickiModCoreApiV1},
    save_events,
    world::{Interaction, Station},
};

const CHANNEL: u32 = 0xec00_0031;
const SETTLE: Duration = Duration::from_secs(4);
// Restore can expose a transient on-foot position before the saved vehicle
// is attached. Require consecutive eligible frames before streaming begins.
fn settled(remaining: &mut Duration, eligible: bool, elapsed: Duration) -> bool {
    if remaining.is_zero() {
        return true;
    }
    *remaining = if eligible && !elapsed.is_zero() && elapsed < Duration::from_secs(1) {
        remaining.saturating_sub(elapsed)
    } else {
        SETTLE
    };
    remaining.is_zero()
}

#[derive(PartialEq)]
struct Observation {
    stage: u32,
    serial: u64,
    prompt: bool,
    owner: Option<u8>,
    checkout: bool,
    locked: bool,
    consumed: bool,
    delivery: Option<u64>,
    bag: (u32, bool, u32),
}

static GAME: Mutex<Option<Game>> = Mutex::new(None);
struct Game {
    api: &'static VickiModCoreApiV1,
    props: &'static native_objects::Entities,
    bags: &'static physical::ApiV1,
    shop: Shop,
    loaded: bool,
    last: Instant,
    station: Option<Station>,
    prior: Option<Observation>,
    settling: Duration,
}

impl Game {
    fn clear(&mut self) {
        if let Some(s) = self.station.take() {
            s.clear(self.api)
        }
    }
    fn tick(&mut self, clock: GameClockSnapshot, host: &Host<'_>) {
        if !self.loaded {
            return;
        }
        let mut input = DevInspectorInputV1::default();
        // SAFETY: Core writes the supplied local record synchronously.
        unsafe { (self.api.poll_dev_inspector)(CHANNEL, &mut input) };
        let frame = Frame::read(self.api, clock).filter(|f| {
            !input.inspector_open
                && !input.f10_menu_open
                && f.actor <= 1
                && !f.interior
                && !f.mission
                && !f.clock_paused
                && f.wanted == 0
                && f.vehicle.is_none()
        });
        let now = Instant::now();
        let elapsed = now.duration_since(self.last);
        self.last = now;
        if !settled(&mut self.settling, frame.is_some(), elapsed) {
            return;
        }
        let dt = elapsed.min(Duration::from_millis(250));
        self.shop.update(self.props, frame.map(|f| f.position), dt);
        let current = frame.filter(|f| f.velocity.length() < 1.);
        let snap = self.shop.world.entities()[0].snapshot();
        if let Some(f) = current
            && let Some(label) = self.shop.prompt(f)
        {
            if self
                .station
                .as_ref()
                .is_none_or(|s| s.position.distance(snap.position) > 0.05)
            {
                if let Some(old) = self.station.take() {
                    old.clear(self.api);
                }
                self.station = Station::new(CHANNEL, 1, snap.position).and_then(|s| {
                    s.styled(
                        1,
                        10,
                        1.2,
                        self.shop.site.placement.radius,
                        Duration::from_secs(86_400),
                    )
                });
            }
            if self.station.as_ref().is_some_and(|s| {
                s.interact_with(self.api, f.position, true, Interaction::Loot, label)
            }) {
                let text = self.shop.interact(f, self.bags);
                self.clear();
                host.log(1, text);
                // SAFETY: the message is static and Core copies it synchronously.
                unsafe { (self.api.post_hud_notification)(text.as_ptr().cast(), text.len()) };
            }
        } else {
            self.clear();
        }
        let mut bag = (0, false, 0);
        let delivery = self.shop.delivery.as_ref().map(|d| d.id);
        if let Some(id) = delivery {
            let b = (self.bags.read)();
            if let Some(offer) = self.shop.handoff(current, b) {
                physical::handoff(offer);
            }
            if b.serial == id && Some(b.manifest) == self.shop.site.manifest() {
                bag = (b.status, b.bound, physical::handoff_status(id));
            }
        }
        let state = self.shop.state;
        let observation = Observation {
            stage: snap.stage,
            serial: snap.serial,
            prompt: self.station.is_some(),
            owner: state.owner(),
            checkout: self.shop.order.is_some(),
            locked: state.locked(),
            consumed: state.consumed(),
            delivery,
            bag,
        };
        if self.prior.as_ref() == Some(&observation) {
            return;
        }
        let message = format!(
            "VIckiMOD Workshop model={:016x} stage={} serial={} prompt={} owner={:?} checkout={} locked={} consumed={} delivery={:?} bag={:?}",
            self.shop.site.placement.model,
            native_objects::phase(snap.stage),
            snap.serial,
            observation.prompt,
            observation.owner,
            observation.checkout,
            observation.locked,
            observation.consumed,
            delivery,
            bag
        );
        host.log(1, &message);
        self.prior = Some(observation);
    }
}

unsafe extern "system" fn tick(raw: *mut c_void, clock: *const GameClockSnapshot) {
    // SAFETY: Core passes our registered VIcki host pointer and tick snapshot.
    if let Ok(host) = unsafe { Host::from_raw(raw.cast()) }
        && let Some(clock) = unsafe { clock.as_ref() }
        && let Ok(mut state) = GAME.try_lock()
        && let Some(game) = state.as_mut()
    {
        game.tick(*clock, &host);
    }
}

unsafe extern "system" fn restore(_: *const c_char, data: *const u8, len: usize) -> bool {
    let Ok(mut slot) = GAME.lock() else {
        return false;
    };
    let Some(game) = slot.as_mut() else {
        return false;
    };
    game.loaded = false;
    game.clear();
    game.prior = None;
    game.settling = SETTLE;
    game.last = Instant::now();
    // Only an empty component means a fresh world. Never treat corrupted
    // JSON as unowned or restock a consumed drop.
    let saved = if len == 0 {
        None
    } else {
        if data.is_null() || len > 4096 {
            return false;
        }
        // SAFETY: Core provides this borrowed byte slice for the callback.
        let Some(Some(record)) = (unsafe { save_events::decode::<Option<Saved>>(data, len) })
        else {
            return false;
        };
        Some(record)
    };
    game.loaded = game.shop.restore(saved);
    game.loaded
}
unsafe extern "system" fn capture(emit: save_events::Emit, ctx: *mut c_void) -> bool {
    let Ok(slot) = GAME.lock() else { return false };
    let Some(game) = slot.as_ref().filter(|g| g.loaded) else {
        return false;
    };
    // SAFETY: Core supplies a synchronous receiver and matching context.
    unsafe { save_events::encode(&game.shop.saved(), emit, ctx) }
}

fn enabled() -> bool {
    [
        "VICKIMOD_WORKSHOP",
        "VICKIMOD_BUCKME_UNIT_TEST",
        "VICKIMOD_LOOT_UNIT_TEST",
        "VICKIMOD_ECONOMY_TRACE",
        "VICKIMOD_PHYSICAL_BAG_PROBE",
        "VICKIMOD_PHYSICAL_BAG_FILL",
        "VICKIMOD_PHYSICAL_BAG_HANDOFF",
    ]
    .iter()
    .all(|k| std::env::var(k).as_deref() == Ok("1"))
        && save_events::synchronized()
        && save_events::profile() == Some("7d")
}

fn register(raw: *mut c_void) -> Option<()> {
    // Core also validates the managed copy and session before publishing
    // its entities service. A missing capability disables the entire shop.
    let mods = vickimod_sdk::loaded_mods_root("vickimod_workshop.asi")?
        .canonicalize()
        .ok()?;
    if mods
        != vickimod_sdk::loaded_mods_root("vickimod_core.dll")?
            .canonicalize()
            .ok()?
    {
        return None;
    }
    // SAFETY: tick belongs to this resident plugin.
    let api = unsafe { abi::connect_core_from_plugin(tick as *const () as *const c_void) }.ok()?;
    let props = native_objects::entities()?;
    let bags = physical::resolve()?;
    let register = save_events::registration()?;
    let checkout = Checkout::resolve()?;
    buckme::requests()?;
    let registry = buckme::transaction_types()?;
    let merchant = buckme::TransactionType::new(
        "vickimod_workshop.pass",
        "VIckiMOD Workshop",
        buckme::ICON_STOREFRONT,
    )?;
    let label = (registry.register)(merchant);
    if label == 0 || (registry.lookup)(label) != merchant {
        return None;
    }
    let model = if std::env::var("VICKIMOD_WORKSHOP_STOCK").as_deref() == Ok("1") {
        native_objects::STOCK
    } else {
        provider::model()?
    };
    let shop = Shop::new(site(model)?, checkout, label, trial::bags()?.inspect)?;
    let callbacks = PluginVTableV1 {
        abi_version: abi::VICKIMOD_CORE_ABI_VERSION,
        name_ptr: c"vickimod_workshop".as_ptr(),
        user_data: raw,
        on_tick: Some(tick),
        on_save_slot_changed: None,
        on_shutdown: None,
    };
    *GAME.lock().ok()? = Some(Game {
        api,
        props,
        bags,
        shop,
        loaded: false,
        last: Instant::now(),
        station: None,
        prior: None,
        settling: SETTLE,
    });
    // SAFETY: Core copies the table and all callbacks remain resident.
    if !unsafe { register(&callbacks, restore, capture) } {
        GAME.lock().ok()?.take();
        return None;
    }
    Some(())
}

#[test]
fn restored_vehicle_and_loading_gaps_restart_the_on_foot_delay() {
    let mut remaining = SETTLE;
    let dt = Duration::from_millis(250);
    for interruption in [(false, dt), (true, SETTLE)] {
        for _ in 0..15 {
            assert!(!settled(&mut remaining, true, dt));
        }
        assert!(!settled(&mut remaining, interruption.0, interruption.1));
        assert_eq!(remaining, SETTLE);
    }
    for _ in 0..15 {
        assert!(!settled(&mut remaining, true, dt));
    }
    assert!(settled(&mut remaining, true, dt));
    // After startup even ineligible frames must tick cleanup and settlement.
    assert!(settled(&mut remaining, false, dt));
}

unsafe extern "system" fn lifecycle(raw: *mut c_void, event: u32) {
    if event == SHUTDOWN {
        if let Ok(mut state) = GAME.lock()
            && let Some(mut game) = state.take()
        {
            game.clear();
        }
    } else if event == READY
        && let Ok(host) = unsafe { Host::from_raw(raw.cast()) }
    {
        if register(raw).is_some() {
            host.log(1, "VIckiMOD Workshop registered");
        } else {
            host.log(
                3,
                "VIckiMOD Workshop disabled, required service or model unavailable",
            );
        }
    }
}
/// # Safety
/// VIcki supplies a resident, immutable v1 table for this plugin's lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_plugin_init_v1(raw: *const HostV1) -> bool {
    if !enabled() {
        return true;
    }
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    let Ok(events) = host.lifecycle() else {
        return false;
    };
    let mut token = 0;
    // SAFETY: the table and callback remain resident through shutdown.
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
