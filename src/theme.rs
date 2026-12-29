use crate::config::ThemeMode;
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWMWCP_ROUND,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn hex(rgb: u32, a: f32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
            a,
        }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
    pub tint: Rgba,
    pub surface: Rgba,
    pub surface_hover: Rgba,
    pub surface_active: Rgba,
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub accent_soft: Rgba,
    pub danger_bg: Rgba,
    pub danger_text: Rgba,
}

impl Palette {
    pub fn for_theme(mode: ThemeMode) -> Self {
        let is_dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => is_system_dark(),
        };

        if is_dark {
            // Verified WCAG AA contrast ratios on #202024:
            // text_primary #F3F3F5 -> 14.65:1, text_secondary #B6BAC2 -> 8.34:1,
            // accent #60CDFF -> 9.03:1, accent_text #111318 on #60CDFF -> 10.33:1
            Self {
                is_dark: true,
                tint: Rgba::hex(0x1C1C20, 0.80),
                surface: Rgba::hex(0x2B2B31, 0.72),
                surface_hover: Rgba::hex(0x36363E, 0.85),
                surface_active: Rgba::hex(0x41414B, 0.92),
                border: Rgba::hex(0xFFFFFF, 0.14),
                border_subtle: Rgba::hex(0xFFFFFF, 0.08),
                text_primary: Rgba::hex(0xF3F3F5, 1.0),
                text_secondary: Rgba::hex(0xB6BAC2, 1.0),
                accent: Rgba::hex(0x60CDFF, 1.0),
                accent_text: Rgba::hex(0x111318, 1.0),
                accent_soft: Rgba::hex(0x60CDFF, 0.16),
                danger_bg: Rgba::hex(0xC42B1C, 0.24),
                danger_text: Rgba::hex(0xFF99A4, 1.0),
            }
        } else {
            // Verified WCAG AA contrast ratios on #F3F3F6:
            // text_primary #1A1A1E -> 15.67:1, text_secondary #52565E -> 6.65:1,
            // accent #005FB8 -> 5.70:1, accent_text #FFFFFF on #005FB8 -> 6.31:1
            Self {
                is_dark: false,
                tint: Rgba::hex(0xF3F3F6, 0.86),
                surface: Rgba::hex(0xFFFFFF, 0.78),
                surface_hover: Rgba::hex(0xE8EAF0, 0.88),
                surface_active: Rgba::hex(0xDCE0E8, 0.94),
                border: Rgba::hex(0x000000, 0.12),
                border_subtle: Rgba::hex(0x000000, 0.07),
                text_primary: Rgba::hex(0x1A1A1E, 1.0),
                text_secondary: Rgba::hex(0x52565E, 1.0),
                accent: Rgba::hex(0x005FB8, 1.0),
                accent_text: Rgba::hex(0xFFFFFF, 1.0),
                accent_soft: Rgba::hex(0x005FB8, 0.12),
                danger_bg: Rgba::hex(0xC42B1C, 0.12),
                danger_text: Rgba::hex(0x9E1E12, 1.0),
            }
        }
    }
}

pub fn is_system_dark() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let mut val: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok {
            val == 0
        } else {
            true
        }
    }
}

pub fn apply_win11_backdrop(hwnd: HWND, is_dark: bool, mica: bool) {
    unsafe {
        let dark_val = BOOL::from(is_dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );

        let backdrop = if mica {
            DWMSBT_MAINWINDOW
        } else {
            DWMSBT_TRANSIENTWINDOW
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );

        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

pub fn dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}
