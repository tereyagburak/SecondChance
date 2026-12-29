use crate::config::{format_vk_label, ChordAction, ChordBindings, DisplayMode, ThemeMode};
use crate::d2d::{brush, draw_mode_glyph, draw_text, hit, rrect, D2dContext};
use crate::theme::{apply_win11_backdrop, dpi_scale, Palette, Rgba};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, RegisterClassW, SetCursor, SetTimer, SetWindowPos, ShowWindow, CS_HREDRAW,
    CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub static SHORTCUTS_VISIBLE: AtomicBool = AtomicBool::new(false);

pub const WM_OSD_KEEP: u32 = WM_APP + 20;
pub const WM_OSD_REVERT: u32 = WM_APP + 21;

const TIMER_HIDE: usize = 1;
const TIMER_REVERT_SMOOTH: usize = 2;

#[derive(Clone)]
pub enum OsdContent {
    Preview {
        mode: DisplayMode,
        enabled: Vec<DisplayMode>,
    },
    Info {
        title: String,
        subtitle: String,
    },
    Shortcuts {
        chords: ChordBindings,
        leader_label: String,
    },
    Volume {
        label: String,
        percent: u32,
        is_muted: bool,
        is_master: bool,
    },
    AudioOutput {
        name: String,
        index: usize,
        total: usize,
    },
    RevertConfirm {
        title: String,
        mode: Option<DisplayMode>,
        total_ms: u32,
        started_at: Instant,
    },
}

struct OsdState {
    hwnd: HWND,
    main_hwnd: HWND,
    d2d: D2dContext,
    theme: ThemeMode,
    content: Option<OsdContent>,
    keep_rect: D2D_RECT_F,
    revert_rect: D2D_RECT_F,
    hover_btn: u8,
    last_size: (i32, i32),
}

thread_local! {
    static OSD_STATE: RefCell<Option<OsdState>> = const { RefCell::new(None) };
}

pub fn create_osd_window(main_hwnd: HWND, theme: ThemeMode) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let class_name = w!("SecondChanceOsdWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(osd_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            w!("SecondChance OSD"),
            WS_POPUP,
            0,
            0,
            340,
            84,
            None,
            None,
            hinst,
            None,
        )
        .expect("Failed to create OSD window");

        let pal = Palette::for_theme(theme);
        apply_win11_backdrop(hwnd, pal.is_dark, false);

        let d2d = D2dContext::new().expect("Failed to init D2D for OSD");
        OSD_STATE.with(|cell| {
            *cell.borrow_mut() = Some(OsdState {
                hwnd,
                main_hwnd,
                d2d,
                theme,
                content: None,
                keep_rect: D2D_RECT_F::default(),
                revert_rect: D2D_RECT_F::default(),
                hover_btn: 0,
                last_size: (0, 0),
            });
        });

        hwnd
    }
}

pub fn set_osd_theme(theme: ThemeMode) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.theme = theme;
            let pal = Palette::for_theme(theme);
            apply_win11_backdrop(st.hwnd, pal.is_dark, false);
            unsafe {
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

fn position_bottom_center(st: &mut OsdState, logical_w: f32, logical_h: f32) {
    unsafe {
        let scale = dpi_scale(st.hwnd);
        let w = (logical_w * scale) as i32;
        let h = (logical_h * scale) as i32;

        // Avoid SetWindowPos when already visible at the same size to prevent Acrylic flicker
        if IsWindowVisible(st.hwnd).as_bool() && st.last_size == (w, h) {
            return;
        }
        st.last_size = (w, h);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        };

        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.bottom - h - (28.0 * scale) as i32;

        let _ = SetWindowPos(
            st.hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn show_osd_preview(mode: DisplayMode, enabled: Vec<DisplayMode>, debounce_ms: u32) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
            st.content = Some(OsdContent::Preview { mode, enabled });
            st.hover_btn = 0;
            position_bottom_center(st, 320.0, 82.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let hold = debounce_ms.max(700) + 600;
                let _ = SetTimer(st.hwnd, TIMER_HIDE, hold, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn show_osd_info(title: impl Into<String>, subtitle: impl Into<String>) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
            st.content = Some(OsdContent::Info {
                title: title.into(),
                subtitle: subtitle.into(),
            });
            st.hover_btn = 0;
            position_bottom_center(st, 420.0, 84.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let _ = SetTimer(st.hwnd, TIMER_HIDE, 2400, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn show_osd_shortcuts(chords: ChordBindings, leader_label: String, timeout_ms: u32) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            let already_same = matches!(
                &st.content,
                Some(OsdContent::Shortcuts { leader_label: l, .. }) if *l == leader_label
            ) && unsafe { IsWindowVisible(st.hwnd).as_bool() };

            st.content = Some(OsdContent::Shortcuts {
                chords,
                leader_label,
            });
            SHORTCUTS_VISIBLE.store(true, Ordering::Relaxed);
            st.hover_btn = 0;
            position_bottom_center(st, 456.0, 326.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let _ = SetTimer(st.hwnd, TIMER_HIDE, timeout_ms, None);
                if !already_same {
                    let _ = InvalidateRect(st.hwnd, None, false);
                }
            }
        }
    });
}

pub fn toggle_osd_shortcuts(chords: ChordBindings, leader_label: String) {
    let is_showing = OSD_STATE.with(|cell| {
        matches!(
            cell.borrow().as_ref().and_then(|s| s.content.as_ref()),
            Some(OsdContent::Shortcuts { .. })
        )
    });
    if is_showing {
        hide_osd();
    } else {
        show_osd_shortcuts(chords, leader_label, 8000);
    }
}

fn position_near_cursor(st: &mut OsdState, logical_w: f32, logical_h: f32, anchor: POINT) {
    unsafe {
        let scale = dpi_scale(st.hwnd);
        let w = (logical_w * scale) as i32;
        let h = (logical_h * scale) as i32;

        let hmon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let bounds = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            mi.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };

        let pad = (8.0 * scale) as i32;
        let gap_x = (18.0 * scale) as i32;
        // Place to the right of the cursor so taskbar thumbnail previews (above the icon) never cover it
        let mut x = anchor.x + gap_x;
        if x + w > bounds.right - pad {
            // Flip to the left of the cursor near the right edge of the screen
            x = anchor.x - w - gap_x;
        }
        let mut y = anchor.y - h / 2;

        if x < bounds.left + pad {
            x = bounds.left + pad;
        }
        if y < bounds.top + pad {
            y = bounds.top + pad;
        }
        if y + h > bounds.bottom - pad {
            y = bounds.bottom - h - pad;
        }

        let is_vis = IsWindowVisible(st.hwnd).as_bool();
        if is_vis && st.last_size == (w, h) {
            let mut cur_rc = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(st.hwnd, &mut cur_rc);
            // Ignore tiny cursor jitters so the Acrylic pill never flickers while scrolling
            if (cur_rc.left - x).abs() < 48 && (cur_rc.top - y).abs() < 24 {
                return;
            }
            let _ = SetWindowPos(st.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
            return;
        }

        st.last_size = (w, h);
        let _ = SetWindowPos(
            st.hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

pub fn show_osd_volume(
    label: String,
    percent: u32,
    is_muted: bool,
    is_master: bool,
    anchor: POINT,
) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
            st.content = Some(OsdContent::Volume {
                label,
                percent: percent.min(100),
                is_muted,
                is_master,
            });
            st.hover_btn = 0;
            position_near_cursor(st, 212.0, 48.0, anchor);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let _ = SetTimer(st.hwnd, TIMER_HIDE, 1250, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

fn draw_speaker_icon(
    rt: &ID2D1HwndRenderTarget,
    x: f32,
    y: f32,
    percent: u32,
    is_muted: bool,
    accent: Rgba,
    muted_col: Rgba,
) {
    unsafe {
        if let Some(b) = brush(rt, if is_muted || percent == 0 { muted_col } else { accent }) {
            // Speaker box + cone
            rt.FillRoundedRectangle(&rrect(x + 2.0, y + 7.0, x + 7.5, y + 15.0, 1.0), &b);
            rt.DrawLine(D2D_POINT_2F { x: x + 7.0, y: y + 7.5 }, D2D_POINT_2F { x: x + 13.0, y: y + 3.0 }, &b, 2.0, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 13.0, y: y + 3.0 }, D2D_POINT_2F { x: x + 13.0, y: y + 19.0 }, &b, 2.0, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 13.0, y: y + 19.0 }, D2D_POINT_2F { x: x + 7.0, y: y + 14.5 }, &b, 2.0, None);

            if is_muted || percent == 0 {
                rt.DrawLine(D2D_POINT_2F { x: x + 16.5, y: y + 7.5 }, D2D_POINT_2F { x: x + 23.0, y: y + 14.5 }, &b, 1.8, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 23.0, y: y + 7.5 }, D2D_POINT_2F { x: x + 16.5, y: y + 14.5 }, &b, 1.8, None);
            } else {
                rt.DrawLine(D2D_POINT_2F { x: x + 17.0, y: y + 7.5 }, D2D_POINT_2F { x: x + 17.0, y: y + 14.5 }, &b, 1.7, None);
                if percent >= 45 {
                    rt.DrawLine(D2D_POINT_2F { x: x + 21.0, y: y + 4.5 }, D2D_POINT_2F { x: x + 21.0, y: y + 17.5 }, &b, 1.7, None);
                }
            }
        }
    }
}

pub fn show_osd_audio_output(name: String, index: usize, total: usize) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
            st.content = Some(OsdContent::AudioOutput { name, index, total });
            st.hover_btn = 0;
            position_bottom_center(st, 360.0, 82.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let _ = SetTimer(st.hwnd, TIMER_HIDE, 1800, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

fn draw_output_icon(rt: &ID2D1HwndRenderTarget, x: f32, y: f32, accent: Rgba, soft: Rgba) {
    unsafe {
        if let Some(fb) = brush(rt, soft) {
            rt.FillRoundedRectangle(&rrect(x, y, x + 36.0, y + 36.0, 8.0), &fb);
        }
        if let Some(ab) = brush(rt, accent) {
            // Headphone arch
            let left_ear = rrect(x + 8.0, y + 18.0, x + 13.5, y + 28.0, 2.5);
            let right_ear = rrect(x + 22.5, y + 18.0, x + 28.0, y + 28.0, 2.5);
            rt.FillRoundedRectangle(&left_ear, &ab);
            rt.FillRoundedRectangle(&right_ear, &ab);
            rt.DrawLine(D2D_POINT_2F { x: x + 10.5, y: y + 19.0 }, D2D_POINT_2F { x: x + 10.5, y: y + 13.0 }, &ab, 2.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 10.5, y: y + 13.0 }, D2D_POINT_2F { x: x + 18.0, y: y + 8.5 }, &ab, 2.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 18.0, y: y + 8.5 }, D2D_POINT_2F { x: x + 25.5, y: y + 13.0 }, &ab, 2.2, None);
            rt.DrawLine(D2D_POINT_2F { x: x + 25.5, y: y + 13.0 }, D2D_POINT_2F { x: x + 25.5, y: y + 19.0 }, &ab, 2.2, None);
        }
    }
}

pub fn show_osd_revert(mode: DisplayMode, seconds: u32) {
    show_osd_revert_custom(format!("{} etkinleştirildi", mode.label()), Some(mode), seconds);
}

pub fn show_osd_revert_custom(title: String, mode: Option<DisplayMode>, seconds: u32) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
            st.content = Some(OsdContent::RevertConfirm {
                title,
                mode,
                total_ms: seconds.max(1) * 1000,
                started_at: Instant::now(),
            });
            st.hover_btn = 0;
            position_bottom_center(st, 396.0, 102.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_HIDE);
                let _ = SetTimer(st.hwnd, TIMER_REVERT_SMOOTH, 50, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn hide_osd() {
    SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_HIDE);
                let _ = KillTimer(st.hwnd, TIMER_REVERT_SMOOTH);
                let _ = ShowWindow(st.hwnd, SW_HIDE);
            }
            st.content = None;
            st.last_size = (0, 0);
        }
    });
}

pub fn is_revert_active() -> bool {
    OSD_STATE.with(|cell| {
        matches!(
            cell.borrow().as_ref().and_then(|s| s.content.as_ref()),
            Some(OsdContent::RevertConfirm { .. })
        )
    })
}

fn draw_action_icon(
    rt: &ID2D1HwndRenderTarget,
    action: ChordAction,
    x: f32,
    y: f32,
    accent: Rgba,
    muted: Rgba,
    soft: Rgba,
) {
    match action {
        ChordAction::ModeInternal => draw_mode_glyph(rt, DisplayMode::Internal, x, y, 22.0, 18.0, accent, muted, soft),
        ChordAction::ModeClone => draw_mode_glyph(rt, DisplayMode::Clone, x, y, 22.0, 18.0, accent, muted, soft),
        ChordAction::ModeExtend => draw_mode_glyph(rt, DisplayMode::Extend, x, y, 22.0, 18.0, accent, muted, soft),
        ChordAction::ModeExternal => draw_mode_glyph(rt, DisplayMode::External, x, y, 22.0, 18.0, accent, muted, soft),
        ChordAction::MoveWindow => unsafe {
            if let Some(b) = brush(rt, muted) {
                rt.DrawRoundedRectangle(&rrect(x + 2.0, y + 3.0, x + 13.0, y + 14.0, 2.0), &b, 1.3, None);
            }
            if let Some(ab) = brush(rt, accent) {
                rt.DrawLine(D2D_POINT_2F { x: x + 9.0, y: y + 9.0 }, D2D_POINT_2F { x: x + 19.0, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 15.5, y: y + 5.5 }, D2D_POINT_2F { x: x + 19.5, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 15.5, y: y + 12.5 }, D2D_POINT_2F { x: x + 19.5, y: y + 9.0 }, &ab, 1.6, None);
            }
        },
        ChordAction::NextMode => unsafe {
            if let Some(ab) = brush(rt, accent) {
                rt.DrawLine(D2D_POINT_2F { x: x + 4.0, y: y + 9.0 }, D2D_POINT_2F { x: x + 18.0, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 13.0, y: y + 4.5 }, D2D_POINT_2F { x: x + 18.0, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 13.0, y: y + 13.5 }, D2D_POINT_2F { x: x + 18.0, y: y + 9.0 }, &ab, 1.6, None);
            }
        },
        ChordAction::PrevMode => unsafe {
            if let Some(ab) = brush(rt, accent) {
                rt.DrawLine(D2D_POINT_2F { x: x + 18.0, y: y + 9.0 }, D2D_POINT_2F { x: x + 4.0, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 9.0, y: y + 4.5 }, D2D_POINT_2F { x: x + 4.0, y: y + 9.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 9.0, y: y + 13.5 }, D2D_POINT_2F { x: x + 4.0, y: y + 9.0 }, &ab, 1.6, None);
            }
        },
        ChordAction::CyclePrimary => unsafe {
            if let Some(ab) = brush(rt, accent) {
                rt.DrawRoundedRectangle(&rrect(x + 2.0, y + 3.0, x + 20.0, y + 15.0, 2.5), &ab, 1.5, None);
            }
            if let Some(fb) = brush(rt, soft) {
                rt.FillRoundedRectangle(&rrect(x + 4.5, y + 5.5, x + 17.5, y + 12.5, 1.5), &fb);
            }
        },
        ChordAction::BrightnessUp | ChordAction::BrightnessDown => unsafe {
            let is_up = matches!(action, ChordAction::BrightnessUp);
            let cx = x + 11.0;
            let cy = y + 9.0;
            if let Some(ab) = brush(rt, accent) {
                rt.DrawEllipse(
                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 4.0,
                        radiusY: 4.0,
                    },
                    &ab,
                    1.5,
                    None,
                );
                if is_up {
                    rt.DrawLine(D2D_POINT_2F { x: cx, y: cy - 7.5 }, D2D_POINT_2F { x: cx, y: cy - 5.5 }, &ab, 1.4, None);
                    rt.DrawLine(D2D_POINT_2F { x: cx, y: cy + 5.5 }, D2D_POINT_2F { x: cx, y: cy + 7.5 }, &ab, 1.4, None);
                    rt.DrawLine(D2D_POINT_2F { x: cx - 7.5, y: cy }, D2D_POINT_2F { x: cx - 5.5, y: cy }, &ab, 1.4, None);
                    rt.DrawLine(D2D_POINT_2F { x: cx + 5.5, y: cy }, D2D_POINT_2F { x: cx + 7.5, y: cy }, &ab, 1.4, None);
                } else {
                    rt.DrawLine(D2D_POINT_2F { x: cx - 6.5, y: cy }, D2D_POINT_2F { x: cx + 6.5, y: cy }, &ab, 1.3, None);
                }
            }
        },
        ChordAction::CycleAudioOutput => unsafe {
            if let Some(ab) = brush(rt, accent) {
                rt.FillRoundedRectangle(&rrect(x + 4.0, y + 8.0, x + 8.0, y + 14.0, 1.5), &ab);
                rt.FillRoundedRectangle(&rrect(x + 14.0, y + 8.0, x + 18.0, y + 14.0, 1.5), &ab);
                rt.DrawLine(D2D_POINT_2F { x: x + 6.0, y: y + 9.0 }, D2D_POINT_2F { x: x + 11.0, y: y + 3.0 }, &ab, 1.6, None);
                rt.DrawLine(D2D_POINT_2F { x: x + 11.0, y: y + 3.0 }, D2D_POINT_2F { x: x + 16.0, y: y + 9.0 }, &ab, 1.6, None);
            }
        },
        ChordAction::ShowShortcuts => unsafe {
            if let Some(b) = brush(rt, accent) {
                rt.DrawRoundedRectangle(&rrect(x + 2.0, y + 4.0, x + 20.0, y + 15.0, 2.5), &b, 1.3, None);
                for kx in [5.5f32, 9.5, 13.5] {
                    rt.FillRectangle(
                        &D2D_RECT_F {
                            left: x + kx,
                            top: y + 7.5,
                            right: x + kx + 2.2,
                            bottom: y + 9.5,
                        },
                        &b,
                    );
                }
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: x + 6.0,
                        top: y + 11.2,
                        right: x + 16.0,
                        bottom: y + 12.8,
                    },
                    &b,
                );
            }
        },
    }
}

fn paint_osd(st: &mut OsdState) {
    let pal = Palette::for_theme(st.theme);
    let scale = dpi_scale(st.hwnd);
    let Ok(rt) = st.d2d.ensure_target(st.hwnd) else {
        return;
    };

    unsafe {
        let bg_tint = if matches!(st.content, Some(OsdContent::Shortcuts { .. })) {
            pal.tint.with_alpha(0.50)
        } else {
            pal.tint
        };
        rt.SetDpi(96.0 * scale, 96.0 * scale);
        rt.BeginDraw();
        rt.Clear(Some(&bg_tint.to_d2d()));

        let size = rt.GetSize();
        let w = size.width;
        let h = size.height;

        if let Some(bb) = brush(&rt, pal.border) {
            rt.DrawRoundedRectangle(&rrect(0.5, 0.5, w - 0.5, h - 0.5, 8.0), &bb, 1.0, None);
        }

        if let Some(content) = st.content.clone() {
            match content {
                OsdContent::Preview { mode, enabled } => {
                    draw_mode_glyph(
                        &rt,
                        mode,
                        18.0,
                        16.0,
                        48.0,
                        42.0,
                        pal.accent,
                        pal.text_secondary,
                        pal.accent_soft,
                    );
                    draw_text(
                        &rt,
                        mode.label(),
                        &st.d2d.font_title,
                        D2D_RECT_F {
                            left: 78.0,
                            top: 15.0,
                            right: w - 18.0,
                            bottom: 40.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );
                    draw_text(
                        &rt,
                        mode.subtitle(),
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: 78.0,
                            top: 40.0,
                            right: w - 18.0,
                            bottom: 58.0,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );

                    let count = enabled.len();
                    let gap = 10.0;
                    let total_w = (count.saturating_sub(1)) as f32 * gap;
                    let start_x = w * 0.5 - total_w * 0.5;
                    for (i, m) in enabled.iter().enumerate() {
                        let is_cur = *m == mode;
                        let color = if is_cur {
                            pal.accent
                        } else {
                            pal.text_secondary.with_alpha(0.45)
                        };
                        if let Some(db) = brush(&rt, color) {
                            let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: start_x + i as f32 * gap,
                                    y: h - 12.0,
                                },
                                radiusX: if is_cur { 3.5 } else { 2.5 },
                                radiusY: if is_cur { 3.5 } else { 2.5 },
                            };
                            rt.FillEllipse(&ellipse, &db);
                        }
                    }
                }
                OsdContent::Info { title, subtitle } => {
                    draw_text(
                        &rt,
                        &title,
                        &st.d2d.font_title,
                        D2D_RECT_F {
                            left: 20.0,
                            top: 13.0,
                            right: w - 20.0,
                            bottom: 39.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                    draw_text(
                        &rt,
                        &subtitle,
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: 20.0,
                            top: 38.0,
                            right: w - 20.0,
                            bottom: h - 10.0,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                }
                OsdContent::Shortcuts {
                    chords,
                    leader_label,
                } => {
                    draw_text(
                        &rt,
                        "SecondChance Kısayolları",
                        &st.d2d.font_body_semi,
                        D2D_RECT_F {
                            left: 16.0,
                            top: 12.0,
                            right: 240.0,
                            bottom: 34.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );
                    draw_text(
                        &rt,
                        &format!("{leader_label} · Esc: kapat"),
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: w - 220.0,
                            top: 12.0,
                            right: w - 16.0,
                            bottom: 34.0,
                        },
                        pal.accent,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    );

                    if let Some(div) = brush(&rt, pal.border_subtle) {
                        rt.FillRectangle(
                            &D2D_RECT_F {
                                left: 16.0,
                                top: 38.0,
                                right: w - 16.0,
                                bottom: 39.0,
                            },
                            &div,
                        );
                    }

                    let col_w = (w - 40.0) / 2.0;
                    for (i, action) in ChordAction::ALL.iter().enumerate() {
                        let col = i % 2;
                        let row = i / 2;
                        let x = 16.0 + col as f32 * (col_w + 8.0);
                        let y = 48.0 + row as f32 * 44.0;
                        let card = D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + col_w,
                            bottom: y + 36.0,
                        };
                        if let Some(cb) = brush(&rt, pal.surface.with_alpha(0.55)) {
                            rt.FillRoundedRectangle(
                                &rrect(card.left, card.top, card.right, card.bottom, 6.0),
                                &cb,
                            );
                        }
                        draw_action_icon(
                            &rt,
                            *action,
                            card.left + 8.0,
                            card.top + 9.0,
                            pal.accent,
                            pal.text_secondary,
                            pal.accent_soft,
                        );
                        draw_text(
                            &rt,
                            action.short_label(),
                            &st.d2d.font_caption,
                            D2D_RECT_F {
                                left: card.left + 35.0,
                                top: card.top,
                                right: card.right - 50.0,
                                bottom: card.bottom,
                            },
                            pal.text_primary,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                        );
                        let key_text = format_vk_label(chords.get(*action));
                        let krc = D2D_RECT_F {
                            left: card.right - 46.0,
                            top: card.top + 7.0,
                            right: card.right - 8.0,
                            bottom: card.bottom - 7.0,
                        };
                        if let Some(kb) = brush(&rt, pal.accent_soft) {
                            rt.FillRoundedRectangle(
                                &rrect(krc.left, krc.top, krc.right, krc.bottom, 4.0),
                                &kb,
                            );
                        }
                        if let Some(kbb) = brush(&rt, pal.accent.with_alpha(0.45)) {
                            rt.DrawRoundedRectangle(
                                &rrect(krc.left, krc.top, krc.right, krc.bottom, 4.0),
                                &kbb,
                                1.0,
                                None,
                            );
                        }
                        draw_text(
                            &rt,
                            &key_text,
                            &st.d2d.font_caption,
                            krc,
                            pal.accent,
                            DWRITE_TEXT_ALIGNMENT_CENTER,
                        );
                    }
                }
                OsdContent::Volume {
                    label,
                    percent,
                    is_muted,
                    is_master,
                } => {
                    draw_speaker_icon(
                        &rt,
                        10.0,
                        13.0,
                        percent,
                        is_muted,
                        pal.accent,
                        pal.text_secondary,
                    );
                    let title = if is_master {
                        "Ana Ses".to_string()
                    } else {
                        label
                    };
                    draw_text(
                        &rt,
                        &title,
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: 38.0,
                            top: 7.0,
                            right: w - 48.0,
                            bottom: 27.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );
                    let pct_text = if is_muted {
                        "Sessiz".to_string()
                    } else {
                        format!("{percent}%")
                    };
                    draw_text(
                        &rt,
                        &pct_text,
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: w - 50.0,
                            top: 7.0,
                            right: w - 12.0,
                            bottom: 27.0,
                        },
                        if is_muted { pal.text_secondary } else { pal.accent },
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    );

                    let track_left = 38.0;
                    let track_right = w - 12.0;
                    let track_top = 31.0;
                    let track_bot = 36.0;
                    if let Some(tb) = brush(&rt, pal.border_subtle) {
                        rt.FillRoundedRectangle(
                            &rrect(track_left, track_top, track_right, track_bot, 2.5),
                            &tb,
                        );
                    }
                    let frac = if is_muted {
                        0.0
                    } else {
                        (percent as f32 / 100.0).clamp(0.0, 1.0)
                    };
                    let fill_right = track_left + (track_right - track_left) * frac;
                    if fill_right > track_left + 1.0 {
                        if let Some(fb) = brush(&rt, pal.accent) {
                            rt.FillRoundedRectangle(
                                &rrect(track_left, track_top, fill_right, track_bot, 2.5),
                                &fb,
                            );
                        }
                    }
                }
                OsdContent::AudioOutput { name, index, total } => {
                    draw_output_icon(&rt, 16.0, 22.0, pal.accent, pal.accent_soft);
                    draw_text(
                        &rt,
                        "Ses Çıkışı",
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: 64.0,
                            top: 13.0,
                            right: w - 18.0,
                            bottom: 30.0,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );
                    draw_text(
                        &rt,
                        &name,
                        &st.d2d.font_body_semi,
                        D2D_RECT_F {
                            left: 64.0,
                            top: 29.0,
                            right: w - 18.0,
                            bottom: 53.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );

                    if total > 1 {
                        let gap = 10.0;
                        let total_w = (total.saturating_sub(1)) as f32 * gap;
                        let start_x = w * 0.5 - total_w * 0.5;
                        for i in 0..total {
                            let is_cur = i == index;
                            let color = if is_cur {
                                pal.accent
                            } else {
                                pal.text_secondary.with_alpha(0.45)
                            };
                            if let Some(db) = brush(&rt, color) {
                                let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                    point: D2D_POINT_2F {
                                        x: start_x + i as f32 * gap,
                                        y: h - 12.0,
                                    },
                                    radiusX: if is_cur { 3.5 } else { 2.5 },
                                    radiusY: if is_cur { 3.5 } else { 2.5 },
                                };
                                rt.FillEllipse(&ellipse, &db);
                            }
                        }
                    }
                }
                OsdContent::RevertConfirm {
                    title,
                    mode,
                    total_ms,
                    started_at,
                } => {
                    let elapsed_ms = started_at.elapsed().as_millis() as u32;
                    let remain_ms = total_ms.saturating_sub(elapsed_ms);
                    let frac = (remain_ms as f32 / total_ms.max(1) as f32).clamp(0.0, 1.0);
                    let secs_left = (remain_ms as f32 / 1000.0).ceil() as u32;

                    if let Some(m) = mode {
                        draw_mode_glyph(
                            &rt,
                            m,
                            16.0,
                            14.0,
                            42.0,
                            36.0,
                            pal.accent,
                            pal.text_secondary,
                            pal.accent_soft,
                        );
                    } else {
                        draw_action_icon(
                            &rt,
                            ChordAction::CyclePrimary,
                            24.0,
                            22.0,
                            pal.accent,
                            pal.text_secondary,
                            pal.accent_soft,
                        );
                    }
                    draw_text(
                        &rt,
                        &title,
                        &st.d2d.font_body_semi,
                        D2D_RECT_F {
                            left: 68.0,
                            top: 12.0,
                            right: w - 16.0,
                            bottom: 34.0,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );
                    draw_text(
                        &rt,
                        &format!("{secs_left} sn içinde geri alınacak (Esc: geri al)"),
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: 68.0,
                            top: 32.0,
                            right: w - 16.0,
                            bottom: 50.0,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );

                    let keep_rc = D2D_RECT_F {
                        left: w - 178.0,
                        top: 56.0,
                        right: w - 98.0,
                        bottom: 84.0,
                    };
                    let revert_rc = D2D_RECT_F {
                        left: w - 90.0,
                        top: 56.0,
                        right: w - 14.0,
                        bottom: 84.0,
                    };
                    st.keep_rect = keep_rc;
                    st.revert_rect = revert_rc;

                    if let Some(kb) = brush(&rt, pal.accent) {
                        rt.FillRoundedRectangle(
                            &rrect(keep_rc.left, keep_rc.top, keep_rc.right, keep_rc.bottom, 5.0),
                            &kb,
                        );
                    }
                    draw_text(
                        &rt,
                        "Koru",
                        &st.d2d.font_caption,
                        keep_rc,
                        pal.accent_text,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );

                    let rev_bg = if st.hover_btn == 2 {
                        pal.surface_hover
                    } else {
                        pal.surface
                    };
                    if let Some(rb) = brush(&rt, rev_bg) {
                        rt.FillRoundedRectangle(
                            &rrect(
                                revert_rc.left,
                                revert_rc.top,
                                revert_rc.right,
                                revert_rc.bottom,
                                5.0,
                            ),
                            &rb,
                        );
                    }
                    if let Some(rbb) = brush(&rt, pal.border) {
                        rt.DrawRoundedRectangle(
                            &rrect(
                                revert_rc.left,
                                revert_rc.top,
                                revert_rc.right,
                                revert_rc.bottom,
                                5.0,
                            ),
                            &rbb,
                            1.0,
                            None,
                        );
                    }
                    draw_text(
                        &rt,
                        "Geri Al",
                        &st.d2d.font_caption,
                        revert_rc,
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );

                    // Real smooth progress bar along the bottom edge
                    let track_left = 14.0;
                    let track_right = w - 14.0;
                    let track_top = h - 9.0;
                    let track_bot = h - 5.0;
                    if let Some(tb) = brush(&rt, pal.border_subtle) {
                        rt.FillRoundedRectangle(
                            &rrect(track_left, track_top, track_right, track_bot, 2.0),
                            &tb,
                        );
                    }
                    let fill_right = track_left + (track_right - track_left) * frac;
                    if fill_right > track_left + 1.0 {
                        if let Some(fb) = brush(&rt, pal.accent) {
                            rt.FillRoundedRectangle(
                                &rrect(track_left, track_top, fill_right, track_bot, 2.0),
                                &fb,
                            );
                        }
                    }
                }
            }
        }

        if rt.EndDraw(None, None).is_err() {
            st.d2d.drop_target();
        }
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            OSD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    paint_osd(st);
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_TIMER => {
            let mut revert_now = None;
            OSD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match wparam.0 {
                        TIMER_HIDE => {
                            let _ = KillTimer(hwnd, TIMER_HIDE);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            SHORTCUTS_VISIBLE.store(false, Ordering::Relaxed);
                            st.content = None;
                            st.last_size = (0, 0);
                        }
                        TIMER_REVERT_SMOOTH => {
                            if let Some(OsdContent::RevertConfirm {
                                total_ms,
                                started_at,
                                ..
                            }) = st.content.clone()
                            {
                                if started_at.elapsed().as_millis() as u32 >= total_ms {
                                    let _ = KillTimer(hwnd, TIMER_REVERT_SMOOTH);
                                    let _ = ShowWindow(hwnd, SW_HIDE);
                                    st.content = None;
                                    revert_now = Some(st.main_hwnd);
                                } else {
                                    let _ = InvalidateRect(hwnd, None, false);
                                }
                            } else {
                                let _ = KillTimer(hwnd, TIMER_REVERT_SMOOTH);
                            }
                        }
                        _ => {}
                    }
                }
            });
            if let Some(main_hwnd) = revert_now {
                let _ = PostMessageW(main_hwnd, WM_OSD_REVERT, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            OSD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let prev = st.hover_btn;
                    if matches!(st.content, Some(OsdContent::RevertConfirm { .. })) {
                        st.hover_btn = if hit(px, py, st.keep_rect) {
                            1
                        } else if hit(px, py, st.revert_rect) {
                            2
                        } else {
                            0
                        };
                        let cursor = if st.hover_btn != 0 {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        };
                        let _ = SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
                    } else {
                        st.hover_btn = 0;
                    }
                    if st.hover_btn != prev {
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            let mut action = None;
            OSD_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if matches!(st.content, Some(OsdContent::RevertConfirm { .. })) {
                        if hit(px, py, st.keep_rect) {
                            action = Some((st.main_hwnd, WM_OSD_KEEP));
                            let _ = KillTimer(hwnd, TIMER_REVERT_SMOOTH);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            st.content = None;
                        } else if hit(px, py, st.revert_rect) {
                            action = Some((st.main_hwnd, WM_OSD_REVERT));
                            let _ = KillTimer(hwnd, TIMER_REVERT_SMOOTH);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            st.content = None;
                        }
                    }
                }
            });
            if let Some((main_hwnd, msg_id)) = action {
                let _ = PostMessageW(main_hwnd, msg_id, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
