//! Physical input arbitration for validation stations. The host only exposes
//! configured Loot and Cancel. No approval bit is accepted from a plugin.
use super::*;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
const LOOT: u32 = 0x41ac83d1;
pub(super) const CHANNELS: [u32; 7] = [
    PERMIT_CHANNEL,
    0xec00_0030, // Named placement inspection, without checkout privileges.
    0xec00_0031, // Standalone workshop example. Only the player confirms in Core.
    0xec00_0007,
    LOOT_TRIAL_CHANNEL,
    0xec00_0016,
    0x56494d50,
];

type Input = unsafe extern "C" fn() -> u64;

#[cfg(windows)]
fn resolve() -> Option<Input> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    if !crate::economy::managed_playground() {
        return None;
    }
    // SAFETY: The validation host remains loaded. The v1 query takes no arguments.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        if module.is_null() {
            return None;
        }
        let sym = GetProcAddress(module, c"vicki_playground_interaction_v1".as_ptr().cast())?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            Input,
        >(sym))
    }
}
#[cfg(not(windows))]
fn resolve() -> Option<Input> {
    None
}
static HOST: LazyLock<Option<Input>> = LazyLock::new(resolve);
pub(super) fn enabled() -> bool {
    HOST.is_some()
}
fn bits() -> u64 {
    if crate::dev_overlay::menu_open() {
        return 0;
    }
    // SAFETY: resolved only on the versioned managed host.
    HOST.map_or(0, |f| unsafe { f() })
}
pub(super) fn caption() -> String {
    let b = bits();
    let primary = (b >> 8) as u8;
    let key = if primary == 0 {
        (b >> 16) as u8
    } else {
        primary
    };
    match (b >> 24) as u8 {
        3 => "Triangle".to_owned(),
        2 => "Y".to_owned(),
        _ if key.is_ascii_alphanumeric() => format!("{} / Y", key as char),
        _ => match key {
            32 => "Space / Y".into(),
            13 => "Enter / Y".into(),
            9 => "Tab / Y".into(),
            0 => "Y".into(),
            _ => format!("VK {key:02X} / Y"),
        },
    }
}

pub(super) fn cancel_label() -> &'static str {
    let b = bits();
    match (b >> 24) as u8 {
        3 => "Circle",
        2 => "B",
        _ if [(b >> 8) as u8, (b >> 16) as u8].contains(&8) => "B",
        _ => "Backspace / B",
    }
}
fn watches(ch: &PluginUiChannel) -> bool {
    ch.watched.iter().any(|w| w.action_hash == LOOT)
}
pub(super) fn selected(ui: &UiBridgeState) -> Option<u32> {
    if ui
        .channels
        .iter()
        .any(|(id, ch)| !CHANNELS.contains(id) && watches(ch))
    {
        return None;
    }
    CHANNELS.into_iter().find(|id| {
        ui.channels.get(id).is_some_and(|ch| {
            watches(ch) && ch.prompt.starts_with("~INPUT_LOOT~ ") && !ch.indicators.is_empty()
        })
    })
}

#[derive(Default)]
struct Latch {
    owner: Option<(u32, String)>,
    bits: u64,
    released: bool,
}
impl Latch {
    fn poll(&mut self, owner: Option<(u32, String)>, b: u64) -> (bool, bool) {
        let last = self.bits;
        let same = self.owner == owner
            && owner.is_some()
            && b & 1 != 0
            && last & 1 != 0
            && (last ^ b) & 0xffff00 == 0;
        let cancel = same && last >> 48 != b >> 48;
        let pressed = same
            && !cancel
            && b & 4 == 0
            && self.released
            && (b >> 32) as u16 == ((last >> 32) as u16).wrapping_add(1);
        self.released = b & 7 == 1;
        self.owner = owner;
        self.bits = b;
        (pressed, cancel)
    }
}

static LATCH: LazyLock<Mutex<Latch>> = LazyLock::new(Default::default);
pub(super) fn owner(ui: &UiBridgeState) -> Option<(u32, String)> {
    selected(ui).map(|id| (id, ui.channels[&id].prompt.clone()))
}
pub(super) fn route(ui: &mut UiBridgeState, shown: Option<(u32, String)>) {
    if !enabled() {
        return;
    }
    let b = bits();
    let id = shown.as_ref().filter(|_| shown == owner(ui)).map(|p| p.0);
    let (pressed, cancel) = LATCH.lock().poll(shown.filter(|_| id.is_some()), b);
    for (&channel, ch) in &mut ui.channels {
        if !CHANNELS.contains(&channel) {
            continue;
        }
        for w in ch.watched.iter_mut().filter(|w| w.action_hash == LOOT) {
            let selected = Some(channel) == id && b & 1 != 0;
            let held = selected && b & 2 != 0;
            w.just_released |= w.pressed && !held;
            w.pressed = held;
            w.just_pressed = selected && (w.just_pressed || pressed);
            if channel == PERMIT_CHANNEL
                && let Some(r) = REVIEW.lock().as_mut()
            {
                // Confirmation belongs exclusively to the current reviewed ticket.
                w.just_pressed = false;
                if cancel || b & 1 == 0 || id != Some(channel) {
                    r.cancelled = true
                }
                if selected
                    && pressed
                    && r.ready
                    && ch.prompt.starts_with("~INPUT_LOOT~ Confirm $1 ")
                {
                    r.confirmed = Some(Instant::now());
                }
            }
        }
    }
}

struct Review {
    method: u32,
    actor: u32,
    ticket: u64,
    epoch: u64,
    revision: u64,
    seen: Instant,
    confirmed: Option<Instant>,
    cancelled: bool,
    ready: bool,
}
static REVIEW: Mutex<Option<Review>> = Mutex::new(None);

/// Refresh a manual $1 review. 1 requests a cash quote, 2 a checking
/// preview. 0 drops the session. This function cannot generate input.
#[unsafe(no_mangle)]
pub extern "system" fn vickimod_core_playground_checkout_v1(
    method: u32,
    actor: u32,
    ticket: u64,
) -> u32 {
    if !enabled() {
        return 0;
    }
    if method == 4 {
        return 1;
    }
    let mut lock = REVIEW.lock();
    if method == 0 {
        *lock = None;
        return 0;
    }
    if method == 3 || bits() & 1 == 0 {
        if let Some(r) = lock.as_mut() {
            r.cancelled = true;
        }
        return 3;
    }
    if !matches!(method, 1 | 2) || actor > 1 {
        return 0;
    }
    let now = Instant::now();
    let r = lock.get_or_insert_with(|| Review {
        method,
        actor,
        ticket,
        epoch: crate::dev_overlay::input_epoch(),
        revision: crate::host::economy_revision(),
        seen: now,
        confirmed: None,
        cancelled: false,
        ready: false,
    });
    if r.method != method
        || r.actor != actor
        || (r.ticket != 0 && r.ticket != ticket)
        || r.cancelled
        || r.epoch != crate::dev_overlay::input_epoch()
        || r.revision != crate::host::economy_revision()
        || now.saturating_duration_since(r.seen) >= Duration::from_millis(500)
    {
        r.cancelled = true;
        return 3;
    }
    r.ticket = ticket;
    r.seen = now;
    if r.ready { 2 } else { 1 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Decision {
    Wait,
    Confirm,
    Cancel,
}
impl Review {
    fn sample(
        &mut self,
        actor: Option<u32>,
        ticket: u64,
        amount: i64,
        armed: bool,
        now: Instant,
    ) -> Decision {
        if self.cancelled
            || Some(self.actor) != actor
            || self.ticket != ticket
            || amount != -1
            || now.saturating_duration_since(self.seen) > Duration::from_millis(400)
        {
            self.cancelled = true;
            return Decision::Cancel;
        }
        self.ready = armed && ticket != 0;
        if let Some(at) = self.confirmed.take() {
            if self.ready && now.saturating_duration_since(at) < Duration::from_millis(400) {
                return Decision::Confirm;
            }
            self.cancelled = true;
            return Decision::Cancel;
        }
        Decision::Wait
    }
}
pub(crate) fn decision(
    method: u32,
    actor: Option<u32>,
    ticket: u64,
    amount: i64,
    armed: bool,
) -> Option<Decision> {
    let mut guard = REVIEW.lock();
    let r = guard.as_mut().filter(|r| r.method == method)?;
    if r.epoch != crate::dev_overlay::input_epoch()
        || r.revision != crate::host::economy_revision()
        || bits() & 1 == 0
    {
        r.cancelled = true
    }
    Some(r.sample(actor, ticket, amount, armed, Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_managed_stations_yield_to_one_owner_or_external_plugin() {
        let mut ui = UiBridgeState::default();
        for id in [0xec00_0007, PERMIT_CHANNEL, 22] {
            ui.channels.insert(
                id,
                PluginUiChannel {
                    prompt: "~INPUT_LOOT~ Collect".into(),
                    watched: vec![WatchedActionV1 {
                        action_hash: LOOT,
                        ..Default::default()
                    }],
                    indicators: vec![DoorIndicatorV1::default()],
                },
            );
        }
        assert_eq!(selected(&ui), None);
        ui.channels.remove(&22);
        assert_eq!(selected(&ui), Some(PERMIT_CHANNEL));
        ui.channels.get_mut(&PERMIT_CHANNEL).unwrap().prompt.clear();
        assert_eq!(selected(&ui), Some(0xec00_0007));
    }
    #[test]
    fn isolated_edge_requires_release_and_current_prompt() {
        let mut l = Latch::default();
        let p = || Some((PERMIT_CHANNEL, "Offer".to_string()));
        let c = || Some((PERMIT_CHANNEL, "Confirm".to_string()));
        assert!(!l.poll(p(), 3).0);
        assert!(!l.poll(p(), 1).0);
        assert!(l.poll(p(), 3 + (1 << 32)).0);
        assert!(!l.poll(c(), 3 + (1 << 32)).0);
        assert!(!l.poll(c(), 1 + (1 << 32)).0);
        assert!(l.poll(c(), 3 + (2 << 32)).0);
        assert!(!l.poll(c(), 0).0);
        assert!(!l.poll(c(), 3 + (3 << 32)).0);
        assert!(l.poll(c(), 5 + (1 << 48)).1);
    }
    #[test]
    fn payment_requires_matching_ticket_and_consumes_single_approval() {
        let now = Instant::now();
        let fresh = || Review {
            method: 2,
            actor: 1,
            ticket: 13,
            epoch: 1,
            revision: 1,
            seen: now,
            confirmed: Some(now),
            cancelled: false,
            ready: true,
        };
        let mut r = fresh();
        assert_eq!(r.sample(Some(1), 13, -1, true, now), Decision::Confirm);
        assert_eq!(r.sample(Some(1), 13, -1, true, now), Decision::Wait);
        for (actor, ticket, amount, armed, delay) in [
            (0, 13, -1, true, 0),
            (1, 12, -1, true, 0),
            (1, 13, -2, true, 0),
            (1, 13, -1, false, 0),
            (1, 13, -1, true, 500),
        ] {
            assert_eq!(
                fresh().sample(
                    Some(actor),
                    ticket,
                    amount,
                    armed,
                    now + Duration::from_millis(delay)
                ),
                Decision::Cancel
            );
        }
    }
}
