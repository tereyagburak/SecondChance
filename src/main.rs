#![windows_subsystem = "windows"]

mod config;
mod d2d;
mod display;
mod icon;
mod theme;
mod ui_flyout;
mod ui_osd;
mod ui_settings;

use config::{is_autostart_enabled, set_autostart_enabled, AppConfig, DisplayMode};
use display::{
    cycle_primary_display, enumerate_monitors, get_current_topology, set_primary_display,
    set_topology,
};
use icon::create_tray_icon;
use std::cell::RefCell;
use std::mem::size_of;
use std::sync::atomic::{AtomicIsize, Ordering};
use theme::is_system_dark;
use ui_flyout::{
    create_flyout_window, hide_flyout, set_flyout_theme, toggle_flyout, WM_FLYOUT_EXIT,
    WM_FLYOUT_OPEN_SETTINGS, WM_FLYOUT_SET_MODE, WM_FLYOUT_SET_PRIMARY,
};
use ui_osd::{
    create_osd_window, hide_osd, is_revert_active, set_osd_theme, show_osd_info, show_osd_preview,
    show_osd_revert, WM_OSD_KEEP, WM_OSD_REVERT,
};
use ui_settings::{
    create_settings_window, get_settings_config, open_settings_window, WM_SETTINGS_CHANGED,
};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallNextHookEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    SetWindowsHookExW, TrackPopupMenu, TranslateMessage, UnhookWindowsHookEx, HHOOK, HICON,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSLLHOOKSTRUCT, MSG, TPM_BOTTOMALIGN,
    TPM_RIGHTBUTTON, WH_MOUSE_LL, WM_APP, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER,
    WNDCLASSW,
};

const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_HOOK_WHEEL: u32 = WM_APP + 2;

const TIMER_SCROLL_APPLY: usize = 100;

const HK_ID_NEXT_MODE: i32 = 1;
const HK_ID_PREV_MODE: i32 = 2;
const HK_ID_PRIMARY: i32 = 3;
const HK_ID_REVERT_ESC: i32 = 4;

const MENU_OPEN_FLYOUT: usize = 1001;
const MENU_OPEN_SETTINGS: usize = 1002;
const MENU_AUTOSTART: usize = 1003;
const MENU_EXIT: usize = 1004;

static MAIN_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct AppState {
    hwnd: HWND,
    config: AppConfig,
    current_mode: DisplayMode,
    pending_mode: Option<DisplayMode>,
    previous_mode: Option<DisplayMode>,
    current_icon: HICON,
    tray_added: bool,
    hotkeys_registered: bool,
    esc_registered: bool,
}

thread_local! {
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn copy_tip(tip: &str) -> [u16; 128] {
    let mut buf = [0u16; 128];
    for (i, ch) in tip.encode_utf16().take(127).enumerate() {
        buf[i] = ch;
    }
    buf
}

fn build_notify_data(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: hicon,
        szTip: copy_tip(tip),
        ..Default::default()
    }
}

fn get_tray_rect(hwnd: HWND) -> Option<RECT> {
    let ident = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        guidItem: Default::default(),
    };
    unsafe { Shell_NotifyIconGetRect(&ident).ok() }
}

fn refresh_tray(st: &mut AppState) {
    let mode = get_current_topology();
    let monitors = enumerate_monitors();
    let primary_idx = monitors
        .iter()
        .find(|m| m.is_primary)
        .map(|m| m.index)
        .unwrap_or(1);
    st.current_mode = mode;

    let new_icon = create_tray_icon(mode, primary_idx, is_system_dark());
    let tip = if mode == DisplayMode::Extend && monitors.len() >= 2 {
        format!("SecondChance · {} (Ana: Monitör {})", mode.label(), primary_idx)
    } else {
        format!("SecondChance · {}", mode.label())
    };

    let nid = build_notify_data(st.hwnd, new_icon, &tip);
    unsafe {
        if st.tray_added {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        } else {
            st.tray_added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
        if !st.current_icon.0.is_null() {
            let _ = DestroyIcon(st.current_icon);
        }
    }
    st.current_icon = new_icon;
}

fn sync_hotkeys(st: &mut AppState) {
    unsafe {
        if st.hotkeys_registered {
            let _ = UnregisterHotKey(st.hwnd, HK_ID_NEXT_MODE);
            let _ = UnregisterHotKey(st.hwnd, HK_ID_PREV_MODE);
            let _ = UnregisterHotKey(st.hwnd, HK_ID_PRIMARY);
            st.hotkeys_registered = false;
        }
        if st.config.hotkeys_enabled {
            let ok1 = RegisterHotKey(
                st.hwnd,
                HK_ID_NEXT_MODE,
                HOT_KEY_MODIFIERS(st.config.hotkey_next_mod),
                st.config.hotkey_next_vk,
            )
            .is_ok();
            let ok2 = RegisterHotKey(
                st.hwnd,
                HK_ID_PREV_MODE,
                HOT_KEY_MODIFIERS(st.config.hotkey_prev_mod),
                st.config.hotkey_prev_vk,
            )
            .is_ok();
            let ok3 = RegisterHotKey(
                st.hwnd,
                HK_ID_PRIMARY,
                HOT_KEY_MODIFIERS(st.config.hotkey_primary_mod),
                st.config.hotkey_primary_vk,
            )
            .is_ok();
            st.hotkeys_registered = ok1 || ok2 || ok3;
        }
    }
}

fn set_esc_hotkey(st: &mut AppState, enable: bool) {
    unsafe {
        if enable && !st.esc_registered {
            st.esc_registered =
                RegisterHotKey(st.hwnd, HK_ID_REVERT_ESC, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32)
                    .is_ok();
        } else if !enable && st.esc_registered {
            let _ = UnregisterHotKey(st.hwnd, HK_ID_REVERT_ESC);
            st.esc_registered = false;
        }
    }
}

fn apply_mode(st: &mut AppState, target: DisplayMode, allow_revert_prompt: bool) {
    let prev = get_current_topology();
    if target == prev {
        refresh_tray(st);
        return;
    }

    match set_topology(target) {
        Ok(()) => {
            refresh_tray(st);
            if allow_revert_prompt && st.config.revert_enabled && target.is_single_screen() {
                st.previous_mode = Some(prev);
                set_esc_hotkey(st, true);
                show_osd_revert(target, st.config.revert_seconds);
            } else {
                st.previous_mode = None;
                set_esc_hotkey(st, false);
                show_osd_info(target.label(), target.subtitle());
            }
        }
        Err(e) => {
            show_osd_info("Ekran modu değişmedi", e);
        }
    }
}

fn handle_scroll_step(st: &mut AppState, delta_positive: bool) {
    if is_revert_active() {
        return;
    }
    let forward = if st.config.invert_scroll {
        !delta_positive
    } else {
        delta_positive
    };
    let base = st.pending_mode.unwrap_or_else(get_current_topology);
    let next = st.config.cycle_mode(base, forward);
    st.pending_mode = Some(next);

    if st.config.scroll_debounce_ms == 0 {
        st.pending_mode = None;
        apply_mode(st, next, true);
        return;
    }

    show_osd_preview(
        next,
        st.config.enabled_modes.clone(),
        st.config.scroll_debounce_ms,
    );
    unsafe {
        let _ = SetTimer(st.hwnd, TIMER_SCROLL_APPLY, st.config.scroll_debounce_ms, None);
    }
}

fn handle_cycle_primary(st: &mut AppState) {
    match cycle_primary_display() {
        Ok(mon) => {
            refresh_tray(st);
            show_osd_info(
                format!("Ana Ekran: Monitör {}", mon.index),
                mon.friendly_name,
            );
        }
        Err(msg) => {
            show_osd_info("Ana ekran değişmedi", msg);
        }
    }
}

fn show_context_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let autostart = is_autostart_enabled();
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_FLYOUT, w!("Ekran modları"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN_SETTINGS, w!("Ayarlar"));
        let _ = AppendMenuW(
            menu,
            MF_STRING | if autostart { MF_CHECKED } else { MF_UNCHECKED },
            MENU_AUTOSTART,
            w!("Windows ile başlat"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Çıkış"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(menu, TPM_BOTTOMALIGN | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
    }
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_MOUSEWHEEL {
        let raw = MAIN_HWND_RAW.load(Ordering::Relaxed);
        if raw != 0 {
            let hwnd = HWND(raw as *mut std::ffi::c_void);
            if let Some(rc) = get_tray_rect(hwnd) {
                let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                if info.pt.x >= rc.left
                    && info.pt.x <= rc.right
                    && info.pt.y >= rc.top
                    && info.pt.y <= rc.bottom
                {
                    let delta = ((info.mouseData >> 16) as i16) as isize;
                    if delta != 0 {
                        let _ = PostMessageW(hwnd, WM_HOOK_WHEEL, WPARAM(delta as usize), LPARAM(0));
                        // Swallow the wheel event so the taskbar or background app does not scroll
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    let hook = HHOOK(MOUSE_HOOK.load(Ordering::Relaxed) as *mut std::ffi::c_void);
    CallNextHookEx(hook, code, wparam, lparam)
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        APP_STATE.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                st.tray_added = false;
                refresh_tray(st);
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_TRAY_CALLBACK => {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP => {
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow().as_ref() {
                            let mut anchor = POINT::default();
                            if let Some(rc) = get_tray_rect(hwnd) {
                                anchor.x = (rc.left + rc.right) / 2;
                                anchor.y = rc.top;
                            } else {
                                let _ = GetCursorPos(&mut anchor);
                            }
                            toggle_flyout(anchor, get_current_topology(), enumerate_monitors());
                            let _ = st;
                        }
                    });
                }
                WM_MBUTTONUP => {
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            handle_cycle_primary(st);
                        }
                    });
                }
                WM_RBUTTONUP => {
                    hide_flyout();
                    show_context_menu(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOOK_WHEEL => {
            let delta = wparam.0 as isize;
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    handle_scroll_step(st, delta > 0);
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SCROLL_APPLY {
                let _ = KillTimer(hwnd, TIMER_SCROLL_APPLY);
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        if let Some(target) = st.pending_mode.take() {
                            apply_mode(st, target, true);
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_OSD_KEEP => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.previous_mode = None;
                    set_esc_hotkey(st, false);
                }
            });
            LRESULT(0)
        }
        WM_OSD_REVERT => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    set_esc_hotkey(st, false);
                    if let Some(prev) = st.previous_mode.take() {
                        let _ = set_topology(prev);
                        refresh_tray(st);
                        show_osd_info("Önceki moda dönüldü", prev.label());
                    }
                }
            });
            LRESULT(0)
        }
        WM_FLYOUT_SET_MODE => {
            if let Some(&mode) = DisplayMode::ALL.get(wparam.0) {
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        apply_mode(st, mode, true);
                    }
                });
            }
            LRESULT(0)
        }
        WM_FLYOUT_SET_PRIMARY => {
            let monitors = enumerate_monitors();
            if let Some(mon) = monitors.get(wparam.0) {
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        match set_primary_display(&mon.device_name) {
                            Ok(updated) => {
                                refresh_tray(st);
                                show_osd_info(
                                    format!("Ana Ekran: Monitör {}", updated.index),
                                    updated.friendly_name,
                                );
                            }
                            Err(e) => show_osd_info("Ana ekran değişmedi", e),
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_FLYOUT_OPEN_SETTINGS => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    open_settings_window(st.config.clone());
                }
            });
            LRESULT(0)
        }
        WM_FLYOUT_EXIT => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_SETTINGS_CHANGED => {
            if let Some(new_cfg) = get_settings_config() {
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.config = new_cfg.clone();
                        set_osd_theme(new_cfg.theme);
                        set_flyout_theme(new_cfg.theme);
                        sync_hotkeys(st);
                        refresh_tray(st);
                    }
                });
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    match wparam.0 as i32 {
                        HK_ID_NEXT_MODE => handle_scroll_step(st, true),
                        HK_ID_PREV_MODE => handle_scroll_step(st, false),
                        HK_ID_PRIMARY => handle_cycle_primary(st),
                        HK_ID_REVERT_ESC => {
                            hide_osd();
                            set_esc_hotkey(st, false);
                            if let Some(prev) = st.previous_mode.take() {
                                let _ = set_topology(prev);
                                refresh_tray(st);
                                show_osd_info("Önceki moda dönüldü", prev.label());
                            }
                        }
                        _ => {}
                    }
                }
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                MENU_OPEN_FLYOUT => {
                    let mut anchor = POINT::default();
                    if let Some(rc) = get_tray_rect(hwnd) {
                        anchor.x = (rc.left + rc.right) / 2;
                        anchor.y = rc.top;
                    } else {
                        let _ = GetCursorPos(&mut anchor);
                    }
                    toggle_flyout(anchor, get_current_topology(), enumerate_monitors());
                }
                MENU_OPEN_SETTINGS => {
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow().as_ref() {
                            open_settings_window(st.config.clone());
                        }
                    });
                }
                MENU_AUTOSTART => {
                    let target = !is_autostart_enabled();
                    match set_autostart_enabled(target) {
                        Ok(()) => show_osd_info(
                            "Otomatik başlatma",
                            if target {
                                "Windows başlangıcına eklendi"
                            } else {
                                "Windows başlangıcından kaldırıldı"
                            },
                        ),
                        Err(e) => show_osd_info("Hata", e),
                    }
                }
                MENU_EXIT => PostQuitMessage(0),
                _ => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    set_osd_theme(st.config.theme);
                    set_flyout_theme(st.config.theme);
                    refresh_tray(st);
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    set_esc_hotkey(st, false);
                    if st.hotkeys_registered {
                        let _ = UnregisterHotKey(st.hwnd, HK_ID_NEXT_MODE);
                        let _ = UnregisterHotKey(st.hwnd, HK_ID_PREV_MODE);
                        let _ = UnregisterHotKey(st.hwnd, HK_ID_PRIMARY);
                    }
                    if st.tray_added {
                        let nid = NOTIFYICONDATAW {
                            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                            hWnd: st.hwnd,
                            uID: TRAY_ICON_ID,
                            ..Default::default()
                        };
                        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                    }
                    if !st.current_icon.0.is_null() {
                        let _ = DestroyIcon(st.current_icon);
                    }
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Single-instance guard so two tray icons never appear side by side
        let _mutex = CreateMutexW(None, true, w!("Local\\SecondChance_SingleInstance_Mutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinst = GetModuleHandleW(None).unwrap();
        let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::Relaxed);

        let class_name = w!("SecondChanceMainWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("SecondChanceHost"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        .expect("Failed to create host window");

        MAIN_HWND_RAW.store(hwnd.0 as isize, Ordering::Relaxed);

        let config = AppConfig::load();
        let _osd = create_osd_window(hwnd, config.theme);
        let _flyout = create_flyout_window(hwnd, config.theme);
        let _settings = create_settings_window(hwnd, config.clone());

        APP_STATE.with(|cell| {
            let mut st = AppState {
                hwnd,
                config,
                current_mode: get_current_topology(),
                pending_mode: None,
                previous_mode: None,
                current_icon: HICON::default(),
                tray_added: false,
                hotkeys_registered: false,
                esc_registered: false,
            };
            refresh_tray(&mut st);
            sync_hotkeys(&mut st);
            *cell.borrow_mut() = Some(st);
        });

        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), hinst, 0)
            .expect("Failed to install mouse wheel hook");
        MOUSE_HOOK.store(hook.0 as isize, Ordering::Relaxed);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(hook);
        CoUninitialize();
    }
}
