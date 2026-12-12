//! The compositor's client-managed hotkeys (`xx_hotkey_manager_v1`), generated from the
//! vendored XML. Hyprland 0.57 also exports the same protocol as `vicinae_hotkey_manager_v1`;
//! every release that ships the old name ships `xx` too, so only this name is bound.

pub(crate) mod xx {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xx-hotkey-v1.xml");
    }

    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/xx-hotkey-v1.xml");
}
