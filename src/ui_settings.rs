use crate::config::{
    format_hotkey, is_autostart_enabled, set_autostart_enabled, AppConfig, DisplayMode, ThemeMode,
};
use crate::d2d::{brush, draw_text, draw_toggle, hit, rrect, D2dContext};
use crate::theme::{apply_win11_backdrop, dpi_scale, Palette};
use std::cell::RefCell;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, LoadCursorW, PostMessageW, RegisterClassW,
    SetCursor, SetForegroundWindow, ShowWindow, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, IDC_HAND,
    SW_HIDE, SW_SHOW, WM_APP, WM_CLOSE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_PAINT, WNDCLASSW, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

pub const WM_SETTINGS_CHANGED: u32 = WM_APP + 40;

#[derive(Clone)]
struct Zone {
    rect: D2D_RECT_F,
    action: SettingsAction,
}

#[derive(Clone, Copy)]
enum SettingsAction {
    ToggleMode(DisplayMode),
    SetDebounce(u32),
    ToggleInvertScroll,
    ToggleRevert,
    ToggleAutostart,
    SetTheme(ThemeMode),
    ToggleHotkeys,
}

struct SettingsState {
    hwnd: HWND,
    main_hwnd: HWND,
    d2d: D2dContext,
    config: AppConfig,
    autostart: bool,
    zones: Vec<Zone>,
    hover_idx: Option<usize>,
    status_msg: Option<String>,
}

thread_local! {
    static SETTINGS_STATE: RefCell<Option<SettingsState>> = const { RefCell::new(None) };
}

pub fn create_settings_window(main_hwnd: HWND, config: AppConfig) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let class_name = w!("SecondChanceSettingsWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class_name,
            w!("SecondChance Ayarlar"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            180,
            140,
            520,
            660,
            None,
            None,
            hinst,
            None,
        )
        .expect("Failed to create settings window");

        let pal = Palette::for_theme(config.theme);
        apply_win11_backdrop(hwnd, pal.is_dark, true);

        let d2d = D2dContext::new().expect("Failed to init D2D for settings");
        SETTINGS_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsState {
                hwnd,
                main_hwnd,
                d2d,
                config,
                autostart: is_autostart_enabled(),
                zones: Vec::new(),
                hover_idx: None,
                status_msg: None,
            });
        });

        hwnd
    }
}

pub fn open_settings_window(config: AppConfig) {
    SETTINGS_STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.config = config;
            st.autostart = is_autostart_enabled();
            st.status_msg = None;
            let pal = Palette::for_theme(st.config.theme);
            apply_win11_backdrop(st.hwnd, pal.is_dark, true);
            unsafe {
                let _ = ShowWindow(st.hwnd, SW_SHOW);
                let _ = SetForegroundWindow(st.hwnd);
                let _ = InvalidateRect(st.hwnd, None, false);
            }
        }
    });
}

pub fn get_settings_config() -> Option<AppConfig> {
    SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.config.clone()))
}

fn draw_section_label(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
    d2d: &D2dContext,
    text: &str,
    y: f32,
    w: f32,
    pal: &Palette,
) {
    draw_text(
        rt,
        text,
        &d2d.font_caption,
        D2D_RECT_F {
            left: 24.0,
            top: y,
            right: w - 24.0,
            bottom: y + 18.0,
        },
        pal.text_secondary,
        DWRITE_TEXT_ALIGNMENT_LEADING,
    );
}

fn draw_row_card(
    rt: &windows::Win32::Graphics::Direct2D::ID2D1HwndRenderTarget,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    hovered: bool,
    pal: &Palette,
) {
    let bg = if hovered {
        pal.surface_hover
    } else {
        pal.surface
    };
    unsafe {
        if let Some(b) = brush(rt, bg) {
            rt.FillRoundedRectangle(&rrect(left, top, right, bottom, 6.0), &b);
        }
        if let Some(bb) = brush(rt, pal.border_subtle) {
            rt.DrawRoundedRectangle(&rrect(left, top, right, bottom, 6.0), &bb, 1.0, None);
        }
    }
}

fn paint_settings(st: &mut SettingsState) {
    let pal = Palette::for_theme(st.config.theme);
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
        let pad = 20.0;
        let mut y = 16.0;
        let mut zi = 0usize;

        // Title
        draw_text(
            &rt,
            "SecondChance Ayarlar",
            &st.d2d.font_title,
            D2D_RECT_F {
                left: pad + 4.0,
                top: y,
                right: w - pad,
                bottom: y + 26.0,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        y += 38.0;

        // Section 1: Scroll Cycle Modes
        draw_section_label(&rt, &st.d2d, "Scroll döngüsündeki ekran modları", y, w, &pal);
        y += 22.0;

        for mode in DisplayMode::ALL {
            let rc = D2D_RECT_F {
                left: pad,
                top: y,
                right: w - pad,
                bottom: y + 36.0,
            };
            draw_row_card(
                &rt,
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                st.hover_idx == Some(zi),
                &pal,
            );
            draw_text(
                &rt,
                mode.label(),
                &st.d2d.font_body,
                D2D_RECT_F {
                    left: rc.left + 14.0,
                    top: rc.top,
                    right: rc.right - 70.0,
                    bottom: rc.bottom,
                },
                pal.text_primary,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            draw_toggle(
                &rt,
                rc.right - 54.0,
                rc.top + 8.0,
                st.config.is_mode_enabled(mode),
                pal.accent,
                pal.accent_text,
                pal.text_secondary,
                pal.text_secondary,
            );
            st.zones.push(Zone {
                rect: rc,
                action: SettingsAction::ToggleMode(mode),
            });
            zi += 1;
            y += 40.0;
        }

        // Section 2: Scroll Behavior & Safety
        y += 10.0;
        draw_section_label(&rt, &st.d2d, "Scroll ve güvenlik", y, w, &pal);
        y += 22.0;

        // Debounce selector row
        let deb_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 42.0,
        };
        draw_row_card(&rt, deb_rc.left, deb_rc.top, deb_rc.right, deb_rc.bottom, false, &pal);
        draw_text(
            &rt,
            "Scroll gecikmesi",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: deb_rc.left + 14.0,
                top: deb_rc.top,
                right: deb_rc.left + 180.0,
                bottom: deb_rc.bottom,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let options = [(0u32, "Anında"), (200, "200 ms"), (350, "350 ms"), (500, "500 ms")];
        let chip_w = 62.0;
        let gap = 6.0;
        let mut cx = deb_rc.right - 12.0 - (options.len() as f32 * chip_w + (options.len() - 1) as f32 * gap);
        for (val, label) in options {
            let crc = D2D_RECT_F {
                left: cx,
                top: deb_rc.top + 8.0,
                right: cx + chip_w,
                bottom: deb_rc.bottom - 8.0,
            };
            let active = st.config.scroll_debounce_ms == val;
            let bg = if active {
                pal.accent
            } else if st.hover_idx == Some(zi) {
                pal.surface_hover
            } else {
                pal.surface_active.with_alpha(0.35)
            };
            if let Some(b) = brush(&rt, bg) {
                rt.FillRoundedRectangle(&rrect(crc.left, crc.top, crc.right, crc.bottom, 5.0), &b);
            }
            draw_text(
                &rt,
                label,
                &st.d2d.font_caption,
                crc,
                if active { pal.accent_text } else { pal.text_primary },
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );
            st.zones.push(Zone {
                rect: crc,
                action: SettingsAction::SetDebounce(val),
            });
            zi += 1;
            cx += chip_w + gap;
        }
        y += 48.0;

        // Invert scroll
        let inv_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 38.0,
        };
        draw_row_card(&rt, inv_rc.left, inv_rc.top, inv_rc.right, inv_rc.bottom, st.hover_idx == Some(zi), &pal);
        draw_text(
            &rt,
            "Scroll yönünü tersine çevir",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: inv_rc.left + 14.0,
                top: inv_rc.top,
                right: inv_rc.right - 70.0,
                bottom: inv_rc.bottom,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_toggle(
            &rt,
            inv_rc.right - 54.0,
            inv_rc.top + 9.0,
            st.config.invert_scroll,
            pal.accent,
            pal.accent_text,
            pal.text_secondary,
            pal.text_secondary,
        );
        st.zones.push(Zone {
            rect: inv_rc,
            action: SettingsAction::ToggleInvertScroll,
        });
        zi += 1;
        y += 42.0;

        // Safe revert
        let rev_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 48.0,
        };
        draw_row_card(&rt, rev_rc.left, rev_rc.top, rev_rc.right, rev_rc.bottom, st.hover_idx == Some(zi), &pal);
        draw_text(
            &rt,
            "Geri alma koruması",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: rev_rc.left + 14.0,
                top: rev_rc.top + 6.0,
                right: rev_rc.right - 70.0,
                bottom: rev_rc.top + 26.0,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_text(
            &rt,
            &format!("Tek ekran modunda {} sn içinde onaylanmazsa eski moda döner", st.config.revert_seconds),
            &st.d2d.font_caption,
            D2D_RECT_F {
                left: rev_rc.left + 14.0,
                top: rev_rc.top + 24.0,
                right: rev_rc.right - 70.0,
                bottom: rev_rc.top + 42.0,
            },
            pal.text_secondary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_toggle(
            &rt,
            rev_rc.right - 54.0,
            rev_rc.top + 14.0,
            st.config.revert_enabled,
            pal.accent,
            pal.accent_text,
            pal.text_secondary,
            pal.text_secondary,
        );
        st.zones.push(Zone {
            rect: rev_rc,
            action: SettingsAction::ToggleRevert,
        });
        zi += 1;
        y += 58.0;

        // Section 3: System & Theme
        draw_section_label(&rt, &st.d2d, "Sistem ve görünüm", y, w, &pal);
        y += 22.0;

        let auto_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 38.0,
        };
        draw_row_card(&rt, auto_rc.left, auto_rc.top, auto_rc.right, auto_rc.bottom, st.hover_idx == Some(zi), &pal);
        draw_text(
            &rt,
            "Windows ile otomatik başlat",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: auto_rc.left + 14.0,
                top: auto_rc.top,
                right: auto_rc.right - 70.0,
                bottom: auto_rc.bottom,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_toggle(
            &rt,
            auto_rc.right - 54.0,
            auto_rc.top + 9.0,
            st.autostart,
            pal.accent,
            pal.accent_text,
            pal.text_secondary,
            pal.text_secondary,
        );
        st.zones.push(Zone {
            rect: auto_rc,
            action: SettingsAction::ToggleAutostart,
        });
        zi += 1;
        y += 42.0;

        // Theme selector
        let theme_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 42.0,
        };
        draw_row_card(&rt, theme_rc.left, theme_rc.top, theme_rc.right, theme_rc.bottom, false, &pal);
        draw_text(
            &rt,
            "Tema",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: theme_rc.left + 14.0,
                top: theme_rc.top,
                right: theme_rc.left + 150.0,
                bottom: theme_rc.bottom,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        let themes = [
            (ThemeMode::System, "Sistem"),
            (ThemeMode::Dark, "Koyu"),
            (ThemeMode::Light, "Açık"),
        ];
        let tw = 68.0;
        let mut tx = theme_rc.right - 12.0 - (themes.len() as f32 * tw + (themes.len() - 1) as f32 * gap);
        for (mode, label) in themes {
            let crc = D2D_RECT_F {
                left: tx,
                top: theme_rc.top + 8.0,
                right: tx + tw,
                bottom: theme_rc.bottom - 8.0,
            };
            let active = st.config.theme == mode;
            let bg = if active {
                pal.accent
            } else if st.hover_idx == Some(zi) {
                pal.surface_hover
            } else {
                pal.surface_active.with_alpha(0.35)
            };
            if let Some(b) = brush(&rt, bg) {
                rt.FillRoundedRectangle(&rrect(crc.left, crc.top, crc.right, crc.bottom, 5.0), &b);
            }
            draw_text(
                &rt,
                label,
                &st.d2d.font_caption,
                crc,
                if active { pal.accent_text } else { pal.text_primary },
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );
            st.zones.push(Zone {
                rect: crc,
                action: SettingsAction::SetTheme(mode),
            });
            zi += 1;
            tx += tw + gap;
        }
        y += 52.0;

        // Section 4: Global Hotkeys (OFF by default)
        draw_section_label(&rt, &st.d2d, "Genel kısayollar (varsayılanda kapalı)", y, w, &pal);
        y += 22.0;

        let hk_rc = D2D_RECT_F {
            left: pad,
            top: y,
            right: w - pad,
            bottom: y + 40.0,
        };
        draw_row_card(&rt, hk_rc.left, hk_rc.top, hk_rc.right, hk_rc.bottom, st.hover_idx == Some(zi), &pal);
        draw_text(
            &rt,
            "Genel kısayolları etkinleştir",
            &st.d2d.font_body,
            D2D_RECT_F {
                left: hk_rc.left + 14.0,
                top: hk_rc.top,
                right: hk_rc.right - 70.0,
                bottom: hk_rc.bottom,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );
        draw_toggle(
            &rt,
            hk_rc.right - 54.0,
            hk_rc.top + 10.0,
            st.config.hotkeys_enabled,
            pal.accent,
            pal.accent_text,
            pal.text_secondary,
            pal.text_secondary,
        );
        st.zones.push(Zone {
            rect: hk_rc,
            action: SettingsAction::ToggleHotkeys,
        });
        y += 46.0;

        let hk_items = [
            (
                "Sonraki mod",
                format_hotkey(st.config.hotkey_next_mod, st.config.hotkey_next_vk),
            ),
            (
                "Önceki mod",
                format_hotkey(st.config.hotkey_prev_mod, st.config.hotkey_prev_vk),
            ),
            (
                "Ana ekranı değiştir",
                format_hotkey(st.config.hotkey_primary_mod, st.config.hotkey_primary_vk),
            ),
        ];
        for (label, combo) in hk_items {
            let irc = D2D_RECT_F {
                left: pad,
                top: y,
                right: w - pad,
                bottom: y + 32.0,
            };
            draw_text(
                &rt,
                label,
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: irc.left + 14.0,
                    top: irc.top,
                    right: irc.right - 150.0,
                    bottom: irc.bottom,
                },
                if st.config.hotkeys_enabled {
                    pal.text_primary
                } else {
                    pal.text_secondary
                },
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
            draw_text(
                &rt,
                &combo,
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: irc.right - 150.0,
                    top: irc.top,
                    right: irc.right - 14.0,
                    bottom: irc.bottom,
                },
                if st.config.hotkeys_enabled {
                    pal.accent
                } else {
                    pal.text_secondary
                },
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            );
            y += 30.0;
        }

        if let Some(msg) = &st.status_msg {
            draw_text(
                &rt,
                msg,
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: pad + 4.0,
                    top: y + 6.0,
                    right: w - pad,
                    bottom: y + 28.0,
                },
                pal.accent,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
        }

        if rt.EndDraw(None, None).is_err() {
            st.d2d.drop_target();
        }
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    paint_settings(st);
                }
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let scale = dpi_scale(hwnd);
            let px = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    let next = st.zones.iter().position(|z| hit(px, py, z.rect));
                    let cursor = if next.is_some() { IDC_HAND } else { IDC_ARROW };
                    let _ = SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
                    if next != st.hover_idx {
                        st.hover_idx = next;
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
            let mut notify_main = None;
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if let Some(z) = st.zones.iter().find(|z| hit(px, py, z.rect)).cloned() {
                        match z.action {
                            SettingsAction::ToggleMode(m) => {
                                if st.config.toggle_mode(m) {
                                    st.config.save();
                                    st.status_msg = None;
                                    notify_main = Some(st.main_hwnd);
                                } else {
                                    st.status_msg =
                                        Some("En az bir ekran modu etkin kalmalı.".to_string());
                                }
                            }
                            SettingsAction::SetDebounce(ms) => {
                                st.config.scroll_debounce_ms = ms;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleInvertScroll => {
                                st.config.invert_scroll = !st.config.invert_scroll;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleRevert => {
                                st.config.revert_enabled = !st.config.revert_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleAutostart => {
                                let target = !st.autostart;
                                match set_autostart_enabled(target) {
                                    Ok(()) => {
                                        st.autostart = target;
                                        st.status_msg = Some(if target {
                                            "Windows başlangıcına eklendi.".to_string()
                                        } else {
                                            "Windows başlangıcından kaldırıldı.".to_string()
                                        });
                                    }
                                    Err(e) => st.status_msg = Some(e),
                                }
                            }
                            SettingsAction::SetTheme(t) => {
                                st.config.theme = t;
                                st.config.save();
                                let pal = Palette::for_theme(t);
                                apply_win11_backdrop(hwnd, pal.is_dark, true);
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleHotkeys => {
                                st.config.hotkeys_enabled = !st.config.hotkeys_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                        }
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            if let Some(mwnd) = notify_main {
                let _ = PostMessageW(mwnd, WM_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
