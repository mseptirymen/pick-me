# Pick Me

A menubar color picker built with [Rune](https://github.com/anomalyco/rune). It lives in the
tray/menu bar, opens from a global shortcut or a compositor key binding, and picks colors from
anywhere on screen.

- Saturation/value square, hue bar, and an editable hex field
- Copy HEX, RGB, or HSL with one click
- Screen eyedropper with a live magnifier loupe
- Follows the system light/dark theme
- Single instance: later launches drive the running app over a Unix socket

## Install

Homebrew 7 and later require trusting a third-party tap before its formulae will load:

```sh
brew trust mseptirymen/tap
brew install mseptirymen/tap/pick-me
```

Open it with **Ctrl+Alt+C** (**⌃⌥C** — Control+Option+C — on macOS) or from the tray icon.
