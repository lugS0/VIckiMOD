//! Unified layered Win32 overlay for `six_core.dll`:
//! - `[F11]` Multi-tab Dev Inspector (`[PgUp]/[PgDn]` switches between Mod 01 / Mod 02 / ...)
//! - `[F9]` Discovered Interiors / Garages Debug Radar synced with VODKA's 3-state monitor
//! - Automatically hides and isolates keys whenever VODKA's `[F10]` Settings Menu is open.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use six_sdk::abi::{DevInspectorInputV1, PerfMonitorState};
use six_sdk::abi::{MAX_VENUE_QUADS, VENUE_MAP_SIZE, VenueQuadV1};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    ETO_CLIPPED, ExtTextOutW, FW_SEMIBOLD, GetDC, HBITMAP, HDC, HFONT, ReleaseDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_DOWN, VK_F9, VK_F11, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClientRect,
    GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MSG,
    PM_REMOVE, PeekMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::vodka_host::{self, HostOverlayStatus};

const VK_PRIOR_KEY: i32 = 0x21; // Page Up
const VK_NEXT_KEY: i32 = 0x22; // Page Down

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DevTabModel {
    pub tab_name: String,
    pub status_line: String,
    pub rows: Vec<String>,
    pub selected_row: usize,
    pub radar_lines: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OverlayState {
    tabs: BTreeMap<u32, DevTabModel>,
    active_channel: u32,
    inspector_open: bool,
    perf_monitor: PerfMonitorState,
    f10_menu_open: bool,
    nav_up: bool,
    nav_down: bool,
    nav_left: bool,
    nav_right: bool,
    nav_confirm: bool,
    nav_back: bool,
}

static STATE: Mutex<OverlayState> = Mutex::new(OverlayState {
    tabs: BTreeMap::new(),
    active_channel: 0,
    inspector_open: false,
    perf_monitor: PerfMonitorState::Off,
    f10_menu_open: false,
    nav_up: false,
    nav_down: false,
    nav_left: false,
    nav_right: false,
    nav_confirm: false,
    nav_back: false,
});
static INSPECTOR_OPEN: AtomicBool = AtomicBool::new(false);
static F10_OPEN: AtomicBool = AtomicBool::new(false);
static UI_STARTED: AtomicBool = AtomicBool::new(false);

pub fn is_inspector_blocking_game_pad() -> bool {
    INSPECTOR_OPEN.load(Ordering::Relaxed) && !F10_OPEN.load(Ordering::Relaxed)
}

pub fn publish_tab(channel_id: u32, model: DevTabModel) {
    let mut g = STATE.lock();
    g.tabs.insert(channel_id, model);
    if g.active_channel == 0 || !g.tabs.contains_key(&g.active_channel) {
        g.active_channel = g.tabs.keys().copied().next().unwrap_or(0);
    }
}

pub fn poll_input_for_channel(channel_id: u32) -> DevInspectorInputV1 {
    let mut g = STATE.lock();
    let is_active_tab = g.active_channel == channel_id;
    let mut out = DevInspectorInputV1 {
        inspector_open: g.inspector_open,
        is_active_tab,
        perf_monitor: g.perf_monitor as u8,
        f10_menu_open: g.f10_menu_open,
        nav_up: false,
        nav_down: false,
        nav_left: false,
        nav_right: false,
        nav_confirm: false,
        nav_back: false,
    };
    if is_active_tab {
        out.nav_up = g.nav_up;
        out.nav_down = g.nav_down;
        out.nav_left = g.nav_left;
        out.nav_right = g.nav_right;
        out.nav_confirm = g.nav_confirm;
        out.nav_back = g.nav_back;
        g.nav_up = false;
        g.nav_down = false;
        g.nav_left = false;
        g.nav_right = false;
        g.nav_confirm = false;
        g.nav_back = false;
    }
    out
}

fn cycle_active_tab(st: &mut OverlayState, forward: bool) {
    let keys: Vec<u32> = st.tabs.keys().copied().collect();
    if keys.is_empty() {
        st.active_channel = 0;
        return;
    }
    let pos = keys
        .iter()
        .position(|&k| k == st.active_channel)
        .unwrap_or(0);
    let next = if forward {
        (pos + 1) % keys.len()
    } else {
        (pos + keys.len() - 1) % keys.len()
    };
    st.active_channel = keys[next];
    st.nav_up = false;
    st.nav_down = false;
    st.nav_left = false;
    st.nav_right = false;
    st.nav_confirm = false;
    st.nav_back = false;
}

pub fn start_overlay_thread() {
    if std::env::var("SIX_CORE_NO_OVERLAY").as_deref() == Ok("1") {
        return;
    }
    if UI_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("six-core-dev-ui".into())
        .spawn(overlay_thread_main);
}

/// Fixes GDI `ExtTextOutW` zeroed alpha channel over pre-filled translucent ARGB card pixels.
pub fn fixup_gdi_text_alpha_region(
    pixels: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
) {
    let x0 = rx.max(0) as usize;
    let y0 = ry.max(0) as usize;
    let x1 = (rx + rw).min(buf_w as i32).max(0) as usize;
    let y1 = (ry + rh).min(buf_h as i32).max(0) as usize;
    for y in y0..y1 {
        let row = y * buf_w;
        for px in &mut pixels[row + x0..row + x1] {
            if (*px >> 24) == 0 && (*px & 0x00FF_FFFF) != 0 {
                *px |= 0xFF00_0000;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_premul_rect(
    pixels: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
    argb: u32,
) {
    let x0 = rx.max(0) as usize;
    let y0 = ry.max(0) as usize;
    let x1 = (rx + rw).min(buf_w as i32).max(0) as usize;
    let y1 = (ry + rh).min(buf_h as i32).max(0) as usize;
    for y in y0..y1 {
        let row = y * buf_w;
        pixels[row + x0..row + x1].fill(argb);
    }
}

/// Clears only the card bounding rectangles drawn in the previous frame.
pub fn clear_dirty_rects(
    pixels: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    rects: &[(i32, i32, i32, i32)],
) {
    for &(rx, ry, rw, rh) in rects {
        fill_premul_rect(pixels, buf_w, buf_h, rx, ry, rw, rh, 0);
    }
}

fn premul_argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    let af = u32::from(a);
    let pr = (u32::from(r) * af) / 255;
    let pg = (u32::from(g) * af) / 255;
    let pb = (u32::from(b) * af) / 255;
    (u32::from(a) << 24) | (pr << 16) | (pg << 8) | pb
}

struct EnumState {
    pid: u32,
    overlay_hwnd: HWND,
    found: HWND,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
    let st = unsafe { &mut *(lparam as *mut EnumState) };
    if hwnd == st.overlay_hwnd || unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut win_pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut win_pid) };
    if win_pid != st.pid {
        return 1;
    }
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) } != 0
        && (rc.right - rc.left) >= 640
        && (rc.bottom - rc.top) >= 480
    {
        st.found = hwnd;
        return 0;
    }
    1
}

fn find_game_window(overlay_hwnd: HWND) -> HWND {
    let mut st = EnumState {
        pid: unsafe { GetCurrentProcessId() },
        overlay_hwnd,
        found: std::ptr::null_mut(),
    };
    unsafe { EnumWindows(Some(enum_windows_cb), (&raw mut st) as LPARAM) };
    st.found
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn inspector_toggle_vk() -> i32 {
    if let Ok(raw) = std::env::var("SIX_INSPECTOR_VK") {
        let s = raw.trim();
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            if let Ok(v) = i32::from_str_radix(hex, 16) {
                return v;
            }
        } else if let Ok(v) = s.parse::<i32>() {
            return v;
        }
    }
    i32::from(VK_F11)
}

fn poll_dev_keys(
    prev: &mut [bool; 10],
    inspector_vk: i32,
    host: HostOverlayStatus,
    fallback_perf: &mut PerfMonitorState,
) {
    F10_OPEN.store(host.f10_menu_open, Ordering::Relaxed);
    if host.f10_menu_open {
        *prev = [false; 10];
        let mut g = STATE.lock();
        g.f10_menu_open = true;
        g.perf_monitor = host.perf_monitor;
        return;
    }

    let inspector_open = INSPECTOR_OPEN.load(Ordering::Relaxed);
    let vks = [
        inspector_vk,
        i32::from(VK_F9),
        i32::from(VK_UP),
        i32::from(VK_DOWN),
        i32::from(VK_LEFT),
        i32::from(VK_RIGHT),
        i32::from(VK_RETURN),
        i32::from(VK_BACK),
        VK_PRIOR_KEY,
        VK_NEXT_KEY,
    ];
    let mut now = [false; 10];
    let count = if inspector_open { 10 } else { 2 };
    for i in 0..count {
        now[i] = (unsafe { GetAsyncKeyState(vks[i]) } as u16 & 0x8000) != 0;
    }

    let mut g = STATE.lock();
    g.f10_menu_open = false;
    if host.live_host_probed {
        g.perf_monitor = host.perf_monitor;
    } else {
        if now[1] && !prev[1] {
            *fallback_perf = fallback_perf.cycle_next();
        }
        g.perf_monitor = *fallback_perf;
    }

    if now[0] && !prev[0] {
        g.inspector_open = !g.inspector_open;
        INSPECTOR_OPEN.store(g.inspector_open, Ordering::Relaxed);
    }
    if g.inspector_open {
        if now[8] && !prev[8] {
            cycle_active_tab(&mut g, false);
        } else if now[9] && !prev[9] {
            cycle_active_tab(&mut g, true);
        } else {
            if now[2] && !prev[2] {
                g.nav_up = true;
            }
            if now[3] && !prev[3] {
                g.nav_down = true;
            }
            if now[4] && !prev[4] {
                g.nav_left = true;
            }
            if now[5] && !prev[5] {
                g.nav_right = true;
            }
            if now[6] && !prev[6] {
                g.nav_confirm = true;
            }
            if now[7] && !prev[7] {
                g.nav_back = true;
                g.inspector_open = false;
                INSPECTOR_OPEN.store(false, Ordering::Relaxed);
            }
        }
    }
    *prev = now;
}

fn draw_text_clipped(
    hdc: HDC,
    x: i32,
    y: i32,
    clip_rc: &RECT,
    text: &str,
    color: COLORREF,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(hdc, color);
        ExtTextOutW(
            hdc,
            x,
            y,
            ETO_CLIPPED,
            clip_rc,
            wide.as_ptr(),
            wide.len() as u32,
            std::ptr::null(),
        );
    }
}

#[derive(Clone, PartialEq, Eq)]
struct RenderSnapshot {
    inspector_open: bool,
    active_channel: u32,
    tabs: BTreeMap<u32, DevTabModel>,
    map: VenueMap,
}

#[derive(Default, Clone, PartialEq, Eq)]
struct VenueMap {
    rooms: Vec<VenueQuadV1>,
    heading: i16,
    indoors: bool,
}

static MAP_DEBUG: AtomicBool = AtomicBool::new(false);

pub(crate) fn enable_map_debug(enabled: bool) {
    MAP_DEBUG.store(enabled, Ordering::Release);
}

static VENUE_MAP: Mutex<VenueMap> = Mutex::new(VenueMap {
    rooms: Vec::new(),
    heading: 0,
    indoors: false,
});

/// # Safety
/// For nonzero count, rooms must point to count readable VenueQuadV1 values.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn six_core_venue_map_v1(
    rooms: *const VenueQuadV1,
    count: usize,
    heading: i16,
    indoors: bool,
) {
    if !MAP_DEBUG.load(Ordering::Acquire) {
        return;
    }
    let mut map = VENUE_MAP.lock();
    map.rooms.clear();
    if rooms.is_null() || count == 0 || count > MAX_VENUE_QUADS {
        map.heading = 0;
        map.indoors = false;
        return;
    }
    map.rooms
        .extend_from_slice(unsafe { std::slice::from_raw_parts(rooms, count) });
    map.heading = heading;
    map.indoors = indoors;
}

impl VenueMap {
    fn draw(&self, pixels: &mut [u32], stride: usize, left: usize, top: usize) {
        const SIZE: usize = VENUE_MAP_SIZE as usize;
        const HALF: f32 = SIZE as f32 / 2.0;
        // Rasterize clipped, rotated quads into a room index buffer, then trace
        // exterior edges or individual room boundaries without double tinting.
        let mut ids = vec![0u8; SIZE * SIZE];
        for (i, room) in self.rooms.iter().enumerate().rev() {
            for (y, row) in ids.as_chunks_mut::<{ SIZE }>().0.iter_mut().enumerate() {
                let scan = y as f32 + 0.5 - HALF;
                let mut start = SIZE;
                let mut end = 0;
                let mut prev = room.points[3];
                for point in room.points {
                    let [ax, ay] = prev.map(f32::from);
                    let [bx, by] = point.map(f32::from);
                    if (ay > scan) != (by > scan) {
                        let x = ax + (bx - ax) * (scan - ay) / (by - ay);
                        let col = (x + HALF).round().clamp(0.0, SIZE as f32) as usize;
                        start = start.min(col);
                        end = end.max(col);
                    }
                    prev = point;
                }
                if start < end {
                    row[start..end].fill((i + 1) as u8);
                }
            }
        }
        let (sin, cos) = (self.heading as f32).to_radians().sin_cos();
        for (index, &id) in ids.iter().enumerate() {
            let (x, y) = (index % SIZE, index / SIZE);
            let (dx, dy) = (x as f32 - HALF, y as f32 - HALF);
            let forward = -dx * sin - dy * cos;
            let side = (dx * cos - dy * sin).abs();
            let border = x == 0 || y == 0 || x == SIZE - 1 || y == SIZE - 1;
            let pixel = if forward >= -5.0 && side <= (9.0 - forward) * 0.4 {
                0xffff_ffff
            } else if dx * dx + dy * dy <= 100.0 {
                0xff11_1821
            } else if border {
                premul_argb(195, 122, 144, 157)
            } else if id != 0 {
                let [r, g, b] = self.rooms[id as usize - 1].rgb;
                let edge = [index - 1, index + 1, index - SIZE, index + SIZE]
                    .iter()
                    .any(|&n| ids[n] == 0 || (self.indoors && ids[n] != id));
                if edge {
                    premul_argb(250, r, g, b)
                } else {
                    premul_argb(190, r / 2, g / 2, b / 2)
                }
            } else {
                premul_argb(155, 16, 23, 31)
            };
            pixels[(top + y) * stride + left + x] = pixel;
        }
    }
}

fn overlay_thread_main() {
    unsafe { SetThreadDpiAwarenessContext(-4isize as _) };
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_name: Vec<u16> = "SixCoreDevOverlayClass\0".encode_utf16().collect();
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe { RegisterClassExW(&wc) };

    let title: Vec<u16> = "six_core_dev_hud\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            640,
            480,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let font_face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    let font: HFONT = unsafe {
        CreateFontW(
            18,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            font_face.as_ptr(),
        )
    };

    let mut dib_w = 0i32;
    let mut dib_h = 0i32;
    let mut mem_dc: HDC = std::ptr::null_mut();
    let mut dib_bmp: HBITMAP = std::ptr::null_mut();
    let mut dib_bits: *mut c_void = std::ptr::null_mut();
    let mut prev_keys = [false; 10];
    let inspector_vk = inspector_toggle_vk();
    let mut fallback_perf = vodka_host::initial_perf_state_from_env_val(
        std::env::var("LARP_PERF_OVERLAY").ok().as_deref(),
    );
    let mut cached_game_hwnd: HWND = std::ptr::null_mut();
    let mut enum_cooldown = 0u32;
    let mut window_shown = false;
    let mut last_win_rect = (0i32, 0i32, 0i32, 0i32);
    let mut last_rendered: Option<(RenderSnapshot, (i32, i32, i32, i32))> = None;
    let mut dirty_rects: Vec<(i32, i32, i32, i32)> = Vec::new();

    loop {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !cached_game_hwnd.is_null() && unsafe { IsWindow(cached_game_hwnd) } == 0 {
            cached_game_hwnd = std::ptr::null_mut();
        }
        if cached_game_hwnd.is_null() {
            if enum_cooldown == 0 {
                cached_game_hwnd = find_game_window(hwnd);
                enum_cooldown = 15;
            } else {
                enum_cooldown -= 1;
            }
        }
        let game_hwnd = cached_game_hwnd;
        let fg_ok = !game_hwnd.is_null()
            && unsafe { IsIconic(game_hwnd) } == 0
            && unsafe { GetForegroundWindow() } == game_hwnd;

        let host = vodka_host::query_host_overlays();
        if fg_ok {
            poll_dev_keys(&mut prev_keys, inspector_vk, host, &mut fallback_perf);
        } else {
            prev_keys = [false; 10];
        }

        let snap = {
            let g = STATE.lock();
            RenderSnapshot {
                inspector_open: g.inspector_open,
                active_channel: g.active_channel,
                tabs: g.tabs.clone(),
                map: VENUE_MAP.lock().clone(),
            }
        };
        let has_radar = snap.tabs.values().any(|t| !t.radar_lines.is_empty());
        let visible =
            !host.f10_menu_open && (snap.inspector_open || has_radar || !snap.map.rooms.is_empty());

        if !fg_ok || !visible {
            if window_shown {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                window_shown = false;
                last_rendered = None;
            }
            std::thread::sleep(std::time::Duration::from_millis(if fg_ok { 16 } else { 100 }));
            continue;
        }

        let mut rc = RECT::default();
        unsafe { GetClientRect(game_hwnd, &mut rc) };
        let w = (rc.right - rc.left).max(640);
        let h = (rc.bottom - rc.top).max(480);

        let mut pt_tl = POINT { x: 0, y: 0 };
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(game_hwnd, &mut pt_tl);
        }
        let rect = (pt_tl.x, pt_tl.y, w, h);

        if !window_shown || rect != last_win_rect {
            unsafe {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    pt_tl.x,
                    pt_tl.y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            window_shown = true;
            last_win_rect = rect;
        }

        if w != dib_w || h != dib_h {
            if !dib_bmp.is_null() {
                unsafe { DeleteObject(dib_bmp) };
            }
            if !mem_dc.is_null() {
                unsafe { DeleteDC(mem_dc) };
            }
            let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
            mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            dib_bmp = unsafe {
                CreateDIBSection(
                    screen_dc,
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut dib_bits,
                    std::ptr::null_mut(),
                    0,
                )
            };
            unsafe { ReleaseDC(std::ptr::null_mut(), screen_dc) };
            if !mem_dc.is_null() && !dib_bmp.is_null() {
                unsafe {
                    SelectObject(mem_dc, dib_bmp);
                    if !font.is_null() {
                        SelectObject(mem_dc, font);
                    }
                    SetBkMode(mem_dc, TRANSPARENT as i32);
                }
                dib_w = w;
                dib_h = h;
                dirty_rects.clear();
                last_rendered = None;
            }
        }

        if let Some((prev_snap, prev_rect)) = &last_rendered
            && *prev_snap == snap
            && *prev_rect == rect
        {
            std::thread::sleep(std::time::Duration::from_millis(16));
            continue;
        }

        if !dib_bits.is_null() && !mem_dc.is_null() {
            let uw = dib_w as usize;
            let uh = dib_h as usize;
            let pixels = unsafe { std::slice::from_raw_parts_mut(dib_bits.cast::<u32>(), uw * uh) };
            clear_dirty_rects(pixels, uw, uh, &dirty_rects);
            dirty_rects.clear();

            let card_bg = premul_argb(215, 14, 18, 26);

            if !snap.map.rooms.is_empty() {
                let size = VENUE_MAP_SIZE;
                let x = dib_w - size - 28;
                let y = dib_h - size - 36;
                snap.map.draw(pixels, uw, x as usize, y as usize);
                let clip = RECT {
                    left: x,
                    top: y,
                    right: x + size,
                    bottom: y + size,
                };
                let scale = if snap.map.indoors {
                    "N    44 m"
                } else {
                    "N    140 m"
                };
                draw_text_clipped(mem_dc, x + 7, y + 4, &clip, scale, 0x00ff_ffff);
                fixup_gdi_text_alpha_region(pixels, uw, uh, x, y, size, size);
                dirty_rects.push((x, y, size, size));
            }

            // Top-right [F9] radar cards stacked across registered plugin tabs.
            let mut ry_cursor = 24;
            for tab in snap.tabs.values() {
                if tab.radar_lines.is_empty() {
                    continue;
                }
                let rw = 360;
                let rx = dib_w - rw - 28;
                let rh = 34 + (tab.radar_lines.len() as i32 * 22);
                let rclip = RECT {
                    left: rx,
                    top: ry_cursor,
                    right: rx + rw,
                    bottom: ry_cursor + rh,
                };
                fill_premul_rect(pixels, uw, uh, rx, ry_cursor, rw, rh, card_bg);
                fill_premul_rect(
                    pixels,
                    uw,
                    uh,
                    rx,
                    ry_cursor,
                    rw,
                    26,
                    premul_argb(235, 25, 42, 74),
                );
                let title = format!("{} RADAR [F9]", tab.tab_name);
                draw_text_clipped(mem_dc, rx + 12, ry_cursor + 4, &rclip, &title, 0x008A_E0FF);
                for (idx, line) in tab.radar_lines.iter().enumerate() {
                    draw_text_clipped(
                        mem_dc,
                        rx + 12,
                        ry_cursor + 30 + (idx as i32 * 22),
                        &rclip,
                        line,
                        0x00E0_E6F0,
                    );
                }
                fixup_gdi_text_alpha_region(pixels, uw, uh, rx, ry_cursor, rw, rh);
                dirty_rects.push((rx, ry_cursor, rw, rh));
                ry_cursor += rh + 12;
            }

            // Top-left [F11] Dev Inspector card for the active plugin tab.
            if snap.inspector_open
                && let Some(tab) = snap.tabs.get(&snap.active_channel)
            {
                let mw = 600;
                let mh = 76 + (tab.rows.len() as i32 * 28);
                let clip = RECT {
                    left: 28,
                    top: 64,
                    right: 28 + mw,
                    bottom: 64 + mh,
                };
                fill_premul_rect(pixels, uw, uh, 28, 64, mw, mh, card_bg);
                fill_premul_rect(pixels, uw, uh, 28, 64, mw, 60, premul_argb(235, 25, 42, 74));

                let tab_keys: Vec<u32> = snap.tabs.keys().copied().collect();
                let tab_idx = tab_keys
                    .iter()
                    .position(|&k| k == snap.active_channel)
                    .unwrap_or(0)
                    + 1;
                let header = if tab_keys.len() > 1 {
                    format!(
                        "SIX-MODS DEV INSPECTOR [F11]  |  [PgUp/PgDn] < {}/{} {} >",
                        tab_idx,
                        tab_keys.len(),
                        tab.tab_name
                    )
                } else {
                    format!("SIX-MODS DEV INSPECTOR [F11]  |  {}", tab.tab_name)
                };
                draw_text_clipped(mem_dc, 42, 70, &clip, &header, 0x008A_E0FF);
                draw_text_clipped(mem_dc, 42, 94, &clip, &tab.status_line, 0x00D8_DCE6);
                for (idx, line) in tab.rows.iter().enumerate() {
                    let ry = 132 + (idx as i32 * 28);
                    let sel = idx == tab.selected_row;
                    if sel {
                        fill_premul_rect(
                            pixels,
                            uw,
                            uh,
                            34,
                            ry - 2,
                            mw - 12,
                            24,
                            premul_argb(220, 52, 82, 130),
                        );
                    }
                    let col = if sel { 0x00FF_FFFF } else { 0x00C8_D0DE };
                    draw_text_clipped(mem_dc, 44, ry, &clip, line, col);
                }
                fixup_gdi_text_alpha_region(pixels, uw, uh, 28, 64, mw, mh);
                dirty_rects.push((28, 64, mw, mh));
            }

            let dst_pt = POINT { x: pt_tl.x, y: pt_tl.y };
            let src_pt = POINT { x: 0, y: 0 };
            let sz = SIZE { cx: dib_w, cy: dib_h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            unsafe {
                UpdateLayeredWindow(
                    hwnd,
                    std::ptr::null_mut(),
                    &dst_pt,
                    &sz,
                    mem_dc,
                    &src_pt,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
            }
            last_rendered = Some((snap, rect));
        }

        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn venue_map_clips_to_tile_and_draws_partitions_only_indoors() {
        let room = |a, b| VenueQuadV1 {
            points: [[a, -35], [b, -35], [b, 35], [a, 35]],
            rgb: [100, 225, 150],
        };
        let mut map = VenueMap {
            rooms: vec![room(-300, 20), room(20, 55)],
            ..Default::default()
        };
        let mut pixels = vec![0; 200 * 200];
        map.draw(&mut pixels, 200, 4, 4);
        assert_eq!(pixels[100 * 200 + 3], 0);
        assert_eq!(pixels[100 * 200 + 100], 0xffff_ffff);
        let wall = 100 * 200 + 120;
        assert_eq!(pixels[wall], pixels[wall + 1]);
        map.indoors = true;
        map.draw(&mut pixels, 200, 4, 4);
        assert_ne!(pixels[wall], pixels[wall + 1]);
    }

    #[test]
    fn gdi_text_alpha_fixup_restores_opaque_glyphs_over_card_pixels() {
        let mut pixels = vec![premul_argb(215, 14, 18, 26); 16];
        pixels[5] = 0x00FF_FFFF;
        fixup_gdi_text_alpha_region(&mut pixels, 4, 4, 0, 0, 4, 4);
        assert_eq!(pixels[5], 0xFFFF_FFFF);
        assert_eq!(pixels[0] >> 24, 215);
    }

    #[test]
    fn dirty_rect_clear_erases_only_previous_cards() {
        let mut pixels = vec![0xAABB_CCDDu32; 8 * 8];
        clear_dirty_rects(&mut pixels, 8, 8, &[(2, 2, 3, 2)]);
        for y in 0..8 {
            for x in 0..8 {
                let px = pixels[y * 8 + x];
                if (2..5).contains(&x) && (2..4).contains(&y) {
                    assert_eq!(px, 0);
                } else {
                    assert_eq!(px, 0xAABB_CCDD);
                }
            }
        }
    }

    #[test]
    fn tab_switching_routes_navigation_only_to_active_plugin_tab() {
        let mut g = STATE.lock();
        *g = OverlayState::default();
        g.inspector_open = true;
        drop(g);

        publish_tab(
            1,
            DevTabModel {
                tab_name: "MOD 01: INTERIORS".to_owned(),
                ..Default::default()
            },
        );
        publish_tab(
            2,
            DevTabModel {
                tab_name: "MOD 02: PROPERTIES".to_owned(),
                ..Default::default()
            },
        );

        {
            let mut g = STATE.lock();
            g.nav_down = true;
        }
        let in1 = poll_input_for_channel(1);
        let in2 = poll_input_for_channel(2);
        assert!(in1.is_active_tab);
        assert!(in1.nav_down);
        assert!(!in2.is_active_tab);
        assert!(!in2.nav_down);

        {
            let mut g = STATE.lock();
            cycle_active_tab(&mut g, true);
            g.nav_confirm = true;
        }
        let in1_after = poll_input_for_channel(1);
        let in2_after = poll_input_for_channel(2);
        assert!(!in1_after.is_active_tab);
        assert!(!in1_after.nav_confirm);
        assert!(in2_after.is_active_tab);
        assert!(in2_after.nav_confirm);
    }
}
