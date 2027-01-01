use crate::display::MonitorInfo;
use std::mem::size_of;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, HANDLE, LUID, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTONEAREST};

// Undocumented DisplayConfig packet type for updating the Windows HDR "SDR content brightness" slider.
const DISPLAYCONFIG_DEVICE_INFO_SET_SDR_WHITE_LEVEL: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(-18);

// Windows maps SDR white level 1000..=6000 (80..=480 nits) to slider 0%..=100%.
const SDR_WHITE_MIN: u32 = 1000;
const SDR_WHITE_MAX: u32 = 6000;

#[repr(C)]
struct DisplayConfigSetSdrWhiteLevel {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    sdr_white_level: u32,
    final_value: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    h_physical_monitor: HANDLE,
    sz_physical_monitor_description: [u16; 128],
}

#[link(name = "dxva2")]
extern "system" {
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(
        h_monitor: HMONITOR,
        pdw_number_of_physical_monitors: *mut u32,
    ) -> BOOL;
    fn GetPhysicalMonitorsFromHMONITOR(
        h_monitor: HMONITOR,
        dw_physical_monitor_array_size: u32,
        p_physical_monitor_array: *mut PhysicalMonitor,
    ) -> BOOL;
    fn DestroyPhysicalMonitors(
        dw_physical_monitor_array_size: u32,
        p_physical_monitor_array: *const PhysicalMonitor,
    ) -> BOOL;
    fn GetMonitorBrightness(
        h_monitor: HANDLE,
        pdw_minimum_brightness: *mut u32,
        pdw_current_brightness: *mut u32,
        pdw_maximum_brightness: *mut u32,
    ) -> BOOL;
    fn SetMonitorBrightness(h_monitor: HANDLE, dw_new_brightness: u32) -> BOOL;
    fn SetVCPFeature(h_monitor: HANDLE, b_vcp_code: u8, dw_new_value: u32) -> BOOL;
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorBrightness {
    pub percent: u32,
    pub is_hdr: bool,
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn find_target_for_gdi(device_name: &str) -> Option<(LUID, u32)> {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
        {
            return None;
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
        ) != ERROR_SUCCESS
        {
            return None;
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
            if wide_to_string(&source_name.viewGdiDeviceName) == device_name {
                return Some((path.targetInfo.adapterId, path.targetInfo.id));
            }
        }
        None
    }
}

fn is_hdr_active(adapter_id: LUID, target_id: u32) -> bool {
    unsafe {
        let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            ..Default::default()
        };
        if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
            return false;
        }
        // Bit 1 of DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO is advancedColorEnabled.
        (info.Anonymous.Anonymous._bitfield & 0b10) != 0
    }
}

fn get_hdr_brightness(adapter_id: LUID, target_id: u32) -> Option<u32> {
    unsafe {
        let mut info = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                adapterId: adapter_id,
                id: target_id,
            },
            SDRWhiteLevel: 0,
        };
        if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
            return None;
        }
        let clamped = info.SDRWhiteLevel.clamp(SDR_WHITE_MIN, SDR_WHITE_MAX);
        let pct = (((clamped - SDR_WHITE_MIN) as f32 / (SDR_WHITE_MAX - SDR_WHITE_MIN) as f32)
            * 100.0)
            .round() as u32;
        Some(pct.min(100))
    }
}

fn set_hdr_brightness(adapter_id: LUID, target_id: u32, percent: u32) -> Result<u32, String> {
    let pct = percent.min(100);
    let raw_white = SDR_WHITE_MIN + pct * ((SDR_WHITE_MAX - SDR_WHITE_MIN) / 100);
    let pkt = DisplayConfigSetSdrWhiteLevel {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_SET_SDR_WHITE_LEVEL,
            size: size_of::<DisplayConfigSetSdrWhiteLevel>() as u32,
            adapterId: adapter_id,
            id: target_id,
        },
        sdr_white_level: raw_white,
        final_value: 1,
    };
    let status = unsafe { DisplayConfigSetDeviceInfo(&pkt.header) };
    if status == 0 {
        Ok(pct)
    } else {
        Err(format!("HDR parlaklık ayarlanamadı ({status})."))
    }
}

fn hmonitor_for_info(mon: &MonitorInfo) -> HMONITOR {
    let pt = POINT {
        x: mon.x + (mon.width as i32) / 2,
        y: mon.y + (mon.height as i32) / 2,
    };
    unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }
}

pub fn get_brightness(mon: &MonitorInfo) -> Option<MonitorBrightness> {
    if let Some((adapter_id, target_id)) = find_target_for_gdi(&mon.device_name) {
        if is_hdr_active(adapter_id, target_id) {
            if let Some(pct) = get_hdr_brightness(adapter_id, target_id) {
                return Some(MonitorBrightness {
                    percent: pct,
                    is_hdr: true,
                });
            }
        }
    }

    let hmon = hmonitor_for_info(mon);
    unsafe {
        let mut count = 0u32;
        if !GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).as_bool() || count == 0 {
            return None;
        }
        let mut list = vec![
            PhysicalMonitor {
                h_physical_monitor: HANDLE::default(),
                sz_physical_monitor_description: [0; 128],
            };
            count as usize
        ];
        if !GetPhysicalMonitorsFromHMONITOR(hmon, count, list.as_mut_ptr()).as_bool() {
            return None;
        }

        let mut min = 0u32;
        let mut cur = 0u32;
        let mut max = 0u32;
        let ok = GetMonitorBrightness(list[0].h_physical_monitor, &mut min, &mut cur, &mut max)
            .as_bool();
        let _ = DestroyPhysicalMonitors(count, list.as_ptr());

        if !ok || max <= min {
            return None;
        }
        let pct = (((cur.clamp(min, max) - min) as f32 / (max - min) as f32) * 100.0).round() as u32;
        Some(MonitorBrightness {
            percent: pct.min(100),
            is_hdr: false,
        })
    }
}

pub fn set_brightness(mon: &MonitorInfo, percent: u32) -> Result<u32, String> {
    let pct = percent.min(100);
    if let Some((adapter_id, target_id)) = find_target_for_gdi(&mon.device_name) {
        if is_hdr_active(adapter_id, target_id) {
            return set_hdr_brightness(adapter_id, target_id, pct);
        }
    }

    let hmon = hmonitor_for_info(mon);
    unsafe {
        let mut count = 0u32;
        if !GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).as_bool() || count == 0 {
            return Err("Bu monitörde DDC/CI bulunamadı.".to_string());
        }
        let mut list = vec![
            PhysicalMonitor {
                h_physical_monitor: HANDLE::default(),
                sz_physical_monitor_description: [0; 128],
            };
            count as usize
        ];
        if !GetPhysicalMonitorsFromHMONITOR(hmon, count, list.as_mut_ptr()).as_bool() {
            return Err("Fiziksel monitör açılamadı.".to_string());
        }

        let mut min = 0u32;
        let mut cur = 0u32;
        let mut max = 100u32;
        let got_range =
            GetMonitorBrightness(list[0].h_physical_monitor, &mut min, &mut cur, &mut max)
                .as_bool();
        let target_raw = if got_range && max > min {
            min + (((max - min) as f32) * (pct as f32 / 100.0)).round() as u32
        } else {
            pct
        };
        let ok = SetMonitorBrightness(list[0].h_physical_monitor, target_raw).as_bool();
        let _ = DestroyPhysicalMonitors(count, list.as_ptr());

        if ok {
            Ok(pct)
        } else {
            Err("Monitör parlaklığı ayarlanamadı (DDC/CI kapalı olabilir).".to_string())
        }
    }
}

// Sends MCCS VCP 0xD6 (Power Mode): 0x05 = hard off, fallback 0x04 = DPM off.
pub fn power_off_all_monitors(monitors: &[MonitorInfo]) {
    for mon in monitors {
        let hmon = hmonitor_for_info(mon);
        unsafe {
            let mut count = 0u32;
            if !GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).as_bool() || count == 0 {
                continue;
            }
            let mut list = vec![
                PhysicalMonitor {
                    h_physical_monitor: HANDLE::default(),
                    sz_physical_monitor_description: [0; 128],
                };
                count as usize
            ];
            if !GetPhysicalMonitorsFromHMONITOR(hmon, count, list.as_mut_ptr()).as_bool() {
                continue;
            }
            for pm in &list {
                if !SetVCPFeature(pm.h_physical_monitor, 0xD6, 0x05).as_bool() {
                    let _ = SetVCPFeature(pm.h_physical_monitor, 0xD6, 0x04);
                }
            }
            let _ = DestroyPhysicalMonitors(count, list.as_ptr());
        }
    }
}
