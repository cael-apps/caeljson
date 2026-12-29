use cael_core::fonts::{sanitize_font_pref, FONT_VALUE_DEFAULT};
use cael_core::themes::{sanitize_accent_pref, sanitize_theme_id, ACCENT_VALUE_DEFAULT};
use cael_core::util::{has_ntfs_ads_colon, is_unc_or_device_path_str};
use cael_shell::appearance::ThemeMode;
use cael_shell::config_store::ClampableConfig;
use cael_shell::window::WindowGeometry;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const MIN_FONT_SIZE: u32 = 10;
pub const MAX_FONT_SIZE: u32 = 24;
pub const MIN_ZOOM_PERCENT: u32 = 50;
pub const MAX_ZOOM_PERCENT: u32 = 250;
pub const DEFAULT_ZOOM_PERCENT: u32 = 100;
pub const MIN_INDENT_SIZE: u32 = 2;
pub const MAX_INDENT_SIZE: u32 = 8;
pub const MAX_RECENT_FILES: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonFormatMode {
    Original,
    Pretty,
    Minified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme_mode: ThemeMode,
    pub color_theme: String,
    pub accent_light: String,
    pub accent_dark: String,
    pub language: String,
    pub ui_font: String,
    pub mono_font: String,
    pub boost_contrast: bool,
    pub backdrop_blur: bool,
    pub match_titlebar_color: bool,
    pub mica_backdrop: bool,
    pub always_on_top: bool,
    pub gpu_acceleration: bool,
    pub show_memory_metrics: bool,
    pub show_inspector: bool,
    pub font_size: u32,
    pub zoom_percent: u32,
    pub indent_size: u32,
    pub open_format: JsonFormatMode,
    pub save_format: JsonFormatMode,
    pub window: WindowGeometry,
    pub recent_files: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            color_theme: "default".to_string(),
            accent_light: ACCENT_VALUE_DEFAULT.to_string(),
            accent_dark: ACCENT_VALUE_DEFAULT.to_string(),
            language: "system".to_string(),
            ui_font: FONT_VALUE_DEFAULT.to_string(),
            mono_font: FONT_VALUE_DEFAULT.to_string(),
            boost_contrast: false,
            backdrop_blur: false,
            match_titlebar_color: true,
            mica_backdrop: false,
            always_on_top: false,
            gpu_acceleration: false,
            show_memory_metrics: false,
            show_inspector: true,
            font_size: 13,
            zoom_percent: DEFAULT_ZOOM_PERCENT,
            indent_size: 2,
            open_format: JsonFormatMode::Pretty,
            save_format: JsonFormatMode::Original,
            window: WindowGeometry::default(),
            recent_files: Vec::new(),
        }
    }
}

impl ClampableConfig for AppConfig {
    fn clamp(&mut self) {
        self.color_theme = sanitize_theme_id(&self.color_theme);
        self.accent_light = sanitize_accent_pref(&self.accent_light);
        self.accent_dark = sanitize_accent_pref(&self.accent_dark);
        self.language = cael_core::i18n::sanitize_config_language(&self.language);
        self.ui_font = sanitize_font_pref(&self.ui_font);
        self.mono_font = sanitize_font_pref(&self.mono_font);
        self.font_size = self.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.zoom_percent = self.zoom_percent.clamp(MIN_ZOOM_PERCENT, MAX_ZOOM_PERCENT);
        self.indent_size = self.indent_size.clamp(MIN_INDENT_SIZE, MAX_INDENT_SIZE);
        self.window.clamp();
        self.recent_files.retain(|p| {
            !p.trim().is_empty()
                && !p.contains('\0')
                && !is_unc_or_device_path_str(p)
                && !has_ntfs_ads_colon(Path::new(p))
        });
        if self.recent_files.len() > MAX_RECENT_FILES {
            self.recent_files.truncate(MAX_RECENT_FILES);
        }
    }
}

impl AppConfig {
    pub fn push_recent_file(&mut self, path: &str) {
        let trimmed = path.trim();
        if trimmed.is_empty()
            || trimmed.contains('\0')
            || is_unc_or_device_path_str(trimmed)
            || has_ntfs_ads_colon(Path::new(trimmed))
        {
            return;
        }
        #[cfg(target_os = "windows")]
        self.recent_files
            .retain(|p| !p.eq_ignore_ascii_case(trimmed));
        #[cfg(not(target_os = "windows"))]
        self.recent_files.retain(|p| p != trimmed);
        self.recent_files.insert(0, trimmed.to_string());
        if self.recent_files.len() > MAX_RECENT_FILES {
            self.recent_files.truncate(MAX_RECENT_FILES);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_config_clamp_bounds_and_hostile_values() {
        let mut cfg = AppConfig {
            color_theme: "../../evil".to_string(),
            font_size: 999,
            zoom_percent: 999,
            indent_size: 0,
            window: WindowGeometry {
                width: Some(10),
                height: Some(99_999),
                x: Some(-50_000),
                y: Some(50_000),
                maximized: false,
            },
            recent_files: vec![
                "".to_string(),
                r"\\server\share\secret.json".to_string(),
                "bad\0path.json".to_string(),
                "stream.json:hidden".to_string(),
                "ok.json".to_string(),
            ],
            ..Default::default()
        };
        for i in 0..25 {
            cfg.recent_files.push(format!("file-{i}.json"));
        }
        cfg.clamp();

        assert_eq!(cfg.color_theme, "evil");
        assert_eq!(cfg.font_size, MAX_FONT_SIZE);
        assert_eq!(cfg.zoom_percent, MAX_ZOOM_PERCENT);
        assert_eq!(cfg.indent_size, MIN_INDENT_SIZE);
        let mut low = AppConfig {
            zoom_percent: 10,
            ..Default::default()
        };
        low.clamp();
        assert_eq!(low.zoom_percent, MIN_ZOOM_PERCENT);
        assert_eq!(cfg.window.width, Some(480));
        assert_eq!(cfg.window.height, Some(4320));
        assert_eq!(cfg.window.x, Some(-16000));
        assert_eq!(cfg.window.y, Some(16000));
        assert_eq!(cfg.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(cfg.recent_files[0], "ok.json");
        assert!(!cfg
            .recent_files
            .iter()
            .any(|p| p.contains('\0') || p.starts_with(r"\\") || p.contains(":hidden")));
    }

    #[test]
    fn test_push_recent_file_dedups_and_blocks_unc() {
        let mut cfg = AppConfig::default();
        cfg.push_recent_file("a.json");
        cfg.push_recent_file("b.json");
        cfg.push_recent_file(r"\\evil\share\x.json");
        cfg.push_recent_file("secret.json:ads");
        cfg.push_recent_file("a.json");
        assert_eq!(cfg.recent_files, vec!["a.json", "b.json"]);
    }

    #[test]
    fn test_format_mode_defaults_and_serde_roundtrip() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.open_format, JsonFormatMode::Pretty);
        assert_eq!(cfg.save_format, JsonFormatMode::Original);

        let custom = AppConfig {
            open_format: JsonFormatMode::Original,
            save_format: JsonFormatMode::Minified,
            ..Default::default()
        };
        let encoded = serde_json::to_string(&custom).unwrap();
        let decoded: AppConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.open_format, JsonFormatMode::Original);
        assert_eq!(decoded.save_format, JsonFormatMode::Minified);
    }

    #[test]
    fn test_language_default_and_clamp() {
        let mut cfg = AppConfig::default();
        assert_eq!(cfg.language, "system");

        cfg.language = "ar".to_string();
        cfg.clamp();
        assert_eq!(cfg.language, "ar");

        cfg.language = "  en_gb ".to_string();
        cfg.clamp();
        assert_eq!(cfg.language, "en-GB");

        cfg.language = "../../evil".to_string();
        cfg.clamp();
        assert_eq!(cfg.language, "system");

        cfg.language = String::new();
        cfg.clamp();
        assert_eq!(cfg.language, "system");

        let encoded = serde_json::json!({ "color_theme": "nord" }).to_string();
        let decoded: AppConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.language, "system");
    }

    #[test]
    fn test_font_prefs_default_and_clamp() {
        let mut cfg: AppConfig = serde_json::from_str("{}").expect("deserialize empty config");
        assert_eq!(cfg.ui_font, "default");
        assert_eq!(cfg.mono_font, "default");

        cfg.ui_font = "System".to_string();
        cfg.mono_font = "Cascadia Mono".to_string();
        cfg.clamp();
        assert_eq!(cfg.ui_font, "system");
        assert_eq!(cfg.mono_font, "Cascadia Mono");

        cfg.ui_font = "Evil; background:url(x)".to_string();
        cfg.mono_font = "Bad<script>".to_string();
        cfg.clamp();
        assert_eq!(cfg.ui_font, "default");
        assert_eq!(cfg.mono_font, "default");

        cfg.ui_font = "a".repeat(120);
        cfg.mono_font = "Roboto\u{202E}Mono".to_string();
        cfg.clamp();
        assert_eq!(cfg.ui_font, "default");
        assert_eq!(cfg.mono_font, "RobotoMono");
    }

    #[test]
    fn test_accent_prefs_default_valid_and_hostile_clamp() {
        let mut cfg: AppConfig = serde_json::from_str("{}").expect("deserialize empty config");
        assert_eq!(cfg.accent_light, ACCENT_VALUE_DEFAULT);
        assert_eq!(cfg.accent_dark, ACCENT_VALUE_DEFAULT);

        cfg.accent_light = "  Emerald ".to_string();
        cfg.accent_dark = "VIOLET".to_string();
        cfg.clamp();
        assert_eq!(cfg.accent_light, "emerald");
        assert_eq!(cfg.accent_dark, "violet");

        cfg.accent_light = "#abc".to_string();
        cfg.accent_dark = " #1CC68C ".to_string();
        cfg.clamp();
        assert_eq!(cfg.accent_light, "#aabbcc");
        assert_eq!(cfg.accent_dark, "#1cc68c");

        cfg.accent_light = "theme".to_string();
        cfg.accent_dark = "DEFAULT".to_string();
        cfg.clamp();
        assert_eq!(cfg.accent_light, "default");
        assert_eq!(cfg.accent_dark, "default");

        for hostile in [
            "</style><script>alert(1)</script>",
            "#fff;background:url(x)",
            "rgb(0,0,0)",
            "expression(alert(1))",
            "emerald\ncolor:red",
            "em\u{202E}erald",
            "#12345",
            "#zzzzzz",
            "",
        ] {
            let mut hcfg = AppConfig {
                accent_light: hostile.to_string(),
                accent_dark: hostile.to_string(),
                ..Default::default()
            };
            hcfg.clamp();
            assert_eq!(hcfg.accent_light, "default", "failed for {hostile:?}");
            assert_eq!(hcfg.accent_dark, "default", "failed for {hostile:?}");
        }
    }
}
