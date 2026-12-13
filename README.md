# DipStick Companion

A desktop app for macOS, Windows and Linux, for a NanoVNA running
[DipStick](https://github.com/HamRadioDude/NanoVNA-DipStick) (or stock NanoVNA-D). Plug the
analyzer in with a USB data cable and it connects by itself.

![DipStick Companion on a NanoVNA-H4: a UHF antenna's SWR from 390 to 480 MHz over a faded reference sweep, with the trim advisor saying shorten 6.5% for a 435 MHz target](docs/screenshot-70cm.jpg)

*A UHF antenna on a NanoVNA-H4. The band sweep was frozen as the reference (grey), then swept again
wider (red). For a 435 MHz target (green), the trim advisor says to shorten it by 6.5%: an element
16.4 long now should be cut to 15.3.*

- **Sweep** any band preset or range, once or live (about five sweeps a second at 101 points on an H4)
- **Charts:** SWR (with the 2:1 line), Smith (with the 2:1 circle), R + jX, return loss
- **Marker:** click or drag on a chart; shows frequency, SWR, impedance and return loss.
  Best SWR and the 2:1 bandwidth are worked out for you
- **Before and after:** freeze a sweep as a faded reference, trim the antenna, and sweep again over it;
  shows how far the dip moved and whether the SWR got better
- **Trim advisor:** set a target frequency (the band centre by default) and it says how much to shorten
  or lengthen, as DipStick does, and the length to cut to if you enter the length now. Also shows where
  X = 0, which isn't always where the SWR is lowest
- **Screenshot** of the analyzer's screen (turned upright for DipStick's portrait layout), saved as PNG
- **Export** the sweep as a Touchstone `.s1p` file
- **Battery** voltage, read every 15 seconds

It talks to the firmware's USB console (`info`, `scan_bin`, `capture`, `vbat`, `resume`):
nothing on the analyzer needs to change.

## Install

Download the file for your system from [Releases](../../releases)
(or, for the latest build, from the newest run on the [Actions](../../actions) page):

| System | File | Notes |
|---|---|---|
| macOS (Apple silicon) | `DipStick-Companion-macos-arm64.zip` | Unzip and open the app. It isn't notarised yet: the first time, right-click it and choose **Open** |
| Windows 10/11 (64-bit) | `DipStick-Companion-windows-x64.zip` | Unzip and run `DipStick Companion.exe`. Windows provides the USB driver itself; SmartScreen may ask you to confirm the first run |
| Debian, Ubuntu, Mint… (x86-64) | `dipstick-companion_*.deb` | `sudo apt install ./dipstick-companion_*.deb`. Installs the udev rule below for you |
| Other Linux (x86-64) | `dipstick-companion-linux-x86_64.tar.gz` | Unpack, install `70-nanovna.rules` as below, run `dipstick-companion` |

### Linux: USB access

Two things can get in the way on Linux, and the included udev rule fixes both:

- **Permission:** the analyzer's port (`/dev/ttyACM0`) normally needs the `dialout` group (`uucp` on Arch).
  The rule lets the logged-in user open it instead.
- **ModemManager** sends modem commands to new USB serial devices for a few seconds after they're
  plugged in, which can scramble the analyzer's console. The rule tells it to leave the analyzer alone.

The `.deb` installs it. Otherwise:

```bash
sudo cp packaging/linux/70-nanovna.rules /etc/udev/rules.d/
```

```bash
sudo udevadm control --reload-rules && sudo udevadm trigger
```

Then unplug the analyzer and plug it back in.

## Build and run

Needs Rust (`rustup`, stable). On Linux, also the X11/Wayland development packages
(Debian/Ubuntu: `sudo apt install libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev`).

```bash
cargo run --release -p dipstick-companion
```

To make `dist/DipStick Companion.app` (unsigned, for your own Mac):

```bash
scripts/bundle.sh
```

A Linux `.deb` (needs `cargo install cargo-deb`):

```bash
cargo build --release && cargo deb -p dipstick-companion --no-build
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
- **Tested on hardware:** macOS with a NanoVNA-H4 (DT-1.16). Windows and Linux are built and
  unit-tested in CI but not yet tried with an analyzer plugged in: reports welcome as issues.

## Layout

| Crate | What it does |
|---|---|
| `crates/vna-core` | Finding the device, the console protocol, SWR / impedance / bandwidth maths, Touchstone, band presets |
| `crates/app` | The egui window; a background thread owns the USB connection |

## Continuous integration

Every push to `main` and every pull request is checked (format, clippy, tests) and packaged on
macOS, Windows and Linux; the packages are attached to the run. Pushing a tag such as `v0.2.0`
also publishes them as a GitHub release.

## Not done yet

Firmware backup, flash and verify (dfu-util's job today); calibration backup; remote control of the
touch screen; signing and notarising (macOS, Windows); Linux on ARM and an Intel Mac build.

## License

MIT: see [LICENSE](LICENSE).
