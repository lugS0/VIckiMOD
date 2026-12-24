use super::*;
use std::{
    ffi::{c_char, c_void},
    path::PathBuf,
    sync::Mutex,
};
use vicki_mod_api::{Host, HostV1, OK, READY, SHUTDOWN};
use vickimod_sdk::{
    abi::{self, DevInspectorInputV1, GameClockSnapshot, PluginVTableV1, VickiModCoreApiV1},
    buckme, save_events,
    world::{Frame, Interaction},
};

struct Game {
    api: &'static VickiModCoreApiV1,
    booth: Booth,
    marker: Option<Station>,
    failed: bool,
}
static GAME: Mutex<Option<Game>> = Mutex::new(None);

impl Game {
    fn clear(&mut self) {
        if let Some(marker) = self.marker.take() {
            marker.clear(self.api);
        }
    }

    fn update(&mut self, frame: Option<Frame>) {
        self.booth.advance();
        let mut input = DevInspectorInputV1::default();
        // SAFETY: Core writes into caller-owned storage for this tick.
        unsafe {
            (self.api.poll_dev_inspector)(CHANNEL, &mut input);
        }
        let mut status = "Stand outdoors on foot in free roam";
        let mut rows = String::new();
        let mut active = false;
        if let Some(f) = frame.filter(|f| {
            !f.interior
                && !f.mission
                && !f.clock_paused
                && f.wanted == 0
                && f.vehicle.is_none()
                && !input.f10_menu_open
        }) {
            let actor = usize::from(f.actor);
            let pressed = input.inspector_open
                && input.is_active_tab
                && input.nav_confirm
                && !input.nav_back
                && !input.nav_left
                && !input.nav_right
                && !input.nav_up
                && !input.nav_down;
            match self.booth.permit(actor) {
                None => status = "Waiting for a valid save",
                Some(Permit::Available) => {
                    if pressed {
                        self.failed = self.booth.buy(actor, f.ahead(2.)).is_none();
                    }
                    status = if self.booth.pending.is_some() {
                        "Review in Money > BuckMe"
                    } else if self.failed {
                        "Offer unavailable. Check balance and test limits"
                    } else {
                        "Personal parking marker"
                    };
                    rows = "Reserve 2 m ahead for $1 from checking".into();
                }
                Some(Permit::Unresolved) => {
                    status = if self.booth.pending.is_some() {
                        "Review in Money > BuckMe"
                    } else {
                        "Unresolved purchase. Do not retry"
                    }
                }
                Some(Permit::Reserved(point)) => {
                    status = "Parking permit active";
                    let distance = point.distance(f.position);
                    rows = format!("Personal marker   {distance:.1} m");
                    if !input.inspector_open && distance <= 60. {
                        if self.marker.as_ref().is_some_and(|m| m.position != point) {
                            self.clear();
                        }
                        if self.marker.is_none() {
                            self.marker = Station::new(CHANNEL, 1, point);
                        }
                        let Some(marker) = self.marker.as_ref() else {
                            return;
                        };
                        active = true;
                        if marker.interact_with(
                            self.api,
                            f.position,
                            true,
                            Interaction::Context,
                            "Check permit",
                        ) {
                            let message = b"Personal parking permit valid";
                            // SAFETY: Core copies the static message synchronously.
                            unsafe {
                                (self.api.post_hud_notification)(
                                    message.as_ptr().cast(),
                                    message.len(),
                                );
                            }
                        }
                    }
                }
            }
        }
        if !active {
            self.clear();
        }
        // SAFETY: Core copies all text before returning.
        unsafe {
            (self.api.publish_dev_inspector)(
                CHANNEL,
                c"Parking".as_ptr(),
                7,
                status.as_ptr().cast(),
                status.len(),
                rows.as_ptr().cast(),
                rows.len(),
                0,
                c"".as_ptr(),
                0,
            );
        }
    }
}

unsafe extern "system" fn tick(_: *mut c_void, clock: *const GameClockSnapshot) {
    if let Ok(mut state) = GAME.lock()
        && let Some(game) = state.as_mut()
    {
        // SAFETY: Core owns the sample for the duration of this callback.
        let frame = unsafe { clock.as_ref() }.and_then(|c| Frame::read(game.api, *c));
        game.update(frame);
    }
}

unsafe extern "system" fn restore(_: *const c_char, data: *const u8, len: usize) -> bool {
    let Ok(mut state) = GAME.lock() else {
        return false;
    };
    let Some(game) = state.as_mut() else {
        return false;
    };
    game.failed = false;
    // SAFETY: Core supplies a borrowed component valid for this callback.
    game.booth
        .restore(unsafe { save_events::decode(data, len) })
}

unsafe extern "system" fn snapshot(emit: save_events::Emit, ctx: *mut c_void) -> bool {
    let Ok(state) = GAME.lock() else { return false };
    let Some(saved) = state.as_ref().and_then(|g| g.booth.saved.as_ref()) else {
        return false;
    };
    // SAFETY: Core supplied the synchronous receiver and context.
    unsafe { save_events::encode(saved, emit, ctx) }
}

fn validation() -> Option<PathBuf> {
    let token = std::env::var("VICKIMOD_PLAYGROUND_SESSION").ok()?;
    if std::env::var("VICKIMOD_PAYMENT_PERMIT_TEST").as_deref() != Ok("1")
        || !save_events::synchronized()
        || save_events::profile() != Some("7d")
        || token.len() != 32
        || !token.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if exe.file_name()? != "vicki-playground.exe" {
        return None;
    }
    let root = exe.parent()?.parent()?.join("validation-7d");
    for (k, sub) in [
        ("VICKI_VALIDATION_DATA_DIR", "data"),
        ("LARP_DATA_DIR", "data"),
        ("VICKI_VALIDATION_MODS_DIR", "mods"),
        ("LARP_MODS_DIR", "mods"),
    ] {
        if PathBuf::from(std::env::var_os(k)?).canonicalize().ok()? != root.join(sub) {
            return None;
        }
    }
    let mods = root.join("mods");
    (vickimod_sdk::loaded_mods_root("vickimod_permit.asi")?
        .canonicalize()
        .ok()?
        == mods)
        .then_some(mods)
}

fn register() -> Option<()> {
    let mods = validation()?;
    if vickimod_sdk::loaded_mods_root("vickimod_core.dll")?
        .canonicalize()
        .ok()?
        != mods
    {
        return None;
    }
    // SAFETY: tick is a function in this plugin. Core remains loaded throughout.
    let api = unsafe { abi::connect_core_from_plugin(tick as *const () as *const c_void) }.ok()?;
    let checkout = Checkout::resolve()?;
    let registry = buckme::transaction_types()?;
    let ty =
        buckme::TransactionType::new("vickimod_permit.reserve", "Parking Permit", ICON_GARAGE)?;
    let label = (registry.register)(ty);
    if label == 0 || (registry.lookup)(label) != ty {
        return None;
    }
    let register = save_events::registration()?;
    let vtable = PluginVTableV1 {
        abi_version: abi::VICKIMOD_CORE_ABI_VERSION,
        name_ptr: c"vickimod_permit".as_ptr(),
        user_data: std::ptr::null_mut(),
        on_tick: Some(tick),
        on_save_slot_changed: None,
        on_shutdown: None,
    };
    *GAME.lock().ok()? = Some(Game {
        api,
        booth: Booth::new(checkout, label),
        marker: None,
        failed: false,
    });
    // SAFETY: Core copies the table. The plugin remains resident.
    if !unsafe { register(&vtable, restore, snapshot) } {
        GAME.lock().ok()?.take();
        return None;
    }
    Some(())
}

unsafe extern "system" fn lifecycle(_: *mut c_void, event: u32) {
    if event == READY {
        let _ = register();
    } else if event == SHUTDOWN
        && let Ok(mut state) = GAME.lock()
    {
        state.take();
    }
}

/// # Safety
/// VIcki supplies a process-lifetime host table to each resident plugin.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_plugin_init_v1(raw: *const HostV1) -> bool {
    if validation().is_none() {
        return true;
    }
    // SAFETY: the caller supplies a valid v1 table.
    let Ok(host) = (unsafe { Host::from_raw(raw) }) else {
        return false;
    };
    let Ok(events) = host.lifecycle() else {
        return false;
    };
    let mut token = 0;
    // SAFETY: both the host and function remain resident.
    unsafe {
        (events.subscribe)(
            host.context(),
            READY | SHUTDOWN,
            Some(lifecycle),
            std::ptr::null_mut(),
            &mut token,
        ) == OK
    }
}
