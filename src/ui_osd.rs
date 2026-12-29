use crate::config::{DisplayMode, ThemeMode};
use crate::d2d::{brush, draw_mode_glyph, draw_text, hit, rrect, D2dContext};
use crate::theme::{apply_win11_backdrop, dpi_scale, Palette};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, KillTimer, LoadCursorW,
    PostMessageW, RegisterClassW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_OSD_KEEP: u32 = WM_APP + 20;
pub const WM_OSD_REVERT: u32 = WM_APP + 21;

const TIMER_HIDE: usize = 1;
const TIMER_REVERT_TICK: usize = 2;

#[derive(Clone)]
pub enum OsdContent {
    Preview {
        mode: DisplayMode,
        progress: f32,
        enabled: Vec<DisplayMode>,
    },
    Info {
        title: String,
        subtitle: String,
    },
    RevertConfirm {
        mode: DisplayMode,
        seconds_left: u32,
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
    hover_btn: u8, // 0 none, 1 keep, 2 revert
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
            });
        });

        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 1);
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

fn position_bottom_center(hwnd: HWND, logical_w: f32, logical_h: f32) {
    unsafe {
        let scale = dpi_scale(hwnd);
        let w = (logical_w * scale) as i32;
        let h = (logical_h * scale) as i32;

        let mut pt = windows::Win32::Foundation::POINT::default();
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
            hwnd,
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
            st.content = Some(OsdContent::Preview {
                mode,
                progress: 1.0,
                enabled,
            });
            st.hover_btn = 0;
            position_bottom_center(st.hwnd, 320.0, 82.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_TICK);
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
            st.content = Some(OsdContent::Info {
                title: title.into(),
                subtitle: subtitle.into(),
            });
            st.hover_btn = 0;
            position_bottom_center(st.hwnd, 420.0, 84.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_REVERT_TICK);
                let _ = SetTimer(st.hwnd, TIMER_HIDE, 2400, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn show_osd_revert(mode: DisplayMode, seconds: u32) {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.content = Some(OsdContent::RevertConfirm {
                mode,
                seconds_left: seconds,
            });
            st.hover_btn = 0;
            position_bottom_center(st.hwnd, 388.0, 96.0);
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_HIDE);
                let _ = SetTimer(st.hwnd, TIMER_REVERT_TICK, 1000, None);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn hide_osd() {
    OSD_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            unsafe {
                let _ = KillTimer(st.hwnd, TIMER_HIDE);
                let _ = KillTimer(st.hwnd, TIMER_REVERT_TICK);
                let _ = ShowWindow(st.hwnd, SW_HIDE);
            }
            st.content = None;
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

fn paint_osd(st: &mut OsdState) {
    let pal = Palette::for_theme(st.theme);
    let scale = dpi_scale(st.hwnd);
    let Ok(rt) = st.d2d.ensure_target(st.hwnd) else {
        return;
    };

    unsafe {
        rt.SetDpi(96.0 * scale, 96.0 * scale);
        rt.BeginDraw();
        rt.Clear(Some(&pal.tint.to_d2d()));

        let size = rt.GetSize();
        let w = size.width;
        let h = size.height;

        if let Some(bb) = brush(&rt, pal.border) {
            rt.DrawRoundedRectangle(&rrect(0.5, 0.5, w - 0.5, h - 0.5, 8.0), &bb, 1.0, None);
        }

        if let Some(content) = st.content.clone() {
            match content {
                OsdContent::Preview {
                    mode,
                    progress: _,
                    enabled,
                } => {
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

                    // Dots showing enabled modes and which one is targeted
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
                                point: windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F {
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
                OsdContent::RevertConfirm { mode, seconds_left } => {
                    draw_mode_glyph(
                        &rt,
                        mode,
                        16.0,
                        14.0,
                        42.0,
                        36.0,
                        pal.accent,
                        pal.text_secondary,
                        pal.accent_soft,
                    );
                    draw_text(
                        &rt,
                        &format!("{} etkinleştirildi", mode.label()),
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
                        &format!("{seconds_left} sn içinde geri alınacak (Esc: geri al)"),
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
            let _ = windows::Win32::Graphics::Gdi::ValidateRect(hwnd, None);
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
                            st.content = None;
                        }
                        TIMER_REVERT_TICK => {
                            if let Some(OsdContent::RevertConfirm { mode, seconds_left }) =
                                st.content.clone()
                            {
                                if seconds_left <= 1 {
                                    let _ = KillTimer(hwnd, TIMER_REVERT_TICK);
                                    let _ = ShowWindow(hwnd, SW_HIDE);
                                    st.content = None;
                                    revert_now = Some(st.main_hwnd);
                                } else {
                                    st.content = Some(OsdContent::RevertConfirm {
                                        mode,
                                        seconds_left: seconds_left - 1,
                                    });
                                    let _ = InvalidateRect(hwnd, None, false);
                                }
                            } else {
                                let _ = KillTimer(hwnd, TIMER_REVERT_TICK);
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
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(
                            LoadCursorW(None, cursor).unwrap_or_default(),
                        );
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
                            let _ = KillTimer(hwnd, TIMER_REVERT_TICK);
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            st.content = None;
                        } else if hit(px, py, st.revert_rect) {
                            action = Some((st.main_hwnd, WM_OSD_REVERT));
                            let _ = KillTimer(hwnd, TIMER_REVERT_TICK);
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
