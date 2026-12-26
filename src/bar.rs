//! Floating per-monitor HyperGlass workspace capsule rendered with Win32 + `rf-glass` + `look.json`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWM_WINDOW_CORNER_PREFERENCE,
    DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWCP_DONOTROUND,
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, FillRgn, GetStockObject, InvalidateRect, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, RoundRect, SelectObject,
    SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW,
    GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowRect, HWND_TOPMOST,
    IDC_HAND, KillTimer, LWA_ALPHA, LWA_COLORKEY, LoadCursorW, MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu, TranslateMessage, WM_APP, WM_DESTROY,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP,
    WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::komorebi::{self, MonitorState, WorkspacePill};
use crate::look::{Look, Material, Rgba};

pub const WM_SYNC_STATE: u32 = WM_APP + 1;
pub const WM_SYNC_LOOK: u32 = WM_APP + 2;
pub const WM_QUIT_APP: u32 = WM_APP + 3;

const CLASS_NAME: &str = "RustyKomorebiBar";
const BAR_H: i32 = 44;
const PAD_X: i32 = 8;
const PILL_H: i32 = 28;
const PILL_GAP: i32 = 4;
const EDGE_MARGIN: i32 = 6;

const MENU_TOP: u32 = 101;
const MENU_BOTTOM: u32 = 102;
const MENU_RESET: u32 = 103;
const MENU_QUIT: u32 = 104;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgePref {
    Top,
    Bottom,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserSettings {
    pub edge: EdgePref,
    /// Optional per-monitor custom (x, y) offsets relative to the monitor's top-left corner.
    #[serde(default)]
    pub custom_pos: HashMap<String, (i32, i32)>,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            edge: EdgePref::Top,
            custom_pos: HashMap::new(),
        }
    }
}

impl UserSettings {
    fn path() -> Option<PathBuf> {
        let appdata = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(appdata).join("rustykomorebi").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = Self::path() else { return };
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, json);
        }
    }
}

struct PillRect {
    monitor_index: usize,
    workspace_index: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

struct BarWindow {
    hwnd: isize,
    glass_hwnd: isize,
    monitor_key: String,
    mon_left: i32,
    mon_top: i32,
    mon_right: i32,
    mon_bottom: i32,
    pills: Vec<WorkspacePill>,
    hit_rects: Vec<PillRect>,
    hover_idx: Option<usize>,
    glass_attached: bool,
    hidden_fullscreen: bool,
    dragging: bool,
    drag_moved: bool,
    drag_start_cursor: (i32, i32),
    drag_start_win: (i32, i32),
}

struct AppState {
    look: Look,
    settings: UserSettings,
    monitors: Vec<MonitorState>,
    bars: HashMap<String, BarWindow>,
    controller_hwnd: isize,
}

static STATE: LazyLock<Mutex<AppState>> = LazyLock::new(|| {
    Mutex::new(AppState {
        look: Look::default_dark(),
        settings: UserSettings::load(),
        monitors: Vec::new(),
        bars: HashMap::new(),
        controller_hwnd: 0,
    })
});

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn set_initial_look(look: Look) {
    if let Ok(mut st) = STATE.lock() {
        st.look = look;
    }
}

pub fn push_monitors(monitors: Vec<MonitorState>) {
    let ctrl = {
        let Ok(mut st) = STATE.lock() else { return };
        st.monitors = monitors;
        st.controller_hwnd
    };
    if ctrl != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(ctrl as *mut _)), WM_SYNC_STATE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn push_look(look: Look) {
    let ctrl = {
        let Ok(mut st) = STATE.lock() else { return };
        if st.look == look {
            return;
        }
        st.look = look;
        st.controller_hwnd
    };
    if ctrl != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(ctrl as *mut _)), WM_SYNC_LOOK, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn request_quit() {
    let ctrl = STATE.lock().map(|s| s.controller_hwnd).unwrap_or(0);
    if ctrl != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(ctrl as *mut _)), WM_QUIT_APP, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn run_message_loop() {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let cls = wide_null(CLASS_NAME);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        // Hidden message-only controller window receives cross-thread state & look updates.
        let ctrl = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst),
            None,
        )
        .unwrap_or_default();

        if let Ok(mut st) = STATE.lock() {
            st.controller_hwnd = ctrl.0 as isize;
            apply_global_glass_look(&st.look);
        }
        let _ = SetTimer(Some(ctrl), 1, 500, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(ctrl), 1);

        // Clean up all HyperGlass attachments & bar windows on exit.
        let hwnds: Vec<(isize, isize)> = STATE
            .lock()
            .map(|mut st| st.bars.drain().map(|(_, b)| (b.hwnd, b.glass_hwnd)).collect())
            .unwrap_or_default();
        for (fg, bg) in hwnds {
            rf_glass::detach(bg);
            let _ = DestroyWindow(HWND(fg as *mut _));
            let _ = DestroyWindow(HWND(bg as *mut _));
        }
        if !ctrl.0.is_null() {
            let _ = DestroyWindow(ctrl);
        }
    }
}

fn apply_global_glass_look(look: &Look) {
    rf_glass::set_look(
        rf_glass::LookParams {
            frost: look.glass.frost,
            tint: look.glass.tint,
            refraction: look.glass.refraction,
            saturation: look.glass.saturation,
        }
        .clamped(),
    );
}

const CHROMA_KEY: u32 = 0x00030201; // RGB(1, 2, 3) transparent color key for the foreground pill layer.

fn apply_window_material(fg_hwnd: HWND, glass_hwnd: HWND, look: &Look, w: i32, h: i32, was_glass: &mut bool) {
    let raw_glass = glass_hwnd.0 as isize;
    let dark_val: u32 = if look.dark { 1 } else { 0 };
    let no_round = DWMWCP_DONOTROUND;
    unsafe {
        for target in [fg_hwnd, glass_hwnd] {
            let _ = DwmSetWindowAttribute(
                target,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&dark_val).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                target,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                std::ptr::from_ref(&no_round).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
        }
    }

    let radius = (h as f32 / 2.0).min(22.0);
    if look.material == Material::Glass {
        let opts = rf_glass::GlassOptions {
            dark: look.dark,
            radius_px: Some(radius),
            cut_corners: true,
            shape: Some([0.0, 0.0, w as f32, h as f32]),
            shadow: None,
            notch_ear: None,
        };
        if !*was_glass {
            let ok = rf_glass::attach_with(raw_glass, opts);
            *was_glass = ok;
            if !ok {
                apply_dwm_fallback(glass_hwnd, Material::Acrylic);
            }
        } else {
            rf_glass::set_options(raw_glass, opts);
        }
    } else {
        if *was_glass {
            rf_glass::detach(raw_glass);
            *was_glass = false;
        }
        apply_dwm_fallback(glass_hwnd, look.material);
    }

    // Foreground layered surface: chroma-keyed outside the pill, translucent over HyperGlass so live blur shines through.
    let surface_alpha: u8 = if look.black || look.material == Material::Solid {
        255
    } else {
        let s = (look.glass.surface / 100.0).clamp(0.0, 1.0);
        (175.0 + s * 60.0).round() as u8
    };
    unsafe {
        let _ = SetLayeredWindowAttributes(fg_hwnd, COLORREF(CHROMA_KEY), surface_alpha, LWA_COLORKEY | LWA_ALPHA);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h);
        let _ = SetWindowRgn(glass_hwnd, Some(rgn), true);
    }
}

fn apply_dwm_fallback(hwnd: HWND, material: Material) {
    let backdrop: DWM_SYSTEMBACKDROP_TYPE = match material {
        Material::Acrylic => DWMSBT_TRANSIENTWINDOW,
        Material::Mica => DWMSBT_MAINWINDOW,
        Material::MicaAlt => DWMSBT_TABBEDWINDOW,
        Material::Solid | Material::Glass => DWMSBT_NONE,
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&backdrop).cast(),
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        );
        if material == Material::Acrylic {
            let bb = DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: true.into(),
                ..Default::default()
            };
            let _ = DwmEnableBlurBehindWindow(hwnd, &bb);
        }
    }
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

fn pill_width_px(name: &str, scale: f32, text_pct: u32) -> i32 {
    let chars = name.chars().count() as f32;
    let factor = scale * (text_pct as f32 / 100.0);
    ((chars * 8.5 + 18.0).max(28.0) * factor).round() as i32
}

fn compute_bar_layout(pills: &[WorkspacePill], scale: f32, text_pct: u32) -> (i32, i32, Vec<PillRect>) {
    let h = (BAR_H as f32 * scale).round() as i32;
    let pad_x = (PAD_X as f32 * scale).round() as i32;
    let pill_h = (PILL_H as f32 * scale).round() as i32;
    let gap = (PILL_GAP as f32 * scale).round() as i32;
    let y0 = (h - pill_h) / 2;
    let mut x = pad_x;
    let mut rects = Vec::with_capacity(pills.len());
    for (i, p) in pills.iter().enumerate() {
        let pw = pill_width_px(&p.name, scale, text_pct);
        rects.push(PillRect {
            monitor_index: p.monitor_index,
            workspace_index: p.index,
            left: x,
            top: y0,
            right: x + pw,
            bottom: y0 + pill_h,
        });
        x += pw;
        if i + 1 < pills.len() {
            x += gap;
        }
    }
    let total_w = (x + pad_x).max((64.0 * scale).round() as i32);
    (total_w, h, rects)
}

fn is_monitor_fullscreen(mon_left: i32, mon_top: i32, mon_right: i32, mon_bottom: i32, bar_hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == bar_hwnd {
            return false;
        }
        let mut cls_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls_buf) as usize;
        if len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..len]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | CLASS_NAME
            ) {
                return false;
            }
        }
        let mut rc = RECT::default();
        if GetWindowRect(fg, &mut rc).is_err() {
            return false;
        }
        rc.left <= mon_left && rc.top <= mon_top && rc.right >= mon_right && rc.bottom >= mon_bottom
    }
}

fn sync_fullscreen_visibility() {
    let Ok(mut st) = STATE.lock() else { return };
    for bar in st.bars.values_mut() {
        let bar_hwnd = HWND(bar.hwnd as *mut _);
        let glass_hwnd = HWND(bar.glass_hwnd as *mut _);
        let fs = is_monitor_fullscreen(bar.mon_left, bar.mon_top, bar.mon_right, bar.mon_bottom, bar_hwnd);
        if fs != bar.hidden_fullscreen {
            bar.hidden_fullscreen = fs;
            unsafe {
                let cmd = if fs { SW_HIDE } else { SW_SHOWNOACTIVATE };
                let _ = ShowWindow(glass_hwnd, cmd);
                let _ = ShowWindow(bar_hwnd, cmd);
            }
        }
    }
}

fn sync_bars() {
    let Ok(mut st) = STATE.lock() else { return };
    let look = st.look.clone();
    let settings = st.settings.clone();
    let monitors = st.monitors.clone();

    // Remove bars for monitors that disappeared.
    let active_keys: Vec<String> = monitors.iter().map(|m| monitor_key(m)).collect();
    let stale: Vec<String> = st.bars.keys().filter(|k| !active_keys.contains(k)).cloned().collect();
    for key in stale {
        if let Some(bar) = st.bars.remove(&key) {
            rf_glass::detach(bar.glass_hwnd);
            unsafe {
                let _ = DestroyWindow(HWND(bar.hwnd as *mut _));
                let _ = DestroyWindow(HWND(bar.glass_hwnd as *mut _));
            }
        }
    }

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
    let cls = wide_null(CLASS_NAME);

    for mon in &monitors {
        if mon.pills.is_empty() {
            continue;
        }
        let key = monitor_key(mon);
        let bar = st.bars.entry(key.clone()).or_insert_with(|| {
            let glass_hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    mon.left + EDGE_MARGIN,
                    mon.top + EDGE_MARGIN,
                    120,
                    BAR_H,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
                .unwrap_or_default()
            };
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    mon.left + EDGE_MARGIN,
                    mon.top + EDGE_MARGIN,
                    120,
                    BAR_H,
                    Some(glass_hwnd),
                    None,
                    Some(hinst),
                    None,
                )
                .unwrap_or_default()
            };
            BarWindow {
                hwnd: hwnd.0 as isize,
                glass_hwnd: glass_hwnd.0 as isize,
                monitor_key: key.clone(),
                mon_left: mon.left,
                mon_top: mon.top,
                mon_right: mon.right,
                mon_bottom: mon.bottom,
                pills: Vec::new(),
                hit_rects: Vec::new(),
                hover_idx: None,
                glass_attached: false,
                hidden_fullscreen: false,
                dragging: false,
                drag_moved: false,
                drag_start_cursor: (0, 0),
                drag_start_win: (0, 0),
            }
        });

        bar.mon_left = mon.left;
        bar.mon_top = mon.top;
        bar.mon_right = mon.right;
        bar.mon_bottom = mon.bottom;
        bar.pills = mon.pills.clone();

        let bar_hwnd = HWND(bar.hwnd as *mut _);
        let glass_hwnd = HWND(bar.glass_hwnd as *mut _);
        let scale = dpi_scale(bar_hwnd);
        let (w, h, rects) = compute_bar_layout(&bar.pills, scale, look.text_percent);
        bar.hit_rects = rects;

        let margin = (EDGE_MARGIN as f32 * scale).round() as i32;
        let (x, y) = if let Some(&(ox, oy)) = settings.custom_pos.get(&bar.monitor_key) {
            let cx = (mon.left + ox).clamp(mon.left, (mon.right - w).max(mon.left));
            let cy = (mon.top + oy).clamp(mon.top, (mon.bottom - h).max(mon.top));
            (cx, cy)
        } else {
            let y = match settings.edge {
                EdgePref::Top => mon.top + margin,
                EdgePref::Bottom => mon.bottom - h - margin,
            };
            (mon.left + margin, y)
        };

        let fs = is_monitor_fullscreen(mon.left, mon.top, mon.right, mon.bottom, bar_hwnd);
        bar.hidden_fullscreen = fs;
        unsafe {
            let flags = if fs { SWP_NOACTIVATE } else { SWP_NOACTIVATE | SWP_SHOWWINDOW };
            let _ = SetWindowPos(glass_hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
            let _ = SetWindowPos(bar_hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
            let cmd = if fs { SW_HIDE } else { SW_SHOWNOACTIVATE };
            let _ = ShowWindow(glass_hwnd, cmd);
            let _ = ShowWindow(bar_hwnd, cmd);
        }
        apply_window_material(bar_hwnd, glass_hwnd, &look, w, h, &mut bar.glass_attached);
        if !fs {
            unsafe {
                let _ = InvalidateRect(Some(bar_hwnd), None, true);
            }
        }
    }
}

fn sync_look() {
    let Ok(mut st) = STATE.lock() else { return };
    let look = st.look.clone();
    apply_global_glass_look(&look);
    for bar in st.bars.values_mut() {
        let bar_hwnd = HWND(bar.hwnd as *mut _);
        let glass_hwnd = HWND(bar.glass_hwnd as *mut _);
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(bar_hwnd, &mut rc);
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        apply_window_material(bar_hwnd, glass_hwnd, &look, w, h, &mut bar.glass_attached);
        unsafe {
            let _ = InvalidateRect(Some(bar_hwnd), None, true);
        }
    }
}

fn monitor_key(mon: &MonitorState) -> String {
    if !mon.name.is_empty() {
        mon.name.clone()
    } else {
        format!("mon-{}", mon.index)
    }
}

fn paint_bar(hwnd: HWND) {
    let (look, pills, rects, hover_idx) = {
        let Ok(st) = STATE.lock() else { return };
        let Some(bar) = st.bars.values().find(|b| b.hwnd == hwnd.0 as isize) else { return };
        let rects: Vec<(i32, i32, i32, i32)> = bar.hit_rects.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        (st.look.clone(), bar.pills.clone(), rects, bar.hover_idx)
    };

    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;

        // Fill outside the pill with the transparent chroma key so the rounded capsule has zero corner artifacts.
        let key_brush = CreateSolidBrush(COLORREF(CHROMA_KEY));
        let _ = FillRect(hdc, &rc, key_brush);
        let _ = DeleteObject(key_brush.into());

        // Background wash over HyperGlass / Acrylic / Solid.
        // Pre-blend translucent colors over an opaque base because GDI COLORREF ignores alpha.
        let base_surface = if look.black {
            Rgba::new(0, 0, 0, 255)
        } else if look.dark {
            Rgba::new(0x14, 0x14, 0x18, 255)
        } else {
            Rgba::new(0xF0, 0xF0, 0xF4, 255)
        };
        let bg_color = if look.black {
            Rgba::new(0, 0, 0, 255)
        } else {
            look.window_bg.blend_over(base_surface)
        };
        let bg_brush = CreateSolidBrush(COLORREF(bg_color.colorref()));
        let bg_rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h);
        let _ = FillRgn(hdc, bg_rgn, bg_brush);
        let _ = DeleteObject(bg_rgn.into());
        let _ = DeleteObject(bg_brush.into());

        // Subtle outer border (pre-blended over bg_color).
        let border_col = look.border.blend_over(bg_color);
        let border_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col.colorref()));
        let old_pen = SelectObject(hdc, border_pen.into());
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = RoundRect(hdc, 0, 0, w, h, h, h);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(border_pen.into());

        // Font following look.json font family & text_percent.
        let scale = dpi_scale(hwnd);
        let font_h = -((13.0 * scale * (look.text_percent as f32 / 100.0)).round() as i32);
        let font_w = wide_null(&look.font);
        let font = CreateFontW(
            font_h,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            windows::Win32::Graphics::Gdi::FONT_CHARSET(0),
            windows::Win32::Graphics::Gdi::FONT_OUTPUT_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_CLIP_PRECISION(0),
            windows::Win32::Graphics::Gdi::FONT_QUALITY(5), // CLEARTYPE_QUALITY
            0,
            PCWSTR(font_w.as_ptr()),
        );
        let old_font = SelectObject(hdc, font.into());
        let _ = SetBkMode(hdc, TRANSPARENT);

        for (i, (pill, &(l, t, r, b))) in pills.iter().zip(rects.iter()).enumerate() {
            let hovered = hover_idx == Some(i);
            let pill_bg = if pill.focused {
                Some(look.accent.blend_over(bg_color))
            } else if hovered {
                Some(look.hover.blend_over(bg_color))
            } else if pill.has_windows {
                let raw = if look.dark { Rgba::new(0xFF, 0xFF, 0xFF, 0x1C) } else { Rgba::new(0x00, 0x00, 0x00, 0x14) };
                Some(raw.blend_over(bg_color))
            } else {
                None
            };

            let effective_bg = pill_bg.unwrap_or(bg_color);
            if let Some(col) = pill_bg {
                let br = CreateSolidBrush(COLORREF(col.colorref()));
                let prgn = CreateRoundRectRgn(l, t, r + 1, b + 1, 12, 12);
                let _ = FillRgn(hdc, prgn, br);
                let _ = DeleteObject(prgn.into());
                let _ = DeleteObject(br.into());
            }

            let txt_col = if pill.focused {
                look.accent_text.blend_over(effective_bg)
            } else if pill.has_windows || hovered {
                look.text.blend_over(effective_bg)
            } else {
                look.text_secondary.blend_over(effective_bg)
            };
            let _ = SetTextColor(hdc, COLORREF(txt_col.colorref()));
            let mut label: Vec<u16> = pill.name.encode_utf16().collect();
            let mut tr = RECT { left: l, top: t, right: r, bottom: b };
            let _ = DrawTextW(hdc, &mut label, &mut tr, windows::Win32::Graphics::Gdi::DT_CENTER | windows::Win32::Graphics::Gdi::DT_VCENTER | windows::Win32::Graphics::Gdi::DT_SINGLELINE);
        }

        SelectObject(hdc, old_font);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(hwnd, &ps);
    }
}

fn show_context_menu(hwnd: HWND) {
    let (edge, is_fr) = {
        let Ok(st) = STATE.lock() else { return };
        (st.settings.edge, st.look.language.to_ascii_lowercase().starts_with("fr"))
    };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let lbl_top = wide_null(if is_fr { "Position : Haut" } else { "Position: Top" });
        let lbl_bot = wide_null(if is_fr { "Position : Bas" } else { "Position: Bottom" });
        let lbl_rst = wide_null(if is_fr { "Réinitialiser la position" } else { "Reset position" });
        let lbl_quit = wide_null(if is_fr { "Quitter RustyKomorebi" } else { "Quit RustyKomorebi" });

        let _ = AppendMenuW(menu, MF_STRING | if edge == EdgePref::Top { MF_CHECKED } else { MF_UNCHECKED }, MENU_TOP as usize, PCWSTR(lbl_top.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING | if edge == EdgePref::Bottom { MF_CHECKED } else { MF_UNCHECKED }, MENU_BOTTOM as usize, PCWSTR(lbl_bot.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, MENU_RESET as usize, PCWSTR(lbl_rst.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, PCWSTR(lbl_quit.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD, pt.x, pt.y, Some(0), hwnd, None).0 as u32;
        let _ = DestroyMenu(menu);

        match cmd {
            MENU_TOP => {
                if let Ok(mut st) = STATE.lock() {
                    st.settings.edge = EdgePref::Top;
                    st.settings.custom_pos.clear();
                    st.settings.save();
                }
                sync_bars();
            }
            MENU_BOTTOM => {
                if let Ok(mut st) = STATE.lock() {
                    st.settings.edge = EdgePref::Bottom;
                    st.settings.custom_pos.clear();
                    st.settings.save();
                }
                sync_bars();
            }
            MENU_RESET => {
                if let Ok(mut st) = STATE.lock() {
                    st.settings.custom_pos.clear();
                    st.settings.save();
                }
                sync_bars();
            }
            MENU_QUIT => {
                PostQuitMessage(0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SYNC_STATE => {
            sync_bars();
            LRESULT(0)
        }
        WM_SYNC_LOOK => {
            sync_look();
            LRESULT(0)
        }
        WM_QUIT_APP => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_TIMER => {
            sync_fullscreen_visibility();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            unsafe {
                if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                    windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(cur));
                }
            }
            LRESULT(1)
        }
        WM_PAINT => {
            paint_bar(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            let mut wrc = RECT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
                let _ = GetWindowRect(hwnd, &mut wrc);
                SetCapture(hwnd);
            }
            if let Ok(mut st) = STATE.lock()
                && let Some(bar) = st.bars.values_mut().find(|b| b.hwnd == hwnd.0 as isize)
            {
                bar.dragging = true;
                bar.drag_moved = false;
                bar.drag_start_cursor = (pt.x, pt.y);
                bar.drag_start_win = (wrc.left, wrc.top);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut move_to = None;
            let mut repaint = false;
            if let Ok(mut st) = STATE.lock()
                && let Some(bar) = st.bars.values_mut().find(|b| b.hwnd == hwnd.0 as isize)
            {
                if bar.dragging {
                    let mut pt = POINT::default();
                    unsafe { let _ = GetCursorPos(&mut pt); }
                    let dx = pt.x - bar.drag_start_cursor.0;
                    let dy = pt.y - bar.drag_start_cursor.1;
                    if bar.drag_moved || dx.abs() > 6 || dy.abs() > 6 {
                        bar.drag_moved = true;
                        move_to = Some((bar.drag_start_win.0 + dx, bar.drag_start_win.1 + dy));
                    }
                } else {
                    let next = bar.hit_rects.iter().position(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom);
                    if next != bar.hover_idx {
                        bar.hover_idx = next;
                        repaint = true;
                    }
                }
            }
            if let Some((nx, ny)) = move_to {
                let glass_h = STATE.lock().ok().and_then(|st| st.bars.values().find(|b| b.hwnd == hwnd.0 as isize).map(|b| b.glass_hwnd));
                unsafe {
                    if let Some(gh) = glass_h {
                        let _ = SetWindowPos(HWND(gh as *mut _), Some(HWND_TOPMOST), nx, ny, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
                    }
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), nx, ny, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
                }
            } else if repaint {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            unsafe { let _ = ReleaseCapture(); }
            let mut clicked = None;
            let mut save_pos = None;
            if let Ok(mut st) = STATE.lock() {
                if let Some(bar) = st.bars.values_mut().find(|b| b.hwnd == hwnd.0 as isize) {
                    let was_drag = bar.dragging && bar.drag_moved;
                    bar.dragging = false;
                    bar.drag_moved = false;
                    if was_drag {
                        let mut wrc = RECT::default();
                        unsafe { let _ = GetWindowRect(hwnd, &mut wrc); }
                        save_pos = Some((bar.monitor_key.clone(), wrc.left - bar.mon_left, wrc.top - bar.mon_top));
                    } else if let Some(hit) = bar.hit_rects.iter().find(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
                        clicked = Some((hit.monitor_index, hit.workspace_index));
                    }
                }
                if let Some((key, ox, oy)) = save_pos {
                    st.settings.custom_pos.insert(key, (ox, oy));
                    st.settings.save();
                }
            }
            if let Some((mon_idx, ws_idx)) = clicked {
                komorebi::focus_workspace(mon_idx, ws_idx);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
