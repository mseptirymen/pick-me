//! Installing the desktop entry that the launcher and the Wayland GlobalShortcuts portal look for.
//!
//! A package manager can only write inside its own prefix, and no desktop environment scans that
//! prefix on Linux. The app therefore installs the entry where XDG says to look, whichever way it
//! was installed.

use std::path::{Path, PathBuf};

/// The desktop file id: must match the app id the portal registers.
pub const DESKTOP_ID: &str = "dev.mich.pick-me.desktop";

const ICON_NAME: &str = "pick-me";

/// The icon shipped with the binary, so no install location can lose it.
const ICON_SVG: &str = include_str!("../assets/pick-me.svg");

/// `$XDG_DATA_HOME`, or `~/.local/share` when unset or relative.
pub fn data_home() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return path;
        }
    }
    home().join(".local/share")
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// The entry text, with `Exec` pointing at `exe` so any install location works.
pub fn entry_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Pick Me\n\
         Comment=Pick and copy colors, including from the screen\n\
         Exec=\"{}\" --toggle\n\
         Icon={ICON_NAME}\n\
         Terminal=false\n\
         Categories=Graphics;\n\
         Keywords=color;picker;eyedropper;hex;\n\
         StartupWMClass=dev.mich.pick-me\n",
        exe.display()
    )
}

pub fn entry_path(data_home: &Path) -> PathBuf {
    data_home.join("applications").join(DESKTOP_ID)
}

pub fn icon_path(data_home: &Path) -> PathBuf {
    data_home
        .join("icons/hicolor/scalable/apps")
        .join(format!("{ICON_NAME}.svg"))
}

/// Write the entry and icon, returning the entry path.
pub fn install(exe: &Path, data_home: &Path) -> std::io::Result<PathBuf> {
    let entry = entry_path(data_home);
    let icon = icon_path(data_home);
    for path in [&entry, &icon] {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&entry, entry_text(exe))?;
    std::fs::write(&icon, ICON_SVG)?;
    Ok(entry)
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when unset or relative.
pub fn config_home() -> PathBuf {
    config_home_from(std::env::var_os("XDG_CONFIG_HOME"), &home())
}

fn config_home_from(xdg_config_home: Option<std::ffi::OsString>, home: &Path) -> PathBuf {
    if let Some(dir) = xdg_config_home {
        let path = PathBuf::from(dir);
        if path.is_absolute() {
            return path;
        }
    }
    home.join(".config")
}

/// The autostart entry that launches Pick Me at login, under a config home.
pub fn autostart_path(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join(DESKTOP_ID)
}

/// The autostart entry text, with `Exec` pointing at `exe`. Unlike the launcher entry this
/// carries no `--toggle`: a bare launch starts the app hidden in the tray, which is what
/// login should do.
pub fn autostart_entry_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Pick Me\n\
         Comment=Pick and copy colors, including from the screen\n\
         Exec=\"{}\"\n\
         Icon={ICON_NAME}\n\
         Terminal=false\n\
         Categories=Graphics;\n\
         StartupWMClass=dev.mich.pick-me\n\
         X-GNOME-Autostart-enabled=true\n",
        exe.display()
    )
}

/// Whether an autostart entry exists and is not masked with `Hidden=true`.
pub fn autostart_enabled(config_home: &Path) -> bool {
    match std::fs::read_to_string(autostart_path(config_home)) {
        Ok(text) => !text.lines().any(|line| line.trim() == "Hidden=true"),
        Err(_) => false,
    }
}

/// Write or remove the autostart entry under `config_home`. Removing treats "already gone"
/// as success, so toggling off is idempotent.
pub fn set_autostart(exe: &Path, config_home: &Path, enabled: bool) -> std::io::Result<()> {
    let path = autostart_path(config_home);
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, autostart_entry_text(exe))
    } else {
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

/// Remove both files, treating "already gone" as success.
pub fn remove(data_home: &Path) -> std::io::Result<()> {
    for path in [entry_path(data_home), icon_path(data_home)] {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-desktop-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn the_entry_launches_the_binary_it_is_given() {
        let text = entry_text(Path::new("/home/mich/.local/bin/pick-me"));
        assert!(text.contains("Exec=\"/home/mich/.local/bin/pick-me\" --toggle"), "{text}");
    }

    #[test]
    fn the_entry_matches_the_app_id_and_icon_name() {
        let text = entry_text(Path::new("/usr/bin/pick-me"));
        assert!(text.contains("StartupWMClass=dev.mich.pick-me"), "{text}");
        assert!(text.contains("Icon=pick-me"), "{text}");
        assert!(text.contains("Name=Pick Me"), "{text}");
        assert!(text.starts_with("[Desktop Entry]"), "{text}");
    }

    #[test]
    fn installing_writes_the_entry_and_the_icon() {
        let dir = temp_dir("install");
        let entry = install(Path::new("/opt/pick-me"), &dir).expect("install");
        assert_eq!(entry, dir.join("applications").join(DESKTOP_ID));
        let text = std::fs::read_to_string(&entry).expect("read entry");
        assert!(text.contains("Exec=\"/opt/pick-me\" --toggle"), "{text}");
        let icon = std::fs::read_to_string(dir.join("icons/hicolor/scalable/apps/pick-me.svg"))
            .expect("read icon");
        assert!(icon.starts_with("<svg"), "{icon}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_config_home_honours_an_absolute_xdg_config_home() {
        let home = Path::new("/home/mich");
        assert_eq!(
            config_home_from(Some(std::ffi::OsString::from("/xdg/config")), home),
            PathBuf::from("/xdg/config")
        );
        assert_eq!(config_home_from(None, home), home.join(".config"));
        // A relative XDG_CONFIG_HOME is meaningless and ignored, like in `data_home`.
        assert_eq!(
            config_home_from(Some(std::ffi::OsString::from("relative/config")), home),
            home.join(".config")
        );
    }

    #[test]
    fn the_autostart_entry_launches_the_binary_into_the_tray() {
        let text = autostart_entry_text(Path::new("/home/mich/.local/bin/pick-me"));
        assert!(text.contains("Exec=\"/home/mich/.local/bin/pick-me\"\n"), "{text}");
        assert!(!text.contains("--toggle"), "a bare launch starts hidden in the tray: {text}");
        assert!(text.contains("X-GNOME-Autostart-enabled=true"), "{text}");
        assert!(text.contains("Name=Pick Me"), "{text}");
    }

    #[test]
    fn enabling_autostart_writes_the_entry_and_disabling_removes_it() {
        let dir = temp_dir("autostart");
        assert!(!autostart_enabled(&dir), "no entry yet");
        set_autostart(Path::new("/opt/pick-me"), &dir, true).expect("enable");
        assert!(autostart_enabled(&dir));
        let text = std::fs::read_to_string(autostart_path(&dir)).expect("read entry");
        assert!(text.contains("Exec=\"/opt/pick-me\""), "{text}");
        set_autostart(Path::new("/opt/pick-me"), &dir, false).expect("disable");
        assert!(!autostart_enabled(&dir));
        assert!(!autostart_path(&dir).exists());
        // Disabling again is still success.
        set_autostart(Path::new("/opt/pick-me"), &dir, false).expect("disable again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hidden_autostart_entry_counts_as_disabled() {
        let dir = temp_dir("autostart-hidden");
        let path = autostart_path(&dir);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, "[Desktop Entry]\nType=Application\nHidden=true\n").expect("write");
        assert!(!autostart_enabled(&dir), "Hidden=true is how desktops mask an autostart entry");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removing_is_idempotent() {
        let dir = temp_dir("remove");
        install(Path::new("/opt/pick-me"), &dir).expect("install");
        remove(&dir).expect("remove");
        assert!(!entry_path(&dir).exists());
        assert!(!icon_path(&dir).exists());
        // A second removal on a clean tree is still success.
        remove(&dir).expect("remove again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
