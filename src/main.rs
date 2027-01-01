#![windows_subsystem = "windows"]

mod audio_output;
mod brightness;
mod config;
mod d2d;
mod display;
mod icon;
mod theme;
mod ui_flyout;
mod ui_osd;
mod ui_settings;
mod volume;

use config::{
    is_autostart_enabled, set_autostart_enabled, AppConfig, ChordAction, DisplayMode,
    LeaderPreset, LEADER_MOD_ALT, LEADER_MOD_CTRL, LEADER_MOD_SHIFT, LEADER_MOD_WIN,
};
use display::{
    cycle_primary_display, enumerate_monitors, get_current_topology,
    list_running_process_names, move_foreground_window_to_next_monitor, set_primary_display,
    set_refresh_rate, set_topology,
};
use icon::create_tray_icon;
use std::cell::RefCell;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use theme::is_system_dark;
use ui_flyout::{
    create_flyout_window, hide_flyout, set_flyout_theme, toggle_flyout, WM_FLYOUT_CYCLE_HZ,
    WM_FLYOUT_EXIT, WM_FLYOUT_OPEN_SETTINGS, WM_FLYOUT_SET_MODE, WM_FLYOUT_SET_PRIMARY,
};
use ui_osd::{
    create_osd_window, hide_osd, is_revert_active, set_osd_theme, show_osd_audio_output,
    show_osd_info, show_osd_preview, show_osd_revert, show_osd_revert_custom, show_osd_shortcuts,
    show_osd_volume, toggle_osd_shortcuts, SHORTCUTS_VISIBLE, WM_OSD_KEEP, WM_OSD_REVERT,
};
use ui_settings::{
    create_settings_window, get_settings_config, open_settings_window, WM_SETTINGS_CHANGED,
};
use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT,
    INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_BACK,
    VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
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
    KBDLLHOOKSTRUCT, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSLLHOOKSTRUCT, MSG,
    TPM_BOTTOMALIGN, TPM_RIGHTBUTTON, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONUP,
    WM_MBUTTONUP, WM_MOUSEWHEEL, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, ENDSESSION_CLOSEAPP, ENDSESSION_LOGOFF,
};

const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_HOOK_WHEEL: u32 = WM_APP + 2;
const WM_CHORD_ARMED: u32 = WM_APP + 3;
const WM_CHORD_KEY: u32 = WM_APP + 4;
const WM_CHORD_CANCEL: u32 = WM_APP + 5;
const WM_HOOK_TASKBAR_WHEEL: u32 = WM_APP + 6;
const WM_HOOK_START_MCLICK: u32 = WM_APP + 7;
const WM_HOOK_AUDIO_CYCLE: u32 = WM_APP + 8;

const TIMER_SCROLL_APPLY: usize = 100;
const TIMER_CHORD_TIMEOUT: usize = 101;
const TIMER_APP_RULES: usize = 102;

const HK_ID_REVERT_ESC: i32 = 4;

const MENU_OPEN_FLYOUT: usize = 1001;
const MENU_OPEN_SETTINGS: usize = 1002;
const MENU_AUTOSTART: usize = 1003;
const MENU_EXIT: usize = 1004;

const CHORD_TIMEOUT_MS: u64 = 4000;

static MAIN_HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
static KEY_HOOK: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

static HOTKEYS_ENABLED: AtomicBool = AtomicBool::new(true);
static TASKBAR_VOLUME_ENABLED: AtomicBool = AtomicBool::new(true);
static AUDIO_OUTPUT_CYCLE_ENABLED: AtomicBool = AtomicBool::new(true);
static START_MCLICK_SEARCH_ENABLED: AtomicBool = AtomicBool::new(true);
static SHIFT_MCLICK_PRIMARY_ENABLED: AtomicBool = AtomicBool::new(true);
static CHORD_ACTIVE: AtomicBool = AtomicBool::new(false);
static CHORD_ARMED_AT_MS: AtomicU64 = AtomicU64::new(0);
// 0 = Win+Backspace, 1 = AltGr+RShift, 2 = Ctrl+Space, 3 = Custom
static LEADER_PRESET_ID: AtomicU32 = AtomicU32::new(0);
static CUSTOM_LEADER_MOD: AtomicU32 = AtomicU32::new(0);
static CUSTOM_LEADER_VK: AtomicU32 = AtomicU32::new(0);
static BRIGHTNESS_UP_VK: AtomicU32 = AtomicU32::new(0x26);
static BRIGHTNESS_DOWN_VK: AtomicU32 = AtomicU32::new(0x28);
static REPEAT_ACTIVE_VK: AtomicU32 = AtomicU32::new(0);

fn sync_leader_atomics(cfg: &AppConfig) {
    HOTKEYS_ENABLED.store(cfg.hotkeys_enabled, Ordering::Relaxed);
    TASKBAR_VOLUME_ENABLED.store(cfg.taskbar_volume_enabled, Ordering::Relaxed);
    AUDIO_OUTPUT_CYCLE_ENABLED.store(cfg.audio_output_cycle_enabled, Ordering::Relaxed);
    START_MCLICK_SEARCH_ENABLED.store(cfg.start_middle_click_search_enabled, Ordering::Relaxed);
    SHIFT_MCLICK_PRIMARY_ENABLED.store(cfg.shift_mclick_primary_enabled, Ordering::Relaxed);
    BRIGHTNESS_UP_VK.store(cfg.chords.brightness_up, Ordering::Relaxed);
    BRIGHTNESS_DOWN_VK.store(cfg.chords.brightness_down, Ordering::Relaxed);
    let pid = match cfg.leader_preset {
        LeaderPreset::WinBackspace => 0,
        LeaderPreset::AltGrRightShift => 1,
        LeaderPreset::CtrlSpace => 2,
        LeaderPreset::Custom => 3,
    };
    LEADER_PRESET_ID.store(pid, Ordering::Relaxed);
    CUSTOM_LEADER_MOD.store(cfg.custom_leader_mod, Ordering::Relaxed);
    CUSTOM_LEADER_VK.store(cfg.custom_leader_vk, Ordering::Relaxed);
}

struct AppState {
    hwnd: HWND,
    config: AppConfig,
    current_mode: DisplayMode,
    pending_mode: Option<DisplayMode>,
    previous_mode: Option<DisplayMode>,
    previous_hz: Option<(String, u32, String)>,
    shift_mclick_prev: Option<DisplayMode>,
    auto_rule_prev: Option<DisplayMode>,
    auto_rule_active: bool,
    brightness_cache: Vec<(String, u32, bool, Instant)>,
    last_ddc_write: Instant,
    current_icon: HICON,
    tray_added: bool,
    esc_registered: bool,
}

thread_local! {
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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
                st.previous_hz = None;
                set_esc_hotkey(st, true);
                show_osd_revert(target, st.config.revert_seconds);
            } else {
                st.previous_mode = None;
                st.previous_hz = None;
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

fn handle_shift_middle_click(st: &mut AppState) {
    let cur = get_current_topology();
    if cur == DisplayMode::Internal {
        if let Some(prev) = st.shift_mclick_prev.take() {
            apply_mode(st, prev, false);
        } else {
            apply_mode(st, DisplayMode::Extend, false);
        }
    } else {
        st.shift_mclick_prev = Some(cur);
        apply_mode(st, DisplayMode::Internal, false);
    }
}

fn handle_chord_action(st: &mut AppState, action: ChordAction, is_repeat: bool) {
    let leader_label = st.config.leader_label();
    match action {
        ChordAction::ShowShortcuts => toggle_osd_shortcuts(st.config.chords.clone(), leader_label),
        ChordAction::MoveWindow => match move_foreground_window_to_next_monitor() {
            Ok(dest) => show_osd_info("Pencere taşındı", dest),
            Err(e) => show_osd_info("Pencere taşınamadı", e),
        },
        ChordAction::NextMode => {
            let next = st.config.cycle_mode(get_current_topology(), true);
            apply_mode(st, next, true);
        }
        ChordAction::PrevMode => {
            let prev = st.config.cycle_mode(get_current_topology(), false);
            apply_mode(st, prev, true);
        }
        ChordAction::CyclePrimary => handle_cycle_primary(st),
        ChordAction::ModeInternal => apply_mode(st, DisplayMode::Internal, true),
        ChordAction::ModeClone => apply_mode(st, DisplayMode::Clone, true),
        ChordAction::ModeExtend => apply_mode(st, DisplayMode::Extend, true),
        ChordAction::ModeExternal => apply_mode(st, DisplayMode::External, true),
        ChordAction::BrightnessUp | ChordAction::BrightnessDown => {
            let step: i32 = if is_repeat { 5 } else { 10 };
            let delta: i32 = if matches!(action, ChordAction::BrightnessUp) {
                step
            } else {
                -step
            };
            let monitors = enumerate_monitors();
            let mut updated = None;
            let now = Instant::now();
            for mon in &monitors {
                // Reuse cached level during key-hold repeats to avoid slow DDC/CI reads.
                let cached = st
                    .brightness_cache
                    .iter()
                    .find(|(dev, _, _, ts)| {
                        *dev == mon.device_name && now.duration_since(*ts).as_millis() < 1500
                    })
                    .map(|(_, pct, is_hdr, _)| (*pct, *is_hdr));

                let current = if is_repeat && cached.is_some() {
                    cached
                } else {
                    brightness::get_brightness(mon).map(|b| (b.percent, b.is_hdr))
                };

                if let Some((cur_pct, is_hdr)) = current {
                    let next = (cur_pct as i32 + delta).clamp(0, 100) as u32;
                    let can_write =
                        is_hdr || !is_repeat || now.duration_since(st.last_ddc_write).as_millis() >= 45;
                    if can_write {
                        if let Ok(applied) = brightness::set_brightness(mon, next) {
                            if !is_hdr {
                                st.last_ddc_write = now;
                            }
                            if let Some(entry) = st
                                .brightness_cache
                                .iter_mut()
                                .find(|(dev, _, _, _)| *dev == mon.device_name)
                            {
                                entry.1 = applied;
                                entry.2 = is_hdr;
                                entry.3 = now;
                            } else {
                                st.brightness_cache
                                    .push((mon.device_name.clone(), applied, is_hdr, now));
                            }
                            updated = Some((mon.friendly_name.clone(), applied, is_hdr));
                        }
                    } else {
                        updated = Some((mon.friendly_name.clone(), cur_pct, is_hdr));
                    }
                }
            }
            match updated {
                Some((name, pct, is_hdr)) => {
                    let title = if is_hdr {
                        format!("HDR Parlaklık: {pct}%")
                    } else {
                        format!("Parlaklık: {pct}%")
                    };
                    show_osd_info(title, name);
                }
                None => {
                    show_osd_info(
                        "Parlaklık ayarlanamadı",
                        "DDC/CI destekleyen veya HDR aktif monitör bulunamadı.",
                    );
                }
            }
        }
        ChordAction::CycleAudioOutput => match audio_output::cycle_audio_output(true) {
            Ok(res) => show_osd_audio_output(res.name, res.index, res.total),
            Err(e) => show_osd_info("Ses çıkışı değiştirilemedi", e),
        },
    }
}

fn evaluate_app_rules(st: &mut AppState) {
    if !st.config.app_rules_enabled || st.config.app_rules.is_empty() {
        return;
    }
    let running = list_running_process_names();
    let matched = st
        .config
        .app_rules
        .iter()
        .find(|r| r.enabled && running.contains(&r.exe_name.to_lowercase()))
        .cloned();

    match matched {
        Some(rule) => {
            if !st.auto_rule_active {
                let cur = get_current_topology();
                if cur != rule.mode {
                    st.auto_rule_prev = Some(cur);
                    st.auto_rule_active = true;
                    if set_topology(rule.mode).is_ok() {
                        refresh_tray(st);
                        show_osd_info(
                            format!("Otomatik: {}", rule.mode.label()),
                            rule.exe_name,
                        );
                    }
                } else {
                    st.auto_rule_active = true;
                }
            }
        }
        None => {
            if st.auto_rule_active {
                st.auto_rule_active = false;
                if let Some(prev) = st.auto_rule_prev.take() {
                    if get_current_topology() != prev && set_topology(prev).is_ok() {
                        refresh_tray(st);
                        show_osd_info("Otomatik kural bitti", format!("{} moduna dönüldü", prev.label()));
                    }
                }
            }
        }
    }
}

fn sync_rules_timer(st: &AppState) {
    unsafe {
        let has_enabled =
            st.config.app_rules_enabled && st.config.app_rules.iter().any(|r| r.enabled);
        if has_enabled {
            let _ = SetTimer(st.hwnd, TIMER_APP_RULES, 2000, None);
        } else {
            let _ = KillTimer(st.hwnd, TIMER_APP_RULES);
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

// Neutral unassigned VK so releasing Win after a swallowed chord does not open the Start menu
unsafe fn mask_win_key_release() {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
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
            || x == 0xE8
    )
}

unsafe fn is_leader_trigger(vk: u16) -> (bool, bool) {
    let preset = LEADER_PRESET_ID.load(Ordering::Relaxed);
    let down = |k: VIRTUAL_KEY| (GetAsyncKeyState(k.0 as i32) as u16 & 0x8000) != 0;
    match preset {
        0 => {
            // Win + Backspace
            let hit = vk == VK_BACK.0 && (down(VK_LWIN) || down(VK_RWIN));
            (hit, hit)
        }
        1 => {
            // AltGr (VK_RMENU) + Right Shift (VK_RSHIFT)
            let hit = vk == VK_RSHIFT.0 && down(VK_RMENU);
            (hit, false)
        }
        2 => {
            // Ctrl + Space
            let hit = vk == VK_SPACE.0 && down(VK_CONTROL) && !down(VK_MENU) && !down(VK_LWIN) && !down(VK_RWIN);
            (hit, false)
        }
        3 => {
            let target_vk = CUSTOM_LEADER_VK.load(Ordering::Relaxed) as u16;
            let req = CUSTOM_LEADER_MOD.load(Ordering::Relaxed);
            if target_vk == 0 || vk != target_vk {
                return (false, false);
            }
            let win_ok = ((req & LEADER_MOD_WIN) != 0) == (down(VK_LWIN) || down(VK_RWIN));
            let ctrl_ok = ((req & LEADER_MOD_CTRL) != 0) == down(VK_CONTROL);
            let alt_ok = ((req & LEADER_MOD_ALT) != 0) == down(VK_MENU);
            let shift_ok = ((req & LEADER_MOD_SHIFT) != 0) == down(VK_SHIFT);
            let hit = win_ok && ctrl_ok && alt_ok && shift_ok;
            (hit, hit && (req & LEADER_MOD_WIN) != 0)
        }
        _ => (false, false),
    }
}

unsafe extern "system" fn key_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wparam.0 as u32;
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let vk = kb.vkCode as u16;
        let raw_hwnd = MAIN_HWND_RAW.load(Ordering::Relaxed);

        if msg == WM_KEYUP || msg == WM_SYSKEYUP {
            let active_rep = REPEAT_ACTIVE_VK.load(Ordering::Relaxed) as u16;
            if active_rep != 0 && vk == active_rep {
                REPEAT_ACTIVE_VK.store(0, Ordering::Relaxed);
                return LRESULT(1);
            }
        } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            // Continue repeating brightness while the bound key stays held down.
            let active_rep = REPEAT_ACTIVE_VK.load(Ordering::Relaxed) as u16;
            if active_rep != 0 && vk == active_rep {
                if raw_hwnd != 0 {
                    let hwnd = HWND(raw_hwnd as *mut std::ffi::c_void);
                    let _ = PostMessageW(hwnd, WM_CHORD_KEY, WPARAM(vk as usize), LPARAM(1));
                }
                return LRESULT(1);
            }

            // Esc closes the Shortcuts OSD immediately regardless of window focus
            if vk == VK_ESCAPE.0 && SHORTCUTS_VISIBLE.load(Ordering::Relaxed) {
                CHORD_ACTIVE.store(false, Ordering::Relaxed);
                REPEAT_ACTIVE_VK.store(0, Ordering::Relaxed);
                if raw_hwnd != 0 {
                    let hwnd = HWND(raw_hwnd as *mut std::ffi::c_void);
                    let _ = PostMessageW(hwnd, WM_CHORD_CANCEL, WPARAM(0), LPARAM(0));
                }
                return LRESULT(1);
            }

            if HOTKEYS_ENABLED.load(Ordering::Relaxed) {
                let (is_leader, needs_win_mask) = is_leader_trigger(vk);

                if CHORD_ACTIVE.load(Ordering::Relaxed) {
                    // Ignore key repeats while holding the leader key so the OSD never flickers
                    if is_leader {
                        CHORD_ARMED_AT_MS.store(now_ms(), Ordering::Relaxed);
                        return LRESULT(1);
                    }
                    let elapsed = now_ms().saturating_sub(CHORD_ARMED_AT_MS.load(Ordering::Relaxed));
                    if elapsed > CHORD_TIMEOUT_MS {
                        CHORD_ACTIVE.store(false, Ordering::Relaxed);
                    } else if !is_modifier_vk(vk) {
                        CHORD_ACTIVE.store(false, Ordering::Relaxed);
                        let is_brightness_vk = vk as u32 == BRIGHTNESS_UP_VK.load(Ordering::Relaxed)
                            || vk as u32 == BRIGHTNESS_DOWN_VK.load(Ordering::Relaxed);
                        if is_brightness_vk && vk != 0 {
                            REPEAT_ACTIVE_VK.store(vk as u32, Ordering::Relaxed);
                        }
                        // Swallow the key even if Win is still held so Win+. never opens Emoji Picker
                        if needs_win_mask
                            || (GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
                            || (GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0
                        {
                            mask_win_key_release();
                        }
                        if raw_hwnd != 0 {
                            let hwnd = HWND(raw_hwnd as *mut std::ffi::c_void);
                            let _ = PostMessageW(hwnd, WM_CHORD_KEY, WPARAM(vk as usize), LPARAM(0));
                        }
                        return LRESULT(1);
                    }
                } else if is_leader {
                    CHORD_ACTIVE.store(true, Ordering::Relaxed);
                    CHORD_ARMED_AT_MS.store(now_ms(), Ordering::Relaxed);
                    if needs_win_mask {
                        mask_win_key_release();
                    }
                    if raw_hwnd != 0 {
                        let hwnd = HWND(raw_hwnd as *mut std::ffi::c_void);
                        let _ = PostMessageW(hwnd, WM_CHORD_ARMED, WPARAM(0), LPARAM(0));
                    }
                    return LRESULT(1);
                }
            }
        }
    }
    let hook = HHOOK(KEY_HOOK.load(Ordering::Relaxed) as *mut std::ffi::c_void);
    CallNextHookEx(hook, code, wparam, lparam)
}

unsafe fn open_windows_search() {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LWIN,
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0x53), // 'S'
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0x53), // 'S'
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LWIN,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
}

unsafe extern "system" fn mouse_ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let raw = MAIN_HWND_RAW.load(Ordering::Relaxed);
        if raw != 0 {
            let hwnd = HWND(raw as *mut std::ffi::c_void);
            let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let msg = wparam.0 as u32;

            if msg == WM_MOUSEWHEEL {
                let delta = ((info.mouseData >> 16) as i16) as isize;
                if delta != 0 {
                    let ctrl_down = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                    let on_tray = get_tray_rect(hwnd)
                        .map(|rc| {
                            info.pt.x >= rc.left
                                && info.pt.x <= rc.right
                                && info.pt.y >= rc.top
                                && info.pt.y <= rc.bottom
                        })
                        .unwrap_or(false);
                    let on_taskbar = on_tray || volume::is_point_on_taskbar(info.pt);

                    if ctrl_down && on_taskbar && AUDIO_OUTPUT_CYCLE_ENABLED.load(Ordering::Relaxed) {
                        let _ = PostMessageW(hwnd, WM_HOOK_AUDIO_CYCLE, WPARAM(delta as usize), LPARAM(0));
                        return LRESULT(1);
                    }
                    if on_tray {
                        let _ = PostMessageW(hwnd, WM_HOOK_WHEEL, WPARAM(delta as usize), LPARAM(0));
                        return LRESULT(1);
                    }
                    if TASKBAR_VOLUME_ENABLED.load(Ordering::Relaxed) && on_taskbar {
                        let packed = ((info.pt.x as i16 as u16) as usize)
                            | (((info.pt.y as i16 as u16) as usize) << 16);
                        let _ = PostMessageW(
                            hwnd,
                            WM_HOOK_TASKBAR_WHEEL,
                            WPARAM(delta as usize),
                            LPARAM(packed as isize),
                        );
                        return LRESULT(1);
                    }
                }
            } else if msg == WM_MBUTTONUP
                && START_MCLICK_SEARCH_ENABLED.load(Ordering::Relaxed)
                && volume::is_point_on_taskbar(info.pt)
            {
                let packed = ((info.pt.x as i16 as u16) as usize)
                    | (((info.pt.y as i16 as u16) as usize) << 16);
                let _ = PostMessageW(
                    hwnd,
                    WM_HOOK_START_MCLICK,
                    WPARAM(0),
                    LPARAM(packed as isize),
                );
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
                    let mut anchor = POINT::default();
                    if let Some(rc) = get_tray_rect(hwnd) {
                        anchor.x = (rc.left + rc.right) / 2;
                        anchor.y = rc.top;
                    } else {
                        let _ = GetCursorPos(&mut anchor);
                    }
                    toggle_flyout(anchor, get_current_topology(), enumerate_monitors());
                }
                WM_MBUTTONUP => {
                    let shift_down = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if shift_down && SHIFT_MCLICK_PRIMARY_ENABLED.load(Ordering::Relaxed) {
                                handle_shift_middle_click(st);
                            } else {
                                handle_cycle_primary(st);
                            }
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
        WM_HOOK_TASKBAR_WHEEL => {
            let delta = wparam.0 as isize;
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let step_pct = APP_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| s.config.volume_step_pct)
                    .unwrap_or(5)
            });
            let anchor = POINT { x, y };
            match volume::handle_taskbar_wheel(anchor, delta > 0, step_pct) {
                volume::TaskbarScrollResult::Adjusted(upd) => {
                    show_osd_volume(upd.label, upd.percent, upd.is_muted, upd.is_master, anchor);
                }
                volume::TaskbarScrollResult::NoAudioSession(app) => {
                    show_osd_info(app, "Bu uygulama için etkin ses oturumu yok.");
                }
                volume::TaskbarScrollResult::Error(e) => {
                    show_osd_info("Ses ayarlanamadı", e);
                }
            }
            LRESULT(0)
        }
        WM_HOOK_AUDIO_CYCLE => {
            let delta = wparam.0 as isize;
            match audio_output::cycle_audio_output(delta > 0) {
                Ok(res) => show_osd_audio_output(res.name, res.index, res.total),
                Err(e) => show_osd_info("Ses çıkışı değiştirilemedi", e),
            }
            LRESULT(0)
        }
        WM_HOOK_START_MCLICK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if volume::is_point_on_start_button(POINT { x, y }) {
                open_windows_search();
            }
            LRESULT(0)
        }
        WM_CHORD_ARMED => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow().as_ref() {
                    show_osd_shortcuts(
                        st.config.chords.clone(),
                        st.config.leader_label(),
                        CHORD_TIMEOUT_MS as u32,
                    );
                }
            });
            let _ = SetTimer(hwnd, TIMER_CHORD_TIMEOUT, CHORD_TIMEOUT_MS as u32, None);
            LRESULT(0)
        }
        WM_CHORD_CANCEL => {
            let _ = KillTimer(hwnd, TIMER_CHORD_TIMEOUT);
            hide_osd();
            LRESULT(0)
        }
        WM_CHORD_KEY => {
            let _ = KillTimer(hwnd, TIMER_CHORD_TIMEOUT);
            let vk = wparam.0 as u32;
            let is_repeat = lparam.0 != 0;
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    if let Some(action) = st.config.chords.find_action(vk) {
                        handle_chord_action(st, action, is_repeat);
                    } else {
                        hide_osd();
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_SCROLL_APPLY => {
                    let _ = KillTimer(hwnd, TIMER_SCROLL_APPLY);
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            if let Some(target) = st.pending_mode.take() {
                                apply_mode(st, target, true);
                            }
                        }
                    });
                }
                TIMER_CHORD_TIMEOUT => {
                    let _ = KillTimer(hwnd, TIMER_CHORD_TIMEOUT);
                    CHORD_ACTIVE.store(false, Ordering::Relaxed);
                }
                TIMER_APP_RULES => {
                    APP_STATE.with(|cell| {
                        if let Some(st) = cell.borrow_mut().as_mut() {
                            evaluate_app_rules(st);
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_OSD_KEEP => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    st.previous_mode = None;
                    st.previous_hz = None;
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
                    } else if let Some((dev, old_hz, name)) = st.previous_hz.take() {
                        let _ = set_refresh_rate(&dev, old_hz);
                        show_osd_info(
                            format!("Önceki yenileme hızına dönüldü: {old_hz} Hz"),
                            name,
                        );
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
        WM_FLYOUT_CYCLE_HZ => {
            let monitors = enumerate_monitors();
            if let Some(mon) = monitors.get(wparam.0) {
                if mon.available_hz.len() > 1 {
                    let old_hz = mon.refresh_hz;
                    let cur_pos = mon
                        .available_hz
                        .iter()
                        .position(|&hz| hz == old_hz)
                        .unwrap_or(0);
                    let next_hz = mon.available_hz[(cur_pos + 1) % mon.available_hz.len()];
                    match set_refresh_rate(&mon.device_name, next_hz) {
                        Ok(hz) => {
                            APP_STATE.with(|cell| {
                                if let Some(st) = cell.borrow_mut().as_mut() {
                                    st.previous_mode = None;
                                    st.previous_hz = Some((
                                        mon.device_name.clone(),
                                        old_hz,
                                        format!("Monitör {} · {}", mon.index, mon.friendly_name),
                                    ));
                                    set_esc_hotkey(st, true);
                                    show_osd_revert_custom(
                                        format!("{hz} Hz etkinleştirildi"),
                                        None,
                                        st.config.revert_seconds,
                                    );
                                }
                            });
                        }
                        Err(e) => show_osd_info("Hz değiştirilemedi", e),
                    }
                }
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
                sync_leader_atomics(&new_cfg);
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        st.config = new_cfg.clone();
                        set_osd_theme(new_cfg.theme);
                        set_flyout_theme(new_cfg.theme);
                        sync_rules_timer(st);
                        refresh_tray(st);
                    }
                });
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HK_ID_REVERT_ESC {
                APP_STATE.with(|cell| {
                    if let Some(st) = cell.borrow_mut().as_mut() {
                        hide_osd();
                        set_esc_hotkey(st, false);
                        if let Some(prev) = st.previous_mode.take() {
                            let _ = set_topology(prev);
                            refresh_tray(st);
                            show_osd_info("Önceki moda dönüldü", prev.label());
                        } else if let Some((dev, old_hz, name)) = st.previous_hz.take() {
                            let _ = set_refresh_rate(&dev, old_hz);
                            show_osd_info(
                                format!("Önceki yenileme hızına dönüldü: {old_hz} Hz"),
                                name,
                            );
                        }
                    }
                });
            }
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
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            let ending = wparam.0 != 0;
            let flags = lparam.0 as u32;
            let is_shutdown =
                ending && (flags & (ENDSESSION_LOGOFF | ENDSESSION_CLOSEAPP)) == 0;
            if is_shutdown {
                let enabled = APP_STATE.with(|cell| {
                    cell.borrow()
                        .as_ref()
                        .map(|s| s.config.power_off_on_shutdown)
                        .unwrap_or(false)
                });
                if enabled {
                    brightness::power_off_all_monitors(&enumerate_monitors());
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            APP_STATE.with(|cell| {
                if let Some(st) = cell.borrow_mut().as_mut() {
                    set_esc_hotkey(st, false);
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
        sync_leader_atomics(&config);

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
                previous_hz: None,
                shift_mclick_prev: None,
                auto_rule_prev: None,
                auto_rule_active: false,
                brightness_cache: Vec::new(),
                last_ddc_write: Instant::now(),
                current_icon: HICON::default(),
                tray_added: false,
                esc_registered: false,
            };
            refresh_tray(&mut st);
            sync_rules_timer(&st);
            *cell.borrow_mut() = Some(st);
        });

        let mhook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_ll_proc), hinst, 0)
            .expect("Failed to install mouse wheel hook");
        MOUSE_HOOK.store(mhook.0 as isize, Ordering::Relaxed);

        let khook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_ll_proc), hinst, 0)
            .expect("Failed to install keyboard chord hook");
        KEY_HOOK.store(khook.0 as isize, Ordering::Relaxed);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(khook);
        let _ = UnhookWindowsHookEx(mhook);
        CoUninitialize();
    }
}
