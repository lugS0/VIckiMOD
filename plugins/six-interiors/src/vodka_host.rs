//! Live introspection of the VODKA (`vodka.exe`) host process.
//!
//! Queries VODKA's own `F9` analytics monitor state (`larp_gpu::overlay::perf::TOGGLES`)
//! and `F10` settings menu state (`larp_hle::settings::OPEN`) directly in memory via
//! dynamic PE signature scanning, with a clean fallback when running outside `vodka.exe`
//! (e.g. unit tests or standalone runners).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// Matches `larp_gpu::overlay::perf::Size`: `Off = 0`, `Simple = 1`, `Full = 2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PerfMonitorState {
    #[default]
    Off = 0,
    Simple = 1,
    Full = 2,
}

impl PerfMonitorState {
    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub const fn is_full(self) -> bool {
        matches!(self, Self::Full)
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Off => Self::Simple,
            Self::Simple => Self::Full,
            Self::Full => Self::Off,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Simple => "Simple",
            Self::Full => "Full",
        }
    }
}

/// Snapshot of VODKA host overlay/menu state for a single frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HostOverlayStatus {
    pub perf_monitor: PerfMonitorState,
    pub f10_menu_open: bool,
    pub live_host_probed: bool,
}

const UNREAD_TOGGLES: u32 = u32::MAX;

/// Computes the initial 3-state monitor mode from `LARP_PERF_OVERLAY`.
/// Mirrors `larp_gpu::overlay::perf::State::from_env` (`"off"` / `"0"` / `"false"` -> `Off`,
/// `"full"` / `"2"` -> `Full`, anything else -> `Simple`).
pub fn initial_perf_state_from_env_val(val: Option<&str>) -> PerfMonitorState {
    let Some(raw) = val else {
        return PerfMonitorState::Off;
    };
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("off")
        || trimmed == "0"
        || trimmed.eq_ignore_ascii_case("false")
    {
        PerfMonitorState::Off
    } else if trimmed.eq_ignore_ascii_case("full") || trimmed == "2" {
        PerfMonitorState::Full
    } else {
        PerfMonitorState::Simple
    }
}

/// Computes the current 3-state monitor mode from `initial` + `TOGGLES` count.
/// When `toggles == u32::MAX` (`UNREAD`), VODKA hasn't rendered its first frame yet, so `initial` applies.
pub const fn state_from_toggles(initial: PerfMonitorState, toggles: u32) -> PerfMonitorState {
    if toggles == UNREAD_TOGGLES {
        return initial;
    }
    match (initial as u32 + toggles) % 3 {
        0 => PerfMonitorState::Off,
        1 => PerfMonitorState::Simple,
        _ => PerfMonitorState::Full,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HostOffsets {
    toggles_rva: usize,
    settings_open_rva: usize,
}

/// Dynamically scans a mapped `vodka.exe` PE image for `perf::TOGGLES` and `settings::OPEN`.
///
/// Signatures verified against `vodka.exe`:
/// 1. `perf::TOGGLES`: `.rdata` string `"LARP_PERF_OVERLAY"` -> `.text` `lea rdx, [rip+disp]`
///    (`48 8D 15 <i32>`), preceded within 32 bytes by `mov eax, [rip+TOGGLES]; cmp eax, -1`
///    (`8B 05 <i32> 83 F8 FF`).
/// 2. `settings::OPEN`: `.rdata` string `"F10 menu"` -> `.text` `lea rax, [rip+disp]; mov edx, 8`
///    (`48 8D 05 <i32> BA 08 00 00 00`), preceded within 24 bytes by
///    `movzx eax, byte ptr [rip+OPEN]; test al, al` (`0F B6 05 <i32> 84 C0`).
pub fn scan_vodka_pe_image(image: &[u8]) -> Option<(usize, usize)> {
    let text = find_pe_section(image, b".text\0\0\0")?;
    let rdata = find_pe_section(image, b".rdata\0\0")?;

    let toggles_rva = find_perf_toggles_rva(image, &text, &rdata)?;
    let settings_open_rva = find_settings_open_rva(image, &text, &rdata)?;
    Some((toggles_rva, settings_open_rva))
}

#[derive(Clone, Copy)]
struct PeSection {
    va: usize,
    raw_ptr: usize,
    raw_size: usize,
}

fn read_u16(buf: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(buf: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_i32(buf: &[u8], off: usize) -> Option<i32> {
    let bytes: [u8; 4] = buf.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

fn find_pe_section(image: &[u8], name: &[u8; 8]) -> Option<PeSection> {
    if image.get(0..2) != Some(b"MZ") {
        return None;
    }
    let e_lfanew = read_u32(image, 0x3C)? as usize;
    if image.get(e_lfanew..e_lfanew + 4) != Some(b"PE\0\0") {
        return None;
    }
    let num_sections = read_u16(image, e_lfanew + 6)? as usize;
    let opt_size = read_u16(image, e_lfanew + 20)? as usize;
    let sec_table = e_lfanew + 24 + opt_size;

    for idx in 0..num_sections {
        let off = sec_table + idx * 40;
        let sec_name = image.get(off..off + 8)?;
        if sec_name == name {
            let va = read_u32(image, off + 12)? as usize;
            let raw_size = read_u32(image, off + 16)? as usize;
            let raw_ptr = read_u32(image, off + 20)? as usize;
            return Some(PeSection {
                va,
                raw_ptr,
                raw_size,
            });
        }
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn section_slice<'a>(image: &'a [u8], sec: &PeSection) -> Option<(&'a [u8], usize)> {
    // In a mapped PE image in memory, sections live at `sec.va`; in a raw disk/synthetic buffer,
    // they may live at `sec.raw_ptr` or `sec.va`. Prefer `sec.va` if it fits and matches, else `raw_ptr`.
    if let Some(slice) = image.get(sec.va..sec.va.saturating_add(sec.raw_size)) {
        return Some((slice, sec.va));
    }
    let slice = image.get(sec.raw_ptr..sec.raw_ptr.saturating_add(sec.raw_size))?;
    Some((slice, sec.va))
}

fn resolve_rip_rel(instr_rva: usize, instr_len: usize, disp: i32) -> Option<usize> {
    let next = i64::try_from(instr_rva + instr_len).ok()?;
    let target = next.checked_add(i64::from(disp))?;
    usize::try_from(target).ok()
}

fn find_perf_toggles_rva(image: &[u8], text: &PeSection, rdata: &PeSection) -> Option<usize> {
    let (rdata_bytes, rdata_va) = section_slice(image, rdata)?;
    let str_off = find_bytes(rdata_bytes, b"LARP_PERF_OVERLAY")?;
    let str_rva = rdata_va + str_off;

    let (text_bytes, text_va) = section_slice(image, text)?;
    for i in 0..text_bytes.len().saturating_sub(7) {
        if text_bytes[i..i + 3] == [0x48, 0x8D, 0x15] {
            let disp = read_i32(text_bytes, i + 3)?;
            if resolve_rip_rel(text_va + i, 7, disp) == Some(str_rva) {
                let start = i.saturating_sub(32);
                for j in start..i.saturating_sub(8) {
                    if text_bytes[j..j + 2] == [0x8B, 0x05]
                        && text_bytes[j + 6..j + 9] == [0x83, 0xF8, 0xFF]
                    {
                        let t_disp = read_i32(text_bytes, j + 2)?;
                        return resolve_rip_rel(text_va + j, 6, t_disp);
                    }
                }
            }
        }
    }
    None
}

fn find_settings_open_rva(image: &[u8], text: &PeSection, rdata: &PeSection) -> Option<usize> {
    let (rdata_bytes, rdata_va) = section_slice(image, rdata)?;
    let str_off = find_bytes(rdata_bytes, b"F10 menu")?;
    let str_rva = rdata_va + str_off;

    let (text_bytes, text_va) = section_slice(image, text)?;
    for i in 0..text_bytes.len().saturating_sub(12) {
        if text_bytes[i..i + 3] == [0x48, 0x8D, 0x05]
            && text_bytes[i + 7..i + 12] == [0xBA, 0x08, 0x00, 0x00, 0x00]
        {
            let disp = read_i32(text_bytes, i + 3)?;
            if resolve_rip_rel(text_va + i, 7, disp) == Some(str_rva) {
                let start = i.saturating_sub(24);
                for j in start..i.saturating_sub(8) {
                    if text_bytes[j..j + 3] == [0x0F, 0xB6, 0x05]
                        && text_bytes[j + 7..j + 9] == [0x84, 0xC0]
                    {
                        let o_disp = read_i32(text_bytes, j + 3)?;
                        return resolve_rip_rel(text_va + j, 7, o_disp);
                    }
                }
            }
        }
    }
    None
}

static PROBED_ONCE: AtomicBool = AtomicBool::new(false);
static HOST_BASE: AtomicUsize = AtomicUsize::new(0);
static TOGGLES_RVA: AtomicUsize = AtomicUsize::new(0);
static SETTINGS_OPEN_RVA: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
fn ensure_host_probed() -> Option<(usize, HostOffsets)> {
    if !PROBED_ONCE.swap(true, Ordering::AcqRel) {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleA;

        let base = unsafe { GetModuleHandleA(std::ptr::null()) } as usize;
        if base != 0
            && let Some(size) = mapped_pe_size(base)
        {
            let image = unsafe { std::slice::from_raw_parts(base as *const u8, size) };
            if let Some((toggles_rva, settings_open_rva)) = scan_vodka_pe_image(image) {
                HOST_BASE.store(base, Ordering::Release);
                TOGGLES_RVA.store(toggles_rva, Ordering::Release);
                SETTINGS_OPEN_RVA.store(settings_open_rva, Ordering::Release);
            }
        }
    }

    let base = HOST_BASE.load(Ordering::Acquire);
    let toggles_rva = TOGGLES_RVA.load(Ordering::Acquire);
    let settings_open_rva = SETTINGS_OPEN_RVA.load(Ordering::Acquire);
    if base == 0 || toggles_rva == 0 || settings_open_rva == 0 {
        return None;
    }
    Some((
        base,
        HostOffsets {
            toggles_rva,
            settings_open_rva,
        },
    ))
}

#[cfg(windows)]
fn mapped_pe_size(base: usize) -> Option<usize> {
    let header = unsafe { std::slice::from_raw_parts(base as *const u8, 0x1000) };
    if header.get(0..2) != Some(b"MZ") {
        return None;
    }
    let e_lfanew = read_u32(header, 0x3C)? as usize;
    if header.get(e_lfanew..e_lfanew + 4) != Some(b"PE\0\0") {
        return None;
    }
    let size_of_image = read_u32(header, e_lfanew + 0x50)? as usize;
    (0x1000..=256 * 1024 * 1024)
        .contains(&size_of_image)
        .then_some(size_of_image)
}

#[cfg(not(windows))]
fn ensure_host_probed() -> Option<(usize, HostOffsets)> {
    let _ = (&PROBED_ONCE, &HOST_BASE, &TOGGLES_RVA, &SETTINGS_OPEN_RVA);
    None
}

/// Queries live `vodka.exe` state if present, otherwise returns `live_host_probed: false`
/// and lets callers use fallback local key tracking.
pub fn query_host_overlays() -> HostOverlayStatus {
    let Some((base, offsets)) = ensure_host_probed() else {
        return HostOverlayStatus::default();
    };

    let toggles_ptr = (base + offsets.toggles_rva) as *const AtomicU32;
    let open_ptr = (base + offsets.settings_open_rva) as *const AtomicBool;

    let toggles = unsafe { (*toggles_ptr).load(Ordering::Relaxed) };
    let f10_menu_open = unsafe { (*open_ptr).load(Ordering::Relaxed) };
    let initial = initial_perf_state_from_env_val(std::env::var("LARP_PERF_OVERLAY").ok().as_deref());

    HostOverlayStatus {
        perf_monitor: state_from_toggles(initial, toggles),
        f10_menu_open,
        live_host_probed: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_and_3_state_toggles_cycle_off_simple_full_off() {
        assert_eq!(initial_perf_state_from_env_val(None), PerfMonitorState::Off);
        assert_eq!(
            initial_perf_state_from_env_val(Some("off")),
            PerfMonitorState::Off
        );
        assert_eq!(
            initial_perf_state_from_env_val(Some("1")),
            PerfMonitorState::Simple
        );
        assert_eq!(
            initial_perf_state_from_env_val(Some("simple")),
            PerfMonitorState::Simple
        );
        assert_eq!(
            initial_perf_state_from_env_val(Some("full")),
            PerfMonitorState::Full
        );

        // Unread sentinel preserves initial state.
        assert_eq!(
            state_from_toggles(PerfMonitorState::Off, u32::MAX),
            PerfMonitorState::Off
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Simple, u32::MAX),
            PerfMonitorState::Simple
        );

        // 3-state cycle: Off -> Simple -> Full -> Off
        assert_eq!(
            state_from_toggles(PerfMonitorState::Off, 0),
            PerfMonitorState::Off
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Off, 1),
            PerfMonitorState::Simple
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Off, 2),
            PerfMonitorState::Full
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Off, 3),
            PerfMonitorState::Off
        );

        // Starting Simple: 0 -> Simple, 1 -> Full, 2 -> Off
        assert_eq!(
            state_from_toggles(PerfMonitorState::Simple, 0),
            PerfMonitorState::Simple
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Simple, 1),
            PerfMonitorState::Full
        );
        assert_eq!(
            state_from_toggles(PerfMonitorState::Simple, 2),
            PerfMonitorState::Off
        );
    }

    #[test]
    fn scans_synthetic_vodka_pe_for_toggles_and_f10_open() {
        let mut img = vec![0u8; 0x5000];
        img[0..2].copy_from_slice(b"MZ");
        img[0x3C..0x40].copy_from_slice(&(0x80u32).to_le_bytes());
        img[0x80..0x84].copy_from_slice(b"PE\0\0");
        img[0x86..0x88].copy_from_slice(&(2u16).to_le_bytes()); // NumberOfSections = 2
        img[0x94..0x96].copy_from_slice(&(0xF0u16).to_le_bytes()); // SizeOfOptionalHeader

        // Section 0: .text at VA 0x1000, size 0x1000
        let sec0 = 0x80 + 24 + 0xF0;
        img[sec0..sec0 + 8].copy_from_slice(b".text\0\0\0");
        img[sec0 + 12..sec0 + 16].copy_from_slice(&(0x1000u32).to_le_bytes());
        img[sec0 + 16..sec0 + 20].copy_from_slice(&(0x1000u32).to_le_bytes());
        img[sec0 + 20..sec0 + 24].copy_from_slice(&(0x1000u32).to_le_bytes());

        // Section 1: .rdata at VA 0x2000, size 0x1000
        let sec1 = sec0 + 40;
        img[sec1..sec1 + 8].copy_from_slice(b".rdata\0\0");
        img[sec1 + 12..sec1 + 16].copy_from_slice(&(0x2000u32).to_le_bytes());
        img[sec1 + 16..sec1 + 20].copy_from_slice(&(0x1000u32).to_le_bytes());
        img[sec1 + 20..sec1 + 24].copy_from_slice(&(0x2000u32).to_le_bytes());

        // Strings in .rdata
        let perf_str_rva = 0x2100usize;
        img[perf_str_rva..perf_str_rva + 17].copy_from_slice(b"LARP_PERF_OVERLAY");
        let f10_str_rva = 0x2200usize;
        img[f10_str_rva..f10_str_rva + 8].copy_from_slice(b"F10 menu");

        let expected_toggles_rva = 0x3400usize;
        let expected_open_rva = 0x4123usize;

        // .text sequence 1 (at 0x1020): mov eax, [rip+toggles]; cmp eax, -1 ... lea rdx, [rip+perf_str]
        let t_mov = 0x1020usize;
        let t_disp = (expected_toggles_rva as i64 - (t_mov as i64 + 6)) as i32;
        img[t_mov..t_mov + 2].copy_from_slice(&[0x8B, 0x05]);
        img[t_mov + 2..t_mov + 6].copy_from_slice(&t_disp.to_le_bytes());
        img[t_mov + 6..t_mov + 9].copy_from_slice(&[0x83, 0xF8, 0xFF]);

        let t_lea = 0x1030usize;
        let s1_disp = (perf_str_rva as i64 - (t_lea as i64 + 7)) as i32;
        img[t_lea..t_lea + 3].copy_from_slice(&[0x48, 0x8D, 0x15]);
        img[t_lea + 3..t_lea + 7].copy_from_slice(&s1_disp.to_le_bytes());

        // .text sequence 2 (at 0x1100): movzx eax, [rip+open]; test al, al ... lea rax, [rip+f10_str]; mov edx, 8
        let o_mov = 0x1100usize;
        let o_disp = (expected_open_rva as i64 - (o_mov as i64 + 7)) as i32;
        img[o_mov..o_mov + 3].copy_from_slice(&[0x0F, 0xB6, 0x05]);
        img[o_mov + 3..o_mov + 7].copy_from_slice(&o_disp.to_le_bytes());
        img[o_mov + 7..o_mov + 9].copy_from_slice(&[0x84, 0xC0]);

        let o_lea = 0x1110usize;
        let s2_disp = (f10_str_rva as i64 - (o_lea as i64 + 7)) as i32;
        img[o_lea..o_lea + 3].copy_from_slice(&[0x48, 0x8D, 0x05]);
        img[o_lea + 3..o_lea + 7].copy_from_slice(&s2_disp.to_le_bytes());
        img[o_lea + 7..o_lea + 12].copy_from_slice(&[0xBA, 0x08, 0x00, 0x00, 0x00]);

        assert_eq!(
            scan_vodka_pe_image(&img),
            Some((expected_toggles_rva, expected_open_rva))
        );
    }
}
