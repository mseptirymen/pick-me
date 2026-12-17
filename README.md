# Pick Me

A menubar color picker built with [Rune](https://github.com/anomalyco/rune). It lives in the
tray/menu bar, opens from a global shortcut or a compositor key binding, and picks colors from
anywhere on screen.

- Saturation/value square, hue bar, and an editable hex field
- Copy HEX, RGB, or HSL with one click
- Screen eyedropper with a live magnifier loupe; a click copies the color and opens the picker
- A settings page (the gear button, top right, or the tray menu's Settings item): light, dark,
  or system appearance, the default
  copy format (also shown in the panel preview and eyedropper chip), launch on startup, and the
  pick and panel shortcuts — saved as you change them
- Single instance: later launches drive the running app over a Unix socket

## Install

Linux, one line:

```sh
curl -fsSL https://github.com/mseptirymen/pick-me/releases/latest/download/install.sh | sh
```

That URL is the script attached to the latest release, so it installs the version it came with. Or
fetch it and read it first — it verifies the download against the release's `SHA256SUMS` before
installing anything:

```sh
curl -fsSLO https://github.com/mseptirymen/pick-me/releases/latest/download/install.sh
sh install.sh
```

Uninstalling is the same line with an argument:

```sh
curl -fsSL https://github.com/mseptirymen/pick-me/releases/latest/download/install.sh | sh -s -- --uninstall
```

Press **Ctrl+Alt+C** (**⌃⌥C** — Control+Option+C — on macOS) to pick from the screen: click any
pixel, its hex goes to the clipboard, and the picker opens with that color. **Ctrl+Alt+P**
(**⌃⌥P** on macOS) opens the picker directly without the eyedropper, and pressing it again closes
the picker. The tray icon opens the picker directly too. Both shortcuts can be changed on the
settings window's Shortcuts page.

To update, run the same command again — it fetches the latest release and replaces the binary in
place. If it is already running, quit it from the tray and start it once more.
