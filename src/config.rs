use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use windows::core::w;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    Internal,
    Clone,
    Extend,
    External,
}

impl DisplayMode {
    pub const ALL: [DisplayMode; 4] = [
        DisplayMode::Internal,
        DisplayMode::Clone,
        DisplayMode::Extend,
        DisplayMode::External,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DisplayMode::Internal => "Yalnız 1. ekran",
            DisplayMode::Clone => "Yinele",
            DisplayMode::Extend => "Genişlet",
            DisplayMode::External => "Yalnız 2. ekran",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            DisplayMode::Internal => "Görüntü yalnızca ana monitörde",
            DisplayMode::Clone => "Aynı görüntü tüm monitörlerde",
            DisplayMode::Extend => "Masaüstü monitörler arasında genişler",
            DisplayMode::External => "Görüntü yalnızca ikinci monitörde",
        }
    }

    pub fn is_single_screen(self) -> bool {
        matches!(self, DisplayMode::Internal | DisplayMode::External)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub enabled_modes: Vec<DisplayMode>,
    pub scroll_debounce_ms: u32,
    pub invert_scroll: bool,
    pub revert_enabled: bool,
    pub revert_seconds: u32,
    pub theme: ThemeMode,
    pub hotkeys_enabled: bool,
    pub hotkey_next_vk: u32,
    pub hotkey_next_mod: u32,
    pub hotkey_prev_vk: u32,
    pub hotkey_prev_mod: u32,
    pub hotkey_primary_vk: u32,
    pub hotkey_primary_mod: u32,
}

// Modifier flags matching Win32 MOD_ALT (1), MOD_CONTROL (2), MOD_SHIFT (4)
pub const HK_MOD_ALT: u32 = 0x0001;
pub const HK_MOD_CTRL: u32 = 0x0002;
pub const HK_MOD_SHIFT: u32 = 0x0004;

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled_modes: DisplayMode::ALL.to_vec(),
            scroll_debounce_ms: 350,
            invert_scroll: false,
            revert_enabled: true,
            revert_seconds: 10,
            theme: ThemeMode::System,
            hotkeys_enabled: false,
            hotkey_next_vk: 0x27,    // VK_RIGHT
            hotkey_next_mod: HK_MOD_CTRL | HK_MOD_ALT,
            hotkey_prev_vk: 0x25,    // VK_LEFT
            hotkey_prev_mod: HK_MOD_CTRL | HK_MOD_ALT,
            hotkey_primary_vk: 0x4D, // 'M'
            hotkey_primary_mod: HK_MOD_CTRL | HK_MOD_ALT,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("SecondChance").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let mut cfg = match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str::<AppConfig>(&raw).unwrap_or_default(),
            Err(_) => AppConfig::default(),
        };
        cfg.sanitize();
        cfg
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn sanitize(&mut self) {
        let mut unique = Vec::new();
        for mode in DisplayMode::ALL {
            if self.enabled_modes.contains(&mode) && !unique.contains(&mode) {
                unique.push(mode);
            }
        }
        if unique.is_empty() {
            unique = DisplayMode::ALL.to_vec();
        }
        self.enabled_modes = unique;

        if !matches!(self.scroll_debounce_ms, 0 | 200 | 350 | 500) {
            self.scroll_debounce_ms = 350;
        }
        self.revert_seconds = self.revert_seconds.clamp(5, 30);
    }

    pub fn is_mode_enabled(&self, mode: DisplayMode) -> bool {
        self.enabled_modes.contains(&mode)
    }

    pub fn toggle_mode(&mut self, mode: DisplayMode) -> bool {
        if let Some(pos) = self.enabled_modes.iter().position(|m| *m == mode) {
            if self.enabled_modes.len() <= 1 {
                return false;
            }
            self.enabled_modes.remove(pos);
            true
        } else {
            self.enabled_modes.push(mode);
            self.sanitize();
            true
        }
    }

    pub fn cycle_mode(&self, current: DisplayMode, forward: bool) -> DisplayMode {
        let list = &self.enabled_modes;
        if list.is_empty() {
            return current;
        }
        match list.iter().position(|m| *m == current) {
            Some(idx) => {
                if forward {
                    list[(idx + 1) % list.len()]
                } else {
                    list[(idx + list.len() - 1) % list.len()]
                }
            }
            None => {
                if forward {
                    list[0]
                } else {
                    list[list.len() - 1]
                }
            }
        }
    }
}

pub fn format_hotkey(mods: u32, vk: u32) -> String {
    let mut parts = Vec::new();
    if mods & HK_MOD_CTRL != 0 {
        parts.push("Ctrl");
    }
    if mods & HK_MOD_ALT != 0 {
        parts.push("Alt");
    }
    if mods & HK_MOD_SHIFT != 0 {
        parts.push("Shift");
    }
    let key = match vk {
        0x25 => "Sol".to_string(),
        0x26 => "Yukarı".to_string(),
        0x27 => "Sağ".to_string(),
        0x28 => "Aşağı".to_string(),
        0x20 => "Space".to_string(),
        b if (0x30..=0x39).contains(&b) || (0x41..=0x5A).contains(&b) => {
            (b as u8 as char).to_string()
        }
        b if (0x70..=0x7B).contains(&b) => format!("F{}", b - 0x6F),
        other => format!("0x{other:X}"),
    };
    parts.push(&key);
    parts.join(" + ")
}

const RUN_KEY_PATH: windows::core::PCWSTR =
    w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: windows::core::PCWSTR = w!("SecondChance");

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut len: u32 = 0;
        let exists =
            RegQueryValueExW(hkey, RUN_VALUE_NAME, None, None, None, Some(&mut len)).is_ok()
                && len > 0;
        let _ = RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY_PATH, 0, KEY_SET_VALUE, &mut hkey)
            .ok()
            .map_err(|e| format!("Kayıt defteri açılamadı: {e}"))?;

        let result = if enable {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Uygulama yolu alınamadı: {e}"))?;
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| format!("Başlangıç kaydı yazılamadı: {e}"))
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            Ok(())
        };

        let _ = RegCloseKey(hkey);
        result
    }
}
