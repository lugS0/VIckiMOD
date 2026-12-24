//! Native world interaction for the validation Playground's single loot site.
//! The game owns the button and draws the label. Only its completion edge is
//! forwarded to the station. No direct item, money or simulated input calls.
use super::{UI_STATE, UiBridgeState};
use crate::{
    natives::{Natives, call_native},
    script_context::{self, Context, Owner},
};
use parking_lot::Mutex;
use std::{
    ffi::{CString, c_char},
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*},
    },
};
use vickimod_sdk::{math::Vec3, world::Interaction};

const CHANNEL: u32 = 0xec00_0007;
const PRESS: u64 = 0x8646_6347;
const REGISTER: usize = 0x45050e0;
const GRANT: usize = 0x4502530;
const COMPLETED: usize = 0x44ff740;
const REMOVE: usize = 0x450a950;
// This handler tests the interaction ID against the same resolver as SET_TEXT.
const EXISTS: usize = 0x4503000;
const SET_TEXT: usize = 0x20f48d0;
const NATIVE_LOCK: usize = 0xaad44e0;
const LOCK: usize = 0x4b40;
const UNLOCK: usize = 0x4d9dab0;
const HANDLERS: &[(u64, usize)] = &[
    (0x80354D9FD1E3C19F, REGISTER),
    (0x1E2183CFA8476A5B, GRANT),
    (0xBBCAC00C33D6CC3C, COMPLETED),
    (0x00F6E2618E1D85F7, REMOVE),
    (0xBF3072E0CFFAE89E, EXISTS),
];
// 1.0.2.1. Include the native's RIP-relative lock reference, entry/exit
// calls, packed arguments, per-ID operations and literal command builder.
const CHECKS: &[(usize, u128)] = &[
    (SET_TEXT, 0x8f034fe8d3894838ec83485357565641),
    (0x20f48ee, 0x2830e800000018b900000097840fc085),
    (0x20f491c, 0xe80789480729f8c5000000001047c748),
    (LOCK, 0x481c698b28ec83485355575656415741),
    (UNLOCK, 0xffff00000000b8492a751049ff018b48),
    (REGISTER, 0x0fce89480010798378ec834853555756),
    (0x45050f5, 0x48fbaffa3ce8f98948065cf3e43d8d48),
    (0x4505116, 0x48588b4450508b4440588b284010f8c5),
    (0x450515e, 0x89480189489848084e8b480000e5ede8),
    (0x4505171, 0xb948068b4800898934e95e5f5d5b78c4),
    (EXISTS + 30, 0xb60f084e8b48fc4e1be8e8088b068b48),
    (COMPLETED + 30, 0xb60f084e8b48000186b8e8088b068b48),
    (GRANT + 30, 0xc48348f98948fdbf25a8e8088b068b48),
    (REMOVE + 30, 0xc48348f98948fcfea078e8088b068b48),
];

const OFF: u32 = 0;
const IDLE: u32 = 1;
const WAITING: u32 = 2;
const GRANTED: u32 = 3;
const LATCHED: u32 = 4;
const REMOVING: u32 = 5;
const REFUSED: u32 = 6;
const MISSING: u32 = 7;
static STATUS: AtomicU32 = AtomicU32::new(OFF);
static OWNED: AtomicBool = AtomicBool::new(false);
static EPOCH: AtomicUsize = AtomicUsize::new(1);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

pub(crate) fn status() -> u32 {
    STATUS.load(Acquire)
}

/// Called inside the existing isolated-directory, session and loot-test gate.
pub(crate) fn configure(natives: &Natives, image: &[u8]) {
    // A registered interaction can still be hidden by the title. Keep
    // the PAD path as default until the native completion edge is verified.
    if std::env::var("VICKIMOD_STANDALONE_PROMPT_TEST").as_deref() == Ok("1")
        && std::env::var("VICKIMOD_CONTENT_TEST").as_deref() == Ok("1")
        && image.len() == 0xb06d000
        && HANDLERS
            .iter()
            .all(|&(h, at)| natives.find(h) == Some(at as u32))
        && CHECKS
            .iter()
            .all(|&(at, b)| image.get(at..at + 16) == Some(&b.to_le_bytes()[..]))
    {
        STATUS.store(IDLE, Release);
    }
}

pub(super) fn owns(channel: u32, hash: u32) -> bool {
    channel == CHANNEL && hash == Interaction::Loot.binding().0 && OWNED.load(Acquire)
}

/// Called on world invalidation under the host lock. A script teardown
/// releases its own IDs. Never look up a prior world's ID in a new script.
pub(crate) fn pause() {
    EPOCH.fetch_add(1, AcqRel);
    OWNED.store(false, Release);
}

#[derive(Clone, Debug, PartialEq)]
struct Prompt {
    at: Vec3,
    label: CString,
}

fn desired(ui: &UiBridgeState) -> Option<Prompt> {
    let ch = ui.channels.get(&CHANNEL)?;
    let ([watch], [marker]) = (&ch.watched[..], &ch.indicators[..]) else {
        return None;
    };
    let (hash, token) = Interaction::Loot.binding();
    let label = ch.prompt.strip_prefix(token)?.trim();
    let p = marker.pos;
    if watch.action_hash != hash
        || !watch.suppress_vanilla
        || Interaction::Loot.prompt(label).is_none()
        || !(p.x.abs() < 50000. && p.y.abs() < 50000. && p.z.abs() < 5000.)
        || p == Vec3::ZERO
        || ui.channels.iter().any(|(&id, other)| {
            id != CHANNEL && other.watched.iter().any(|w| w.action_hash == hash)
        })
    {
        return None;
    }
    Some(Prompt {
        at: p,
        label: CString::new(label).ok()?,
    })
}

fn current() -> Option<Prompt> {
    if !crate::host::economy_current() || crate::dev_overlay::is_inspector_blocking_game_pad() {
        return None;
    }
    desired(&UI_STATE.lock())
}

fn arguments(p: Vec3) -> [u64; 11] {
    // Definition, packed XYZ, null entity (16 bytes), zero offset XYZ,
    // no offset, false, zero, false. The handler reads through byte 0x53.
    let xy = u64::from(p.x.to_bits()) | (u64::from(p.y.to_bits()) << 32);
    [PRESS, xy, u64::from(p.z.to_bits()), 0, 0, 0, 0, 0, 0, 0, 0]
}

fn label(ctx: &Context, id: u32, text: &CString) {
    type LockFn = unsafe extern "system" fn(usize);
    type TextFn = unsafe extern "system" fn(u32, *const c_char);
    // SAFETY: configure validates all three functions and the lock address.
    // The title copies the literal into a queued command before returning.
    // No allocation, native handler or Rust callback in the critical section.
    unsafe {
        let lock: LockFn = std::mem::transmute(ctx.base + LOCK);
        let unlock: LockFn = std::mem::transmute(ctx.base + UNLOCK);
        let set: TextFn = std::mem::transmute(ctx.base + SET_TEXT);
        let native = ctx.base + NATIVE_LOCK;
        lock(native);
        set(id, text.as_ptr());
        unlock(native);
    }
}

struct Live {
    owner: Owner,
    id: u32,
    prompt: Prompt,
    // Require a neutral sample on registration and after any wording change.
    // A press started on "Review" cannot also confirm the collection.
    held: Option<bool>,
    removing: bool,
}

impl Live {
    fn latch(&mut self, pressed: bool, ui: &mut UiBridgeState) -> bool {
        if self.removing || desired(ui).as_ref() != Some(&self.prompt) {
            return false;
        }
        let Some(action) = ui
            .channels
            .get_mut(&CHANNEL)
            .and_then(|ch| ch.watched.first_mut())
        else {
            return false;
        };
        let edge = pressed && self.held == Some(false);
        action.just_pressed |= edge;
        action.just_released |= self.held == Some(true) && !pressed;
        action.pressed = pressed;
        self.held = Some(pressed);
        edge
    }
}

#[derive(Default)]
struct State {
    epoch: usize,
    live: Option<Live>,
    log: Option<String>,
    tick: u64,
    pending: Option<u64>,
    retry: u64,
}

impl State {
    fn change(&mut self, next: u32, event: &str) {
        OWNED.store(matches!(next, GRANTED | LATCHED), Release);
        if STATUS.swap(next, AcqRel) != next || next == LATCHED {
            self.log = Some(format!(
                "native_prompt state={next} id={} {event}",
                self.live.as_ref().map_or(0, |p| p.id)
            ));
        }
    }

    fn accepts(&self, key: usize, owner: Owner) -> bool {
        key == self.epoch && self.live.as_ref().is_none_or(|p| p.owner == owner)
    }
}

/// Offer after other script clients. Keep servicing a withdrawal even when
/// the UI channel is now empty. A missed owner cannot monopolize the queue.
pub(super) fn sample(tick: u64) -> Option<String> {
    if status() == OFF {
        return None;
    }
    let mut s = STATE.try_lock()?;
    let epoch = EPOCH.load(Acquire);
    if epoch != s.epoch {
        *s = State {
            epoch,
            ..Default::default()
        };
        s.change(IDLE, "world reset");
    }
    s.tick = tick;
    let wanted = current().is_some();
    if !wanted && s.live.is_none() {
        s.retry = 0;
        s.change(IDLE, "idle");
        return s.log.take();
    }
    if s.live.is_some() && s.pending.is_some_and(|at| tick.saturating_sub(at) >= 120) {
        s.retry = tick + 480;
        s.pending = None;
        s.change(MISSING, "owner unavailable");
    }
    if tick >= s.retry {
        if s.live.is_none() {
            s.change(WAITING, "awaiting script");
        } else if !wanted {
            s.change(REMOVING, "withdrawn");
        }
        if script_context::offer(s.live.as_ref().map(|p| p.owner), epoch, service) {
            s.pending = Some(tick);
        }
    }
    s.log.take()
}

fn service(ctx: &Context, key: usize) {
    let mut s = STATE.lock();
    if key != EPOCH.load(Acquire) || !s.accepts(key, ctx.owner) {
        return;
    }
    s.pending = None;
    let request = current();
    // SAFETY: called exclusively under the verified script context, with
    // handler hashes and per-operation call sites checked by configure.
    let call =
        |handler: usize, args: &[u64]| unsafe { call_native(ctx.base + handler, args)[0] as u32 };
    if let Some(live) = &mut s.live {
        let id = &[u64::from(live.id)];
        if call(EXISTS, id) == 0 {
            s.live = None;
            s.change(IDLE, "released");
            return;
        }
        let Some(p) = request.filter(|p| !live.removing && p.at == live.prompt.at) else {
            if !live.removing {
                live.removing = true;
                call(REMOVE, id);
                s.change(REMOVING, "unregister");
            }
            return;
        };
        if p.label != live.prompt.label {
            label(ctx, live.id, &p.label);
            live.prompt = p;
            live.held = None;
        }
        let pressed = call(COMPLETED, id) == 1;
        if key == EPOCH.load(Acquire) && live.latch(pressed, &mut UI_STATE.lock()) {
            s.change(LATCHED, "completed");
        } else if status() != LATCHED {
            s.change(GRANTED, "granted");
        }
    } else if let Some(prompt) = request {
        let id = call(REGISTER, &arguments(prompt.at));
        if id == 0 {
            s.retry = s.tick + 120;
            s.change(REFUSED, "registration refused");
            return;
        }
        label(ctx, id, &prompt.label);
        call(GRANT, &[u64::from(id)]);
        s.live = Some(Live {
            owner: ctx.owner,
            id,
            prompt,
            held: None,
            removing: false,
        });
        s.change(GRANTED, "granted");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_thread::PluginUiChannel;
    use vickimod_sdk::abi::{DoorIndicatorV1, WatchedActionV1};

    fn ui() -> UiBridgeState {
        let mut ui = UiBridgeState::default();
        ui.channels.insert(
            CHANNEL,
            PluginUiChannel {
                watched: vec![WatchedActionV1 {
                    action_hash: Interaction::Loot.binding().0,
                    suppress_vanilla: true,
                    ..Default::default()
                }],
                indicators: vec![DoorIndicatorV1 {
                    pos: Vec3::new(-25.5, 45.0, 2.75),
                    ..Default::default()
                }],
                prompt: "~INPUT_LOOT~ Inspect loot plan".into(),
            },
        );
        ui
    }

    #[test]
    fn only_one_uncontested_literal_and_position() {
        let mut ui = ui();
        let p = desired(&ui).unwrap();
        assert_eq!(p.label.as_bytes(), b"Inspect loot plan");
        let args = arguments(p.at);
        assert_eq!(args[0], PRESS);
        assert_eq!(args[1] as u32, p.at.x.to_bits());
        assert_eq!(args[1] >> 32, u64::from(p.at.y.to_bits()));
        assert_eq!(args[2], u64::from(p.at.z.to_bits()));
        assert_eq!(&args[3..], &[0; 8]);
        let other = ui.channels[&CHANNEL].watched[0];
        ui.channels.entry(9).or_default().watched.push(other);
        assert!(desired(&ui).is_none());
        ui.channels.remove(&9);
        for bad in [
            "~INPUT_TALK~ Look",
            "~INPUT_LOOT~ ~Y~",
            "~INPUT_LOOT~ A\nB",
            "~INPUT_LOOT~",
        ] {
            ui.channels.get_mut(&CHANNEL).unwrap().prompt = bad.to_string();
            assert!(desired(&ui).is_none());
        }
        ui.channels.get_mut(&CHANNEL).unwrap().prompt = "~INPUT_LOOT~ Look".into();
        ui.channels.get_mut(&CHANNEL).unwrap().indicators[0].pos.x = f32::NAN;
        assert!(desired(&ui).is_none());
    }

    #[test]
    fn matching_script_and_epoch_required_once_granted() {
        let mut ui = ui();
        let mut s = State {
            epoch: 4,
            live: Some(Live {
                owner: script_context::test_owner(5),
                id: 77,
                prompt: desired(&ui).unwrap(),
                held: None,
                removing: false,
            }),
            ..Default::default()
        };
        assert!(s.accepts(4, script_context::test_owner(5)));
        assert!(!s.accepts(4, script_context::test_owner(6)));
        assert!(!s.accepts(3, script_context::test_owner(5)));
        let live = s.live.as_mut().unwrap();
        assert!(!live.latch(true, &mut ui));
        assert!(!live.latch(false, &mut ui));
        ui.channels.get_mut(&CHANNEL).unwrap().watched[0].just_released = false;
        assert!(live.latch(true, &mut ui));
        let action = &mut ui.channels.get_mut(&CHANNEL).unwrap().watched[0];
        assert!(action.pressed && action.just_pressed);
        action.just_pressed = false;
        assert!(!live.latch(true, &mut ui));
        assert!(!ui.channels[&CHANNEL].watched[0].just_pressed);
        assert!(!live.latch(false, &mut ui));
        assert!(ui.channels[&CHANNEL].watched[0].just_released);
        assert!(live.latch(true, &mut ui));
        assert!(!live.latch(false, &mut ui));
        ui.channels.get_mut(&CHANNEL).unwrap().prompt.push('!');
        assert!(!live.latch(true, &mut ui));
        ui.channels.get_mut(&CHANNEL).unwrap().prompt.pop();
        live.removing = true;
        assert!(!live.latch(true, &mut ui));
        live.removing = false;
        ui.channels.clear();
        assert!(!live.latch(true, &mut ui));
    }

    #[test]
    #[ignore = "requires local 1.0.2.1 executable"]
    fn verify_local_interaction_sites() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = Natives::scan_pe_file(&exe);
        for &(hash, rva) in HANDLERS {
            assert_eq!(natives.find(hash), Some(rva as u32), "handler {hash:x}");
        }
        let (code, _) = crate::natives::pe_sections(&exe, true).unwrap();
        for &(at, expected) in CHECKS {
            let bytes = code
                .iter()
                .find_map(|(start, data)| data.get(at.checked_sub(*start)?..)?.get(..16))
                .unwrap();
            assert_eq!(bytes, expected.to_le_bytes(), "site {at:x}");
        }
        assert_eq!(NATIVE_LOCK, REGISTER + 0x15 + 7 + 0x65cf3e4);
    }
}
