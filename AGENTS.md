# Agent notes

## Never grab the keyboard exclusively

Do not use `KeyPolicy::Exclusive` for either overlay. On Wayland it holds Enter, Escape and every
other key system-wide until the overlay releases them, and a hidden or stuck overlay leaves other
applications unable to type. The picker panel uses `KeyPolicy::OnDemand` (keys only while focused)
and the eyedropper uses `KeyPolicy::None` (a visible Cancel button, no keys). `Panel::hide` and
`Eyedropper::finish` both release keys.

## Build and check

```sh
cargo build
cargo test
cargo run -- --snap target/panel.png --scene default   # headless, no overlays, no input grab
cargo run -- --tree target/tree.json --scene default
```

`--snap` and `--tree` run the preview app, which renders the panel view in a plain window. Native
overlays are not created headlessly.

## Live runs

A live run creates layer-shell overlays. Keep test runs short and kill the process afterwards:

```sh
timeout 10 ./target/debug/color-picker --open
```

The app also has a single-instance socket: `color-picker --toggle`, `--open`, `--pick` drive the
running instance instead of starting another copy.
