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

    pub fn next(self) -> DisplayMode {
        match self {
            DisplayMode::Internal => DisplayMode::Clone,
            DisplayMode::Clone => DisplayMode::Extend,
            DisplayMode::Extend => DisplayMode::External,
            DisplayMode::External => DisplayMode::Internal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChordAction {
    ShowShortcuts,
    MoveWindow,
    NextMode,
    PrevMode,
    CyclePrimary,
    ModeInternal,
    ModeClone,
    ModeExtend,
    ModeExternal,
    BrightnessUp,
    BrightnessDown,
    CycleAudioOutput,
}

impl ChordAction {
    pub const ALL: [ChordAction; 12] = [
        ChordAction::ShowShortcuts,
        ChordAction::MoveWindow,
        ChordAction::NextMode,
        ChordAction::PrevMode,
        ChordAction::CyclePrimary,
        ChordAction::CycleAudioOutput,
        ChordAction::ModeInternal,
        ChordAction::ModeClone,
        ChordAction::ModeExtend,
        ChordAction::ModeExternal,
        ChordAction::BrightnessUp,
        ChordAction::BrightnessDown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ChordAction::ShowShortcuts => "Kısayolları göster",
            ChordAction::MoveWindow => "Aktif pencereyi diğer ekrana gönder",
            ChordAction::NextMode => "Sonraki ekran modu",
            ChordAction::PrevMode => "Önceki ekran modu",
            ChordAction::CyclePrimary => "Ana ekranı değiştir",
            ChordAction::ModeInternal => "Yalnız 1. ekran",
            ChordAction::ModeClone => "Yinele",
            ChordAction::ModeExtend => "Genişlet",
            ChordAction::ModeExternal => "Yalnız 2. ekran",
            ChordAction::BrightnessUp => "Monitör parlaklığını artır",
            ChordAction::BrightnessDown => "Monitör parlaklığını azalt",
            ChordAction::CycleAudioOutput => "Ses çıkışını değiştir",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            ChordAction::ShowShortcuts => "Bu pencereyi aç / kapat",
            ChordAction::MoveWindow => "Pencereyi gönder",
            ChordAction::NextMode => "Sonraki mod",
            ChordAction::PrevMode => "Önceki mod",
            ChordAction::CyclePrimary => "Ana ekranı değiştir",
            ChordAction::ModeInternal => "Yalnız 1. ekran",
            ChordAction::ModeClone => "Yinele",
            ChordAction::ModeExtend => "Genişlet",
            ChordAction::ModeExternal => "Yalnız 2. ekran",
            ChordAction::BrightnessUp => "Parlaklık artır",
            ChordAction::BrightnessDown => "Parlaklık azalt",
            ChordAction::CycleAudioOutput => "Ses çıkışı değiştir",
        }
    }

    pub fn default_vk(self) -> u32 {
        match self {
            ChordAction::ShowShortcuts => 0xBE,    // VK_OEM_PERIOD (.)
            ChordAction::MoveWindow => 0x4D,       // M
            ChordAction::NextMode => 0x27,         // VK_RIGHT
            ChordAction::PrevMode => 0x25,         // VK_LEFT
            ChordAction::CyclePrimary => 0x50,     // P
            ChordAction::ModeInternal => 0x31,     // 1
            ChordAction::ModeClone => 0x32,        // 2
            ChordAction::ModeExtend => 0x33,       // 3
            ChordAction::ModeExternal => 0x34,     // 4
            ChordAction::BrightnessUp => 0x26,     // VK_UP
            ChordAction::BrightnessDown => 0x28,   // VK_DOWN
            ChordAction::CycleAudioOutput => 0x41, // A
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ChordBindings {
    pub show_shortcuts: u32,
    pub move_window: u32,
    pub next_mode: u32,
    pub prev_mode: u32,
    pub cycle_primary: u32,
    pub mode_internal: u32,
    pub mode_clone: u32,
    pub mode_extend: u32,
    pub mode_external: u32,
    pub brightness_up: u32,
    pub brightness_down: u32,
    pub cycle_audio_output: u32,
}

impl Default for ChordBindings {
    fn default() -> Self {
        Self {
            show_shortcuts: ChordAction::ShowShortcuts.default_vk(),
            move_window: ChordAction::MoveWindow.default_vk(),
            next_mode: ChordAction::NextMode.default_vk(),
            prev_mode: ChordAction::PrevMode.default_vk(),
            cycle_primary: ChordAction::CyclePrimary.default_vk(),
            mode_internal: ChordAction::ModeInternal.default_vk(),
            mode_clone: ChordAction::ModeClone.default_vk(),
            mode_extend: ChordAction::ModeExtend.default_vk(),
            mode_external: ChordAction::ModeExternal.default_vk(),
            brightness_up: ChordAction::BrightnessUp.default_vk(),
            brightness_down: ChordAction::BrightnessDown.default_vk(),
            cycle_audio_output: ChordAction::CycleAudioOutput.default_vk(),
        }
    }
}

impl ChordBindings {
    pub fn get(&self, action: ChordAction) -> u32 {
        match action {
            ChordAction::ShowShortcuts => self.show_shortcuts,
            ChordAction::MoveWindow => self.move_window,
            ChordAction::NextMode => self.next_mode,
            ChordAction::PrevMode => self.prev_mode,
            ChordAction::CyclePrimary => self.cycle_primary,
            ChordAction::ModeInternal => self.mode_internal,
            ChordAction::ModeClone => self.mode_clone,
            ChordAction::ModeExtend => self.mode_extend,
            ChordAction::ModeExternal => self.mode_external,
            ChordAction::BrightnessUp => self.brightness_up,
            ChordAction::BrightnessDown => self.brightness_down,
            ChordAction::CycleAudioOutput => self.cycle_audio_output,
        }
    }

    pub fn set(&mut self, action: ChordAction, vk: u32) {
        // Clear any conflicting slot so each key maps to one action
        for other in ChordAction::ALL {
            if other != action && self.get(other) == vk {
                self.set_raw(other, 0);
            }
        }
        self.set_raw(action, vk);
    }

    fn set_raw(&mut self, action: ChordAction, vk: u32) {
        match action {
            ChordAction::ShowShortcuts => self.show_shortcuts = vk,
            ChordAction::MoveWindow => self.move_window = vk,
            ChordAction::NextMode => self.next_mode = vk,
            ChordAction::PrevMode => self.prev_mode = vk,
            ChordAction::CyclePrimary => self.cycle_primary = vk,
            ChordAction::ModeInternal => self.mode_internal = vk,
            ChordAction::ModeClone => self.mode_clone = vk,
            ChordAction::ModeExtend => self.mode_extend = vk,
            ChordAction::ModeExternal => self.mode_external = vk,
            ChordAction::BrightnessUp => self.brightness_up = vk,
            ChordAction::BrightnessDown => self.brightness_down = vk,
            ChordAction::CycleAudioOutput => self.cycle_audio_output = vk,
        }
    }

    pub fn find_action(&self, vk: u32) -> Option<ChordAction> {
        if vk == 0 {
            return None;
        }
        ChordAction::ALL.into_iter().find(|&a| self.get(a) == vk)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    pub exe_name: String,
    pub mode: DisplayMode,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaderPreset {
    WinBackspace,
    AltGrRightShift,
    CtrlSpace,
    Custom,
}

impl LeaderPreset {
    pub const ALL: [LeaderPreset; 4] = [
        LeaderPreset::WinBackspace,
        LeaderPreset::AltGrRightShift,
        LeaderPreset::CtrlSpace,
        LeaderPreset::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LeaderPreset::WinBackspace => "Win + Bksp",
            LeaderPreset::AltGrRightShift => "AltGr + RShift",
            LeaderPreset::CtrlSpace => "Ctrl + Space",
            LeaderPreset::Custom => "Özel",
        }
    }
}

// Modifier bitmask for custom leader chord: Win (8), Ctrl (2), Alt (1), Shift (4)
pub const LEADER_MOD_ALT: u32 = 0x0001;
pub const LEADER_MOD_CTRL: u32 = 0x0002;
pub const LEADER_MOD_SHIFT: u32 = 0x0004;
pub const LEADER_MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub enabled_modes: Vec<DisplayMode>,
    pub scroll_debounce_ms: u32,
    pub invert_scroll: bool,
    pub revert_enabled: bool,
    pub revert_seconds: u32,
    pub taskbar_volume_enabled: bool,
    pub audio_output_cycle_enabled: bool,
    pub start_middle_click_search_enabled: bool,
    pub shift_mclick_primary_enabled: bool,
    pub power_off_on_shutdown: bool,
    pub volume_step_pct: u32,
    pub theme: ThemeMode,
    pub hotkeys_enabled: bool,
    pub leader_preset: LeaderPreset,
    pub custom_leader_mod: u32,
    pub custom_leader_vk: u32,
    pub chords: ChordBindings,
    pub app_rules_enabled: bool,
    pub app_rules: Vec<AppRule>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled_modes: DisplayMode::ALL.to_vec(),
            scroll_debounce_ms: 350,
            invert_scroll: false,
            revert_enabled: true,
            revert_seconds: 10,
            taskbar_volume_enabled: true,
            audio_output_cycle_enabled: true,
            start_middle_click_search_enabled: true,
            shift_mclick_primary_enabled: true,
            power_off_on_shutdown: true,
            volume_step_pct: 5,
            theme: ThemeMode::System,
            // Leader key prevents global conflicts, kept toggleable in Settings
            hotkeys_enabled: true,
            leader_preset: LeaderPreset::WinBackspace,
            custom_leader_mod: LEADER_MOD_CTRL | LEADER_MOD_SHIFT,
            custom_leader_vk: 0x20, // Space
            chords: ChordBindings::default(),
            app_rules_enabled: true,
            app_rules: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn leader_label(&self) -> String {
        match self.leader_preset {
            LeaderPreset::WinBackspace => "Win + Backspace".to_string(),
            LeaderPreset::AltGrRightShift => "AltGr + Right Shift".to_string(),
            LeaderPreset::CtrlSpace => "Ctrl + Space".to_string(),
            LeaderPreset::Custom => {
                let mut parts = Vec::new();
                if self.custom_leader_mod & LEADER_MOD_WIN != 0 {
                    parts.push("Win".to_string());
                }
                if self.custom_leader_mod & LEADER_MOD_CTRL != 0 {
                    parts.push("Ctrl".to_string());
                }
                if self.custom_leader_mod & LEADER_MOD_ALT != 0 {
                    parts.push("Alt".to_string());
                }
                if self.custom_leader_mod & LEADER_MOD_SHIFT != 0 {
                    parts.push("Shift".to_string());
                }
                parts.push(format_vk_label(self.custom_leader_vk));
                parts.join(" + ")
            }
        }
    }

    pub fn leader_short_label(&self) -> String {
        match self.leader_preset {
            LeaderPreset::WinBackspace => "Win+Bksp".to_string(),
            LeaderPreset::AltGrRightShift => "AltGr+RShift".to_string(),
            LeaderPreset::CtrlSpace => "Ctrl+Space".to_string(),
            LeaderPreset::Custom => self.leader_label().replace(" + ", "+"),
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
        if !matches!(self.volume_step_pct, 2 | 5 | 10) {
            self.volume_step_pct = 5;
        }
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

pub fn format_vk_label(vk: u32) -> String {
    match vk {
        0 => "Atanmadı".to_string(),
        0x25 => "←".to_string(),
        0x26 => "↑".to_string(),
        0x27 => "→".to_string(),
        0x28 => "↓".to_string(),
        0x20 => "Space".to_string(),
        0x0D => "Enter".to_string(),
        0x09 => "Tab".to_string(),
        0xBE => ".".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBB => "=".to_string(),
        0xBF => "/".to_string(),
        0xBA => ";".to_string(),
        0xDE => "'".to_string(),
        0xDB => "[".to_string(),
        0xDD => "]".to_string(),
        0xDC => "\\".to_string(),
        0xC0 => "`".to_string(),
        b if (0x30..=0x39).contains(&b) || (0x41..=0x5A).contains(&b) => {
            (b as u8 as char).to_string()
        }
        b if (0x60..=0x69).contains(&b) => format!("Num{}", b - 0x60),
        b if (0x70..=0x7B).contains(&b) => format!("F{}", b - 0x6F),
        other => format!("0x{other:X}"),
    }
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
