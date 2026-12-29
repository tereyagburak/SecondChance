use crate::display::MonitorInfo;
use windows::Win32::Foundation::{BOOL, HANDLE, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTONEAREST};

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
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorBrightness {
    pub percent: u32,
}

fn hmonitor_for_info(mon: &MonitorInfo) -> HMONITOR {
    let pt = POINT {
        x: mon.x + (mon.width as i32) / 2,
        y: mon.y + (mon.height as i32) / 2,
    };
    unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }
}

pub fn get_brightness(mon: &MonitorInfo) -> Option<MonitorBrightness> {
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
        })
    }
}

pub fn set_brightness(mon: &MonitorInfo, percent: u32) -> Result<u32, String> {
    let pct = percent.min(100);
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
            Err("Monitör parlaklığı ayarlanamadı (DDC/CI kapalı veya HDR açık olabilir).".to_string())
        }
    }
}
