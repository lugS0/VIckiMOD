//! Win32 transparent `UpdateLayeredWindow` dev-only overlay (`[F7/F8]` Inspector & `[F9]` Radar).
//! Player-facing prompts, notifications, and 3D door indicators render natively inside GTA VI.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC,
    CreateDIBSection, CreateFontW, DIB_RGB_COLORS, DeleteDC, DeleteObject, ETO_CLIPPED, ExtTextOutW,
    FW_SEMIBOLD, GetDC, HBITMAP, HDC, HFONT, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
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

use crate::gameplay::{HudRenderModel, UiInputSnapshot};
use crate::vodka_host::{self, HostOverlayStatus, PerfMonitorState};

static SHARED_HUD: Mutex<HudRenderModel> = Mutex::new(HudRenderModel {
    visible: false,
    native_prompt: None,
    watched_actions: Vec::new(),
    door_indicators: Vec::new(),
    carry_bag_items: 0,
    carry_bag_value: 0,
    dirty_cash: 0,
    game_hour: 0,
    inspector_open: false,
    inspector_lines: Vec::new(),
    discovery_radar_lines: Vec::new(),
    nearest_summary: String::new(),
});
static PENDING_INPUT: Mutex<UiInputSnapshot> = Mutex::new(UiInputSnapshot {
    toggle_inspector: false,
    perf_monitor: PerfMonitorState::Off,
    f10_menu_open: false,
    press_e: false,
    press_g: false,
    press_r: false,
    press_x: false,
    cycle_floor: false,
    hold_f: false,
    nav_up: false,
    nav_down: false,
    nav_left: false,
    nav_right: false,
    nav_confirm: false,
    nav_back: false,
});
static INSPECTOR_OPEN: AtomicBool = AtomicBool::new(false);
static UI_STARTED: AtomicBool = AtomicBool::new(false);

pub fn publish_hud(model: HudRenderModel) {
    INSPECTOR_OPEN.store(model.inspector_open, Ordering::Relaxed);
    *SHARED_HUD.lock() = model;
}

pub fn take_input_snapshot() -> UiInputSnapshot {
    let mut g = PENDING_INPUT.lock();
    let out = g.clone();
    g.toggle_inspector = false;
    g.nav_up = false;
    g.nav_down = false;
    g.nav_left = false;
    g.nav_right = false;
    g.nav_confirm = false;
    g.nav_back = false;
    out
}

pub fn start_overlay_thread() {
    if UI_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("six-interiors-ui".into())
        .spawn(overlay_thread_main);
}

/// Fixes GDI `TextOutW` zeroed alpha channel over pre-filled translucent ARGB card pixels.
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
    if unsafe { GetClientRect(hwnd, &mut rc) } != 0 && (rc.right - rc.left) >= 640 && (rc.bottom - rc.top) >= 480 {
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
    prev: &mut [bool; 8],
    inspector_open: bool,
    inspector_vk: i32,
    host: HostOverlayStatus,
    fallback_perf: &mut PerfMonitorState,
) {
    if host.f10_menu_open {
        *prev = [false; 8];
        let mut g = PENDING_INPUT.lock();
        g.f10_menu_open = true;
        g.perf_monitor = host.perf_monitor;
        return;
    }

    let vks = [
        inspector_vk,
        i32::from(VK_F9),
        i32::from(VK_UP),
        i32::from(VK_DOWN),
        i32::from(VK_LEFT),
        i32::from(VK_RIGHT),
        i32::from(VK_RETURN),
        i32::from(VK_BACK),
    ];
    let mut now = [false; 8];
    let count = if inspector_open { 8 } else { 2 };
    for i in 0..count {
        now[i] = (unsafe { GetAsyncKeyState(vks[i]) } as u16 & 0x8000) != 0;
    }

    let mut g = PENDING_INPUT.lock();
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
        g.toggle_inspector = true;
    }
    if inspector_open {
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

fn overlay_thread_main() {
    unsafe { SetThreadDpiAwarenessContext(-4isize as _) };
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_name: Vec<u16> = "SixInteriorsOverlayClass\0".encode_utf16().collect();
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

    let title: Vec<u16> = "six_interiors_hud\0".encode_utf16().collect();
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
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let font_face: Vec<u16> = "Segoe UI Semibold\0".encode_utf16().collect();
    let font: HFONT = unsafe {
        CreateFontW(
            -18,
            0,
            0,
            0,
            FW_SEMIBOLD as i32,
            0,
            0,
            0,
            1,
            0,
            0,
            4,
            0,
            font_face.as_ptr(),
        )
    };

    let mut dib_w = 0i32;
    let mut dib_h = 0i32;
    let mut mem_dc: HDC = std::ptr::null_mut();
    let mut dib_bmp: HBITMAP = std::ptr::null_mut();
    let mut dib_bits: *mut c_void = std::ptr::null_mut();
    let inspector_vk = inspector_toggle_vk();
    let mut prev_keys = [false; 8];
    let mut fallback_perf = vodka_host::initial_perf_state_from_env_val(
        std::env::var("LARP_PERF_OVERLAY").ok().as_deref(),
    );
    let mut cached_game_hwnd: HWND = std::ptr::null_mut();
    let mut enum_cooldown = 0u32;
    let mut window_shown = false;
    let mut last_win_rect = (0i32, 0i32, 0i32, 0i32);
    let mut last_rendered: Option<(HudRenderModel, (i32, i32, i32, i32))> = None;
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
            poll_dev_keys(
                &mut prev_keys,
                INSPECTOR_OPEN.load(Ordering::Relaxed),
                inspector_vk,
                host,
                &mut fallback_perf,
            );
        } else {
            prev_keys = [false; 8];
        }

        let hud = SHARED_HUD.lock().clone();
        if !fg_ok || !hud.visible || host.f10_menu_open {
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
            }
            dib_w = w;
            dib_h = h;
            dirty_rects.clear();
            last_rendered = None;
        }

        if last_rendered
            .as_ref()
            .is_some_and(|(prev_hud, pr)| prev_hud == &hud && *pr == rect)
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

            // Optional [F9] Discovered Interiors radar card (top-right).
            if !hud.discovery_radar_lines.is_empty() {
                let rw = 340;
                let rx = dib_w - rw - 28;
                let ry = 24;
                let rh = 34 + (hud.discovery_radar_lines.len() as i32 * 22);
                let rclip = RECT {
                    left: rx,
                    top: ry,
                    right: rx + rw,
                    bottom: ry + rh,
                };
                fill_premul_rect(pixels, uw, uh, rx, ry, rw, rh, card_bg);
                fill_premul_rect(pixels, uw, uh, rx, ry, rw, 26, premul_argb(235, 25, 42, 74));
                draw_text_clipped(
                    mem_dc,
                    rx + 12,
                    ry + 4,
                    &rclip,
                    "DISCOVERED INTERIORS [F9]",
                    0x008A_E0FF,
                );
                for (idx, line) in hud.discovery_radar_lines.iter().enumerate() {
                    draw_text_clipped(
                        mem_dc,
                        rx + 12,
                        ry + 30 + (idx as i32 * 22),
                        &rclip,
                        line,
                        0x00E0_E6F0,
                    );
                }
                fixup_gdi_text_alpha_region(pixels, uw, uh, rx, ry, rw, rh);
                dirty_rects.push((rx, ry, rw, rh));
            }

            // Left panel: [F11] Dev Inspector only (includes Carry Bag & Dirty Cash in header).
            if hud.inspector_open {
                let mw = 540;
                let mh = 76 + (hud.inspector_lines.len() as i32 * 28);
                let clip = RECT {
                    left: 28,
                    top: 64,
                    right: 28 + mw,
                    bottom: 64 + mh,
                };
                fill_premul_rect(pixels, uw, uh, 28, 64, mw, mh, card_bg);
                fill_premul_rect(pixels, uw, uh, 28, 64, mw, 60, premul_argb(235, 25, 42, 74));
                draw_text_clipped(
                    mem_dc,
                    42,
                    70,
                    &clip,
                    "MOD 01 DEV INSPECTOR [F11]",
                    0x008A_E0FF,
                );
                let status_line = format!(
                    "Bag: {}/8 (${}) | Dirty: ${} | {:02}:00 | {}",
                    hud.carry_bag_items,
                    hud.carry_bag_value,
                    hud.dirty_cash,
                    hud.game_hour,
                    hud.nearest_summary
                );
                draw_text_clipped(mem_dc, 42, 94, &clip, &status_line, 0x00D8_DCE6);
                for (idx, (line, sel)) in hud.inspector_lines.iter().enumerate() {
                    let ry = 132 + (idx as i32 * 28);
                    if *sel {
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
                    let col = if *sel { 0x00FF_FFFF } else { 0x00C8_D0DE };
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
            last_rendered = Some((hud, rect));
        }

        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdi_text_alpha_fixup_restores_opaque_glyphs_over_card_pixels() {
        let mut pixels = vec![premul_argb(215, 14, 18, 26); 16];
        // Simulate GDI TextOutW writing white (0x00FF_FFFF) with alpha=0 at (1, 1)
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
}
