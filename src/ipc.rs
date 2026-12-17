//! A tiny single-instance command socket.
//!
//! The menubar app owns the tray and overlays. A second launch (`pick-me --toggle`, from a
//! compositor key binding, or another script) connects to this socket instead of starting a
//! second copy, so a key binding costs nothing and drives the running app.

use rune::{AppHandle, OverlayHandle};

use crate::Shell;
use crate::picker::Panel;

/// The command a launch asks for, if any. A process relaunched by an in-app update keeps its
/// original arguments (Rune replays them), so it starts bare in the tray instead of replaying
/// `--toggle`/`--open`/`--pick`.
pub fn command_from_args() -> Option<&'static str> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    command_from_args_in(&args, std::env::var_os("RUNE_RELAUNCH_AFTER").is_some())
}

fn command_from_args_in(args: &[std::ffi::OsString], relaunched: bool) -> Option<&'static str> {
    if relaunched {
        return None;
    }
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    if has("--pick") {
        Some("pick")
    } else if has("--toggle") {
        Some("toggle")
    } else if has("--open") {
        Some("open")
    } else {
        None
    }
}

/// Send `command` to a running instance. `false` means no instance answered, so the caller
/// should start one.
pub fn try_send(command: &str) -> bool {
    #[cfg(unix)]
    {
        use std::io::Write;
        let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket_path()) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(500)));
        stream.write_all(command.as_bytes()).and_then(|_| stream.write_all(b"\n")).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = command;
        false
    }
}

/// Listen for commands and drive the panel from them.
pub fn serve(app: AppHandle<Shell>, panel: OverlayHandle<Panel>) {
    #[cfg(unix)]
    {
        use std::io::BufRead;
        use std::os::unix::fs::PermissionsExt;

        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
            return;
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let mut line = String::new();
                let _ = std::io::BufReader::new(stream).read_line(&mut line);
                match line.trim() {
                    "open" => panel.update(|panel, tx| crate::picker::run_command(panel, "open", tx)),
                    "pick" => panel.update(|panel, tx| crate::picker::run_command(panel, "pick", tx)),
                    "toggle" => panel.update(|panel, tx| crate::picker::run_command(panel, "toggle", tx)),
                    "copy" => panel.update(|panel, tx| {
                        let kind = panel.settings.default_copy;
                        panel.copy(kind, tx);
                    }),
                    "quit" => {
                        app.quit();
                        break;
                    }
                    _ => {}
                }
            }
            let _ = std::fs::remove_file(&path);
        });
    }
    #[cfg(not(unix))]
    {
        let _ = (app, panel);
    }
}

#[cfg(unix)]
fn socket_path() -> std::path::PathBuf {
    socket_path_in(
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir),
    )
}

#[cfg(unix)]
fn socket_path_in(dir: std::path::PathBuf) -> std::path::PathBuf {
    dir.join("pick-me.sock")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_socket_is_named_after_the_app() {
        let dir = std::path::PathBuf::from("/run/user/1000");
        assert_eq!(socket_path_in(dir.clone()), dir.join("pick-me.sock"));
    }

    #[test]
    fn a_relaunched_process_ignores_launch_commands() {
        let args = |rest: &[&str]| {
            std::iter::once("pick-me".to_owned())
                .chain(rest.iter().map(|arg| arg.to_string()))
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(command_from_args_in(&args(&["--toggle"]), false), Some("toggle"));
        assert_eq!(command_from_args_in(&args(&["--open"]), false), Some("open"));
        assert_eq!(command_from_args_in(&args(&["--toggle"]), true), None);
        assert_eq!(command_from_args_in(&args(&["--open"]), true), None);
        assert_eq!(command_from_args_in(&args(&["--pick"]), true), None);
    }
}
