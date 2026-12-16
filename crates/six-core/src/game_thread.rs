//! `CheatsUpdate` -> `Defer(4)` game-thread execution bridge for `v1.0.2.1`.
//! Safely runs `PLAYER_PED_ID`, `GET_ENTITY_COORDS`, `SET_ENTITY_COORDS`,
//! `WantedSet`, `CLEAR_PLAYER_WANTED_LEVEL`, `ClockSet`, and ad-hoc native probes
//! on the title's own update thread.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use parking_lot::Mutex;
use six_sdk::math::Vec3;

use crate::natives::{
    CLEAR_PLAYER_WANTED_LEVEL, GET_ENTITY_COORDS, IS_COLLISION_MARKED_OUTSIDE_CANDIDATE, Natives,
    PLAYER_PED_ID, SET_ENTITY_COORDS, SET_ENTITY_HEADING, call_native, pe_sections,
};

const CHEAT_QUEUE: u32 = 4;
const ENTITY_ID_AT: usize = 0x9C;
const ENTITY_FORWARD_AT: usize = 0x50;

#[repr(C)]
struct DeferClosure {
    data: *mut u32,
    call: unsafe extern "system" fn(*mut u32),
    copy: unsafe extern "system" fn(*mut u32, *const u32),
    drop: unsafe extern "system" fn(*mut u32),
}

#[derive(Debug, Clone)]
pub enum GameThreadRequest {
    Teleport(Vec3),
    SetPose { pos: Vec3, heading_deg: f32 },
    HealPlayer,
    SetWanted(u8),
    SetTime { hour: i32, minute: i32, second: i32 },
    ProbeNative { hash: u64, args: Vec<u64> },
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedSites {
    pub cheats_update: Option<usize>,
    pub defer_fn: Option<usize>,
    pub cheat_dispatch: Option<usize>,
    pub player_ped_global: Option<usize>,
    pub wanted_set: Option<usize>,
    pub wanted_get: Option<usize>,
    pub wanted_level_at: Option<usize>,
    pub clock_set: Option<usize>,
    pub player_vehicle_global: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CachedBridgeAddrs {
    pub base: usize,
    pub image_size: usize,
    pub cheat_dispatch_addr: Option<usize>,
    pub player_ped_rva: Option<usize>,
    pub wanted_set_addr: Option<usize>,
    pub wanted_get_addr: Option<usize>,
    pub wanted_level_at: Option<usize>,
    pub clock_set_addr: Option<usize>,
    pub ped_fn: Option<usize>,
    pub get_coords_fn: Option<usize>,
    pub set_coords_fn: Option<usize>,
    pub set_heading_fn: Option<usize>,
    pub is_outside_fn: Option<usize>,
    pub clear_wanted_fn: Option<usize>,
}

pub struct GameBridge {
    pub title_base: usize,
    pub sites: ResolvedSites,
    pub natives: Natives,
    pub addrs: CachedBridgeAddrs,
}

static BRIDGE: Mutex<Option<GameBridge>> = Mutex::new(None);
static REQUESTS: Mutex<VecDeque<GameThreadRequest>> = Mutex::new(VecDeque::new());
static BROKEN: AtomicBool = AtomicBool::new(false);
static IN_TICK: AtomicBool = AtomicBool::new(false);
static TICK_SEQ: AtomicU64 = AtomicU64::new(0);
static TICKET: AtomicU32 = AtomicU32::new(0);
static LIVE_WANTED: AtomicU8 = AtomicU8::new(0);
static FAST_DEFER_ADDR: AtomicUsize = AtomicUsize::new(0);
static PENDING_REQ_COUNT: AtomicUsize = AtomicUsize::new(0);
static LAST_PROBE: Mutex<Option<(u64, [u64; 4])>> = Mutex::new(None);
pub static ORIG_CHEATS_UPDATE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
enum Take {
    At(usize),
    Back(usize),
    Rel { at: usize, next: usize },
    Number(usize),
}

fn parse_pattern(pat: &str) -> Vec<Option<u8>> {
    pat.split_ascii_whitespace()
        .map(|tok| {
            if tok == "??" {
                None
            } else {
                u8::from_str_radix(tok, 16).ok()
            }
        })
        .collect()
}

fn find_unique(code: &[(usize, &[u8])], pat: &str) -> Option<(usize, usize)> {
    let tokens = parse_pattern(pat);
    if tokens.is_empty() {
        return None;
    }
    let mut found = None;
    for (sec_idx, &(rva_start, bytes)) in code.iter().enumerate() {
        if bytes.len() < tokens.len() {
            continue;
        }
        'outer: for i in 0..=bytes.len() - tokens.len() {
            for (j, &t) in tokens.iter().enumerate() {
                if let Some(b) = t
                    && bytes[i + j] != b
                {
                    continue 'outer;
                }
            }
            if found.is_some() {
                return None;
            }
            found = Some((sec_idx, rva_start + i));
        }
    }
    found
}

fn resolve_place(code: &[(usize, &[u8])], image_size: usize, pat: &str, take: Take) -> Option<usize> {
    let (sec_idx, rva_at) = find_unique(code, pat)?;
    let (rva_start, bytes) = code[sec_idx];
    let here = &bytes[rva_at - rva_start..];
    match take {
        Take::At(off) => Some(rva_at + off),
        Take::Back(off) => rva_at.checked_sub(off).filter(|v| v.is_multiple_of(16)),
        Take::Rel { at, next } => {
            let disp = i32::from_le_bytes(here.get(at..at + 4)?.try_into().ok()?);
            let target = (rva_at + next) as i64 + i64::from(disp);
            usize::try_from(target)
                .ok()
                .filter(|&t| t > 0 && t < image_size)
        }
        Take::Number(off) => Some(u32::from_le_bytes(here.get(off..off + 4)?.try_into().ok()?) as usize),
    }
}

pub fn resolve_sites_from_pe(bytes: &[u8], image_size: usize, use_raw: bool) -> ResolvedSites {
    let Some((code, _)) = pe_sections(bytes, use_raw) else {
        return ResolvedSites::default();
    };
    const PAT_CHEATS: &str =
        "48 83 EC 28 E8 07 00 00 00 B0 01 48 83 C4 28 C3 56 57 53 48 83 EC 30 8B 35";
    const PAT_DEFER: &str =
        "B9 04 00 00 00 4C 8D 0D ?? ?? ?? ?? C6 05 ?? ?? ?? ?? 01 48 89 02 4C 89 42 08 4C 8D 05 ?? ?? ?? ?? 4C 89 4A 10 C7 00 00 00 00 00 4C 89 42 18 E8 ?? ?? ?? ??";
    const PAT_CHEAT_DISPATCH: &str =
        "8B 01 48 8D 48 F0 48 83 F9 03 73 0C 48 8D 0D ?? ?? ?? ?? 80 34 08 01 C3 48 8D 0D ?? ?? ?? ?? 48 FF 24 C1";
    const PAT_PED: &str = "48 83 EC 38 48 8B 05 ?? ?? ?? ?? 48 89 CA 48 85 C0 74 1B C5 F8 28 40 70";
    const PAT_WANTED: &str =
        "8B 9E 9C 00 00 00 40 8A AC 24 ?? ?? ?? ?? 89 D7 45 89 C7 45 89 CD 89 D9 E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? 44 8B A0 ?? ?? 00 00";
    const PAT_CLOCK: &str =
        "56 57 53 48 83 EC 50 C5 FC 10 05 ?? ?? ?? ?? 45 89 C1 41 89 D0 89 CA 48 8D 74 24 30 48 8D 0D ?? ?? ?? ?? 48 8D 3D";
    const PAT_VEH: &str =
        "56 57 48 83 EC 38 48 89 CE 48 8D 0D ?? ?? ?? ?? 48 89 F2 E8 ?? ?? ?? ?? 48 85 F6 0F 84 ?? ?? ?? ?? 48 89 F1 E8 ?? ?? ?? ?? 84 C0 0F 85";

    ResolvedSites {
        cheats_update: resolve_place(&code, image_size, PAT_CHEATS, Take::At(16)),
        defer_fn: resolve_place(&code, image_size, PAT_DEFER, Take::Rel { at: 48, next: 52 }),
        cheat_dispatch: resolve_place(&code, image_size, PAT_CHEAT_DISPATCH, Take::At(0)),
        player_ped_global: resolve_place(&code, image_size, PAT_PED, Take::Rel { at: 7, next: 11 }),
        wanted_set: resolve_place(&code, image_size, PAT_WANTED, Take::Back(39)),
        wanted_get: resolve_place(&code, image_size, PAT_WANTED, Take::Rel { at: 25, next: 29 }),
        wanted_level_at: resolve_place(&code, image_size, PAT_WANTED, Take::Number(41)),
        clock_set: resolve_place(&code, image_size, PAT_CLOCK, Take::At(0)),
        player_vehicle_global: resolve_place(&code, image_size, PAT_VEH, Take::Rel { at: 12, next: 16 }),
    }
}

/// Initializes the game-thread bridge once the mapped image is running.
///
/// # Safety
/// `title_base..title_base + image_size` must be a valid mapped `v1.0.2.1` image.
pub unsafe fn install_bridge_state(title_base: usize, image_size: usize) -> (ResolvedSites, usize) {
    let img = unsafe { std::slice::from_raw_parts(title_base as *const u8, image_size) };
    let sites = resolve_sites_from_pe(img, image_size, false);
    let natives = unsafe { Natives::scan_mapped(title_base, image_size) };
    let count = natives.len();
    let addrs = CachedBridgeAddrs {
        base: title_base,
        image_size,
        cheat_dispatch_addr: sites.cheat_dispatch.map(|r| title_base + r),
        player_ped_rva: sites.player_ped_global,
        wanted_set_addr: sites.wanted_set.map(|r| title_base + r),
        wanted_get_addr: sites.wanted_get.map(|r| title_base + r),
        wanted_level_at: sites.wanted_level_at,
        clock_set_addr: sites.clock_set.map(|r| title_base + r),
        ped_fn: natives.find(PLAYER_PED_ID).map(|r| title_base + r as usize),
        get_coords_fn: natives.find(GET_ENTITY_COORDS).map(|r| title_base + r as usize),
        set_coords_fn: natives.find(SET_ENTITY_COORDS).map(|r| title_base + r as usize),
        set_heading_fn: natives.find(SET_ENTITY_HEADING).map(|r| title_base + r as usize),
        is_outside_fn: natives
            .find(IS_COLLISION_MARKED_OUTSIDE_CANDIDATE)
            .map(|r| title_base + r as usize),
        clear_wanted_fn: natives
            .find(CLEAR_PLAYER_WANTED_LEVEL)
            .map(|r| title_base + r as usize),
    };
    FAST_DEFER_ADDR.store(
        sites.defer_fn.map_or(0, |r| title_base + r),
        Ordering::Release,
    );
    *BRIDGE.lock() = Some(GameBridge {
        title_base,
        sites: sites.clone(),
        natives,
        addrs,
    });
    (sites, count)
}

pub fn enqueue_request(req: GameThreadRequest) -> bool {
    if BROKEN.load(Ordering::Relaxed) || BRIDGE.lock().is_none() {
        return false;
    }
    let mut q = REQUESTS.lock();
    q.push_back(req);
    PENDING_REQ_COUNT.store(q.len(), Ordering::Release);
    true
}

pub fn live_wanted_level() -> u8 {
    LIVE_WANTED.load(Ordering::Relaxed)
}

pub fn last_probe() -> Option<(u64, [u64; 4])> {
    *LAST_PROBE.lock()
}

pub extern "system" fn hook_cheats_update() {
    let orig = ORIG_CHEATS_UPDATE.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "system" fn() = unsafe { std::mem::transmute(orig) };
        f();
    }

    let seq = TICK_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let (base, size) = crate::host::fast_title_image();
    if let Some(snap) = crate::title_v1021::read_clock_snapshot_fast(base, size) {
        crate::host::record_frame_and_dispatch_tick(&snap);
    }

    if BROKEN.load(Ordering::Relaxed) {
        return;
    }
    let needs_work = seq.is_multiple_of(6) || PENDING_REQ_COUNT.load(Ordering::Acquire) != 0;
    if !needs_work {
        return;
    }
    let defer_addr = FAST_DEFER_ADDR.load(Ordering::Acquire);
    if defer_addr == 0 {
        return;
    }

    let closure = DeferClosure {
        data: (&raw const TICKET).cast_mut().cast::<u32>(),
        call: deferred_worker,
        copy: copy_ticket,
        drop: drop_ticket,
    };
    IN_TICK.store(true, Ordering::Release);
    let defer_fn: unsafe extern "system" fn(u32, *const DeferClosure) =
        unsafe { std::mem::transmute(defer_addr) };
    unsafe { defer_fn(CHEAT_QUEUE, &closure) };
    IN_TICK.store(false, Ordering::Release);
}

unsafe extern "system" fn copy_ticket(to: *mut u32, from: *const u32) {
    if !to.is_null() && !from.is_null() {
        unsafe { to.write_unaligned(from.read_unaligned()) };
    }
}

unsafe extern "system" fn drop_ticket(_ticket: *mut u32) {}

unsafe extern "system" fn deferred_worker(_ticket: *mut u32) {
    if BROKEN.load(Ordering::Relaxed) {
        return;
    }
    let res = catch_unwind(AssertUnwindSafe(run_deferred_body));
    if res.is_err() {
        BROKEN.store(true, Ordering::Relaxed);
        crate::host::with_host(|h| {
            h.log(0, "game_thread: panic in deferred_worker; bridge disabled");
        });
    }
}

fn run_deferred_body() {
    let addrs = {
        let g = BRIDGE.lock();
        let Some(b) = g.as_ref() else {
            return;
        };
        b.addrs
    };

    let player_ped = addrs
        .player_ped_rva
        .and_then(|r| unsafe {
            crate::memory::read_in_image::<usize>(addrs.base, addrs.image_size, r)
        })
        .filter(|&p| p > 0x10000);

    // Sample world coords via PLAYER_PED_ID + GET_ENTITY_COORDS when available.
    let mut sampled_pos = None;
    if let (Some(ped_fn), Some(get_coords_fn)) = (addrs.ped_fn, addrs.get_coords_fn)
        && player_ped.is_some()
    {
        let me = unsafe { call_native(ped_fn, &[]) };
        if me[0] != 0 {
            let out = unsafe { call_native(get_coords_fn, &[me[0], me[1], 1]) };
            let x = f32::from_bits(out[0] as u32);
            let y = f32::from_bits((out[0] >> 32) as u32);
            let z = f32::from_bits(out[1] as u32);
            if x.is_finite()
                && y.is_finite()
                && z.is_finite()
                && x.abs() < 50_000.0
                && y.abs() < 50_000.0
            {
                sampled_pos = Some(Vec3::new(x, y, z));
            }
        }
    } else if player_ped.is_none() {
        sampled_pos = crate::title_v1021::read_gameplay_camera_pos(addrs.base);
    }
    if sampled_pos.is_some() {
        let mut heading_deg = 0.0f32;
        if let Some(ped) = player_ped
            && let Some(fwd) = crate::memory::peek_val::<[f32; 3]>(ped + ENTITY_FORWARD_AT)
            && fwd[0].is_finite()
            && fwd[1].is_finite()
            && (fwd[0].abs() > 1e-4 || fwd[1].abs() > 1e-4)
        {
            heading_deg = (-fwd[0]).atan2(fwd[1]).to_degrees().rem_euclid(360.0);
        }
        let mut inside_collision = false;
        if let (Some(pos), Some(is_out_fn)) = (sampled_pos, addrs.is_outside_fn) {
            let xy = u64::from(pos.x.to_bits()) | (u64::from(pos.y.to_bits()) << 32);
            let z = u64::from(pos.z.to_bits());
            let res = unsafe { call_native(is_out_fn, &[xy, z]) };
            inside_collision = (res[0] & 0xFF) == 0;
        }
        crate::host::with_host(|h| {
            h.consume_accum_dt_and_update_kinematics_ext(
                sampled_pos,
                heading_deg,
                inside_collision,
                0.1,
            );
        });
    }

    // Read live wanted level via WantedGet(ped_entity_id) + wanted_level_at.
    if let (Some(ped), Some(wg_addr), Some(off)) =
        (player_ped, addrs.wanted_get_addr, addrs.wanted_level_at)
        && let Some(entity_id) = crate::memory::peek_val::<u32>(ped + ENTITY_ID_AT)
    {
        let get_fn: unsafe extern "system" fn(u32) -> usize =
            unsafe { std::mem::transmute(wg_addr) };
        let state_ptr = unsafe { get_fn(entity_id) };
        if state_ptr > 0x10000
            && let Some(stars) = crate::memory::peek_val::<i32>(state_ptr + off)
        {
            LIVE_WANTED.store(stars.clamp(0, 6) as u8, Ordering::Relaxed);
        }
    }

    if PENDING_REQ_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let pending: Vec<GameThreadRequest> = {
        let mut q = REQUESTS.lock();
        let out: Vec<GameThreadRequest> = q.drain(..).collect();
        PENDING_REQ_COUNT.store(0, Ordering::Release);
        out
    };
    for req in pending {
        match req {
            GameThreadRequest::Teleport(pos) => {
                if let (Some(ped_fn), Some(set_coords_fn)) = (addrs.ped_fn, addrs.set_coords_fn) {
                    let me = unsafe { call_native(ped_fn, &[]) };
                    if me[0] != 0 {
                        let xy = u64::from(pos.x.to_bits()) | (u64::from(pos.y.to_bits()) << 32);
                        let z = u64::from(pos.z.to_bits());
                        unsafe {
                            call_native(set_coords_fn, &[me[0], me[1], xy, z, 0, 0, 0, 1, 0]);
                        }
                    }
                }
            }
            GameThreadRequest::SetPose { pos, heading_deg } => {
                if let (Some(ped_fn), Some(set_coords_fn)) = (addrs.ped_fn, addrs.set_coords_fn) {
                    let me = unsafe { call_native(ped_fn, &[]) };
                    if me[0] != 0 {
                        let xy = u64::from(pos.x.to_bits()) | (u64::from(pos.y.to_bits()) << 32);
                        let z = u64::from(pos.z.to_bits());
                        unsafe {
                            call_native(set_coords_fn, &[me[0], me[1], xy, z, 0, 0, 0, 1, 0]);
                        }
                        if let Some(sh_fn) = addrs.set_heading_fn {
                            unsafe {
                                call_native(sh_fn, &[me[0], me[1], u64::from(heading_deg.to_bits())]);
                            }
                        }
                    }
                }
            }
            GameThreadRequest::HealPlayer => {
                if player_ped.is_some()
                    && let Some(cd_addr) = addrs.cheat_dispatch_addr
                {
                    let idx: u32 = 2;
                    let dispatch: unsafe extern "system" fn(*const u32) =
                        unsafe { std::mem::transmute(cd_addr) };
                    unsafe { dispatch(&raw const idx) };
                }
            }
            GameThreadRequest::SetWanted(level) => {
                let lvl = i32::from(level.min(6));
                if let (Some(ped), Some(ws_addr)) = (player_ped, addrs.wanted_set_addr) {
                    let now = i32::from(LIVE_WANTED.load(Ordering::Relaxed));
                    let set_fn: unsafe extern "system" fn(usize, i32, u32, u32, u32) =
                        unsafe { std::mem::transmute(ws_addr) };
                    unsafe { set_fn(ped, lvl, u32::from(lvl < now), 1, 1) };
                    if lvl == 0
                        && let (Some(ped_fn), Some(cw_fn)) = (addrs.ped_fn, addrs.clear_wanted_fn)
                    {
                        let me = unsafe { call_native(ped_fn, &[]) };
                        if me[0] != 0 {
                            unsafe { call_native(cw_fn, &[me[0], me[1]]) };
                        }
                    }
                    LIVE_WANTED.store(lvl as u8, Ordering::Relaxed);
                }
            }
            GameThreadRequest::SetTime {
                hour,
                minute,
                second,
            } => {
                // Only mutate clock once the player ped is spawned in the world.
                if player_ped.is_some()
                    && (0..24).contains(&hour)
                    && (0..60).contains(&minute)
                    && (0..60).contains(&second)
                    && let Some(cs_addr) = addrs.clock_set_addr
                {
                    let set_fn: unsafe extern "system" fn(i32, i32, i32) =
                        unsafe { std::mem::transmute(cs_addr) };
                    unsafe { set_fn(hour, minute, second) };
                }
            }
            GameThreadRequest::ProbeNative { hash, args } => {
                let handler = {
                    let g = BRIDGE.lock();
                    g.as_ref()
                        .and_then(|b| b.natives.find(hash).map(|r| b.title_base + r as usize))
                };
                if let Some(addr) = handler {
                    let out = unsafe { call_native(addr, &args) };
                    *LAST_PROBE.lock() = Some((hash, out));
                    crate::host::with_host(|h| {
                        h.log(2, &format!("native probe {hash:#018x} -> {out:x?}"));
                    });
                }
            }
        }
    }
}
