# DipStick Companion

A Mac app for a NanoVNA running [DipStick](https://github.com/HamRadioDude/NanoVNA-DipStick)
(or stock NanoVNA-D). Plug the analyzer in with a USB data cable and it connects by itself.

- **Sweep** any band preset or range, once or live (about five sweeps a second at 101 points on an H4)
- **Charts:** SWR (with the 2:1 line), Smith (with the 2:1 circle), R + jX, return loss
- **Marker:** click or drag on a chart; shows frequency, SWR, impedance and return loss.
  Best SWR and the 2:1 bandwidth are worked out for you
- **Screenshot** of the analyzer's screen (turned upright for DipStick's portrait layout), saved as PNG
- **Export** the sweep as a Touchstone `.s1p` file
- **Battery** voltage, read every 15 seconds

It talks to the firmware's USB console (`info`, `scan_bin`, `capture`, `vbat`, `resume`):
nothing on the analyzer needs to change.

## Build and run

Needs Rust (`rustup`, stable).

```bash
cargo run --release -p dipstick-companion
```

To make `dist/DipStick Companion.app` (unsigned, for your own Mac):

```bash
scripts/bundle.sh
```

Tests (protocol parsing against a fake device, and the RF maths):

```bash
cargo test
```

Set `RUST_LOG=dipstick_companion=debug` to log every sweep and device event to stderr.

## Things to know

- **Calibration:** sweeps are corrected with the calibration the analyzer has loaded, which is the one
  for the band DipStick is on. For a range that calibration doesn't cover, open that band on the
  analyzer first.
- **Sweeps pause DipStick's own sweep.** The app hands it back (`resume`) after a single sweep and
  when you turn Live off.
- **One program at a time** can have the serial port open: close any terminal (`screen`) or other
  NanoVNA program first.
- **Use a direct USB port.** Through some hubs the analyzer can drop off USB.

## Layout

| Crate | What it does |
|---|---|
| `crates/vna-core` | Finding the device, the console protocol, SWR / impedance / bandwidth maths, Touchstone, band presets |
| `crates/app` | The egui window; a background thread owns the USB connection |

## Not done yet

Firmware backup, flash and verify (dfu-util's job today); calibration backup; remote control of the
touch screen; signing and notarising for sharing the app.

## License

MIT: see [LICENSE](LICENSE).
