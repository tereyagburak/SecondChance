use std::collections::HashMap;
use std::mem::size_of;
use windows::core::Interface;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, POINT};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowLongW, GetWindowPlacement, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SetLayeredWindowAttributes,
    SetWindowLongW, SetWindowPos, ShowWindow, WindowFromPoint, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, LWA_ALPHA, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE,
    SW_RESTORE, SW_SHOWMAXIMIZED, WINDOWPLACEMENT, WM_CLOSE, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST,
};

#[derive(Debug, Clone)]
pub struct VolumeUpdate {
    pub label: String,
    pub percent: u32,
    pub is_muted: bool,
    pub is_master: bool,
}

#[derive(Debug, Clone)]
pub enum TaskbarScrollResult {
    Adjusted(VolumeUpdate),
    NoAudioSession(String),
    Error(String),
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

pub fn is_point_on_taskbar(pt: POINT) -> bool {
    unsafe {
        let mut hwnd = WindowFromPoint(pt);
        if hwnd.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 64];
        // Walk up a few parent levels because Win11 taskbar hosts nested XAML child windows
        for _ in 0..6 {
            let len = GetClassNameW(hwnd, &mut buf);
            if len > 0 {
                let cls = String::from_utf16_lossy(&buf[..len as usize]);
                if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                    return true;
                }
            }
            let Ok(parent) = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) else {
                break;
            };
            if parent.0.is_null() || parent == hwnd {
                break;
            }
            hwnd = parent;
        }
        false
    }
}

fn clean_button_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    let suffixes = [
        "çalışan pencere",
        "running window",
        "running windows",
        "sabitlenmiş",
        "pinned",
    ];
    if let Some((left, right)) = s.rsplit_once(" - ") {
        let r = right.to_lowercase();
        if suffixes.iter().any(|suf| r.contains(suf)) {
            s = left.trim().to_string();
        }
    }
    s
}

fn is_shell_control_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "" | "görev çubuğu"
            | "taskbar"
            | "başlat"
            | "start"
            | "ara"
            | "search"
            | "görev görünümü"
            | "task view"
            | "araç takımları"
            | "widgets"
            | "sohbet"
            | "chat"
            | "copilot"
            | "masaüstünü göster"
            | "show desktop"
            | "sistem tepsisi"
            | "gizli simgeleri göster"
            | "show hidden icons"
    )
}

pub fn is_point_on_start_button(pt: POINT) -> bool {
    unsafe {
        let Ok(uia): Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(elem) = uia.ElementFromPoint(pt) else {
            return false;
        };
        let name = elem
            .CurrentName()
            .map(|b| b.to_string())
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let auto_id = elem
            .CurrentAutomationId()
            .map(|b| b.to_string())
            .unwrap_or_default();
        auto_id == "StartButton" || name == "başlat" || name == "start"
    }
}

fn inspect_taskbar_target(pt: POINT) -> Option<(String, String)> {
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
        let elem = uia.ElementFromPoint(pt).ok()?;
        let name = elem
            .CurrentName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let class_name = elem
            .CurrentClassName()
            .map(|b| b.to_string())
            .unwrap_or_default();
        let auto_id = elem
            .CurrentAutomationId()
            .map(|b| b.to_string())
            .unwrap_or_default();

        let looks_like_app_btn = class_name.contains("TaskListButton")
            || auto_id.starts_with("Appid:")
            || class_name.contains("TaskListThumbnailWnd");

        if !looks_like_app_btn {
            return None;
        }

        let cleaned = clean_button_name(&name);
        if is_shell_control_name(&cleaned) && !auto_id.starts_with("Appid:") {
            return None;
        }
        Some((cleaned, auto_id))
    }
}

fn build_pid_exe_map() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let exe = wide_to_string(&entry.szExeFile);
                    if !exe.is_empty() {
                        map.insert(entry.th32ProcessID, exe);
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    map
}

fn find_pids_by_window_title(target: &str) -> Vec<u32> {
    struct Ctx {
        needle: String,
        pids: Vec<u32>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len <= 0 {
            return true.into();
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if title == ctx.needle || title.contains(&ctx.needle) || ctx.needle.contains(&title) {
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 && !ctx.pids.contains(&pid) {
                ctx.pids.push(pid);
            }
        }
        true.into()
    }

    let needle = target.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut ctx = Ctx {
        needle,
        pids: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.pids
}

fn stem_exe(exe: &str) -> String {
    let lower = exe.to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

fn pretty_app_label(button_name: &str, exe_stem: &str) -> String {
    if !button_name.is_empty() {
        if let Some((head, _)) = button_name.split_once(" - ") {
            let t = head.trim();
            if !t.is_empty() && t.chars().count() <= 28 {
                return t.to_string();
            }
        }
        if button_name.chars().count() <= 28 {
            return button_name.to_string();
        }
    }
    let mut chars = exe_stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Uygulama".to_string(),
    }
}

fn adjust_master_volume(delta_step: f32) -> Result<VolumeUpdate, String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|_| "Ses aygıtı yöneticisine ulaşılamadı.".to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|_| "Varsayılan hoparlör bulunamadı.".to_string())?;
        let endpoint: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|_| "Ana ses kontrolü açılamadı.".to_string())?;

        let cur = endpoint
            .GetMasterVolumeLevelScalar()
            .map_err(|_| "Ses seviyesi okunamadı.".to_string())?;
        let next = (cur + delta_step).clamp(0.0, 1.0);
        endpoint
            .SetMasterVolumeLevelScalar(next, std::ptr::null())
            .map_err(|_| "Ses seviyesi değiştirilemedi.".to_string())?;

        let muted = endpoint.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let final_muted = if delta_step > 0.0 && muted {
            let _ = endpoint.SetMute(false, std::ptr::null());
            false
        } else {
            muted
        };

        Ok(VolumeUpdate {
            label: "Ana Ses".to_string(),
            percent: (next * 100.0).round() as u32,
            is_muted: final_muted,
            is_master: true,
        })
    }
}

fn adjust_app_volume(
    button_name: &str,
    auto_id: &str,
    delta_step: f32,
) -> TaskbarScrollResult {
    let pid_map = build_pid_exe_map();
    let title_pids = find_pids_by_window_title(button_name);
    let mut target_stems: Vec<String> = title_pids
        .iter()
        .filter_map(|pid| pid_map.get(pid).map(|e| stem_exe(e)))
        .collect();

    let btn_lower = button_name.to_lowercase();
    let aid_lower = auto_id.to_lowercase();

    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return TaskbarScrollResult::Error("Ses aygıtı yöneticisine ulaşılamadı.".to_string());
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return TaskbarScrollResult::Error("Varsayılan hoparlör bulunamadı.".to_string());
        };
        let Ok(mgr): Result<IAudioSessionManager2, _> = device.Activate(CLSCTX_ALL, None) else {
            return TaskbarScrollResult::Error("Ses oturum yöneticisi açılamadı.".to_string());
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return TaskbarScrollResult::Error("Ses oturumları listelenemedi.".to_string());
        };
        let count = sessions.GetCount().unwrap_or(0);

        let mut matched: Vec<(ISimpleAudioVolume, String)> = Vec::new();
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2): Result<IAudioSessionControl2, _> = ctrl.cast() else {
                continue;
            };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if pid == 0 {
                continue;
            }
            let exe = pid_map.get(&pid).cloned().unwrap_or_default();
            let stem = stem_exe(&exe);
            let display = ctrl2
                .GetDisplayName()
                .map(|p| p.to_string().unwrap_or_default())
                .unwrap_or_default()
                .to_lowercase();

            let is_match = title_pids.contains(&pid)
                || target_stems.iter().any(|s| s == &stem && !s.is_empty())
                || (!stem.is_empty() && (btn_lower.contains(&stem) || aid_lower.contains(&stem)))
                || (!display.is_empty() && btn_lower.contains(&display));

            if is_match {
                if !stem.is_empty() && !target_stems.contains(&stem) {
                    target_stems.push(stem.clone());
                }
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    matched.push((vol, stem));
                }
            }
        }

        if matched.is_empty() {
            let label = if button_name.is_empty() {
                "Uygulama".to_string()
            } else {
                button_name.to_string()
            };
            return TaskbarScrollResult::NoAudioSession(label);
        }

        let cur = matched[0].0.GetMasterVolume().unwrap_or(1.0);
        let next = (cur + delta_step).clamp(0.0, 1.0);
        let mut final_muted = matched[0].0.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        if delta_step > 0.0 && final_muted {
            final_muted = false;
        }

        for (vol, _) in &matched {
            let _ = vol.SetMasterVolume(next, std::ptr::null());
            if delta_step > 0.0 {
                let _ = vol.SetMute(false, std::ptr::null());
            }
        }

        let label = pretty_app_label(button_name, &matched[0].1);
        TaskbarScrollResult::Adjusted(VolumeUpdate {
            label,
            percent: (next * 100.0).round() as u32,
            is_muted: final_muted,
            is_master: false,
        })
    }
}

pub fn handle_taskbar_wheel(pt: POINT, delta_positive: bool, step_pct: u32) -> TaskbarScrollResult {
    let step = (step_pct.clamp(1, 25) as f32) / 100.0;
    let signed_step = if delta_positive { step } else { -step };

    if let Some((btn_name, auto_id)) = inspect_taskbar_target(pt) {
        adjust_app_volume(&btn_name, &auto_id, signed_step)
    } else {
        match adjust_master_volume(signed_step) {
            Ok(update) => TaskbarScrollResult::Adjusted(update),
            Err(e) => TaskbarScrollResult::Error(e),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskbarAppWindow {
    pub hwnd: HWND,
    pub pid: u32,
    pub label: String,
    pub exe_path: Option<String>,
    pub is_topmost: bool,
    pub is_maximized: bool,
    pub is_muted: Option<bool>,
}

fn find_main_window_by_title_or_stem(button_name: &str, auto_id: &str) -> Option<(HWND, u32, String)> {
    let pid_map = build_pid_exe_map();
    let aid_lower = auto_id.to_lowercase();

    struct SearchCtx<'a> {
        needle: String,
        aid_lower: &'a str,
        pid_map: &'a HashMap<u32, String>,
        exact: Option<(HWND, u32, String)>,
        partial: Option<(HWND, u32, String)>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return true.into();
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len <= 0 {
            return true.into();
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]).trim().to_string();
        let title_lower = title.to_lowercase();
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let ctx = &mut *(lparam.0 as *mut SearchCtx<'_>);
        let stem = ctx
            .pid_map
            .get(&pid)
            .map(|e| stem_exe(e))
            .unwrap_or_default();

        if stem == "secondchance" {
            return true.into();
        }

        if !ctx.needle.is_empty() && title_lower == ctx.needle {
            ctx.exact = Some((hwnd, pid, title));
            return false.into();
        }
        if ctx.partial.is_none() {
            let title_match = !ctx.needle.is_empty()
                && (title_lower.contains(&ctx.needle) || ctx.needle.contains(&title_lower));
            let stem_match = !stem.is_empty()
                && (ctx.needle.contains(&stem) || ctx.aid_lower.contains(&stem));
            if title_match || stem_match {
                ctx.partial = Some((hwnd, pid, title));
            }
        }
        true.into()
    }

    let mut ctx = SearchCtx {
        needle: button_name.trim().to_lowercase(),
        aid_lower: &aid_lower,
        pid_map: &pid_map,
        exact: None,
        partial: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.exact.or(ctx.partial)
}

fn get_exe_path(pid: u32) -> Option<String> {
    unsafe {
        let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(hproc);
        if ok && size > 0 {
            Some(String::from_utf16_lossy(&buf[..size as usize]))
        } else {
            None
        }
    }
}

fn get_app_mute_state(target_pid: u32) -> Option<bool> {
    let pid_map = build_pid_exe_map();
    let target_stem = pid_map.get(&target_pid).map(|e| stem_exe(e)).unwrap_or_default();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        let mgr: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
        let sessions = mgr.GetSessionEnumerator().ok()?;
        let count = sessions.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else { continue };
            let Ok(ctrl2): Result<IAudioSessionControl2, _> = ctrl.cast() else { continue };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            let stem = pid_map.get(&pid).map(|e| stem_exe(e)).unwrap_or_default();
            if pid == target_pid || (!target_stem.is_empty() && stem == target_stem) {
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    return Some(vol.GetMute().map(|b| b.as_bool()).unwrap_or(false));
                }
            }
        }
        None
    }
}

pub fn toggle_app_mute(target_pid: u32) -> Result<bool, String> {
    let pid_map = build_pid_exe_map();
    let target_stem = pid_map.get(&target_pid).map(|e| stem_exe(e)).unwrap_or_default();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|_| "Ses yöneticisine ulaşılamadı.".to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|_| "Varsayılan hoparlör bulunamadı.".to_string())?;
        let mgr: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|_| "Ses oturum yöneticisi açılamadı.".to_string())?;
        let sessions = mgr
            .GetSessionEnumerator()
            .map_err(|_| "Ses oturumları okunamadı.".to_string())?;
        let count = sessions.GetCount().unwrap_or(0);

        let mut matched = Vec::new();
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else { continue };
            let Ok(ctrl2): Result<IAudioSessionControl2, _> = ctrl.cast() else { continue };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            let stem = pid_map.get(&pid).map(|e| stem_exe(e)).unwrap_or_default();
            if pid == target_pid || (!target_stem.is_empty() && stem == target_stem) {
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    matched.push(vol);
                }
            }
        }
        if matched.is_empty() {
            return Err("Bu uygulama için etkin ses oturumu yok.".to_string());
        }
        let next_muted = !matched[0].GetMute().map(|b| b.as_bool()).unwrap_or(false);
        for vol in &matched {
            let _ = vol.SetMute(next_muted, std::ptr::null());
        }
        Ok(next_muted)
    }
}

pub fn find_app_window_at_taskbar_point(pt: POINT) -> Option<TaskbarAppWindow> {
    let (btn_name, auto_id) = inspect_taskbar_target(pt)?;
    let (hwnd, pid, title) = find_main_window_by_title_or_stem(&btn_name, &auto_id)?;
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_topmost = (ex & WS_EX_TOPMOST.0) != 0;
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let _ = GetWindowPlacement(hwnd, &mut wp);
        let is_maximized = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32;
        let pid_map = build_pid_exe_map();
        let stem = pid_map.get(&pid).map(|e| stem_exe(e)).unwrap_or_default();
        let label = pretty_app_label(&title, &stem);
        let exe_path = get_exe_path(pid);
        let is_muted = get_app_mute_state(pid);

        Some(TaskbarAppWindow {
            hwnd,
            pid,
            label,
            exe_path,
            is_topmost,
            is_maximized,
            is_muted,
        })
    }
}

pub fn toggle_window_topmost(hwnd: HWND) -> bool {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let cur_top = (ex & WS_EX_TOPMOST.0) != 0;
        let next_top = !cur_top;
        let insert = if next_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(hwnd, insert, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        next_top
    }
}

pub fn set_window_opacity(hwnd: HWND, percent: u8) {
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if percent >= 100 {
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
        } else {
            if (ex & WS_EX_LAYERED.0) == 0 {
                let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
            }
            let alpha = ((percent as f32 / 100.0) * 255.0).round() as u8;
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), alpha, LWA_ALPHA);
        }
    }
}

pub fn minimize_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_MINIMIZE);
    }
}

pub fn toggle_maximize_window(hwnd: HWND, currently_maximized: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, if currently_maximized { SW_RESTORE } else { SW_MAXIMIZE });
    }
}

pub fn close_window(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, WM_CLOSE, windows::Win32::Foundation::WPARAM(0), LPARAM(0));
    }
}

pub fn open_exe_location(exe_path: &str) {
    let _ = std::process::Command::new("explorer.exe")
        .arg(format!("/select,\"{exe_path}\""))
        .spawn();
}

pub fn kill_process(pid: u32) -> Result<(), String> {
    unsafe {
        let hproc = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|_| "İşlem sonlandırmak için erişim izni yok.".to_string())?;
        let ok = TerminateProcess(hproc, 1).is_ok();
        let _ = CloseHandle(hproc);
        if ok {
            Ok(())
        } else {
            Err("İşlem sonlandırılamadı.".to_string())
        }
    }
}
