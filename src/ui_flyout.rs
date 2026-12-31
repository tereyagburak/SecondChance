use crate::brightness::{get_brightness, set_brightness};
use crate::config::{DisplayMode, ThemeMode};
use crate::d2d::{brush, draw_mode_glyph, draw_text, hit, rrect, D2dContext};
use crate::display::MonitorInfo;
use crate::theme::{apply_win11_backdrop, dpi_scale, Palette};
use std::cell::RefCell;
use std::time::Instant;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, IsWindowVisible, LoadCursorW, PostMessageW, RegisterClassW,
    SetCursor, SetForegroundWindow, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, SWP_SHOWWINDOW, SW_HIDE, WA_INACTIVE, WM_ACTIVATE,
    WM_APP, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const WM_FLYOUT_SET_MODE: u32 = WM_APP + 30;
pub const WM_FLYOUT_SET_PRIMARY: u32 = WM_APP + 31;
pub const WM_FLYOUT_OPEN_SETTINGS: u32 = WM_APP + 32;
pub const WM_FLYOUT_EXIT: u32 = WM_APP + 33;
pub const WM_FLYOUT_CYCLE_HZ: u32 = WM_APP + 34;

#[derive(Clone)]
struct HitZone {
    rect: D2D_RECT_F,
    action: FlyoutAction,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FlyoutAction {
    Mode(usize),
    Monitor(usize),
    CycleHz(usize),
    BrightnessSlider(usize),
    Settings,
    Exit,
}

struct FlyoutState {
    hwnd: HWND,
    main_hwnd: HWND,
    d2d: D2dContext,
    theme: ThemeMode,
    current_mode: DisplayMode,
    monitors: Vec<MonitorInfo>,
    brightness: Vec<Option<(u32, bool)>>,
    slider_rects: Vec<Option<D2D_RECT_F>>,
    dragging_mon: Option<usize>,
    last_ddc_push: Instant,
    zones: Vec<HitZone>,
    hover_idx: Option<usize>,
    focus_idx: usize,
}

thread_local! {
    static FLYOUT_STATE: RefCell<Option<FlyoutState>> = const { RefCell::new(None) };
}

pub fn create_flyout_window(main_hwnd: HWND, theme: ThemeMode) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let class_name = w!("SecondChanceFlyoutWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(flyout_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("SecondChance"),
            WS_POPUP,
            0,
            0,
            340,
            420,
            None,
            None,
            hinst,
            None,
        )
        .expect("Failed to create flyout window");

        let pal = Palette::for_theme(theme);
        apply_win11_backdrop(hwnd, pal.is_dark, false);

        let d2d = D2dContext::new().expect("Failed to init D2D for flyout");
        FLYOUT_STATE.with(|cell| {
            *cell.borrow_mut() = Some(FlyoutState {
                hwnd,
                main_hwnd,
                d2d,
                theme,
                current_mode: DisplayMode::Extend,
                monitors: Vec::new(),
                brightness: Vec::new(),
                slider_rects: Vec::new(),
                dragging_mon: None,
                last_ddc_push: Instant::now(),
                zones: Vec::new(),
                hover_idx: None,
                focus_idx: 0,
            });
        });

        hwnd
    }
}

pub fn set_flyout_theme(theme: ThemeMode) {
    FLYOUT_STATE.with(|cell| {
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

pub fn toggle_flyout(anchor: POINT, current_mode: DisplayMode, monitors: Vec<MonitorInfo>) {
    // Query HDR white level / DDC/CI brightness outside the RefCell borrow
    let brightness: Vec<Option<(u32, bool)>> = monitors
        .iter()
        .map(|m| get_brightness(m).map(|b| (b.percent, b.is_hdr)))
        .collect();
    let bright_rows = brightness.iter().filter(|b| b.is_some()).count() as f32;

    let show_params = FLYOUT_STATE.with(|cell| {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return None;
        };
        let st = guard.as_mut()?;
        unsafe {
            if IsWindowVisible(st.hwnd).as_bool() {
                return Some((st.hwnd, None));
            }

            st.current_mode = current_mode;
            st.monitors = monitors;
            st.brightness = brightness;
            st.slider_rects = vec![None; st.monitors.len()];
            st.dragging_mon = None;
            st.hover_idx = None;
            st.focus_idx = DisplayMode::ALL
                .iter()
                .position(|m| *m == current_mode)
                .unwrap_or(0);

            let scale = dpi_scale(st.hwnd);
            let mon_rows = st.monitors.len().max(1) as f32;
            let logical_w = 340.0;
            let logical_h =
                52.0 + (4.0 * 52.0) + 38.0 + (mon_rows * 48.0) + (bright_rows * 30.0) + 56.0;

            let w = (logical_w * scale) as i32;
            let h = (logical_h * scale) as i32;

            let hmon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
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

            let pad = (10.0 * scale) as i32;
            let mut x = anchor.x - w / 2;
            let mut y = work.bottom - h - pad;
            if x + w > work.right - pad {
                x = work.right - w - pad;
            }
            if x < work.left + pad {
                x = work.left + pad;
            }
            if y < work.top + pad {
                y = work.top + pad;
            }

            Some((st.hwnd, Some((x, y, w, h))))
        }
    });

    if let Some((hwnd, rect)) = show_params {
        unsafe {
            match rect {
                Some((x, y, w, h)) => {
                    let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                None => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }
}

pub fn hide_flyout() {
    FLYOUT_STATE.with(|cell| {
        if let Some(st) = cell.borrow().as_ref() {
            unsafe {
                let _ = ShowWindow(st.hwnd, SW_HIDE);
            }
        }
    });
}

fn dispatch_action(st: &FlyoutState, action: FlyoutAction) {
    unsafe {
        let _ = ShowWindow(st.hwnd, SW_HIDE);
        match action {
            FlyoutAction::Mode(idx) => {
                let _ = PostMessageW(st.main_hwnd, WM_FLYOUT_SET_MODE, WPARAM(idx), LPARAM(0));
            }
            FlyoutAction::Monitor(idx) => {
                let _ = PostMessageW(st.main_hwnd, WM_FLYOUT_SET_PRIMARY, WPARAM(idx), LPARAM(0));
            }
            FlyoutAction::CycleHz(idx) => {
                let _ = PostMessageW(st.main_hwnd, WM_FLYOUT_CYCLE_HZ, WPARAM(idx), LPARAM(0));
            }
            FlyoutAction::BrightnessSlider(_) => {}
            FlyoutAction::Settings => {
                let _ = PostMessageW(st.main_hwnd, WM_FLYOUT_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            }
            FlyoutAction::Exit => {
                let _ = PostMessageW(st.main_hwnd, WM_FLYOUT_EXIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn paint_flyout(st: &mut FlyoutState) {
    let pal = Palette::for_theme(st.theme);
    let scale = dpi_scale(st.hwnd);
    let Ok(rt) = st.d2d.ensure_target(st.hwnd) else {
        return;
    };

    st.zones.clear();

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

        draw_text(
            &rt,
            "SecondChance",
            &st.d2d.font_title,
            D2D_RECT_F {
                left: 16.0,
                top: 12.0,
                right: 200.0,
                bottom: 40.0,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_text(
            &rt,
            "Ekran Modu",
            &st.d2d.font_caption,
            D2D_RECT_F {
                left: w - 120.0,
                top: 12.0,
                right: w - 16.0,
                bottom: 40.0,
            },
            pal.text_secondary,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        );

        let mut y = 46.0;
        let mut zone_i = 0usize;

        for (i, mode) in DisplayMode::ALL.iter().enumerate() {
            let row = D2D_RECT_F {
                left: 10.0,
                top: y,
                right: w - 10.0,
                bottom: y + 46.0,
            };
            let selected = *mode == st.current_mode;
            let hovered = st.hover_idx == Some(zone_i);
            let focused = st.focus_idx == zone_i;

            let bg = if selected {
                pal.accent_soft
            } else if hovered {
                pal.surface_hover
            } else {
                pal.surface
            };
            if let Some(b) = brush(&rt, bg) {
                rt.FillRoundedRectangle(&rrect(row.left, row.top, row.right, row.bottom, 6.0), &b);
            }
            if selected || focused {
                let stroke = if focused {
                    pal.accent
                } else {
                    pal.accent.with_alpha(0.55)
                };
                if let Some(sb) = brush(&rt, stroke) {
                    rt.DrawRoundedRectangle(
                        &rrect(row.left, row.top, row.right, row.bottom, 6.0),
                        &sb,
                        if focused { 1.6 } else { 1.0 },
                        None,
                    );
                }
            }

            draw_mode_glyph(
                &rt,
                *mode,
                row.left + 10.0,
                row.top + 6.0,
                34.0,
                34.0,
                if selected { pal.accent } else { pal.text_primary },
                pal.text_secondary,
                pal.accent_soft,
            );
            draw_text(
                &rt,
                mode.label(),
                &st.d2d.font_body_semi,
                D2D_RECT_F {
                    left: row.left + 54.0,
                    top: row.top + 5.0,
                    right: row.right - 28.0,
                    bottom: row.top + 25.0,
                },
                pal.text_primary,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            draw_text(
                &rt,
                mode.subtitle(),
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: row.left + 54.0,
                    top: row.top + 23.0,
                    right: row.right - 14.0,
                    bottom: row.top + 41.0,
                },
                pal.text_secondary,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );

            if selected {
                draw_text(
                    &rt,
                    "Etkin",
                    &st.d2d.font_caption,
                    D2D_RECT_F {
                        left: row.right - 52.0,
                        top: row.top + 6.0,
                        right: row.right - 10.0,
                        bottom: row.top + 24.0,
                    },
                    pal.accent,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                );
            }

            st.zones.push(HitZone {
                rect: row,
                action: FlyoutAction::Mode(i),
            });
            zone_i += 1;
            y += 52.0;
        }

        // Primary Monitor & Hz Section
        y += 6.0;
        if let Some(div) = brush(&rt, pal.border_subtle) {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 14.0,
                    top: y,
                    right: w - 14.0,
                    bottom: y + 1.0,
                },
                &div,
            );
        }
        y += 8.0;
        draw_text(
            &rt,
            "Ana Ekran · Yenileme Hızı (Hz)",
            &st.d2d.font_caption,
            D2D_RECT_F {
                left: 16.0,
                top: y,
                right: w - 16.0,
                bottom: y + 20.0,
            },
            pal.text_secondary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        y += 24.0;

        if st.monitors.is_empty() {
            draw_text(
                &rt,
                "Aktif monitör bulunamadı",
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: 16.0,
                    top: y,
                    right: w - 16.0,
                    bottom: y + 32.0,
                },
                pal.text_secondary,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
        } else {
            for (i, mon) in st.monitors.iter().enumerate() {
                let row = D2D_RECT_F {
                    left: 10.0,
                    top: y,
                    right: w - 10.0,
                    bottom: y + 42.0,
                };
                let hz_rc = D2D_RECT_F {
                    left: row.right - 68.0,
                    top: row.top + 8.0,
                    right: row.right - 8.0,
                    bottom: row.bottom - 8.0,
                };
                let mon_click_rc = D2D_RECT_F {
                    left: row.left,
                    top: row.top,
                    right: hz_rc.left - 4.0,
                    bottom: row.bottom,
                };

                let hovered = st.hover_idx == Some(zone_i);
                let focused = st.focus_idx == zone_i;
                let bg = if mon.is_primary {
                    pal.accent_soft
                } else if hovered {
                    pal.surface_hover
                } else {
                    pal.surface
                };
                if let Some(b) = brush(&rt, bg) {
                    rt.FillRoundedRectangle(
                        &rrect(row.left, row.top, row.right, row.bottom, 6.0),
                        &b,
                    );
                }
                if focused {
                    if let Some(sb) = brush(&rt, pal.accent) {
                        rt.DrawRoundedRectangle(
                            &rrect(row.left, row.top, row.right, row.bottom, 6.0),
                            &sb,
                            1.5,
                            None,
                        );
                    }
                }

                let title = format!("{} · {}", mon.index, mon.friendly_name);
                draw_text(
                    &rt,
                    &title,
                    &st.d2d.font_body,
                    D2D_RECT_F {
                        left: row.left + 12.0,
                        top: row.top + 2.0,
                        right: hz_rc.left - 8.0,
                        bottom: row.top + 23.0,
                    },
                    pal.text_primary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                let meta = if mon.is_primary {
                    format!("Ana · {}×{}", mon.width, mon.height)
                } else {
                    format!("{}×{}", mon.width, mon.height)
                };
                draw_text(
                    &rt,
                    &meta,
                    &st.d2d.font_caption,
                    D2D_RECT_F {
                        left: row.left + 12.0,
                        top: row.top + 21.0,
                        right: hz_rc.left - 8.0,
                        bottom: row.bottom - 2.0,
                    },
                    if mon.is_primary {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );

                st.zones.push(HitZone {
                    rect: mon_click_rc,
                    action: FlyoutAction::Monitor(i),
                });
                zone_i += 1;

                // Clickable Hz pill (cycles supported refresh rates for this monitor)
                let hz_hover = st.hover_idx == Some(zone_i);
                let can_cycle = mon.available_hz.len() > 1;
                let hz_bg = if hz_hover && can_cycle {
                    pal.accent
                } else {
                    pal.surface_active.with_alpha(0.65)
                };
                if let Some(hb) = brush(&rt, hz_bg) {
                    rt.FillRoundedRectangle(
                        &rrect(hz_rc.left, hz_rc.top, hz_rc.right, hz_rc.bottom, 5.0),
                        &hb,
                    );
                }
                draw_text(
                    &rt,
                    &format!("{} Hz", mon.refresh_hz),
                    &st.d2d.font_caption,
                    hz_rc,
                    if hz_hover && can_cycle {
                        pal.accent_text
                    } else {
                        pal.text_primary
                    },
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                );
                if can_cycle {
                    st.zones.push(HitZone {
                        rect: hz_rc,
                        action: FlyoutAction::CycleHz(i),
                    });
                    zone_i += 1;
                }

                y += 46.0;

                // Optional HDR SDR-white or DDC/CI hardware brightness slider for this monitor
                if let Some(Some((pct, is_hdr))) = st.brightness.get(i).copied() {
                    let srow = D2D_RECT_F {
                        left: 14.0,
                        top: y,
                        right: w - 14.0,
                        bottom: y + 24.0,
                    };
                    let label = if is_hdr { "HDR Parlak" } else { "Parlaklık" };
                    draw_text(
                        &rt,
                        label,
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: srow.left + 4.0,
                            top: srow.top,
                            right: srow.left + 68.0,
                            bottom: srow.bottom,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );

                    let track = D2D_RECT_F {
                        left: srow.left + 72.0,
                        top: srow.top + 9.0,
                        right: srow.right - 44.0,
                        bottom: srow.top + 15.0,
                    };
                    let hit_rc = D2D_RECT_F {
                        left: track.left - 6.0,
                        top: srow.top,
                        right: track.right + 6.0,
                        bottom: srow.bottom,
                    };
                    if i < st.slider_rects.len() {
                        st.slider_rects[i] = Some(track);
                    }

                    if let Some(tb) = brush(&rt, pal.surface_active.with_alpha(0.65)) {
                        rt.FillRoundedRectangle(
                            &rrect(track.left, track.top, track.right, track.bottom, 3.0),
                            &tb,
                        );
                    }
                    let frac = (pct.min(100) as f32) / 100.0;
                    let thumb_x = track.left + (track.right - track.left) * frac;
                    if thumb_x > track.left + 1.0 {
                        if let Some(fb) = brush(&rt, pal.accent) {
                            rt.FillRoundedRectangle(
                                &rrect(track.left, track.top, thumb_x, track.bottom, 3.0),
                                &fb,
                            );
                        }
                    }
                    if let Some(kb) = brush(&rt, pal.accent) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F {
                                    x: thumb_x,
                                    y: (track.top + track.bottom) * 0.5,
                                },
                                radiusX: 6.5,
                                radiusY: 6.5,
                            },
                            &kb,
                        );
                    }
                    draw_text(
                        &rt,
                        &format!("{pct}%"),
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: srow.right - 42.0,
                            top: srow.top,
                            right: srow.right,
                            bottom: srow.bottom,
                        },
                        pal.text_primary,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    );

                    st.zones.push(HitZone {
                        rect: hit_rc,
                        action: FlyoutAction::BrightnessSlider(i),
                    });
                    zone_i += 1;
                    y += 30.0;
                } else {
                    y += 2.0;
                }
            }
            let _ = y;
        }

        // Footer bar
        let foot_top = h - 46.0;
        if let Some(div) = brush(&rt, pal.border_subtle) {
            rt.FillRectangle(
                &D2D_RECT_F {
                    left: 14.0,
                    top: foot_top - 6.0,
                    right: w - 14.0,
                    bottom: foot_top - 5.0,
                },
                &div,
            );
        }

        let settings_rc = D2D_RECT_F {
            left: 10.0,
            top: foot_top,
            right: w - 84.0,
            bottom: h - 10.0,
        };
        let exit_rc = D2D_RECT_F {
            left: w - 76.0,
            top: foot_top,
            right: w - 10.0,
            bottom: h - 10.0,
        };

        for (rc, label, action) in [
            (settings_rc, "Ayarlar", FlyoutAction::Settings),
            (exit_rc, "Çıkış", FlyoutAction::Exit),
        ] {
            let hovered = st.hover_idx == Some(zone_i);
            let focused = st.focus_idx == zone_i;
            let bg = if hovered {
                pal.surface_hover
            } else {
                pal.surface
            };
            if let Some(b) = brush(&rt, bg) {
                rt.FillRoundedRectangle(&rrect(rc.left, rc.top, rc.right, rc.bottom, 6.0), &b);
            }
            if focused {
                if let Some(sb) = brush(&rt, pal.accent) {
                    rt.DrawRoundedRectangle(
                        &rrect(rc.left, rc.top, rc.right, rc.bottom, 6.0),
                        &sb,
                        1.5,
                        None,
                    );
                }
            }
            draw_text(
                &rt,
                label,
                &st.d2d.font_body,
                rc,
                if matches!(action, FlyoutAction::Exit) && hovered {
                    pal.danger_text
                } else {
                    pal.text_primary
                },
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );
            st.zones.push(HitZone { rect: rc, action });
            zone_i += 1;
        }

        if rt.EndDraw(None, None).is_err() {
            st.d2d.drop_target();
        }
    }
}

fn apply_slider_at(st: &mut FlyoutState, mon_idx: usize, px: f32, force_hw: bool) {
    let Some(Some(track)) = st.slider_rects.get(mon_idx).copied() else {
        return;
    };
    let frac = ((px - track.left) / (track.right - track.left).max(1.0)).clamp(0.0, 1.0);
    let pct = (frac * 100.0).round() as u32;
    let (changed, is_hdr) = st
        .brightness
        .get(mon_idx)
        .and_then(|v| *v)
        .map(|(old, hdr)| (old != pct, hdr))
        .unwrap_or((false, false));
    if mon_idx < st.brightness.len() {
        st.brightness[mon_idx] = Some((pct, is_hdr));
    }
    let elapsed_ok = is_hdr || st.last_ddc_push.elapsed().as_millis() >= 45;
    if (force_hw || (changed && elapsed_ok)) && mon_idx < st.monitors.len() {
        let _ = set_brightness(&st.monitors[mon_idx], pct);
        st.last_ddc_push = Instant::now();
    }
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            FLYOUT_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        paint_flyout(st);
                    }
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            let mut captured = false;
            FLYOUT_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if let Some(z) = st
                            .zones
                            .iter()
                            .find(|z| {
                                matches!(z.action, FlyoutAction::BrightnessSlider(_))
                                    && hit(px, py, z.rect)
                            })
                            .cloned()
                        {
                            if let FlyoutAction::BrightnessSlider(idx) = z.action {
                                st.dragging_mon = Some(idx);
                                apply_slider_at(st, idx, px, true);
                                let _ = InvalidateRect(hwnd, None, false);
                                captured = true;
                            }
                        }
                    }
                }
            });
            if captured {
                let _ = SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            FLYOUT_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if let Some(idx) = st.dragging_mon {
                            let _ = SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
                            apply_slider_at(st, idx, px, false);
                            let _ = InvalidateRect(hwnd, None, false);
                            return;
                        }
                        let next = st.zones.iter().position(|z| hit(px, py, z.rect));
                        let cursor = if next.is_some() { IDC_HAND } else { IDC_ARROW };
                        let _ = SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
                        if next != st.hover_idx {
                            st.hover_idx = next;
                            if let Some(idx) = next {
                                st.focus_idx = idx;
                            }
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            let mut was_drag = false;
            let mut fire = None;
            FLYOUT_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        if let Some(idx) = st.dragging_mon.take() {
                            apply_slider_at(st, idx, px, true);
                            let _ = InvalidateRect(hwnd, None, false);
                            was_drag = true;
                            return;
                        }
                        if let Some(z) = st.zones.iter().find(|z| hit(px, py, z.rect)) {
                            if !matches!(z.action, FlyoutAction::BrightnessSlider(_)) {
                                fire = Some((st.hwnd, st.main_hwnd, z.action));
                            }
                        }
                    }
                }
            });
            if was_drag {
                let _ = ReleaseCapture();
                return LRESULT(0);
            }
            if let Some((fwnd, mwnd, action)) = fire {
                let _ = ShowWindow(fwnd, SW_HIDE);
                match action {
                    FlyoutAction::Mode(idx) => {
                        let _ = PostMessageW(mwnd, WM_FLYOUT_SET_MODE, WPARAM(idx), LPARAM(0));
                    }
                    FlyoutAction::Monitor(idx) => {
                        let _ = PostMessageW(mwnd, WM_FLYOUT_SET_PRIMARY, WPARAM(idx), LPARAM(0));
                    }
                    FlyoutAction::CycleHz(idx) => {
                        let _ = PostMessageW(mwnd, WM_FLYOUT_CYCLE_HZ, WPARAM(idx), LPARAM(0));
                    }
                    FlyoutAction::Settings => {
                        let _ = PostMessageW(mwnd, WM_FLYOUT_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
                    }
                    FlyoutAction::Exit => {
                        let _ = PostMessageW(mwnd, WM_FLYOUT_EXIT, WPARAM(0), LPARAM(0));
                    }
                    FlyoutAction::BrightnessSlider(_) => {}
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            FLYOUT_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let count = st.zones.len();
                    if vk == VK_ESCAPE.0 {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    } else if vk == VK_DOWN.0 || vk == VK_TAB.0 {
                        if count > 0 {
                            st.focus_idx = (st.focus_idx + 1) % count;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if vk == VK_UP.0 {
                        if count > 0 {
                            st.focus_idx = (st.focus_idx + count - 1) % count;
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                        if let Some(z) = st.zones.get(st.focus_idx) {
                            let action = z.action;
                            dispatch_action(st, action);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
