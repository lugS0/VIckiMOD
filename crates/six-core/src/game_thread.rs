//! `CheatsUpdate` -> `Defer(4)` game-thread execution bridge for `v1.0.2.1`.
//! Safely runs `PLAYER_PED_ID`, `GET_ENTITY_COORDS`, `SET_ENTITY_COORDS`,
//! `WantedSet`, `CLEAR_PLAYER_WANTED_LEVEL`, `ClockSet`, and ad-hoc native probes
//! on the title's own update thread.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use parking_lot::Mutex;
use six_sdk::abi::{
    DoorIndicatorV1, MAX_DOOR_INDICATORS, MAX_WATCHED_ACTIONS, PlayerVehicleSnapshot,
    WatchedActionV1,
};
use six_sdk::math::Vec3;

use crate::natives::{
    CLEAR_PLAYER_WANTED_LEVEL, GET_ENTITY_COORDS, GET_INTERIOR_FROM_COLLISION,
    GET_INTERIOR_FROM_ENTITY, GET_PLAYER_CHARACTER_HASH, GET_ROOM_KEY_FROM_ENTITY,
    GRAPHICS_DRAW_MARKER, Natives, PAD_DISABLE_CONTROL_ACTION,
    PAD_IS_DISABLED_CONTROL_JUST_PRESSED, PAD_IS_DISABLED_CONTROL_PRESSED, PLAYER_PED_ID,
    SET_ENTITY_COORDS, SET_ENTITY_HEADING, call_native, pe_sections,
};

const CHEAT_QUEUE: u32 = 4;
const ENTITY_ID_AT: usize = 0x9C;
const ENTITY_FORWARD_AT: usize = 0x50;
const CHEAT_VEH_DETACH_SENTINEL: u32 = 0x1_FFFF;
const MODEL_WAIT_FRAMES: u32 = 300;
const ENTITY_WAIT_FRAMES: u32 = 30;
const SETTLE_POSE_FRAMES: u32 = 3;

const INSPECTOR_SUPPRESS_ACTIONS: [u32; 12] = [
    0x4CF8_71D0, // INPUT_PHONE
    0xBD38_566B, // INPUT_CELLPHONE_UP
    0xAAA3_B5DE, // INPUT_CELLPHONE_DOWN
    0xB73B_CA77, // INPUT_CONTEXT
    0x6319_DB71, // INPUT_CELLPHONE_LEFT
    0x05CA_7C52, // INPUT_CELLPHONE_RIGHT
    0xA65E_BAB4, // INPUT_CELLPHONE_SELECT
    0xDEB3_4313, // INPUT_CELLPHONE_CANCEL
    0xC7B5_340A, // INPUT_FRONTEND_UP
    0x156F_7119, // INPUT_FRONTEND_DOWN
    0x5B48_F938, // INPUT_FRONTEND_LEFT
    0xAABD_B7DE, // INPUT_FRONTEND_RIGHT
];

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
    PostHudNotification(String),
    DespawnVehicle(u32),
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedSites {
    pub cheats_update: Option<usize>,
    pub defer_fn: Option<usize>,
    pub cheat_dispatch: Option<usize>,
    pub cheat_table: Option<usize>,
    pub player_ped_global: Option<usize>,
    pub wanted_set: Option<usize>,
    pub wanted_get: Option<usize>,
    pub wanted_level_at: Option<usize>,
    pub clock_set: Option<usize>,
    pub player_vehicle_global: Option<usize>,
    pub hud_text_prep: Option<usize>,
    pub hud_feed_mgr: Option<usize>,
    pub hud_feed_post: Option<usize>,
    pub hud_help_mgr: Option<usize>,
    pub hud_display_help: Option<usize>,
    pub hud_clear_help: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CachedBridgeAddrs {
    pub base: usize,
    pub image_size: usize,
    economy: Option<crate::economy::Probe>,
    pub cheat_dispatch_addr: Option<usize>,
    pub player_ped_rva: Option<usize>,
    pub player_vehicle_rva: Option<usize>,
    pub cheat_last_veh_id_rva: Option<usize>,
    pub vehicle_spawn_fn: Option<usize>,
    pub model_lookup_fn: Option<usize>,
    pub model_request_fn: Option<usize>,
    pub model_loaded_fn: Option<usize>,
    pub model_release_fn: Option<usize>,
    pub veh_from_entity_id_fn: Option<usize>,
    pub delete_vehicle_fn: Option<usize>,
    pub entity_to_script_handle_fn: Option<usize>,
    pub wanted_set_addr: Option<usize>,
    pub wanted_get_addr: Option<usize>,
    pub wanted_level_at: Option<usize>,
    pub clock_set_addr: Option<usize>,
    pub hud_text_prep_addr: Option<usize>,
    pub hud_feed_mgr_addr: Option<usize>,
    pub hud_feed_post_addr: Option<usize>,
    pub hud_help_mgr_addr: Option<usize>,
    pub hud_display_help_addr: Option<usize>,
    pub hud_clear_help_addr: Option<usize>,
    pub character_fn: Option<usize>,
    pub ped_fn: Option<usize>,
    pub get_coords_fn: Option<usize>,
    pub set_coords_fn: Option<usize>,
    pub set_heading_fn: Option<usize>,
    pub interior_from_collision_fn: Option<usize>,
    pub interior_from_entity_fn: Option<usize>,
    pub room_from_entity_fn: Option<usize>,
    pub clear_wanted_fn: Option<usize>,
    pub pad_disable_fn: Option<usize>,
    pub pad_pressed_fn: Option<usize>,
    pub pad_just_pressed_fn: Option<usize>,
    pub draw_marker_fn: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InteriorSample {
    pub collision: u32,
    pub entity: u32,
    pub room: u32,
}

impl InteriorSample {
    pub fn confirmed(self) -> bool {
        // A point under a roof may hit interior collision while the player
        // is still outside. Require the ped to be in that same interior.
        const LIMBO: u32 = 0xE69E_4C84;
        !matches!(self.entity, 0 | u32::MAX)
            && self.entity == self.collision
            && !matches!(self.room, 0 | LIMBO | u32::MAX)
    }

    fn read(
        addrs: &CachedBridgeAddrs,
        ped: [u64; 2],
        pos: Vec3,
        mut invoke: impl FnMut(usize, &[u64]) -> u32,
    ) -> Option<Self> {
        let collision = addrs.interior_from_collision_fn?;
        let entity = addrs.interior_from_entity_fn?;
        let room = addrs.room_from_entity_fn?;
        // Both inputs occupy two slots. The first call takes packed XYZ.
        // The other two take the full 128-bit PLAYER_PED_ID handle.
        let xy = u64::from(pos.x.to_bits()) | (u64::from(pos.y.to_bits()) << 32);
        Some(Self {
            collision: invoke(collision, &[xy, u64::from(pos.z.to_bits())]),
            entity: invoke(entity, &ped),
            room: invoke(room, &ped),
        })
    }
}

pub struct GameBridge {
    pub title_base: usize,
    pub sites: ResolvedSites,
    pub natives: Natives,
    pub addrs: CachedBridgeAddrs,
}

#[derive(Default)]
struct PluginUiChannel {
    watched: Vec<WatchedActionV1>,
    prompt: String,
    indicators: Vec<DoorIndicatorV1>,
}

#[derive(Default)]
struct UiBridgeState {
    channels: BTreeMap<u32, PluginUiChannel>,
    last_rendered_prompt: String,
}

#[derive(Debug, Clone)]
struct VehicleSpawnJob {
    tag: u64,
    model_key: u64,
    pos: Vec3,
    heading_deg: f32,
}

#[derive(Debug, Clone)]
enum VehicleSpawnPhase {
    WaitingLoad {
        job: VehicleSpawnJob,
        handle: [u8; 16],
        frames_left: u32,
    },
    WaitingEntity {
        job: VehicleSpawnJob,
        frames_left: u32,
    },
    SettlingPose {
        job: VehicleSpawnJob,
        entity_id: u32,
        frames_left: u32,
    },
}

static BRIDGE: Mutex<Option<GameBridge>> = Mutex::new(None);
static REQUESTS: Mutex<VecDeque<GameThreadRequest>> = Mutex::new(VecDeque::new());
static UI_STATE: Mutex<UiBridgeState> = Mutex::new(UiBridgeState {
    channels: BTreeMap::new(),
    last_rendered_prompt: String::new(),
});
/// Report submissions independently from polling so an observer cannot
/// swallow the input intended for another plugin.
#[unsafe(no_mangle)]
pub extern "system" fn six_core_interactions_v1() -> six_sdk::interactions::Snapshot {
    let mut out = six_sdk::interactions::Snapshot::default();
    let ui = UI_STATE.lock();
    for (&id, channel) in &ui.channels {
        if channel.prompt.is_empty() && channel.watched.is_empty() && channel.indicators.is_empty() {
            continue;
        }
        let Some(dst) = out.rows.get_mut(out.len as usize) else {
            out.partial = true;
            break;
        };
        *dst = six_sdk::interactions::Channel::new(
            id,
            &channel.prompt,
            &channel.watched,
            &channel.indicators,
        );
        out.partial |= dst.truncated;
        out.len += 1;
    }
    out
}

static SPAWN_QUEUE: Mutex<VecDeque<VehicleSpawnJob>> = Mutex::new(VecDeque::new());
static ACTIVE_SPAWN: Mutex<Option<VehicleSpawnPhase>> = Mutex::new(None);
static COMPLETED_SPAWNS: Mutex<Vec<(u64, Result<u32, ()>)>> = Mutex::new(Vec::new());
static SPAWN_WORK_ACTIVE: AtomicBool = AtomicBool::new(false);
static LIVE_PLAYER_VEHICLE: Mutex<PlayerVehicleSnapshot> = Mutex::new(PlayerVehicleSnapshot {
    in_vehicle: false,
    entity_id: 0,
    model_key: 0,
    pos: Vec3::ZERO,
    heading_deg: 0.0,
});
static PER_FRAME_UI_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_SAMPLE_SEQ: AtomicU64 = AtomicU64::new(0);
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

fn resolve_place(
    code: &[(usize, &[u8])],
    image_size: usize,
    pat: &str,
    take: Take,
) -> Option<usize> {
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
        Take::Number(off) => {
            Some(u32::from_le_bytes(here.get(off..off + 4)?.try_into().ok()?) as usize)
        }
    }
}

pub fn resolve_sites_from_pe(bytes: &[u8], image_size: usize, use_raw: bool) -> ResolvedSites {
    let Some((code, _)) = pe_sections(bytes, use_raw) else {
        return ResolvedSites::default();
    };
    const PAT_CHEATS: &str =
        "48 83 EC 28 E8 07 00 00 00 B0 01 48 83 C4 28 C3 56 57 53 48 83 EC 30 8B 35";
    const PAT_DEFER: &str = "B9 04 00 00 00 4C 8D 0D ?? ?? ?? ?? C6 05 ?? ?? ?? ?? 01 48 89 02 4C 89 42 08 4C 8D 05 ?? ?? ?? ?? 4C 89 4A 10 C7 00 00 00 00 00 4C 89 42 18 E8 ?? ?? ?? ??";
    const PAT_CHEAT_DISPATCH: &str = "8B 01 48 8D 48 F0 48 83 F9 03 73 0C 48 8D 0D ?? ?? ?? ?? 80 34 08 01 C3 48 8D 0D ?? ?? ?? ?? 48 FF 24 C1";
    const PAT_PED: &str = "48 83 EC 38 48 8B 05 ?? ?? ?? ?? 48 89 CA 48 85 C0 74 1B C5 F8 28 40 70";
    const PAT_WANTED: &str = "8B 9E 9C 00 00 00 40 8A AC 24 ?? ?? ?? ?? 89 D7 45 89 C7 45 89 CD 89 D9 E8 ?? ?? ?? ?? 48 85 C0 0F 84 ?? ?? ?? ?? 44 8B A0 ?? ?? 00 00";
    const PAT_CLOCK: &str = "56 57 53 48 83 EC 50 C5 FC 10 05 ?? ?? ?? ?? 45 89 C1 41 89 D0 89 CA 48 8D 74 24 30 48 8D 0D ?? ?? ?? ?? 48 8D 3D";
    const PAT_VEH: &str = "56 57 48 83 EC 38 48 89 CE 48 8D 0D ?? ?? ?? ?? 48 89 F2 E8 ?? ?? ?? ?? 48 85 F6 0F 84 ?? ?? ?? ?? 48 89 F1 E8 ?? ?? ?? ?? 84 C0 0F 85";
    const PAT_HUD_PREP: &str = "E9 1B 00 00 00 CC CC CC CC CC CC CC CC CC CC CC 48 8B 05 81";
    const PAT_HUD_FEED_MGR: &str = "48 8B 05 31 86 78 07 C3 CC CC CC CC CC CC CC CC 48 63";
    const PAT_HUD_FEED_POST: &str =
        "56 57 48 83 EC 28 48 89 CF 48 89 D1 48 89 D6 E8 2C 00 00 00 89 C0 48 89";
    const PAT_HUD_HELP_MGR: &str = "48 8B 05 41 5F 03 07 C3 CC CC CC CC CC CC CC CC";
    const PAT_HUD_DISPLAY_HELP: &str =
        "41 57 41 56 41 54 56 57 55 53 48 83 EC 20 48 89 CE B9 20 00 00 00 44 89";
    const PAT_HUD_CLEAR_HELP: &str = "56 48 83 EC 20 48 89 CE B9 08 00 00 00 E8 EE 8B D3 02 48 89 C1 48 85 C0 74 0A 48 8D 05 9F 98 F3 03";

    ResolvedSites {
        cheats_update: resolve_place(&code, image_size, PAT_CHEATS, Take::At(16)),
        defer_fn: resolve_place(&code, image_size, PAT_DEFER, Take::Rel { at: 48, next: 52 }),
        cheat_dispatch: resolve_place(&code, image_size, PAT_CHEAT_DISPATCH, Take::At(0)),
        cheat_table: resolve_place(
            &code,
            image_size,
            PAT_CHEAT_DISPATCH,
            Take::Rel { at: 27, next: 31 },
        ),
        player_ped_global: resolve_place(&code, image_size, PAT_PED, Take::Rel { at: 7, next: 11 }),
        wanted_set: resolve_place(&code, image_size, PAT_WANTED, Take::Back(39)),
        wanted_get: resolve_place(
            &code,
            image_size,
            PAT_WANTED,
            Take::Rel { at: 25, next: 29 },
        ),
        wanted_level_at: resolve_place(&code, image_size, PAT_WANTED, Take::Number(41)),
        clock_set: resolve_place(&code, image_size, PAT_CLOCK, Take::At(0)),
        player_vehicle_global: resolve_place(
            &code,
            image_size,
            PAT_VEH,
            Take::Rel { at: 12, next: 16 },
        ),
        hud_text_prep: resolve_place(&code, image_size, PAT_HUD_PREP, Take::At(0)),
        hud_feed_mgr: resolve_place(&code, image_size, PAT_HUD_FEED_MGR, Take::At(0)),
        hud_feed_post: resolve_place(&code, image_size, PAT_HUD_FEED_POST, Take::At(0)),
        hud_help_mgr: resolve_place(&code, image_size, PAT_HUD_HELP_MGR, Take::At(0)),
        hud_display_help: resolve_place(&code, image_size, PAT_HUD_DISPLAY_HELP, Take::At(0)),
        hud_clear_help: resolve_place(&code, image_size, PAT_HUD_CLEAR_HELP, Take::At(0)),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DerivedVehicleSites {
    pub cheat_last_veh_id_rva: Option<usize>,
    pub vehicle_spawn_rva: Option<usize>,
    pub model_lookup_rva: Option<usize>,
    pub model_request_rva: Option<usize>,
    pub model_loaded_rva: Option<usize>,
    pub model_release_rva: Option<usize>,
    pub veh_from_entity_id_rva: Option<usize>,
    pub delete_vehicle_rva: Option<usize>,
    pub entity_to_script_handle_rva: Option<usize>,
}

fn read_u64_at(buf: &[u8], off: usize) -> Option<u64> {
    let bytes: [u8; 8] = buf.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_rel32_target(
    buf: &[u8],
    rva: usize,
    op_len: usize,
    disp_off: usize,
    image_size: usize,
) -> Option<usize> {
    let disp = i32::from_le_bytes(
        buf.get(rva + disp_off..rva + disp_off + 4)?
            .try_into()
            .ok()?,
    );
    let target = (rva + op_len) as i64 + i64::from(disp);
    usize::try_from(target)
        .ok()
        .filter(|&t| t > 0 && t < image_size)
}

pub fn derive_vehicle_sites(
    img: &[u8],
    base: usize,
    image_size: usize,
    cheat_table_rva: Option<usize>,
    ped_fn_rva: Option<u32>,
) -> DerivedVehicleSites {
    let mut out = DerivedVehicleSites::default();
    let img_len = img.len().min(image_size);

    if let Some(tbl_rva) = cheat_table_rva
        && tbl_rva + 16 * 8 <= img_len
    {
        let mut target_spawn: Option<usize> = None;
        let mut seen = 0usize;
        for slot in 7..16usize {
            let Some(ptr) = read_u64_at(img, tbl_rva + slot * 8) else {
                continue;
            };
            let hrva = if base != 0 && (ptr as usize) >= base && (ptr as usize) < base + img_len {
                (ptr as usize) - base
            } else if ptr >= 0x1_4000_0000 && (ptr as usize) < 0x1_4000_0000 + img_len {
                (ptr as usize) - 0x1_4000_0000
            } else {
                continue;
            };
            let Some(code) = img.get(hrva..hrva + 19) else {
                continue;
            };
            if code[..6] != [0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9] || code[14] != 0xE8 {
                continue;
            }
            let Some(spawn_rva) = read_rel32_target(img, hrva, 19, 15, img_len) else {
                continue;
            };
            if target_spawn.is_some_and(|t| t != spawn_rva) {
                target_spawn = None;
                seen = 0;
                break;
            }
            target_spawn = Some(spawn_rva);
            seen += 1;
        }

        if let Some(sp) = target_spawn
            && seen >= 2
            && sp + 0x260 <= img_len
            && img[sp + 0x22] == 0xE8
            && img.get(sp + 0x3B..sp + 0x3D) == Some(&[0x8B, 0x0D][..])
            && img[sp + 0x41] == 0xE8
            && img[sp + 0x50] == 0xE8
            && img[sp + 0x81] == 0xE8
            && img[sp + 0x89] == 0xE8
            && img[sp + 0x251] == 0xE8
        {
            out.vehicle_spawn_rva = Some(sp);
            out.model_lookup_rva = read_rel32_target(img, sp + 0x22, 5, 1, img_len);
            out.cheat_last_veh_id_rva = read_rel32_target(img, sp + 0x3B, 6, 2, img_len);
            out.veh_from_entity_id_rva = read_rel32_target(img, sp + 0x41, 5, 1, img_len);
            out.delete_vehicle_rva = read_rel32_target(img, sp + 0x50, 5, 1, img_len);
            out.model_request_rva = read_rel32_target(img, sp + 0x81, 5, 1, img_len);
            out.model_loaded_rva = read_rel32_target(img, sp + 0x89, 5, 1, img_len);
            out.model_release_rva = read_rel32_target(img, sp + 0x251, 5, 1, img_len);
        }
    }

    if let Some(ped_rva) = ped_fn_rva.map(|r| r as usize)
        && let Some(slice) = img.get(ped_rva..ped_rva.saturating_add(0x60).min(img_len))
    {
        for i in 5..slice.len().saturating_sub(4) {
            if slice[i - 5] == 0xE8 && slice[i..i + 4] == [0xC5, 0xF8, 0x10, 0x03] {
                if let Some(helper_rva) = read_rel32_target(img, ped_rva + i - 5, 5, 1, img_len)
                    && helper_rva + 0x22 <= img_len
                    && img[helper_rva + 0x1D] == 0xE9
                {
                    out.entity_to_script_handle_rva =
                        read_rel32_target(img, helper_rva + 0x1D, 5, 1, img_len);
                }
                break;
            }
        }
    }

    out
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
    let ped_fn_rva = natives.find(PLAYER_PED_ID);
    let v_sites = derive_vehicle_sites(img, title_base, image_size, sites.cheat_table, ped_fn_rva);
    let addrs = CachedBridgeAddrs {
        base: title_base,
        image_size,
        economy: crate::economy::Probe::configure(&natives, img),
        cheat_dispatch_addr: sites.cheat_dispatch.map(|r| title_base + r),
        player_ped_rva: sites.player_ped_global,
        player_vehicle_rva: sites.player_vehicle_global,
        cheat_last_veh_id_rva: v_sites.cheat_last_veh_id_rva,
        vehicle_spawn_fn: v_sites.vehicle_spawn_rva.map(|r| title_base + r),
        model_lookup_fn: v_sites.model_lookup_rva.map(|r| title_base + r),
        model_request_fn: v_sites.model_request_rva.map(|r| title_base + r),
        model_loaded_fn: v_sites.model_loaded_rva.map(|r| title_base + r),
        model_release_fn: v_sites.model_release_rva.map(|r| title_base + r),
        veh_from_entity_id_fn: v_sites.veh_from_entity_id_rva.map(|r| title_base + r),
        delete_vehicle_fn: v_sites.delete_vehicle_rva.map(|r| title_base + r),
        entity_to_script_handle_fn: v_sites.entity_to_script_handle_rva.map(|r| title_base + r),
        wanted_set_addr: sites.wanted_set.map(|r| title_base + r),
        wanted_get_addr: sites.wanted_get.map(|r| title_base + r),
        wanted_level_at: sites.wanted_level_at,
        clock_set_addr: sites.clock_set.map(|r| title_base + r),
        hud_text_prep_addr: sites.hud_text_prep.map(|r| title_base + r),
        hud_feed_mgr_addr: sites.hud_feed_mgr.map(|r| title_base + r),
        hud_feed_post_addr: sites.hud_feed_post.map(|r| title_base + r),
        hud_help_mgr_addr: sites.hud_help_mgr.map(|r| title_base + r),
        hud_display_help_addr: sites.hud_display_help.map(|r| title_base + r),
        hud_clear_help_addr: sites.hud_clear_help.map(|r| title_base + r),
        character_fn: natives
            .find(GET_PLAYER_CHARACTER_HASH)
            .map(|r| title_base + r as usize),
        ped_fn: ped_fn_rva.map(|r| title_base + r as usize),
        get_coords_fn: natives
            .find(GET_ENTITY_COORDS)
            .map(|r| title_base + r as usize),
        set_coords_fn: natives
            .find(SET_ENTITY_COORDS)
            .map(|r| title_base + r as usize),
        set_heading_fn: natives
            .find(SET_ENTITY_HEADING)
            .map(|r| title_base + r as usize),
        interior_from_collision_fn: natives
            .find(GET_INTERIOR_FROM_COLLISION)
            .map(|r| title_base + r as usize),
        interior_from_entity_fn: natives
            .find(GET_INTERIOR_FROM_ENTITY)
            .map(|r| title_base + r as usize),
        room_from_entity_fn: natives
            .find(GET_ROOM_KEY_FROM_ENTITY)
            .map(|r| title_base + r as usize),
        clear_wanted_fn: natives
            .find(CLEAR_PLAYER_WANTED_LEVEL)
            .map(|r| title_base + r as usize),
        pad_disable_fn: natives
            .find(PAD_DISABLE_CONTROL_ACTION)
            .map(|r| title_base + r as usize),
        pad_pressed_fn: natives
            .find(PAD_IS_DISABLED_CONTROL_PRESSED)
            .map(|r| title_base + r as usize),
        pad_just_pressed_fn: natives
            .find(PAD_IS_DISABLED_CONTROL_JUST_PRESSED)
            .map(|r| title_base + r as usize),
        draw_marker_fn: natives
            .find(GRAPHICS_DRAW_MARKER)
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

pub(crate) fn native_rva(hash: u64) -> Option<u32> {
    BRIDGE.lock().as_ref()?.natives.find(hash)
}

pub fn last_probe() -> Option<(u64, [u64; 4])> {
    *LAST_PROBE.lock()
}

pub fn live_player_vehicle() -> PlayerVehicleSnapshot {
    *LIVE_PLAYER_VEHICLE.lock()
}

pub fn request_vehicle_spawn(tag: u64, model_key: u64, pos: Vec3, heading_deg: f32) -> bool {
    if BROKEN.load(Ordering::Relaxed) || BRIDGE.lock().is_none() || model_key == 0 {
        return false;
    }
    SPAWN_QUEUE.lock().push_back(VehicleSpawnJob {
        tag,
        model_key,
        pos,
        heading_deg,
    });
    SPAWN_WORK_ACTIVE.store(true, Ordering::Release);
    true
}

pub fn poll_vehicle_spawn_result(tag: u64) -> Option<Result<u32, ()>> {
    let mut done = COMPLETED_SPAWNS.lock();
    let idx = done.iter().position(|(t, _)| *t == tag)?;
    Some(done.remove(idx).1)
}

use six_sdk::loot_spawn::trial::LOOT_TRIAL_CHANNEL;

fn pickup_conflict(ui: &UiBridgeState) -> bool {
    ui.channels.get(&LOOT_TRIAL_CHANNEL).is_some_and(|pickup| {
        pickup.watched.iter().any(|action| {
            ui.channels.iter().any(|(&id, channel)| {
                id != LOOT_TRIAL_CHANNEL
                    && channel
                        .watched
                        .iter()
                        .any(|w| w.action_hash == action.action_hash)
            })
        })
    })
}

pub fn poll_watched_actions(channel_id: u32, out: &mut [WatchedActionV1]) -> usize {
    let mut ui = UI_STATE.lock();
    let mut matched = 0usize;
    let blocked = channel_id == LOOT_TRIAL_CHANNEL && pickup_conflict(&ui);
    let Some(ch) = ui.channels.get_mut(&channel_id) else {
        for dst in out.iter_mut() {
            dst.pressed = false;
            dst.just_pressed = false;
            dst.just_released = false;
        }
        return 0;
    };
    for dst in out.iter_mut() {
        if let Some(src) = ch
            .watched
            .iter_mut()
            .find(|w| w.action_hash == dst.action_hash)
        {
            dst.pressed = src.pressed;
            dst.just_pressed = !blocked && src.just_pressed;
            dst.just_released = src.just_released;
            src.just_pressed = false;
            src.just_released = false;
            matched += 1;
        } else {
            dst.pressed = false;
            dst.just_pressed = false;
            dst.just_released = false;
        }
    }
    matched
}

pub fn submit_world_ui(
    channel_id: u32,
    watched: &[WatchedActionV1],
    prompt: &str,
    indicators: &[DoorIndicatorV1],
) -> bool {
    let mut ui = UI_STATE.lock();
    if watched.is_empty() && prompt.is_empty() && indicators.is_empty() {
        if let Some(existing) = ui.channels.get(&channel_id) {
            if existing.watched.is_empty()
                && existing.prompt.is_empty()
                && existing.indicators.is_empty()
            {
                return true;
            }
        } else {
            return true;
        }
    }

    let mut next_watched = Vec::with_capacity(watched.len().min(MAX_WATCHED_ACTIONS));
    let prev_watched = ui
        .channels
        .get(&channel_id)
        .map(|c| c.watched.as_slice())
        .unwrap_or(&[]);
    for w in watched.iter().take(MAX_WATCHED_ACTIONS) {
        if let Some(prev) = prev_watched
            .iter()
            .find(|old| old.action_hash == w.action_hash)
        {
            next_watched.push(WatchedActionV1 {
                action_hash: w.action_hash,
                suppress_vanilla: w.suppress_vanilla,
                pressed: prev.pressed,
                just_pressed: prev.just_pressed,
                just_released: prev.just_released,
            });
        } else {
            next_watched.push(WatchedActionV1 {
                action_hash: w.action_hash,
                suppress_vanilla: w.suppress_vanilla,
                pressed: false,
                just_pressed: false,
                just_released: false,
            });
        }
    }

    let ch = ui.channels.entry(channel_id).or_default();
    ch.watched = next_watched;
    ch.prompt.clear();
    ch.prompt.push_str(prompt);
    ch.indicators.clear();
    ch.indicators
        .extend(indicators.iter().copied().take(MAX_DOOR_INDICATORS));

    let active = ui
        .channels
        .values()
        .any(|c| !c.watched.is_empty() || !c.prompt.is_empty() || !c.indicators.is_empty())
        || !ui.last_rendered_prompt.is_empty()
        || crate::dev_overlay::is_inspector_blocking_game_pad();
    PER_FRAME_UI_ACTIVE.store(active, Ordering::Release);
    true
}

fn sanitize_cstr(text: &str) -> Option<CString> {
    let clean: String = text
        .chars()
        .map(|c| if c == '\0' { ' ' } else { c })
        .collect();
    CString::new(clean).ok()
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
    let needs_work = PER_FRAME_UI_ACTIVE.load(Ordering::Acquire)
        || SPAWN_WORK_ACTIVE.load(Ordering::Acquire)
        || crate::dev_overlay::is_inspector_blocking_game_pad()
        || seq.is_multiple_of(6)
        || PENDING_REQ_COUNT.load(Ordering::Acquire) != 0;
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
            h.invalidate_player_sample();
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

    // Throttle kinematics, collision, and wanted level sampling to every 6th tick
    // even when PER_FRAME_UI_ACTIVE schedules Defer(4) every frame.
    let cur_seq = TICK_SEQ.load(Ordering::Relaxed);
    let prev_sample_seq = LAST_SAMPLE_SEQ.load(Ordering::Relaxed);
    let should_sample = prev_sample_seq == 0 || cur_seq.wrapping_sub(prev_sample_seq) >= 6;
    if should_sample {
        LAST_SAMPLE_SEQ.store(cur_seq, Ordering::Relaxed);

        let mut sampled_pos = None;
        let mut sampled_ped = [0; 2];
        let mut interior = None;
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
                    let pos = Vec3::new(x, y, z);
                    sampled_pos = Some(pos);
                    sampled_ped = [me[0], me[1]];
                    interior =
                        InteriorSample::read(&addrs, sampled_ped, pos, |addr, args| unsafe {
                            call_native(addr, args)[0] as u32
                        });
                }
            }
        }
        if let Some(pos) = sampled_pos {
            let mut heading_deg = 0.0f32;
            if let Some(ped) = player_ped
                && let Some(fwd) = crate::memory::peek_val::<[f32; 3]>(ped + ENTITY_FORWARD_AT)
                && fwd[0].is_finite()
                && fwd[1].is_finite()
                && (fwd[0].abs() > 1e-4 || fwd[1].abs() > 1e-4)
            {
                heading_deg = (-fwd[0]).atan2(fwd[1]).to_degrees().rem_euclid(360.0);
            }
            let inside_collision = interior.is_some_and(InteriorSample::confirmed);
            // Player index zero is the local player, not a ped handle or a model hash.
            let character = addrs
                .character_fn
                .map(|handler| unsafe { call_native(handler, &[0])[0] as u32 });
            crate::host::with_host(|h| {
                crate::script_context::advance(cur_seq);
                if let Some(publisher) = &mut h.map_areas
                    && let Some(message) = publisher.sample(cur_seq)
                {
                    h.log(2, &format!("native_map {message}"));
                }
                if let Some(trace) = &mut h.region_trace
                    && let Some(line) = trace.sample(cur_seq, pos, live_wanted_level(), interior)
                {
                    h.log(2, &line);
                }
                h.observe_character(character);
                h.consume_accum_dt_and_update_kinematics_ext(
                    sampled_pos,
                    heading_deg,
                    inside_collision,
                    0.1,
                );
            });
            if let Some(probe) = addrs.economy {
                // Defer(4) owns the live handle here. Never call natives under the host lock.
                unsafe { probe.sample(addrs.base, sampled_ped, cur_seq) };
            }
        } else {
            crate::host::with_host(|h| {
                h.invalidate_player_sample();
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

        // Sample live player vehicle (entity_id, archetype +0x60 model_key, world pos, heading).
        let mut pveh = PlayerVehicleSnapshot::default();
        if let Some(veh_ptr) = addrs
            .player_vehicle_rva
            .and_then(|r| unsafe {
                crate::memory::read_in_image::<usize>(addrs.base, addrs.image_size, r)
            })
            .filter(|&p| p > 0x10000)
        {
            pveh.in_vehicle = true;
            pveh.entity_id = crate::memory::peek_val::<u32>(veh_ptr + ENTITY_ID_AT).unwrap_or(0);
            if let Some(arch_ptr) =
                crate::memory::peek_val::<usize>(veh_ptr + 0x20).filter(|&a| a > 0x10000)
            {
                pveh.model_key = crate::memory::peek_val::<u64>(arch_ptr + 0x60).unwrap_or(0);
            }
            if let Some(fwd) = crate::memory::peek_val::<[f32; 3]>(veh_ptr + ENTITY_FORWARD_AT)
                && fwd[0].is_finite()
                && fwd[1].is_finite()
                && (fwd[0].abs() > 1e-4 || fwd[1].abs() > 1e-4)
            {
                pveh.heading_deg = (-fwd[0]).atan2(fwd[1]).to_degrees().rem_euclid(360.0);
            }
            if let (Some(e2s_fn), Some(gc_fn)) =
                (addrs.entity_to_script_handle_fn, addrs.get_coords_fn)
            {
                let mut h16 = [0u64; 2];
                let e2s: unsafe extern "system" fn(usize, *mut [u64; 2], u32) =
                    unsafe { std::mem::transmute(e2s_fn) };
                unsafe { e2s(veh_ptr, &mut h16, 2) };
                if h16[0] != 0 {
                    let out = unsafe { call_native(gc_fn, &[h16[0], h16[1], 1]) };
                    let x = f32::from_bits(out[0] as u32);
                    let y = f32::from_bits((out[0] >> 32) as u32);
                    let z = f32::from_bits(out[1] as u32);
                    if x.is_finite() && y.is_finite() && z.is_finite() {
                        pveh.pos = Vec3::new(x, y, z);
                    }
                }
            }
        }
        *LIVE_PLAYER_VEHICLE.lock() = pveh;
        if let Some(pos) = sampled_pos {
            crate::features::sample(addrs.base, addrs.image_size, pveh.in_vehicle, pos);
        }
    }

    if player_ped.is_some() {
        // Service streamed pickups on every eligible frame, outside the host lock.
        crate::economy::loot_spawn::world::set_base(addrs.base);
        crate::economy::loot_spawn::world::tick();
        if let Some(line) = crate::economy::loot_spawn::world::take_log() {
            crate::host::with_host(|h| h.log(2, &line));
        }
        run_per_frame_ui_and_input(&addrs);
        if SPAWN_WORK_ACTIVE.load(Ordering::Acquire) {
            run_vehicle_spawn_tick(&addrs);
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
                                call_native(
                                    sh_fn,
                                    &[me[0], me[1], u64::from(heading_deg.to_bits())],
                                );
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
            GameThreadRequest::PostHudNotification(msg) => {
                if player_ped.is_some()
                    && !msg.is_empty()
                    && let (Some(prep_addr), Some(mgr_addr), Some(post_addr)) = (
                        addrs.hud_text_prep_addr,
                        addrs.hud_feed_mgr_addr,
                        addrs.hud_feed_post_addr,
                    )
                    && let Some(cstr) = sanitize_cstr(&msg)
                {
                    let prep: unsafe extern "C" fn() = unsafe { std::mem::transmute(prep_addr) };
                    let get_mgr: unsafe extern "C" fn() -> *mut c_void =
                        unsafe { std::mem::transmute(mgr_addr) };
                    let post: unsafe extern "C" fn(*mut c_void, *const c_char) -> i32 =
                        unsafe { std::mem::transmute(post_addr) };
                    unsafe {
                        prep();
                        let mgr = get_mgr();
                        if !mgr.is_null() {
                            post(mgr, cstr.as_ptr());
                        }
                    }
                }
            }
            GameThreadRequest::DespawnVehicle(entity_id) => {
                if entity_id != 0
                    && let (Some(get_veh_fn), Some(del_fn)) =
                        (addrs.veh_from_entity_id_fn, addrs.delete_vehicle_fn)
                {
                    let current_veh_ptr = addrs
                        .player_vehicle_rva
                        .and_then(|r| unsafe {
                            crate::memory::read_in_image::<usize>(addrs.base, addrs.image_size, r)
                        })
                        .filter(|&p| p > 0x10000);
                    let getter: unsafe extern "system" fn(u32) -> usize =
                        unsafe { std::mem::transmute(get_veh_fn) };
                    let veh_ptr = unsafe { getter(entity_id) };
                    if veh_ptr > 0x10000 && Some(veh_ptr) != current_veh_ptr {
                        let deleter: unsafe extern "system" fn(usize, u32) =
                            unsafe { std::mem::transmute(del_fn) };
                        unsafe { deleter(veh_ptr, 0) };
                    }
                }
            }
        }
    }
}

fn push_spawn_result(tag: u64, res: Result<u32, ()>) {
    let mut done = COMPLETED_SPAWNS.lock();
    if done.len() >= 32 {
        let _ = done.remove(0);
    }
    done.push((tag, res));
}

fn run_vehicle_spawn_tick(addrs: &CachedBridgeAddrs) {
    let (
        Some(lookup_fn),
        Some(req_fn),
        Some(loaded_fn),
        Some(rel_fn),
        Some(spawn_fn),
        Some(last_id_rva),
    ) = (
        addrs.model_lookup_fn,
        addrs.model_request_fn,
        addrs.model_loaded_fn,
        addrs.model_release_fn,
        addrs.vehicle_spawn_fn,
        addrs.cheat_last_veh_id_rva,
    )
    else {
        let mut q = SPAWN_QUEUE.lock();
        while let Some(job) = q.pop_front() {
            push_spawn_result(job.tag, Err(()));
        }
        SPAWN_WORK_ACTIVE.store(false, Ordering::Release);
        return;
    };

    let mut active = ACTIVE_SPAWN.lock();
    if active.is_none() {
        let Some(job) = SPAWN_QUEUE.lock().pop_front() else {
            SPAWN_WORK_ACTIVE.store(false, Ordering::Release);
            return;
        };
        let mut index = 0x3F_FFFFu32;
        let lookup: unsafe extern "system" fn(u64, *mut u32, u32) -> usize =
            unsafe { std::mem::transmute(lookup_fn) };
        unsafe { lookup(job.model_key, &mut index, 0) };
        if (!index & 0x3F_FFFF) == 0 {
            push_spawn_result(job.tag, Err(()));
            return;
        }
        let mut handle = [0u8; 16];
        let request: unsafe extern "system" fn(*mut u8, u32) -> *mut u8 =
            unsafe { std::mem::transmute(req_fn) };
        unsafe { request(handle.as_mut_ptr(), index) };
        *active = Some(VehicleSpawnPhase::WaitingLoad {
            job,
            handle,
            frames_left: MODEL_WAIT_FRAMES,
        });
    }

    let phase = active.take();
    match phase {
        Some(VehicleSpawnPhase::WaitingLoad {
            job,
            mut handle,
            frames_left,
        }) => {
            let loaded: unsafe extern "system" fn(*mut u8) -> bool =
                unsafe { std::mem::transmute(loaded_fn) };
            let release: unsafe extern "system" fn(*mut u8) =
                unsafe { std::mem::transmute(rel_fn) };
            if unsafe { loaded(handle.as_mut_ptr()) } {
                let last_ptr = (addrs.base + last_id_rva) as *mut u32;
                unsafe { last_ptr.write_volatile(CHEAT_VEH_DETACH_SENTINEL) };
                let spawn: unsafe extern "system" fn(u64) =
                    unsafe { std::mem::transmute(spawn_fn) };
                unsafe {
                    spawn(job.model_key);
                    release(handle.as_mut_ptr());
                }
                let eid = unsafe { last_ptr.read_volatile() };
                if (eid & CHEAT_VEH_DETACH_SENTINEL) != CHEAT_VEH_DETACH_SENTINEL && eid != 0 {
                    unsafe { last_ptr.write_volatile(CHEAT_VEH_DETACH_SENTINEL) };
                    place_vehicle_pose(addrs, eid, job.pos, job.heading_deg);
                    *active = Some(VehicleSpawnPhase::SettlingPose {
                        job,
                        entity_id: eid,
                        frames_left: SETTLE_POSE_FRAMES,
                    });
                } else {
                    *active = Some(VehicleSpawnPhase::WaitingEntity {
                        job,
                        frames_left: ENTITY_WAIT_FRAMES,
                    });
                }
            } else if frames_left <= 1 {
                unsafe { release(handle.as_mut_ptr()) };
                push_spawn_result(job.tag, Err(()));
            } else {
                *active = Some(VehicleSpawnPhase::WaitingLoad {
                    job,
                    handle,
                    frames_left: frames_left - 1,
                });
            }
        }
        Some(VehicleSpawnPhase::WaitingEntity { job, frames_left }) => {
            let last_ptr = (addrs.base + last_id_rva) as *mut u32;
            let eid = unsafe { last_ptr.read_volatile() };
            if (eid & CHEAT_VEH_DETACH_SENTINEL) != CHEAT_VEH_DETACH_SENTINEL && eid != 0 {
                unsafe { last_ptr.write_volatile(CHEAT_VEH_DETACH_SENTINEL) };
                place_vehicle_pose(addrs, eid, job.pos, job.heading_deg);
                *active = Some(VehicleSpawnPhase::SettlingPose {
                    job,
                    entity_id: eid,
                    frames_left: SETTLE_POSE_FRAMES,
                });
            } else if frames_left <= 1 {
                push_spawn_result(job.tag, Err(()));
            } else {
                *active = Some(VehicleSpawnPhase::WaitingEntity {
                    job,
                    frames_left: frames_left - 1,
                });
            }
        }
        Some(VehicleSpawnPhase::SettlingPose {
            job,
            entity_id,
            frames_left,
        }) => {
            place_vehicle_pose(addrs, entity_id, job.pos, job.heading_deg);
            if frames_left <= 1 {
                push_spawn_result(job.tag, Ok(entity_id));
            } else {
                *active = Some(VehicleSpawnPhase::SettlingPose {
                    job,
                    entity_id,
                    frames_left: frames_left - 1,
                });
            }
        }
        None => {}
    }

    let still_busy = active.is_some() || !SPAWN_QUEUE.lock().is_empty();
    SPAWN_WORK_ACTIVE.store(still_busy, Ordering::Release);
}

fn place_vehicle_pose(addrs: &CachedBridgeAddrs, entity_id: u32, pos: Vec3, heading_deg: f32) {
    let (Some(get_veh_fn), Some(e2s_fn), Some(set_coords_fn)) = (
        addrs.veh_from_entity_id_fn,
        addrs.entity_to_script_handle_fn,
        addrs.set_coords_fn,
    ) else {
        return;
    };
    let getter: unsafe extern "system" fn(u32) -> usize =
        unsafe { std::mem::transmute(get_veh_fn) };
    let veh_ptr = unsafe { getter(entity_id) };
    if veh_ptr <= 0x10000 {
        return;
    }
    let mut h16 = [0u64; 2];
    let e2s: unsafe extern "system" fn(usize, *mut [u64; 2], u32) =
        unsafe { std::mem::transmute(e2s_fn) };
    unsafe { e2s(veh_ptr, &mut h16, 2) };
    if h16[0] == 0 {
        return;
    }
    let xy = u64::from(pos.x.to_bits()) | (u64::from(pos.y.to_bits()) << 32);
    let z = u64::from(pos.z.to_bits());
    unsafe {
        call_native(set_coords_fn, &[h16[0], h16[1], xy, z, 0, 0, 0, 1, 0]);
    }
    if let Some(sh_fn) = addrs.set_heading_fn {
        unsafe {
            call_native(sh_fn, &[h16[0], h16[1], u64::from(heading_deg.to_bits())]);
        }
    }
}

fn run_per_frame_ui_and_input(addrs: &CachedBridgeAddrs) {
    let (watched_union, indicators_snap, active_prompt, last_prompt) = {
        let ui = UI_STATE.lock();
        let mut merged: Vec<(u32, bool, bool)> = Vec::new();
        for ch in ui.channels.values() {
            for w in &ch.watched {
                if let Some(existing) = merged.iter_mut().find(|e| e.0 == w.action_hash) {
                    existing.1 |= w.suppress_vanilla;
                    existing.2 |= w.pressed;
                } else {
                    merged.push((w.action_hash, w.suppress_vanilla, w.pressed));
                }
            }
        }
        if crate::dev_overlay::is_inspector_blocking_game_pad() {
            for &hash in &INSPECTOR_SUPPRESS_ACTIONS {
                if let Some(existing) = merged.iter_mut().find(|e| e.0 == hash) {
                    existing.1 = true;
                } else {
                    merged.push((hash, true, false));
                }
            }
        }

        let mut indicators = Vec::with_capacity(MAX_DOOR_INDICATORS);
        for ch in ui.channels.values() {
            for &ind in &ch.indicators {
                if indicators.len() >= MAX_DOOR_INDICATORS {
                    break;
                }
                indicators.push(ind);
            }
        }

        let prompts: Vec<&str> = ui
            .channels
            .values()
            .map(|c| c.prompt.trim())
            .filter(|p| !p.is_empty())
            .collect();
        (
            merged,
            indicators,
            prompts.join("\n"),
            ui.last_rendered_prompt.clone(),
        )
    };

    // 1. Poll watched PAD::* actions (and suppress vanilla actions when prompted).
    if !watched_union.is_empty() {
        let mut updates = Vec::with_capacity(watched_union.len());
        for (hash, suppress, prev_pressed) in watched_union {
            if suppress && let Some(dis_fn) = addrs.pad_disable_fn {
                unsafe { call_native(dis_fn, &[0, u64::from(hash), 1]) };
            }
            let now_pressed = addrs
                .pad_pressed_fn
                .is_some_and(|f| (unsafe { call_native(f, &[0, u64::from(hash)]) }[0] & 0xFF) != 0);
            let native_jp = addrs
                .pad_just_pressed_fn
                .is_some_and(|f| (unsafe { call_native(f, &[0, u64::from(hash)]) }[0] & 0xFF) != 0);
            let jp = native_jp || (now_pressed && !prev_pressed);
            let jr = !now_pressed && prev_pressed;
            updates.push((hash, now_pressed, jp, jr));
        }
        let mut ui = UI_STATE.lock();
        // A property or interior interaction must never also grant trial loot.
        let conflict = pickup_conflict(&ui);
        for (&id, ch) in &mut ui.channels {
            for &(hash, now_pressed, jp, jr) in &updates {
                if let Some(entry) = ch.watched.iter_mut().find(|w| w.action_hash == hash) {
                    entry.pressed = now_pressed;
                    entry.just_pressed =
                        (id != LOOT_TRIAL_CHANNEL || !conflict) && (entry.just_pressed || jp);
                    entry.just_released |= jr;
                }
            }
        }
    }

    // All world indicators go through the title renderer.
    if let Some(dm_fn) = addrs.draw_marker_fn {
        for ind in indicators_snap {
            if ind.alpha == 0 {
                continue;
            }
            let z = ind.pos.z + 0.35;
            let xy = u64::from(ind.pos.x.to_bits()) | (u64::from(ind.pos.y.to_bits()) << 32);
            let (r, g, b) = match ind.state {
                0 => (0.30_f32, 0.92_f32, 0.55_f32), // OpenUnlocked (Green)
                1 => (0.96_f32, 0.65_f32, 0.18_f32), // LockedBreachable (Amber)
                2 => (0.24_f32, 0.78_f32, 0.98_f32), // PropertyForSaleLegal (Sky Cyan)
                3 => (0.98_f32, 0.80_f32, 0.22_f32), // PropertyForSaleDirty (Gold)
                4 => (0.32_f32, 0.60_f32, 0.96_f32), // GarageBayEmpty (Cool Blue)
                _ => (0.20_f32, 0.90_f32, 0.75_f32), // GarageBayOccupied (Emerald Cyan)
            };
            let a = (f32::from(ind.alpha) / 255.0).clamp(0.0, 1.0);
            let scale = u64::from(0.22_f32.to_bits());
            let zero_f = u64::from(0.0_f32.to_bits());
            unsafe {
                call_native(
                    dm_fn,
                    &[
                        0, // UpsideDownCone
                        xy,
                        u64::from(z.to_bits()),
                        0,
                        0,
                        0,
                        0,
                        scale,
                        scale,
                        scale,
                        u64::from(r.to_bits()),
                        u64::from(g.to_bits()),
                        u64::from(b.to_bits()),
                        u64::from(a.to_bits()),
                        zero_f,
                        1, // bobUpAndDown
                        1, // faceCamera
                        0,
                        0,
                    ],
                );
            }
        }
    }

    // 3. Update or clear native HUD help prompt only on string change.
    if active_prompt != last_prompt
        && let (Some(prep_addr), Some(mgr_addr)) =
            (addrs.hud_text_prep_addr, addrs.hud_help_mgr_addr)
    {
        let prep: unsafe extern "C" fn() = unsafe { std::mem::transmute(prep_addr) };
        let get_mgr: unsafe extern "C" fn() -> *mut c_void =
            unsafe { std::mem::transmute(mgr_addr) };
        if !active_prompt.is_empty()
            && let Some(disp_addr) = addrs.hud_display_help_addr
            && let Some(cstr) = sanitize_cstr(&active_prompt)
        {
            let disp: unsafe extern "C" fn(*mut c_void, *const c_char, u8, u8, u8, i32) =
                unsafe { std::mem::transmute(disp_addr) };
            unsafe {
                prep();
                let mgr = get_mgr();
                if !mgr.is_null() {
                    disp(mgr, cstr.as_ptr(), 1, 0, 1, -1);
                }
            }
            UI_STATE.lock().last_rendered_prompt = active_prompt;
        } else if active_prompt.is_empty()
            && let Some(clr_addr) = addrs.hud_clear_help_addr
        {
            let clr: unsafe extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(clr_addr) };
            unsafe {
                prep();
                let mgr = get_mgr();
                if !mgr.is_null() {
                    clr(mgr);
                }
            }
            let mut ui = UI_STATE.lock();
            ui.last_rendered_prompt.clear();
            let still_active =
                ui.channels.values().any(|c| {
                    !c.watched.is_empty() || !c.prompt.is_empty() || !c.indicators.is_empty()
                }) || crate::dev_overlay::is_inspector_blocking_game_pad();
            PER_FRAME_UI_ACTIVE.store(still_active, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interior_read_uses_packed_position_and_two_slot_ped() {
        let mut sites = CachedBridgeAddrs {
            interior_from_collision_fn: Some(11),
            interior_from_entity_fn: Some(12),
            room_from_entity_fn: Some(13),
            ..Default::default()
        };
        let ped = [123, 456];
        let pos = Vec3::new(-403.24, 1700.99, 3.08);
        let s = InteriorSample::read(&sites, ped, pos, |addr, args| {
            if addr == 11 {
                assert_eq!(args[0] as u32, pos.x.to_bits());
                assert_eq!((args[0] >> 32) as u32, pos.y.to_bits());
                assert_eq!(args[1], u64::from(pos.z.to_bits()));
            } else {
                assert_eq!(args, ped);
            }
            if addr == 13 { 17 } else { 42 }
        })
        .unwrap();
        assert!(s.confirmed());
        for (collision, entity, room) in [
            (0, 0, 0),
            (42, 0, 17),
            (0, 42, 17),
            (41, 42, 17),
            (42, 42, 0),
            (42, 42, 0xE69E_4C84),
            (42, 42, u32::MAX),
        ] {
            assert!(
                !InteriorSample {
                    collision,
                    entity,
                    room
                }
                .confirmed()
            );
        }
        sites.room_from_entity_fn = None;
        assert!(InteriorSample::read(&sites, ped, pos, |_, _| unreachable!()).is_none());
    }

    #[test]
    #[ignore = "requires local v1.0.2.1 executable"]
    fn verify_local_interior_queries() {
        let exe = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe"
        ))
        .unwrap();
        let natives = Natives::scan_pe_file(&exe);
        assert_eq!(natives.find(GET_PLAYER_CHARACTER_HASH), Some(0x0450_0A90));
        assert_eq!(natives.find(GET_INTERIOR_FROM_COLLISION), Some(0x03E9_3280));
        assert_eq!(natives.find(GET_INTERIOR_FROM_ENTITY), Some(0x03E8_5E00));
        assert_eq!(natives.find(GET_ROOM_KEY_FROM_ENTITY), Some(0x03E8_76E0));
    }

    #[test]
    fn watched_action_latches_survive_submit_and_clear_on_poll() {
        let hash = 0x41AC_83D1;
        submit_world_ui(
            1,
            &[WatchedActionV1 {
                action_hash: hash,
                suppress_vanilla: true,
                ..Default::default()
            }],
            "~INPUT_LOOT~ Enter",
            &[],
        );
        submit_world_ui(
            2,
            &[WatchedActionV1 {
                action_hash: hash,
                suppress_vanilla: false,
                ..Default::default()
            }],
            "~INPUT_LOOT~ Buy Garage",
            &[],
        );
        submit_world_ui(
            LOOT_TRIAL_CHANNEL,
            &[WatchedActionV1 {
                action_hash: hash,
                ..Default::default()
            }],
            "Pickup",
            &[],
        );
        assert!(PER_FRAME_UI_ACTIVE.load(Ordering::Acquire));

        {
            let mut ui = UI_STATE.lock();
            for ch in ui.channels.values_mut() {
                if let Some(entry) = ch.watched.iter_mut().find(|w| w.action_hash == hash) {
                    entry.pressed = true;
                    entry.just_pressed = true;
                }
            }
        }

        // A diagnostic read sees the latch without consuming it.
        let view = six_core_interactions_v1();
        let entry = view.channels().iter().find(|row| row.id == 1).unwrap();
        assert_eq!(entry.prompt(), Some("~INPUT_LOOT~ Enter"));
        assert!(entry.actions()[0].just_pressed);

        // Re-submitting channel 1 preserves its unconsumed just_pressed latch.
        submit_world_ui(
            1,
            &[WatchedActionV1 {
                action_hash: hash,
                suppress_vanilla: false,
                ..Default::default()
            }],
            "",
            &[],
        );

        let mut polled1 = [WatchedActionV1 {
            action_hash: hash,
            ..Default::default()
        }];
        let mut polled2 = [WatchedActionV1 {
            action_hash: hash,
            ..Default::default()
        }];
        assert_eq!(poll_watched_actions(1, &mut polled1), 1);
        assert!(polled1[0].pressed);
        assert!(polled1[0].just_pressed);

        // Channel 2 must still have its independent just_pressed latch!
        assert_eq!(poll_watched_actions(2, &mut polled2), 1);
        assert!(polled2[0].pressed);
        assert!(polled2[0].just_pressed);

        // Second poll on channel 1 sees pressed=true but just_pressed consumed.
        assert_eq!(poll_watched_actions(1, &mut polled1), 1);
        assert!(polled1[0].pressed);
        assert!(!polled1[0].just_pressed);

        // Only the trial yields on competing prompts, even if it has an old latch.
        assert_eq!(poll_watched_actions(LOOT_TRIAL_CHANNEL, &mut polled1), 1);
        assert!(!polled1[0].just_pressed);
        submit_world_ui(LOOT_TRIAL_CHANNEL, &[], "", &[]);
        // Clearing all channels resets PER_FRAME_UI_ACTIVE.
        submit_world_ui(1, &[], "", &[]);
        submit_world_ui(2, &[], "", &[]);
        assert!(!PER_FRAME_UI_ACTIVE.load(Ordering::Acquire));
    }

    #[test]
    fn derives_vehicle_bridge_sites_from_synthetic_pe() {
        let mut img = vec![0u8; 0x3000];
        let tbl_rva = 0x100usize;
        let handler1_rva = 0x400usize;
        let handler2_rva = 0x440usize;
        let spawn_rva = 0x800usize;

        // Slots 8 and 9 point to handler1 and handler2
        img[tbl_rva + 8 * 8..tbl_rva + 9 * 8]
            .copy_from_slice(&(0x1_4000_0000u64 + handler1_rva as u64).to_le_bytes());
        img[tbl_rva + 9 * 8..tbl_rva + 10 * 8]
            .copy_from_slice(&(0x1_4000_0000u64 + handler2_rva as u64).to_le_bytes());

        for hrva in [handler1_rva, handler2_rva] {
            img[hrva..hrva + 6].copy_from_slice(&[0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9]);
            img[hrva + 14] = 0xE8;
            let rel = (spawn_rva as i32) - ((hrva + 19) as i32);
            img[hrva + 15..hrva + 19].copy_from_slice(&rel.to_le_bytes());
        }

        let put_call = |buf: &mut [u8], at: usize, target: usize| {
            buf[at] = 0xE8;
            let rel = (target as i32) - ((at + 5) as i32);
            buf[at + 1..at + 5].copy_from_slice(&rel.to_le_bytes());
        };
        put_call(&mut img, spawn_rva + 0x22, 0x1000);
        img[spawn_rva + 0x3B..spawn_rva + 0x3D].copy_from_slice(&[0x8B, 0x0D]);
        let eid_rel = (0x2000i32) - ((spawn_rva + 0x3B + 6) as i32);
        img[spawn_rva + 0x3D..spawn_rva + 0x41].copy_from_slice(&eid_rel.to_le_bytes());
        put_call(&mut img, spawn_rva + 0x41, 0x1100);
        put_call(&mut img, spawn_rva + 0x50, 0x1200);
        put_call(&mut img, spawn_rva + 0x81, 0x1300);
        put_call(&mut img, spawn_rva + 0x89, 0x1400);
        put_call(&mut img, spawn_rva + 0x251, 0x1500);

        let ped_rva = 0x1800usize;
        let helper_rva = 0x1900usize;
        put_call(&mut img, ped_rva + 0x10, helper_rva);
        img[ped_rva + 0x15..ped_rva + 0x19].copy_from_slice(&[0xC5, 0xF8, 0x10, 0x03]);
        img[helper_rva + 0x1D] = 0xE9;
        let e2s_rel = (0x1A00i32) - ((helper_rva + 0x1D + 5) as i32);
        img[helper_rva + 0x1E..helper_rva + 0x22].copy_from_slice(&e2s_rel.to_le_bytes());

        let derived = derive_vehicle_sites(&img, 0, img.len(), Some(tbl_rva), Some(ped_rva as u32));
        assert_eq!(derived.vehicle_spawn_rva, Some(spawn_rva));
        assert_eq!(derived.model_lookup_rva, Some(0x1000));
        assert_eq!(derived.cheat_last_veh_id_rva, Some(0x2000));
        assert_eq!(derived.veh_from_entity_id_rva, Some(0x1100));
        assert_eq!(derived.delete_vehicle_rva, Some(0x1200));
        assert_eq!(derived.model_request_rva, Some(0x1300));
        assert_eq!(derived.model_loaded_rva, Some(0x1400));
        assert_eq!(derived.model_release_rva, Some(0x1500));
        assert_eq!(derived.entity_to_script_handle_rva, Some(0x1A00));
    }

    #[test]
    fn hud_signatures_parse_cleanly() {
        let pats = [
            "E9 1B 00 00 00 CC CC CC CC CC CC CC CC CC CC CC 48 8B 05 81",
            "48 8B 05 31 86 78 07 C3 CC CC CC CC CC CC CC CC 48 63",
            "56 57 48 83 EC 28 48 89 CF 48 89 D1 48 89 D6 E8 2C 00 00 00 89 C0 48 89",
            "48 8B 05 41 5F 03 07 C3 CC CC CC CC CC CC CC CC",
            "41 57 41 56 41 54 56 57 55 53 48 83 EC 20 48 89 CE B9 20 00 00 00 44 89",
            "56 48 83 EC 20 48 89 CE B9 08 00 00 00 E8 EE 8B D3 02 48 89 C1 48 85 C0 74 0A 48 8D 05 9F 98 F3 03",
        ];
        for p in pats {
            let parsed = parse_pattern(p);
            assert!(!parsed.is_empty());
            assert!(parsed.iter().all(|b| b.is_some()));
        }
    }
}
