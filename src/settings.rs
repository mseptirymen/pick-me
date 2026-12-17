//! Persisted user settings: appearance, the default copy format, launch-on-startup, and the
//! pick and panel shortcuts.
//!
//! Stored as `key=value` lines in `$XDG_CONFIG_HOME/pick-me/settings.txt`. The format is
//! deliberately hand-rolled: five keys do not justify a serialization dependency, and a
//! tolerant reader means a hand-edited or partially written file still loads.

use std::path::{Path, PathBuf};

use rune::Shortcut;

use crate::picker::CopyKind;

/// The built-in pick chord: a literal Control chord on every platform, never the macOS `mod`
/// key (`AGENTS.md`).
pub fn default_shortcut() -> Shortcut {
    "ctrl+alt+c".parse().expect("the built-in chord parses")
}

/// The built-in chord that opens the panel directly, also literal Control on every platform.
pub fn default_panel_shortcut() -> Shortcut {
    "ctrl+alt+p".parse().expect("the built-in chord parses")
}

/// Whether the panel follows the system theme or pins light or dark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    /// The effective darkness for a system that reports `system_dark`.
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The native color scheme to ask the platform for: drives the settings window's
    /// titlebar so it stays readable when the theme is pinned.
    pub fn color_scheme(self) -> rune::ColorScheme {
        match self {
            Self::System => rune::ColorScheme::System,
            Self::Light => rune::ColorScheme::Light,
            Self::Dark => rune::ColorScheme::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn from_key(text: &str) -> Option<Self> {
        match text.trim() {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub theme: ThemeMode,
    pub default_copy: CopyKind,
    pub launch_on_startup: bool,
    pub shortcut: Option<Shortcut>,
    pub panel_shortcut: Option<Shortcut>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            default_copy: CopyKind::Hex,
            launch_on_startup: false,
            shortcut: Some(default_shortcut()),
            panel_shortcut: Some(default_panel_shortcut()),
        }
    }
}

/// `$XDG_CONFIG_HOME/pick-me/settings.txt` for a given config home.
pub fn settings_path(config_home: &Path) -> PathBuf {
    config_home.join("pick-me").join("settings.txt")
}

impl Settings {
    /// Load the saved settings under `config_home`. A missing or unreadable file yields the
    /// defaults, so a first run and a corrupt file look the same.
    pub fn load(config_home: &Path) -> Self {
        match std::fs::read_to_string(settings_path(config_home)) {
            Ok(text) => Self::decode(&text),
            Err(_) => Self::default(),
        }
    }

    /// Write the settings under `config_home`, creating the directory if needed.
    pub fn save(&self, config_home: &Path) -> std::io::Result<PathBuf> {
        let path = settings_path(config_home);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, self.encode())?;
        Ok(path)
    }

    pub fn encode(&self) -> String {
        let chord = |shortcut: &Option<Shortcut>| match shortcut {
            Some(chord) => chord.to_string(),
            None => "none".to_owned(),
        };
        format!(
            "theme={}\ndefault_copy={}\nlaunch_on_startup={}\nshortcut={}\npanel_shortcut={}\n",
            self.theme.key(),
            self.default_copy.key(),
            self.launch_on_startup,
            chord(&self.shortcut),
            chord(&self.panel_shortcut)
        )
    }

    /// Parse `key=value` lines. Unknown keys and unrecognised values are ignored, so each
    /// key falls back to its default independently.
    pub fn decode(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "theme" => {
                    if let Some(theme) = ThemeMode::from_key(value) {
                        settings.theme = theme;
                    }
                }
                "default_copy" => {
                    if let Some(kind) = CopyKind::from_key(value) {
                        settings.default_copy = kind;
                    }
                }
                "launch_on_startup" => match value.trim() {
                    "true" => settings.launch_on_startup = true,
                    "false" => settings.launch_on_startup = false,
                    _ => {}
                },
                "shortcut" => {
                    if let Some(chord) = decode_shortcut(value) {
                        settings.shortcut = chord;
                    }
                }
                "panel_shortcut" => {
                    if let Some(chord) = decode_shortcut(value) {
                        settings.panel_shortcut = chord;
                    }
                }
                _ => {}
            }
        }
        settings
    }
}

/// Decode a saved shortcut value. `None` means the line is not a usable chord, so the
/// default stays; `Some(None)` is the explicit `none` that disables the shortcut.
fn decode_shortcut(value: &str) -> Option<Option<Shortcut>> {
    match value.trim() {
        "none" => Some(None),
        text => text.parse::<Shortcut>().ok().map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "pick-me-settings-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn system_mode_follows_the_system_theme() {
        assert!(ThemeMode::System.is_dark(true));
        assert!(!ThemeMode::System.is_dark(false));
    }

    #[test]
    fn light_and_dark_pin_the_theme() {
        assert!(
            !ThemeMode::Light.is_dark(true),
            "light stays light on a dark system"
        );
        assert!(
            ThemeMode::Dark.is_dark(false),
            "dark stays dark on a light system"
        );
    }

    #[test]
    fn theme_keys_round_trip() {
        for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
            assert_eq!(ThemeMode::from_key(mode.key()), Some(mode));
        }
        assert_eq!(ThemeMode::from_key("sepia"), None);
    }

    #[test]
    fn settings_round_trip_through_encode_and_decode() {
        let settings = Settings {
            theme: ThemeMode::Dark,
            default_copy: CopyKind::Hsl,
            launch_on_startup: true,
            ..Settings::default()
        };
        assert_eq!(Settings::decode(&settings.encode()), settings);
    }

    #[test]
    fn encoding_uses_stable_keys() {
        let text = Settings::default().encode();
        assert!(text.contains("theme=system"), "{text}");
        assert!(text.contains("default_copy=hex"), "{text}");
        assert!(text.contains("launch_on_startup=false"), "{text}");
        assert!(text.contains("shortcut=ctrl+alt+c"), "{text}");
        assert!(text.contains("panel_shortcut=ctrl+alt+p"), "{text}");
    }

    #[test]
    fn the_panel_shortcut_round_trips_and_none_is_kept() {
        let chord: rune::Shortcut = "ctrl+alt+p".parse().unwrap();
        let settings = Settings { panel_shortcut: Some(chord), ..Settings::default() };
        assert!(settings.encode().contains("panel_shortcut=ctrl+alt+p"));
        assert_eq!(Settings::decode(&settings.encode()), settings);

        let cleared = Settings { panel_shortcut: None, ..Settings::default() };
        assert!(cleared.encode().contains("panel_shortcut=none"));
        assert_eq!(
            Settings::decode(&cleared.encode()).panel_shortcut,
            None,
            "none survives a reload"
        );
    }

    #[test]
    fn a_missing_or_unreadable_panel_shortcut_falls_back_to_the_default() {
        assert_eq!(Settings::decode("theme=dark\n").panel_shortcut, Some(default_panel_shortcut()));
        assert_eq!(
            Settings::decode("panel_shortcut=not a chord\n").panel_shortcut,
            Some(default_panel_shortcut())
        );
    }

    #[test]
    fn malformed_lines_fall_back_to_defaults_per_key() {
        let decoded =
            Settings::decode("theme=dark\ndefault_copy=banana\nlaunch_on_startup=yes\nother=x\n");
        assert_eq!(decoded.theme, ThemeMode::Dark, "a good key still applies");
        assert_eq!(
            decoded.default_copy,
            CopyKind::Hex,
            "an unknown format keeps the default"
        );
        assert!(
            !decoded.launch_on_startup,
            "an unknown boolean keeps the default"
        );
        assert_eq!(Settings::decode(""), Settings::default());
        assert_eq!(Settings::decode("not a setting\n=\n"), Settings::default());
    }

    #[test]
    fn a_missing_file_loads_the_defaults() {
        let dir = temp_dir("missing");
        assert_eq!(Settings::load(&dir), Settings::default());
    }

    #[test]
    fn a_shortcut_round_trips_and_none_is_kept() {
        let chord: rune::Shortcut = "ctrl+alt+k".parse().unwrap();
        let settings = Settings { shortcut: Some(chord), ..Settings::default() };
        assert!(settings.encode().contains("shortcut=ctrl+alt+k"));
        assert_eq!(Settings::decode(&settings.encode()), settings);

        let cleared = Settings { shortcut: None, ..Settings::default() };
        assert!(cleared.encode().contains("shortcut=none"));
        assert_eq!(Settings::decode(&cleared.encode()).shortcut, None, "none survives a reload");
    }

    #[test]
    fn a_missing_or_unreadable_shortcut_falls_back_to_the_default() {
        assert_eq!(Settings::decode("theme=dark\n").shortcut, Some(default_shortcut()));
        assert_eq!(Settings::decode("shortcut=not a chord\n").shortcut, Some(default_shortcut()));
    }

    #[test]
    fn saving_then_loading_round_trips() {
        let dir = temp_dir("roundtrip");
        let settings = Settings {
            theme: ThemeMode::Light,
            default_copy: CopyKind::Rgb,
            launch_on_startup: true,
            ..Settings::default()
        };
        let path = settings.save(&dir).expect("save");
        assert_eq!(path, dir.join("pick-me").join("settings.txt"));
        assert_eq!(Settings::load(&dir), settings);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
