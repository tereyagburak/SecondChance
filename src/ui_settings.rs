use crate::config::{
    format_vk_label, is_autostart_enabled, set_autostart_enabled, AppConfig, AppRule, ChordAction,
    DisplayMode, LeaderPreset, ThemeMode, LEADER_MOD_ALT, LEADER_MOD_CTRL, LEADER_MOD_SHIFT,
    LEADER_MOD_WIN,
};
use crate::d2d::{brush, draw_text, draw_toggle, hit, rrect, D2dContext};
use crate::display::list_visible_app_exes;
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
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, LoadCursorW, PostMessageW, RegisterClassW, SetCursor,
    SetForegroundWindow, ShowWindow, CS_HREDRAW, CS_VREDRAW, IDC_ARROW, IDC_HAND,
    MINMAXINFO, SW_HIDE, SW_SHOW, WM_APP, WM_CLOSE, WM_DESTROY, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WNDCLASSW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME,
};

pub const WM_SETTINGS_CHANGED: u32 = WM_APP + 40;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Shortcuts,
    Rules,
}

#[derive(Clone)]
struct Zone {
    rect: D2D_RECT_F,
    action: SettingsAction,
}

#[derive(Clone)]
enum SettingsAction {
    SwitchTab(Tab),
    ToggleMode(DisplayMode),
    SetDebounce(u32),
    ToggleInvertScroll,
    ToggleRevert,
    ToggleTaskbarVolume,
    SetVolumeStep(u32),
    ToggleAudioOutputCycle,
    ToggleStartMiddleSearch,
    ToggleShiftMclickPrimary,
    TogglePowerOffOnShutdown,
    ToggleAutostart,
    SetTheme(ThemeMode),
    ToggleHotkeys,
    SetLeaderPreset(LeaderPreset),
    CaptureCustomLeader,
    CaptureChord(ChordAction),
    ResetChords,
    ToggleRulesEnabled,
    ToggleRuleItem(usize),
    CycleRuleMode(usize),
    DeleteRule(usize),
    OpenAppPicker,
    PickApp(String),
    CloseAppPicker,
}

struct SettingsState {
    hwnd: HWND,
    main_hwnd: HWND,
    d2d: D2dContext,
    config: AppConfig,
    autostart: bool,
    tab: Tab,
    zones: Vec<Zone>,
    hover_idx: Option<usize>,
    status_msg: Option<String>,
    capturing: Option<ChordAction>,
    capturing_leader: bool,
    picking_app: bool,
    running_apps: Vec<String>,
    scroll_y: f32,
    content_h: f32,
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
            WS_OVERLAPPED
                | WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_THICKFRAME,
            180,
            80,
            560,
            720,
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
                tab: Tab::General,
                zones: Vec::new(),
                hover_idx: None,
                status_msg: None,
                capturing: None,
                capturing_leader: false,
                picking_app: false,
                running_apps: Vec::new(),
                scroll_y: 0.0,
                content_h: 0.0,
            });
        });

        hwnd
    }
}

pub fn open_settings_window(config: AppConfig) {
    let hwnd = SETTINGS_STATE.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(st) = guard.as_mut() {
                st.config = config;
                st.autostart = is_autostart_enabled();
                st.status_msg = None;
                st.capturing = None;
                st.capturing_leader = false;
                st.picking_app = false;
                let pal = Palette::for_theme(st.config.theme);
                apply_win11_backdrop(st.hwnd, pal.is_dark, true);
                return Some(st.hwnd);
            }
        }
        None
    });
    // Release RefCell borrow before ShowWindow because Windows dispatches WM_SIZE/WM_PAINT synchronously
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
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
        let h = size.height;
        let pad = 20.0;
        let mut zi = 0usize;

        // Title
        draw_text(
            &rt,
            "SecondChance Ayarlar",
            &st.d2d.font_title,
            D2D_RECT_F {
                left: pad + 4.0,
                top: 14.0,
                right: w - pad,
                bottom: 40.0,
            },
            pal.text_primary,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        );

        // Tabs
        let tabs = [
            (Tab::General, "Genel"),
            (Tab::Shortcuts, "Kısayollar"),
            (Tab::Rules, "Otomatik Kurallar"),
        ];
        let tab_y = 48.0;
        let tab_gap = 6.0;
        let tab_w = (w - pad * 2.0 - tab_gap * 2.0) / 3.0;
        for (i, (tab, label)) in tabs.iter().enumerate() {
            let tx = pad + i as f32 * (tab_w + tab_gap);
            let trc = D2D_RECT_F {
                left: tx,
                top: tab_y,
                right: tx + tab_w,
                bottom: tab_y + 32.0,
            };
            let active = st.tab == *tab;
            let bg = if active {
                pal.accent
            } else if st.hover_idx == Some(zi) {
                pal.surface_hover
            } else {
                pal.surface
            };
            if let Some(b) = brush(&rt, bg) {
                rt.FillRoundedRectangle(&rrect(trc.left, trc.top, trc.right, trc.bottom, 6.0), &b);
            }
            draw_text(
                &rt,
                label,
                &st.d2d.font_body_semi,
                trc,
                if active { pal.accent_text } else { pal.text_primary },
                DWRITE_TEXT_ALIGNMENT_CENTER,
            );
            st.zones.push(Zone {
                rect: trc,
                action: SettingsAction::SwitchTab(*tab),
            });
            zi += 1;
        }

        let mut y = 96.0 - st.scroll_y;

        match st.tab {
            Tab::General => {
                draw_section_label(&rt, &st.d2d, "Scroll döngüsündeki ekran modları", y, w, &pal);
                y += 22.0;

                for mode in DisplayMode::ALL {
                    let rc = D2D_RECT_F {
                        left: pad,
                        top: y,
                        right: w - pad,
                        bottom: y + 36.0,
                    };
                    draw_row_card(&rt, rc.left, rc.top, rc.right, rc.bottom, st.hover_idx == Some(zi), &pal);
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

                y += 12.0;
                draw_section_label(&rt, &st.d2d, "Scroll ve güvenlik", y, w, &pal);
                y += 22.0;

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
                y += 46.0;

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
                draw_toggle(&rt, inv_rc.right - 54.0, inv_rc.top + 9.0, st.config.invert_scroll, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: inv_rc,
                    action: SettingsAction::ToggleInvertScroll,
                });
                zi += 1;
                y += 42.0;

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
                draw_toggle(&rt, rev_rc.right - 54.0, rev_rc.top + 14.0, st.config.revert_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: rev_rc,
                    action: SettingsAction::ToggleRevert,
                });
                zi += 1;
                y += 52.0;

                // Taskbar app volume mixer row
                let vol_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 42.0,
                };
                draw_row_card(&rt, vol_rc.left, vol_rc.top, vol_rc.right, vol_rc.bottom, false, &pal);
                draw_text(
                    &rt,
                    "Görev çubuğu ses kontrolü",
                    &st.d2d.font_body,
                    D2D_RECT_F {
                        left: vol_rc.left + 14.0,
                        top: vol_rc.top,
                        right: vol_rc.left + 215.0,
                        bottom: vol_rc.bottom,
                    },
                    pal.text_primary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                let steps = [(2u32, "2%"), (5, "5%"), (10, "10%")];
                let sw = 44.0;
                let mut sx = vol_rc.right - 66.0 - (steps.len() as f32 * sw + (steps.len() - 1) as f32 * 4.0);
                for (val, label) in steps {
                    let src = D2D_RECT_F {
                        left: sx,
                        top: vol_rc.top + 9.0,
                        right: sx + sw,
                        bottom: vol_rc.bottom - 9.0,
                    };
                    let active = st.config.volume_step_pct == val;
                    let sbg = if active {
                        pal.accent
                    } else if st.hover_idx == Some(zi) {
                        pal.surface_hover
                    } else {
                        pal.surface_active.with_alpha(0.35)
                    };
                    if let Some(sb) = brush(&rt, sbg) {
                        rt.FillRoundedRectangle(&rrect(src.left, src.top, src.right, src.bottom, 5.0), &sb);
                    }
                    draw_text(
                        &rt,
                        label,
                        &st.d2d.font_caption,
                        src,
                        if active { pal.accent_text } else { pal.text_primary },
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                    st.zones.push(Zone {
                        rect: src,
                        action: SettingsAction::SetVolumeStep(val),
                    });
                    zi += 1;
                    sx += sw + 4.0;
                }
                let vt_rc = D2D_RECT_F {
                    left: vol_rc.right - 58.0,
                    top: vol_rc.top + 6.0,
                    right: vol_rc.right - 10.0,
                    bottom: vol_rc.bottom - 6.0,
                };
                draw_toggle(&rt, vol_rc.right - 54.0, vol_rc.top + 11.0, st.config.taskbar_volume_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: vt_rc,
                    action: SettingsAction::ToggleTaskbarVolume,
                });
                zi += 1;
                y += 46.0;

                // Toggle: Ctrl + Scroll audio output switching
                let ao_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 36.0,
                };
                draw_row_card(&rt, ao_rc.left, ao_rc.top, ao_rc.right, ao_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(&rt, "Ctrl + Scroll ses çıkışı değiştirme", &st.d2d.font_body, D2D_RECT_F { left: ao_rc.left + 14.0, top: ao_rc.top, right: ao_rc.right - 70.0, bottom: ao_rc.bottom }, pal.text_primary, DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(&rt, ao_rc.right - 54.0, ao_rc.top + 8.0, st.config.audio_output_cycle_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone { rect: ao_rc, action: SettingsAction::ToggleAudioOutputCycle });
                zi += 1;
                y += 40.0;

                // Toggle: Start button middle-click opens Search
                let sm_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 36.0,
                };
                draw_row_card(&rt, sm_rc.left, sm_rc.top, sm_rc.right, sm_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(&rt, "Başlat orta tık ile Windows Arama", &st.d2d.font_body, D2D_RECT_F { left: sm_rc.left + 14.0, top: sm_rc.top, right: sm_rc.right - 70.0, bottom: sm_rc.bottom }, pal.text_primary, DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(&rt, sm_rc.right - 54.0, sm_rc.top + 8.0, st.config.start_middle_click_search_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone { rect: sm_rc, action: SettingsAction::ToggleStartMiddleSearch });
                zi += 1;
                y += 40.0;

                // Toggle: Shift + Middle-click toggles Primary-only mode
                let sp_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 36.0,
                };
                draw_row_card(&rt, sp_rc.left, sp_rc.top, sp_rc.right, sp_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(&rt, "Shift + Orta tık Yalnız 1. ekran geçişi", &st.d2d.font_body, D2D_RECT_F { left: sp_rc.left + 14.0, top: sp_rc.top, right: sp_rc.right - 70.0, bottom: sp_rc.bottom }, pal.text_primary, DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(&rt, sp_rc.right - 54.0, sp_rc.top + 8.0, st.config.shift_mclick_primary_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone { rect: sp_rc, action: SettingsAction::ToggleShiftMclickPrimary });
                zi += 1;
                y += 40.0;

                // Toggle: Power off monitors via DDC/CI VCP 0xD6 on Windows shutdown
                let po_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 48.0,
                };
                draw_row_card(&rt, po_rc.left, po_rc.top, po_rc.right, po_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(&rt, "Kapanışta monitörleri kapat", &st.d2d.font_body, D2D_RECT_F { left: po_rc.left + 14.0, top: po_rc.top + 6.0, right: po_rc.right - 70.0, bottom: po_rc.top + 26.0 }, pal.text_primary, DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_text(&rt, "PC kapanırken DDC/CI ile standby yerine tam kapatır", &st.d2d.font_caption, D2D_RECT_F { left: po_rc.left + 14.0, top: po_rc.top + 24.0, right: po_rc.right - 70.0, bottom: po_rc.top + 42.0 }, pal.text_secondary, DWRITE_TEXT_ALIGNMENT_LEADING);
                draw_toggle(&rt, po_rc.right - 54.0, po_rc.top + 14.0, st.config.power_off_on_shutdown, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone { rect: po_rc, action: SettingsAction::TogglePowerOffOnShutdown });
                zi += 1;
                y += 56.0;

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
                draw_toggle(&rt, auto_rc.right - 54.0, auto_rc.top + 9.0, st.autostart, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: auto_rc,
                    action: SettingsAction::ToggleAutostart,
                });
                zi += 1;
                y += 42.0;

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
            }
            Tab::Shortcuts => {
                let hk_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 40.0,
                };
                draw_row_card(&rt, hk_rc.left, hk_rc.top, hk_rc.right, hk_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(
                    &rt,
                    "Komut modu kısayolları",
                    &st.d2d.font_body_semi,
                    D2D_RECT_F {
                        left: hk_rc.left + 14.0,
                        top: hk_rc.top,
                        right: hk_rc.right - 70.0,
                        bottom: hk_rc.bottom,
                    },
                    pal.text_primary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                draw_toggle(&rt, hk_rc.right - 54.0, hk_rc.top + 10.0, st.config.hotkeys_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: hk_rc,
                    action: SettingsAction::ToggleHotkeys,
                });
                zi += 1;
                y += 46.0;

                // Leader prefix preset selector
                let lp_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 42.0,
                };
                draw_row_card(&rt, lp_rc.left, lp_rc.top, lp_rc.right, lp_rc.bottom, false, &pal);
                draw_text(
                    &rt,
                    "Ana önek",
                    &st.d2d.font_body,
                    D2D_RECT_F {
                        left: lp_rc.left + 14.0,
                        top: lp_rc.top,
                        right: lp_rc.left + 100.0,
                        bottom: lp_rc.bottom,
                    },
                    pal.text_primary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                let lgap = 5.0;
                let lw = 96.0;
                let mut lx = lp_rc.right - 10.0 - (LeaderPreset::ALL.len() as f32 * lw + (LeaderPreset::ALL.len() - 1) as f32 * lgap);
                for preset in LeaderPreset::ALL {
                    let crc = D2D_RECT_F {
                        left: lx,
                        top: lp_rc.top + 7.0,
                        right: lx + lw,
                        bottom: lp_rc.bottom - 7.0,
                    };
                    let active = st.config.leader_preset == preset;
                    let is_cap_leader = st.capturing_leader && preset == LeaderPreset::Custom;
                    let bg = if active || is_cap_leader {
                        pal.accent
                    } else if st.hover_idx == Some(zi) {
                        pal.surface_hover
                    } else {
                        pal.surface_active.with_alpha(0.35)
                    };
                    if let Some(b) = brush(&rt, bg) {
                        rt.FillRoundedRectangle(&rrect(crc.left, crc.top, crc.right, crc.bottom, 5.0), &b);
                    }
                    let text = if is_cap_leader {
                        "Tuşa basın...".to_string()
                    } else {
                        preset.label().to_string()
                    };
                    draw_text(
                        &rt,
                        &text,
                        &st.d2d.font_caption,
                        crc,
                        if active || is_cap_leader { pal.accent_text } else { pal.text_primary },
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                    st.zones.push(Zone {
                        rect: crc,
                        action: if preset == LeaderPreset::Custom {
                            SettingsAction::CaptureCustomLeader
                        } else {
                            SettingsAction::SetLeaderPreset(preset)
                        },
                    });
                    zi += 1;
                    lx += lw + lgap;
                }
                y += 48.0;

                let prefix_short = st.config.leader_short_label();
                let header_hint = format!("Aktif önek: {} · Değiştirmek için sağdaki kutuya tıklayın", st.config.leader_label());
                draw_section_label(&rt, &st.d2d, &header_hint, y, w, &pal);
                y += 20.0;

                for action in ChordAction::ALL {
                    let rc = D2D_RECT_F {
                        left: pad,
                        top: y,
                        right: w - pad,
                        bottom: y + 34.0,
                    };
                    draw_row_card(&rt, rc.left, rc.top, rc.right, rc.bottom, false, &pal);
                    draw_text(
                        &rt,
                        action.label(),
                        &st.d2d.font_body,
                        D2D_RECT_F {
                            left: rc.left + 14.0,
                            top: rc.top,
                            right: rc.right - 210.0,
                            bottom: rc.bottom,
                        },
                        if st.config.hotkeys_enabled { pal.text_primary } else { pal.text_secondary },
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    );

                    draw_text(
                        &rt,
                        &format!("{prefix_short} +"),
                        &st.d2d.font_caption,
                        D2D_RECT_F {
                            left: rc.right - 215.0,
                            top: rc.top,
                            right: rc.right - 102.0,
                            bottom: rc.bottom,
                        },
                        pal.text_secondary,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                    );

                    let key_rc = D2D_RECT_F {
                        left: rc.right - 96.0,
                        top: rc.top + 5.0,
                        right: rc.right - 8.0,
                        bottom: rc.bottom - 5.0,
                    };
                    let is_cap = st.capturing == Some(action);
                    let kbg = if is_cap {
                        pal.accent
                    } else if st.hover_idx == Some(zi) {
                        pal.surface_hover
                    } else {
                        pal.accent_soft
                    };
                    if let Some(kb) = brush(&rt, kbg) {
                        rt.FillRoundedRectangle(&rrect(key_rc.left, key_rc.top, key_rc.right, key_rc.bottom, 5.0), &kb);
                    }
                    let label = if is_cap {
                        "Tuşa basın...".to_string()
                    } else {
                        format_vk_label(st.config.chords.get(action))
                    };
                    draw_text(
                        &rt,
                        &label,
                        &st.d2d.font_caption,
                        key_rc,
                        if is_cap { pal.accent_text } else { pal.accent },
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                    );
                    st.zones.push(Zone {
                        rect: key_rc,
                        action: SettingsAction::CaptureChord(action),
                    });
                    zi += 1;
                    y += 38.0;
                }

                let reset_rc = D2D_RECT_F {
                    left: w - pad - 150.0,
                    top: y + 6.0,
                    right: w - pad,
                    bottom: y + 34.0,
                };
                draw_row_card(&rt, reset_rc.left, reset_rc.top, reset_rc.right, reset_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(&rt, "Varsayılanlara dön", &st.d2d.font_caption, reset_rc, pal.text_primary, DWRITE_TEXT_ALIGNMENT_CENTER);
                st.zones.push(Zone {
                    rect: reset_rc,
                    action: SettingsAction::ResetChords,
                });
                y += 42.0;
            }
            Tab::Rules => {
                let master_rc = D2D_RECT_F {
                    left: pad,
                    top: y,
                    right: w - pad,
                    bottom: y + 48.0,
                };
                draw_row_card(&rt, master_rc.left, master_rc.top, master_rc.right, master_rc.bottom, st.hover_idx == Some(zi), &pal);
                draw_text(
                    &rt,
                    "Uygulama bazlı otomatik mod",
                    &st.d2d.font_body_semi,
                    D2D_RECT_F {
                        left: master_rc.left + 14.0,
                        top: master_rc.top + 6.0,
                        right: master_rc.right - 70.0,
                        bottom: master_rc.top + 26.0,
                    },
                    pal.text_primary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                draw_text(
                    &rt,
                    "Seçili uygulama açıldığında hedef moda geçer, kapanınca eski moda döner",
                    &st.d2d.font_caption,
                    D2D_RECT_F {
                        left: master_rc.left + 14.0,
                        top: master_rc.top + 24.0,
                        right: master_rc.right - 70.0,
                        bottom: master_rc.top + 42.0,
                    },
                    pal.text_secondary,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                );
                draw_toggle(&rt, master_rc.right - 54.0, master_rc.top + 14.0, st.config.app_rules_enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                st.zones.push(Zone {
                    rect: master_rc,
                    action: SettingsAction::ToggleRulesEnabled,
                });
                zi += 1;
                y += 58.0;

                if st.picking_app {
                    draw_section_label(&rt, &st.d2d, "Açık bir uygulama seçin:", y, w, &pal);
                    let close_rc = D2D_RECT_F {
                        left: w - pad - 70.0,
                        top: y - 4.0,
                        right: w - pad,
                        bottom: y + 20.0,
                    };
                    draw_text(&rt, "İptal", &st.d2d.font_caption, close_rc, pal.accent, DWRITE_TEXT_ALIGNMENT_TRAILING);
                    st.zones.push(Zone {
                        rect: close_rc,
                        action: SettingsAction::CloseAppPicker,
                    });
                    zi += 1;
                    y += 24.0;

                    if st.running_apps.is_empty() {
                        draw_text(
                            &rt,
                            "Eklenebilecek açık uygulama bulunamadı.",
                            &st.d2d.font_caption,
                            D2D_RECT_F {
                                left: pad + 4.0,
                                top: y + 8.0,
                                right: w - pad,
                                bottom: y + 32.0,
                            },
                            pal.text_secondary,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                        );
                    } else {
                        for app in st.running_apps.iter().take(9) {
                            let rc = D2D_RECT_F {
                                left: pad,
                                top: y,
                                right: w - pad,
                                bottom: y + 36.0,
                            };
                            draw_row_card(&rt, rc.left, rc.top, rc.right, rc.bottom, st.hover_idx == Some(zi), &pal);
                            draw_text(
                                &rt,
                                app,
                                &st.d2d.font_body,
                                D2D_RECT_F {
                                    left: rc.left + 14.0,
                                    top: rc.top,
                                    right: rc.right - 90.0,
                                    bottom: rc.bottom,
                                },
                                pal.text_primary,
                                DWRITE_TEXT_ALIGNMENT_LEADING,
                            );
                            draw_text(
                                &rt,
                                "Ekle",
                                &st.d2d.font_caption,
                                D2D_RECT_F {
                                    left: rc.right - 70.0,
                                    top: rc.top,
                                    right: rc.right - 14.0,
                                    bottom: rc.bottom,
                                },
                                pal.accent,
                                DWRITE_TEXT_ALIGNMENT_TRAILING,
                            );
                            st.zones.push(Zone {
                                rect: rc,
                                action: SettingsAction::PickApp(app.clone()),
                            });
                            zi += 1;
                            y += 40.0;
                        }
                    }
                } else {
                    let add_rc = D2D_RECT_F {
                        left: pad,
                        top: y,
                        right: w - pad,
                        bottom: y + 36.0,
                    };
                    let add_bg = if st.hover_idx == Some(zi) {
                        pal.accent.with_alpha(0.9)
                    } else {
                        pal.accent
                    };
                    if let Some(ab) = brush(&rt, add_bg) {
                        rt.FillRoundedRectangle(&rrect(add_rc.left, add_rc.top, add_rc.right, add_rc.bottom, 6.0), &ab);
                    }
                    draw_text(&rt, "Açık uygulama ekle", &st.d2d.font_body_semi, add_rc, pal.accent_text, DWRITE_TEXT_ALIGNMENT_CENTER);
                    st.zones.push(Zone {
                        rect: add_rc,
                        action: SettingsAction::OpenAppPicker,
                    });
                    zi += 1;
                    y += 48.0;

                    if st.config.app_rules.is_empty() {
                        draw_text(
                            &rt,
                            "Henüz kural yok. Yukarıdan bir uygulama ekleyerek başlayabilirsiniz.",
                            &st.d2d.font_caption,
                            D2D_RECT_F {
                                left: pad + 4.0,
                                top: y + 6.0,
                                right: w - pad,
                                bottom: y + 30.0,
                            },
                            pal.text_secondary,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                        );
                    } else {
                        for (idx, rule) in st.config.app_rules.iter().enumerate().take(8) {
                            let rc = D2D_RECT_F {
                                left: pad,
                                top: y,
                                right: w - pad,
                                bottom: y + 40.0,
                            };
                            draw_row_card(&rt, rc.left, rc.top, rc.right, rc.bottom, false, &pal);
                            draw_text(
                                &rt,
                                &rule.exe_name,
                                &st.d2d.font_body,
                                D2D_RECT_F {
                                    left: rc.left + 14.0,
                                    top: rc.top,
                                    right: rc.right - 220.0,
                                    bottom: rc.bottom,
                                },
                                if rule.enabled { pal.text_primary } else { pal.text_secondary },
                                DWRITE_TEXT_ALIGNMENT_LEADING,
                            );

                            let mode_rc = D2D_RECT_F {
                                left: rc.right - 210.0,
                                top: rc.top + 7.0,
                                right: rc.right - 102.0,
                                bottom: rc.bottom - 7.0,
                            };
                            let mbg = if st.hover_idx == Some(zi) {
                                pal.surface_hover
                            } else {
                                pal.accent_soft
                            };
                            if let Some(mb) = brush(&rt, mbg) {
                                rt.FillRoundedRectangle(&rrect(mode_rc.left, mode_rc.top, mode_rc.right, mode_rc.bottom, 5.0), &mb);
                            }
                            draw_text(&rt, rule.mode.label(), &st.d2d.font_caption, mode_rc, pal.accent, DWRITE_TEXT_ALIGNMENT_CENTER);
                            st.zones.push(Zone {
                                rect: mode_rc,
                                action: SettingsAction::CycleRuleMode(idx),
                            });
                            zi += 1;

                            let tog_rc = D2D_RECT_F {
                                left: rc.right - 94.0,
                                top: rc.top + 10.0,
                                right: rc.right - 54.0,
                                bottom: rc.top + 30.0,
                            };
                            draw_toggle(&rt, tog_rc.left, tog_rc.top, rule.enabled, pal.accent, pal.accent_text, pal.text_secondary, pal.text_secondary);
                            st.zones.push(Zone {
                                rect: tog_rc,
                                action: SettingsAction::ToggleRuleItem(idx),
                            });
                            zi += 1;

                            let del_rc = D2D_RECT_F {
                                left: rc.right - 46.0,
                                top: rc.top + 7.0,
                                right: rc.right - 10.0,
                                bottom: rc.bottom - 7.0,
                            };
                            draw_text(
                                &rt,
                                "Sil",
                                &st.d2d.font_caption,
                                del_rc,
                                if st.hover_idx == Some(zi) { pal.danger_text } else { pal.text_secondary },
                                DWRITE_TEXT_ALIGNMENT_CENTER,
                            );
                            st.zones.push(Zone {
                                rect: del_rc,
                                action: SettingsAction::DeleteRule(idx),
                            });
                            zi += 1;

                            y += 44.0;
                        }
                    }
                }
            }
        }

        if let Some(msg) = &st.status_msg {
            draw_text(
                &rt,
                msg,
                &st.d2d.font_caption,
                D2D_RECT_F {
                    left: pad + 4.0,
                    top: h - 34.0,
                    right: w - pad,
                    bottom: h - 10.0,
                },
                pal.accent,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            );
        }

        if rt.EndDraw(None, None).is_err() {
            st.d2d.drop_target();
        }
        st.content_h = (y + st.scroll_y + 28.0).max(h);
    }
}

fn is_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        x if x == VK_LWIN.0
            || x == VK_RWIN.0
            || x == VK_CONTROL.0
            || x == VK_LCONTROL.0
            || x == VK_RCONTROL.0
            || x == VK_SHIFT.0
            || x == VK_LSHIFT.0
            || x == VK_RSHIFT.0
            || x == VK_MENU.0
            || x == VK_LMENU.0
            || x == VK_RMENU.0
            || x == VK_BACK.0
    )
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = dpi_scale(hwnd);
            mmi.ptMinTrackSize.x = (520.0 * scale) as i32;
            mmi.ptMinTrackSize.y = (520.0 * scale) as i32;
            LRESULT(0)
        }
        WM_SIZE => {
            SETTINGS_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        let scale = dpi_scale(hwnd);
                        let mut rc = windows::Win32::Foundation::RECT::default();
                        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                        let h = (rc.bottom - rc.top).max(1) as f32 / scale;
                        let max_scroll = (st.content_h - h).max(0.0);
                        st.scroll_y = st.scroll_y.clamp(0.0, max_scroll);
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            SETTINGS_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        let scale = dpi_scale(hwnd);
                        let mut rc = windows::Win32::Foundation::RECT::default();
                        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                        let h = (rc.bottom - rc.top).max(1) as f32 / scale;
                        let max_scroll = (st.content_h - h).max(0.0);
                        st.scroll_y = (st.scroll_y - delta * 0.35).clamp(0.0, max_scroll);
                    }
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_PAINT => {
            SETTINGS_STATE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(st) = guard.as_mut() {
                        paint_settings(st);
                    }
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
                        st.capturing = None;
                        st.capturing_leader = false;
                        match z.action {
                            SettingsAction::SetLeaderPreset(preset) => {
                                st.config.leader_preset = preset;
                                st.config.save();
                                st.status_msg = Some(format!(
                                    "Ana önek güncellendi: {}",
                                    st.config.leader_label()
                                ));
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::CaptureCustomLeader => {
                                st.capturing_leader = true;
                                st.status_msg = Some(
                                    "Özel önek için değiştirici + tuş basın (Esc: iptal)."
                                        .to_string(),
                                );
                            }
                            SettingsAction::SwitchTab(t) => {
                                st.tab = t;
                                st.picking_app = false;
                                st.hover_idx = None;
                                st.status_msg = None;
                                st.scroll_y = 0.0;
                            }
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
                            SettingsAction::ToggleTaskbarVolume => {
                                st.config.taskbar_volume_enabled = !st.config.taskbar_volume_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::SetVolumeStep(pct) => {
                                st.config.volume_step_pct = pct;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleAudioOutputCycle => {
                                st.config.audio_output_cycle_enabled =
                                    !st.config.audio_output_cycle_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleStartMiddleSearch => {
                                st.config.start_middle_click_search_enabled =
                                    !st.config.start_middle_click_search_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleShiftMclickPrimary => {
                                st.config.shift_mclick_primary_enabled =
                                    !st.config.shift_mclick_primary_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::TogglePowerOffOnShutdown => {
                                st.config.power_off_on_shutdown =
                                    !st.config.power_off_on_shutdown;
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
                            SettingsAction::CaptureChord(action) => {
                                st.capturing = Some(action);
                                st.status_msg = Some(
                                    "Yeni tuşa basın (Esc ile iptal edebilirsiniz).".to_string(),
                                );
                            }
                            SettingsAction::ResetChords => {
                                st.config.chords = Default::default();
                                st.config.save();
                                st.status_msg = Some("Kısayollar varsayılana döndürüldü.".to_string());
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleRulesEnabled => {
                                st.config.app_rules_enabled = !st.config.app_rules_enabled;
                                st.config.save();
                                notify_main = Some(st.main_hwnd);
                            }
                            SettingsAction::ToggleRuleItem(idx) => {
                                if let Some(rule) = st.config.app_rules.get_mut(idx) {
                                    rule.enabled = !rule.enabled;
                                    st.config.save();
                                    notify_main = Some(st.main_hwnd);
                                }
                            }
                            SettingsAction::CycleRuleMode(idx) => {
                                if let Some(rule) = st.config.app_rules.get_mut(idx) {
                                    rule.mode = rule.mode.next();
                                    st.config.save();
                                    notify_main = Some(st.main_hwnd);
                                }
                            }
                            SettingsAction::DeleteRule(idx) => {
                                if idx < st.config.app_rules.len() {
                                    st.config.app_rules.remove(idx);
                                    st.config.save();
                                    notify_main = Some(st.main_hwnd);
                                }
                            }
                            SettingsAction::OpenAppPicker => {
                                st.running_apps = list_visible_app_exes();
                                st.picking_app = true;
                            }
                            SettingsAction::PickApp(exe) => {
                                if !st
                                    .config
                                    .app_rules
                                    .iter()
                                    .any(|r| r.exe_name.eq_ignore_ascii_case(&exe))
                                {
                                    st.config.app_rules.push(AppRule {
                                        exe_name: exe.clone(),
                                        mode: DisplayMode::Internal,
                                        enabled: true,
                                    });
                                    st.config.save();
                                    st.status_msg = Some(format!("{exe} kuralı eklendi."));
                                    notify_main = Some(st.main_hwnd);
                                } else {
                                    st.status_msg = Some(format!("{exe} zaten listede."));
                                }
                                st.picking_app = false;
                            }
                            SettingsAction::CloseAppPicker => {
                                st.picking_app = false;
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
            let vk = wparam.0 as u16;
            let mut notify_main = None;
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if st.capturing_leader {
                        if vk == VK_ESCAPE.0 {
                            st.capturing_leader = false;
                            st.status_msg = None;
                            let _ = InvalidateRect(hwnd, None, false);
                        } else if !is_modifier_vk(vk) {
                            let mut mods = 0u32;
                            if (GetKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
                                || (GetKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0
                            {
                                mods |= LEADER_MOD_WIN;
                            }
                            if (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= LEADER_MOD_CTRL;
                            }
                            if (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= LEADER_MOD_ALT;
                            }
                            if (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
                                mods |= LEADER_MOD_SHIFT;
                            }
                            if mods == 0 {
                                st.status_msg = Some(
                                    "Lütfen Ctrl, Alt, Shift veya Win ile birlikte bir tuşa basın."
                                        .to_string(),
                                );
                            } else {
                                st.config.leader_preset = LeaderPreset::Custom;
                                st.config.custom_leader_mod = mods;
                                st.config.custom_leader_vk = vk as u32;
                                st.config.save();
                                st.capturing_leader = false;
                                st.status_msg = Some(format!(
                                    "Özel önek kaydedildi: {}",
                                    st.config.leader_label()
                                ));
                                notify_main = Some(st.main_hwnd);
                            }
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if let Some(action) = st.capturing {
                        if vk == VK_ESCAPE.0 {
                            st.capturing = None;
                            st.status_msg = None;
                            let _ = InvalidateRect(hwnd, None, false);
                        } else if !is_modifier_vk(vk) {
                            st.config.chords.set(action, vk as u32);
                            st.config.save();
                            st.capturing = None;
                            st.status_msg = Some(format!(
                                "{}: {} + {}",
                                action.short_label(),
                                st.config.leader_short_label(),
                                format_vk_label(vk as u32)
                            ));
                            notify_main = Some(st.main_hwnd);
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    } else if vk == VK_ESCAPE.0 {
                        if st.picking_app {
                            st.picking_app = false;
                            let _ = InvalidateRect(hwnd, None, false);
                        } else {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }
                }
            });
            if let Some(mwnd) = notify_main {
                let _ = PostMessageW(mwnd, WM_SETTINGS_CHANGED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            SETTINGS_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.capturing = None;
                    st.capturing_leader = false;
                    st.picking_app = false;
                }
            });
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
