use crate::config::DisplayMode;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_TOPOLOGY_CLONE, DISPLAYCONFIG_TOPOLOGY_EXTEND, DISPLAYCONFIG_TOPOLOGY_EXTERNAL,
    DISPLAYCONFIG_TOPOLOGY_ID, DISPLAYCONFIG_TOPOLOGY_INTERNAL, QDC_DATABASE_CURRENT,
    QDC_ONLY_ACTIVE_PATHS, SDC_APPLY, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND,
    SDC_TOPOLOGY_EXTERNAL, SDC_TOPOLOGY_INTERNAL,
};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, GetMonitorInfoW,
    MonitorFromWindow, CDS_NORESET, CDS_SET_PRIMARY, CDS_UPDATEREGISTRY, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
    DISPLAY_DEVICE_PRIMARY_DEVICE, DM_DISPLAYFREQUENCY, DM_POSITION, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_MODE, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, SWP_NOACTIVATE, SWP_NOZORDER, SW_MAXIMIZE, SW_RESTORE, SW_SHOWMAXIMIZED,
    WINDOWPLACEMENT, WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone)]
pub struct MonitorInfo {
    pub index: usize,
    pub device_name: String,
    pub friendly_name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub available_hz: Vec<u32>,
    pub is_primary: bool,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

pub fn get_current_topology() -> DisplayMode {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut path_count, &mut mode_count)
            != windows::Win32::Foundation::ERROR_SUCCESS
        {
            return DisplayMode::Extend;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let mut topo = DISPLAYCONFIG_TOPOLOGY_ID(0);
        let status = QueryDisplayConfig(
            QDC_DATABASE_CURRENT,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            Some(&mut topo),
        );
        if status != windows::Win32::Foundation::ERROR_SUCCESS {
            return DisplayMode::Extend;
        }

        if topo == DISPLAYCONFIG_TOPOLOGY_INTERNAL {
            DisplayMode::Internal
        } else if topo == DISPLAYCONFIG_TOPOLOGY_CLONE {
            DisplayMode::Clone
        } else if topo == DISPLAYCONFIG_TOPOLOGY_EXTEND {
            DisplayMode::Extend
        } else if topo == DISPLAYCONFIG_TOPOLOGY_EXTERNAL {
            DisplayMode::External
        } else {
            DisplayMode::Extend
        }
    }
}

fn describe_display_config_error(code: i32, mode: DisplayMode) -> String {
    match code {
        5 => "Erişim reddedildi. Güvenli masaüstü veya yönetici yetkisi gerekiyor olabilir.".to_string(),
        31 => match mode {
            DisplayMode::Internal | DisplayMode::External | DisplayMode::Clone => {
                "İkinci monitör algılanmadı veya ekran sürücüsü bu modu desteklemiyor.".to_string()
            }
            DisplayMode::Extend => {
                "Genişletme modu uygulanamadı; monitör bağlantısını kontrol edin.".to_string()
            }
        },
        50 => "Ekran sürücüsü veya donanım bu görüntü modunu desteklemiyor.".to_string(),
        87 => "Geçersiz ekran yapılandırması isteği gönderildi.".to_string(),
        1610 => "Mevcut ekran düzeni okunamadı; sürücü meşgul olabilir.".to_string(),
        other => format!("Ekran modu uygulanamadı ({other})."),
    }
}

fn describe_disp_change_error(code: i32) -> &'static str {
    match code {
        1 => "Değişikliğin uygulanması için bilgisayarı yeniden başlatın.",
        -1 => "Ekran sürücüsü bu düzen değişikliğini reddetti.",
        -2 => "Seçilen çözünürlük veya yenileme hızı bu monitörle uyumsuz.",
        -3 => "Ekran ayarları kayıt defterine yazılamadı.",
        -4 => "Geçersiz ekran ayarı bayrağı gönderildi.",
        -5 => "Geçersiz ekran ayarı parametresi gönderildi.",
        -6 => "Sistem şu an birden fazla monitör yapılandırmasını desteklemiyor.",
        _ => "Ekran düzeni güncellenemedi.",
    }
}

pub fn set_topology(mode: DisplayMode) -> Result<(), String> {
    let flag = match mode {
        DisplayMode::Internal => SDC_TOPOLOGY_INTERNAL,
        DisplayMode::Clone => SDC_TOPOLOGY_CLONE,
        DisplayMode::Extend => SDC_TOPOLOGY_EXTEND,
        DisplayMode::External => SDC_TOPOLOGY_EXTERNAL,
    };

    let status = unsafe { SetDisplayConfig(None, None, SDC_APPLY | flag) };
    if status == 0 {
        Ok(())
    } else {
        Err(describe_display_config_error(status, mode))
    }
}

fn friendly_names_by_gdi() -> HashMap<String, String> {
    let mut map = HashMap::new();
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != windows::Win32::Foundation::ERROR_SUCCESS
        {
            return map;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != windows::Win32::Foundation::ERROR_SUCCESS
        {
            return map;
        }

        for path in paths.iter().take(path_count as usize) {
            let mut source_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                viewGdiDeviceName: [0; 32],
            };
            if DisplayConfigGetDeviceInfo(&mut source_name.header) != 0 {
                continue;
            }
            let gdi_name = wide_to_string(&source_name.viewGdiDeviceName);

            let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            target_name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            };
            if DisplayConfigGetDeviceInfo(&mut target_name.header) != 0 {
                continue;
            }
            let friendly = wide_to_string(&target_name.monitorFriendlyDeviceName);
            if !gdi_name.is_empty() && !friendly.is_empty() {
                map.insert(gdi_name, friendly);
            }
        }
    }
    map
}

fn list_supported_hz(wide_name: &[u16], width: u32, height: u32) -> Vec<u32> {
    let mut rates = BTreeSet::new();
    let mut idx = 0u32;
    unsafe {
        loop {
            let mut dm = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if !EnumDisplaySettingsW(
                PCWSTR(wide_name.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(idx),
                &mut dm,
            )
            .as_bool()
            {
                break;
            }
            idx += 1;
            if dm.dmPelsWidth == width && dm.dmPelsHeight == height && dm.dmDisplayFrequency >= 24 {
                rates.insert(dm.dmDisplayFrequency);
            }
        }
    }
    rates.into_iter().collect()
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let names = friendly_names_by_gdi();
    let mut monitors = Vec::new();
    let mut dev_idx = 0u32;

    unsafe {
        loop {
            let mut dd = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            if !EnumDisplayDevicesW(PCWSTR::null(), dev_idx, &mut dd, 0).as_bool() {
                break;
            }
            dev_idx += 1;

            if (dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) == 0 {
                continue;
            }

            let device_name = wide_to_string(&dd.DeviceName);
            let mut dm = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            let wide_name: Vec<u16> = device_name
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            if !EnumDisplaySettingsW(
                PCWSTR(wide_name.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool()
            {
                continue;
            }

            let pos = dm.Anonymous1.Anonymous2.dmPosition;
            let available_hz = list_supported_hz(&wide_name, dm.dmPelsWidth, dm.dmPelsHeight);
            let friendly = names.get(&device_name).cloned().unwrap_or_else(|| {
                let s = wide_to_string(&dd.DeviceString);
                if s.is_empty() {
                    format!("Monitör {}", monitors.len() + 1)
                } else {
                    s
                }
            });

            monitors.push(MonitorInfo {
                index: monitors.len() + 1,
                device_name,
                friendly_name: friendly,
                x: pos.x,
                y: pos.y,
                width: dm.dmPelsWidth,
                height: dm.dmPelsHeight,
                refresh_hz: dm.dmDisplayFrequency,
                available_hz,
                is_primary: (dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0,
            });
        }
    }

    monitors.sort_by_key(|m| (m.x, m.y));
    for (i, m) in monitors.iter_mut().enumerate() {
        m.index = i + 1;
    }
    monitors
}

pub fn set_refresh_rate(device_name: &str, hz: u32) -> Result<u32, String> {
    let wide_name: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !EnumDisplaySettingsW(
            PCWSTR(wide_name.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
        .as_bool()
        {
            return Err("Mevcut ekran ayarları okunamadı.".to_string());
        }
        dm.dmDisplayFrequency = hz;
        dm.dmFields |= DM_DISPLAYFREQUENCY;
        let res = ChangeDisplaySettingsExW(
            PCWSTR(wide_name.as_ptr()),
            Some(&dm),
            None,
            CDS_UPDATEREGISTRY,
            None,
        );
        if res != DISP_CHANGE_SUCCESSFUL {
            return Err(describe_disp_change_error(res.0).to_string());
        }
        Ok(hz)
    }
}

pub fn set_primary_display(target_device: &str) -> Result<MonitorInfo, String> {
    let monitors = enumerate_monitors();
    if monitors.len() < 2 {
        return Err("Ana ekranı değiştirmek için en az 2 aktif monitör gerekli.".to_string());
    }
    let target = monitors
        .iter()
        .find(|m| m.device_name == target_device)
        .cloned()
        .ok_or_else(|| "Hedef monitör bulunamadı.".to_string())?;

    if target.is_primary {
        return Ok(target);
    }

    let offset_x = target.x;
    let offset_y = target.y;

    unsafe {
        let mut ordered = monitors.clone();
        ordered.sort_by_key(|m| if m.device_name == target_device { 0 } else { 1 });

        for m in &ordered {
            let wide_name: Vec<u16> = m
                .device_name
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut dm = DEVMODEW {
                dmSize: size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if !EnumDisplaySettingsW(
                PCWSTR(wide_name.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut dm,
            )
            .as_bool()
            {
                return Err(format!("{} ayarları okunamadı.", m.friendly_name));
            }
            dm.Anonymous1.Anonymous2.dmPosition.x -= offset_x;
            dm.Anonymous1.Anonymous2.dmPosition.y -= offset_y;
            dm.dmFields |= DM_POSITION;

            let mut flags = CDS_UPDATEREGISTRY | CDS_NORESET;
            if m.device_name == target_device {
                flags |= CDS_SET_PRIMARY;
            }
            let res = ChangeDisplaySettingsExW(
                PCWSTR(wide_name.as_ptr()),
                Some(&dm),
                None,
                flags,
                None,
            );
            if res != DISP_CHANGE_SUCCESSFUL {
                return Err(format!(
                    "{}: {}",
                    m.friendly_name,
                    describe_disp_change_error(res.0)
                ));
            }
        }

        let commit = ChangeDisplaySettingsExW(PCWSTR::null(), None, None, Default::default(), None);
        if commit != DISP_CHANGE_SUCCESSFUL {
            return Err(describe_disp_change_error(commit.0).to_string());
        }
    }

    let mut updated = target;
    updated.is_primary = true;
    updated.x = 0;
    updated.y = 0;
    Ok(updated)
}

pub fn cycle_primary_display() -> Result<MonitorInfo, String> {
    let mode = get_current_topology();
    if mode != DisplayMode::Extend {
        return Err("Ana ekranı değiştirmek için Genişlet modunda olun.".to_string());
    }
    let monitors = enumerate_monitors();
    if monitors.len() < 2 {
        return Err("Ana ekranı değiştirmek için en az 2 aktif monitör gerekli.".to_string());
    }
    let current_idx = monitors.iter().position(|m| m.is_primary).unwrap_or(0);
    let next = &monitors[(current_idx + 1) % monitors.len()];
    set_primary_display(&next.device_name)
}

pub fn move_window_to_next_monitor(hwnd: HWND) -> Result<String, String> {
    let monitors = enumerate_monitors();
    if monitors.len() < 2 {
        return Err("Pencere taşımak için en az 2 aktif monitör gerekli.".to_string());
    }

    unsafe {
        if hwnd.0.is_null() {
            return Err("Taşınacak aktif pencere bulunamadı.".to_string());
        }

        let cur_hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut cur_mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(cur_hmon, &mut cur_mi).as_bool() {
            return Err("Mevcut monitör bilgisi alınamadı.".to_string());
        }

        let cur_idx = monitors
            .iter()
            .position(|m| {
                m.x == cur_mi.rcMonitor.left && m.y == cur_mi.rcMonitor.top
            })
            .unwrap_or(0);
        let target = &monitors[(cur_idx + 1) % monitors.len()];

        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let _ = GetWindowPlacement(hwnd, &mut wp);
        let was_maximized = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32;

        if was_maximized {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        let mut wr = RECT::default();
        let _ = GetWindowRect(hwnd, &mut wr);
        let win_w = (wr.right - wr.left).max(200);
        let win_h = (wr.bottom - wr.top).max(120);

        let src_w = (cur_mi.rcMonitor.right - cur_mi.rcMonitor.left).max(1) as f32;
        let src_h = (cur_mi.rcMonitor.bottom - cur_mi.rcMonitor.top).max(1) as f32;
        let rel_x = ((wr.left - cur_mi.rcMonitor.left) as f32 / src_w).clamp(0.0, 0.85);
        let rel_y = ((wr.top - cur_mi.rcMonitor.top) as f32 / src_h).clamp(0.0, 0.85);

        let dst_w = target.width as i32;
        let dst_h = target.height as i32;
        let new_w = win_w.min(dst_w);
        let new_h = win_h.min(dst_h);
        let new_x = target.x + (rel_x * dst_w as f32) as i32;
        let new_y = target.y + (rel_y * dst_h as f32) as i32;

        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            new_x,
            new_y,
            new_w,
            new_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );

        if was_maximized {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }

        Ok(format!("Monitör {} · {}", target.index, target.friendly_name))
    }
}

pub fn move_foreground_window_to_next_monitor() -> Result<String, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    move_window_to_next_monitor(hwnd)
}

pub fn list_running_process_names() -> HashSet<String> {
    let mut set = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return set;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = wide_to_string(&entry.szExeFile).to_lowercase();
                if !name.is_empty() {
                    set.insert(name);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    set
}

pub fn list_visible_app_exes() -> Vec<String> {
    let mut pid_to_name = HashMap::new();
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let name = wide_to_string(&entry.szExeFile);
                    if !name.is_empty() {
                        pid_to_name.insert(entry.th32ProcessID, name);
                    }
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }

    struct EnumCtx<'a> {
        pid_to_name: &'a HashMap<u32, String>,
        names: BTreeSet<String>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
            return true.into();
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return true.into();
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let ctx = &mut *(lparam.0 as *mut EnumCtx<'_>);
        if let Some(name) = ctx.pid_to_name.get(&pid) {
            let lower = name.to_lowercase();
            if lower != "secondchance.exe"
                && lower != "explorer.exe"
                && lower != "applicationframehost.exe"
                && lower != "textinputhost.exe"
                && lower != "shellexperiencehost.exe"
            {
                ctx.names.insert(name.clone());
            }
        }
        true.into()
    }

    let mut ctx = EnumCtx {
        pid_to_name: &pid_to_name,
        names: BTreeSet::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.names.into_iter().collect()
}
