use crate::config::DisplayMode;
use std::collections::HashMap;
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
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW,
    CDS_NORESET, CDS_SET_PRIMARY, CDS_UPDATEREGISTRY, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
    DISPLAY_DEVICEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE,
    ENUM_CURRENT_SETTINGS,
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
            let friendly = names
                .get(&device_name)
                .cloned()
                .unwrap_or_else(|| {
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
                is_primary: (dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0,
            });
        }
    }

    // Order left-to-right then top-to-bottom so numbering stays predictable
    monitors.sort_by_key(|m| (m.x, m.y));
    for (i, m) in monitors.iter_mut().enumerate() {
        m.index = i + 1;
    }
    monitors
}

pub fn set_primary_display(target_device: &str) -> Result<MonitorInfo, String> {
    let monitors = enumerate_monitors();
    if monitors.len() < 2 {
        return Err("Ana ekranı değiştirmek için en az 2 aktif monitör gerekli".to_string());
    }
    let target = monitors
        .iter()
        .find(|m| m.device_name == target_device)
        .cloned()
        .ok_or_else(|| "Hedef monitör bulunamadı".to_string())?;

    if target.is_primary {
        return Ok(target);
    }

    let offset_x = target.x;
    let offset_y = target.y;

    unsafe {
        // Move the target monitor to (0, 0) with CDS_SET_PRIMARY first, then shift siblings.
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
                return Err(format!("{} ayarları okunamadı", m.friendly_name));
            }
            dm.Anonymous1.Anonymous2.dmPosition.x -= offset_x;
            dm.Anonymous1.Anonymous2.dmPosition.y -= offset_y;
            dm.dmFields |= windows::Win32::Graphics::Gdi::DM_POSITION;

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
        return Err("Ana ekranı değiştirmek için Genişlet modunda olun".to_string());
    }
    let monitors = enumerate_monitors();
    if monitors.len() < 2 {
        return Err("Ana ekranı değiştirmek için en az 2 aktif monitör gerekli".to_string());
    }
    let current_idx = monitors.iter().position(|m| m.is_primary).unwrap_or(0);
    let next = &monitors[(current_idx + 1) % monitors.len()];
    set_primary_display(&next.device_name)
}
