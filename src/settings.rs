use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, w};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

const REGISTRY_RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const REGISTRY_STARTUP_VALUE: PCWSTR = w!("GlassDock");
const REGISTRY_PERSONALIZE_SUBKEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const REGISTRY_APPS_LIGHT_VALUE: PCWSTR = w!("AppsUseLightTheme");

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PinnedAppEntry {
    pub name: String,
    pub executable_path: String,
    pub arguments: String,
    pub working_directory: String,
    pub icon_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub dock_enabled: bool,
    pub dock_icon_size: f64,
    pub dock_magnification_scale: f64,
    pub dock_magnification_radius: f64,
    pub dock_icon_spacing: f64,
    pub dock_min_width_percent: f64,
    pub dock_show_utility_shelf: bool,
    pub dock_position: String,
    pub dock_auto_hide: bool,
    pub dock_always_auto_hide: bool,
    pub dock_auto_hide_delay_ms: i32,
    pub hide_windows_taskbar: bool,

    pub magic_lamp_enabled: bool,
    pub magic_lamp_duration_ms: i32,
    pub magic_lamp_curve_tension: f64,

    pub island_enabled: bool,
    pub island_media_enabled: bool,
    pub island_volume_hud_enabled: bool,
    pub island_battery_alerts_enabled: bool,
    pub island_show_when_idle: bool,
    pub island_hover_expand_delay_ms: i32,
    pub island_pill_scale: f64,

    pub glass_theme: String,
    pub glass_opacity: f64,
    pub dock_corner_radius: f64,
    pub accent_tint_hex: String,
    pub border_glow_intensity: f64,

    pub hide_in_fullscreen: bool,
    pub launch_on_startup: bool,
    pub start_minimized_to_tray: bool,

    pub pinned_apps: Vec<PinnedAppEntry>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            dock_enabled: true,
            dock_icon_size: 50.0,
            dock_magnification_scale: 1.65,
            dock_magnification_radius: 2.8,
            dock_icon_spacing: 13.0,
            dock_min_width_percent: 58.0,
            dock_show_utility_shelf: true,
            dock_position: "BottomCenter".to_string(),
            dock_auto_hide: true,
            dock_always_auto_hide: true,
            dock_auto_hide_delay_ms: 340,
            hide_windows_taskbar: true,

            magic_lamp_enabled: true,
            magic_lamp_duration_ms: 460,
            magic_lamp_curve_tension: 1.0,

            island_enabled: true,
            island_media_enabled: true,
            island_volume_hud_enabled: true,
            island_battery_alerts_enabled: true,
            island_show_when_idle: false,
            island_hover_expand_delay_ms: 180,
            island_pill_scale: 1.0,

            glass_theme: "Dark".to_string(),
            glass_opacity: 0.78,
            dock_corner_radius: 26.0,
            accent_tint_hex: "#5B8CFF".to_string(),
            border_glow_intensity: 0.55,

            hide_in_fullscreen: true,
            launch_on_startup: false,
            start_minimized_to_tray: false,

            pinned_apps: Vec::new(),
        }
    }
}

impl AppSettings {
    pub fn sanitize(&mut self) {
        self.dock_icon_size = self.dock_icon_size.clamp(32.0, 80.0);
        self.dock_magnification_scale = self.dock_magnification_scale.clamp(1.0, 2.2);
        self.dock_magnification_radius = self.dock_magnification_radius.clamp(1.5, 4.2);
        self.dock_icon_spacing = self.dock_icon_spacing.clamp(4.0, 28.0);
        self.dock_min_width_percent = self.dock_min_width_percent.clamp(0.0, 85.0);
        if self.dock_position != "BottomLeft" && self.dock_position != "BottomRight" {
            self.dock_position = "BottomCenter".to_string();
        }
        self.dock_auto_hide_delay_ms = self.dock_auto_hide_delay_ms.clamp(50, 1500);

        self.magic_lamp_duration_ms = self.magic_lamp_duration_ms.clamp(180, 900);
        self.magic_lamp_curve_tension = self.magic_lamp_curve_tension.clamp(0.7, 1.5);

        self.island_hover_expand_delay_ms = self.island_hover_expand_delay_ms.clamp(0, 1000);
        self.island_pill_scale = self.island_pill_scale.clamp(0.85, 1.25);

        self.glass_opacity = self.glass_opacity.clamp(0.25, 0.95);
        self.dock_corner_radius = self.dock_corner_radius.clamp(12.0, 34.0);
        self.border_glow_intensity = self.border_glow_intensity.clamp(0.0, 1.0);

        if self.glass_theme != "Light" && self.glass_theme != "Auto" {
            self.glass_theme = "Dark".to_string();
        }

        if self.accent_tint_hex.trim().is_empty() {
            self.accent_tint_hex = "#5B8CFF".to_string();
        }
    }

    pub fn resolve_is_dark(&self) -> bool {
        match self.glass_theme.as_str() {
            "Light" => false,
            "Auto" => query_windows_apps_dark_mode(),
            _ => true,
        }
    }

    pub fn accent_rgb(&self) -> (u8, u8, u8) {
        parse_hex_rgb(&self.accent_tint_hex)
    }
}

pub fn parse_hex_rgb(hex: &str) -> (u8, u8, u8) {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return (r, g, b);
        }
    } else if trimmed.len() == 8 {
        // #AARRGGBB
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
            u8::from_str_radix(&trimmed[6..8], 16),
        ) {
            return (r, g, b);
        }
    }
    (0x5B, 0x8C, 0xFF)
}

pub struct SettingsStore {
    pub current: AppSettings,
}

impl SettingsStore {
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = serde_json::from_str::<AppSettings>(&content) {
                parsed.sanitize();
                if let Some(enabled) = read_startup_registry() {
                    parsed.launch_on_startup = enabled;
                }
                return Self { current: parsed };
            }
        }

        let mut settings = AppSettings {
            pinned_apps: Self::default_pinned_apps(),
            ..AppSettings::default()
        };
        settings.sanitize();
        if let Some(enabled) = read_startup_registry() {
            settings.launch_on_startup = enabled;
        }
        let store = Self { current: settings };
        store.save_disk_only();
        store
    }

    pub fn save(&mut self) {
        self.current.sanitize();
        self.save_disk_only();
        apply_startup_registry(self.current.launch_on_startup);
    }

    fn save_disk_only(&self) {
        let dir = Self::config_dir();
        if fs::create_dir_all(&dir).is_ok() {
            if let Ok(json) = serde_json::to_string_pretty(&self.current) {
                let _ = fs::write(Self::config_path(), json);
            }
        }
    }

    #[allow(dead_code)]
    pub fn update<F: FnOnce(&mut AppSettings)>(&mut self, mutate: F) {
        mutate(&mut self.current);
        self.save();
    }

    pub fn reset_to_defaults(&mut self) {
        let pinned_backup = self.current.pinned_apps.clone();
        let mut defaults = AppSettings {
            pinned_apps: if pinned_backup.is_empty() {
                Self::default_pinned_apps()
            } else {
                pinned_backup
            },
            ..AppSettings::default()
        };
        defaults.sanitize();
        self.current = defaults;
        self.save();
    }

    #[allow(dead_code)]
    pub fn resolve_is_dark(&self) -> bool {
        self.current.resolve_is_dark()
    }

    #[allow(dead_code)]
    pub fn parse_hex_rgb(hex: &str) -> (u8, u8, u8) {
        parse_hex_rgb(hex)
    }

    pub fn config_dir() -> PathBuf {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(appdata).join("GlassDock")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config_v3.json")
    }

    pub fn default_pinned_apps() -> Vec<PinnedAppEntry> {
        let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
        let sys32 = PathBuf::from(&win_dir).join("System32");
        let prog_files =
            std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
        let prog_files_x86 = std::env::var("ProgramFiles(x86)")
            .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
        let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();

        let candidates: Vec<(&str, Vec<PathBuf>)> = vec![
            ("File Explorer", vec![PathBuf::from(&win_dir).join("explorer.exe")]),
            (
                "Microsoft Edge",
                vec![
                    PathBuf::from(&prog_files_x86).join(r"Microsoft\Edge\Application\msedge.exe"),
                    PathBuf::from(&prog_files).join(r"Microsoft\Edge\Application\msedge.exe"),
                ],
            ),
            (
                "Google Chrome",
                vec![
                    PathBuf::from(&prog_files).join(r"Google\Chrome\Application\chrome.exe"),
                    PathBuf::from(&prog_files_x86).join(r"Google\Chrome\Application\chrome.exe"),
                ],
            ),
            (
                "Visual Studio Code",
                vec![
                    PathBuf::from(&local_app_data).join(r"Programs\Microsoft VS Code\Code.exe"),
                    PathBuf::from(&prog_files).join(r"Microsoft VS Code\Code.exe"),
                ],
            ),
            (
                "Windows Terminal",
                vec![PathBuf::from(&local_app_data).join(r"Microsoft\WindowsApps\wt.exe")],
            ),
            ("Calculator", vec![sys32.join("calc.exe")]),
            ("Paint", vec![sys32.join("mspaint.exe")]),
            ("Notepad", vec![sys32.join("notepad.exe")]),
            ("Snipping Tool", vec![sys32.join("SnippingTool.exe")]),
            ("Task Manager", vec![sys32.join("Taskmgr.exe")]),
            ("Control Panel", vec![sys32.join("control.exe")]),
        ];

        let mut pinned = Vec::new();
        for (name, paths) in candidates {
            if let Some(found) = paths.into_iter().find(|p| Path::new(p).is_file()) {
                pinned.push(PinnedAppEntry {
                    name: name.to_string(),
                    executable_path: found.to_string_lossy().to_string(),
                    arguments: String::new(),
                    working_directory: String::new(),
                    icon_path: String::new(),
                });
            }
        }
        pinned
    }
}

fn query_windows_apps_dark_mode() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            REGISTRY_PERSONALIZE_SUBKEY,
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return true;
        }

        let mut val_type = REG_VALUE_TYPE(0);
        let mut data: u32 = 0;
        let mut data_len = std::mem::size_of::<u32>() as u32;
        let res = RegQueryValueExW(
            key,
            REGISTRY_APPS_LIGHT_VALUE,
            None,
            Some(&mut val_type),
            Some((&mut data as *mut u32).cast::<u8>()),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(key);

        if res.is_ok() && val_type == REG_DWORD {
            data == 0
        } else {
            true
        }
    }
}

fn read_startup_registry() -> Option<bool> {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            REGISTRY_RUN_SUBKEY,
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return None;
        }

        let mut data_len: u32 = 0;
        let res = RegQueryValueExW(
            key,
            REGISTRY_STARTUP_VALUE,
            None,
            None,
            None,
            Some(&mut data_len),
        );
        let _ = RegCloseKey(key);
        Some(res.is_ok() && data_len > 0)
    }
}

fn apply_startup_registry(enable: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            REGISTRY_RUN_SUBKEY,
            0,
            KEY_SET_VALUE | KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return;
        }

        if enable {
            if let Ok(exe_path) = std::env::current_exe() {
                let value = format!("\"{}\"", exe_path.to_string_lossy());
                let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr().cast::<u8>(),
                    wide.len() * std::mem::size_of::<u16>(),
                );
                let _ = RegSetValueExW(key, REGISTRY_STARTUP_VALUE, 0, REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(key, REGISTRY_STARTUP_VALUE);
        }

        let _ = RegCloseKey(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_sanitize_clamps() {
        let mut s = AppSettings::default();
        assert!(s.dock_enabled);
        assert_eq!(s.dock_icon_size, 50.0);
        assert_eq!(s.dock_min_width_percent, 58.0);
        assert_eq!(s.dock_position, "BottomCenter");
        assert_eq!(s.accent_tint_hex, "#5B8CFF");

        s.dock_icon_size = 500.0;
        s.dock_position = "Invalid".to_string();
        s.glass_opacity = 0.01;
        s.glass_theme = "Unknown".to_string();
        s.accent_tint_hex = "   ".to_string();
        s.sanitize();

        assert_eq!(s.dock_icon_size, 80.0);
        assert_eq!(s.dock_position, "BottomCenter");
        assert_eq!(s.glass_opacity, 0.25);
        assert_eq!(s.glass_theme, "Dark");
        assert_eq!(s.accent_tint_hex, "#5B8CFF");
    }

    #[test]
    fn hex_rgb_parsing() {
        assert_eq!(parse_hex_rgb("#5B8CFF"), (0x5B, 0x8C, 0xFF));
        assert_eq!(parse_hex_rgb("FF102030"), (0x10, 0x20, 0x30));
        assert_eq!(parse_hex_rgb("invalid"), (0x5B, 0x8C, 0xFF));
    }

    #[test]
    fn json_roundtrip_preserves_defaults() {
        let s: AppSettings = serde_json::from_str("{}").expect("empty object deserializes");
        assert_eq!(s.dock_magnification_scale, 1.65);
        assert_eq!(s.magic_lamp_duration_ms, 460);
        assert!(s.hide_windows_taskbar);
    }
}
