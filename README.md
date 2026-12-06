<img width="400" alt="incredicalculator_logo" src="https://github.com/user-attachments/assets/4236fc38-b98f-4808-875f-66e30cfe82cc" />
<br>
<img width="800" alt="w screen on compressed" src="https://github.com/user-attachments/assets/a2241203-1344-4080-a58c-f3509413bc73" />

## [Visit the website](https://jiink.github.io/incredicalculator/)

The Incredicalculator is a programmer's calculator. It allows you to perform integer and bitwise math using decimal, hexadecimal, and binary inputs. It also features several "applets" useful for calculator tasks, such as calculating aspect ratios. Full-size mechanical keys make button presses much more reliable and comfortable than those on popular calculators. Additionally, custom applet development is very easy thanks to an accurate PC simulator.

This is intended to be firmware for a specific board (the Incredicalculator hardware), but the software is easily portable and can be used in the browser. To find out more about the hardware, visit the website linked above.

## Installing the firmware

1. Go to the latest [Release](https://github.com/jiink/incredicalculator/releases) and download the file ending in `.uf2`
2. Plug your Incredicalculator into your PC via a USB cable.
3. Make sure the power switch is in the OFF position.
4. While holding down the SUPER button, turn the calculator's power switch into the ON position.
5. A hard drive should show up on your computer. This is just like installing UF2 firmware onto Raspberry Pi Pico or any other RP2040/RP2350 projects through USB.
6. Drag and drop the UF2 file into that hard drive.
7. The calculator should receive the firmware and reboot by itself. 

## Things U gotta know

Press Super and Shift together (in either order) to open or close the apps menu.

<img width="457" alt="image" src="https://github.com/user-attachments/assets/3b830da7-403a-49b0-82c5-b716e7f24bfe" />

## Building

To build the project:
- Do NOT run `cargo build` in the project's root directory. You will get misled by weird errors. Instead you must first pick whether you want to build the PC program, the RP2350 program, or the browser build.
    - To build the PC program from the project's root directory, run `cargo build --manifest-path incredicalculator_pc/Cargo.toml`
    - To build the RP program from the project's root directory, run `cargo build --release --manifest-path incredicalculator_rp/Cargo.toml --target thumbv8m.main-none-eabihf`
    - To build the browser version, run `rustup target add wasm32-unknown-unknown` once, then `cargo build --target wasm32-unknown-unknown --manifest-path incredicalculator_web/Cargo.toml`
    - Or just cd into the respective subdirectory and run cargo build

To run the RP2350 project:
- `cd incredicalculator_rp && cargo run --release`

To run the PC simulator:
- `cd incredicalculator_pc && cargo run`

To enter ROM BOOTSEL mode, hold Super while powering on or resetting the RP2350. 

To run the browser build:
- Use a wasm-capable Rust toolchain and build the web crate from its directory: `cd incredicalculator_web && wasm-pack build --target web --out-dir pkg`
- With the `wasm32-unknown-unknown` target installed, `cd incredicalculator_web && cargo build` also builds for WebAssembly; the web directory's Cargo config selects that target by default.
- On Windows with this project's Rust 1.89 toolchain, install the compatible wasm-pack version with `cargo install --locked --version 0.13.1 wasm-pack` if it is not already available. (`wasm-pack` 0.15.0 requires Rust 1.91 even with `--locked`.) Make sure Python 3 is on `PATH`.
- The easiest way to launch it is:
  - `cd incredicalculator_web && ./start-browser.sh`
  - On Windows, run `incredicalculator_web\start-browser.bat` from the project root.
  - then open `http://127.0.0.1:8000` in a browser
  - if that port is busy, the launcher will kill the stale process and retry automatically; you can override it with `PORT=4173 ./start-browser.sh`
  - On Windows, set a different port with `set PORT=4173` before running `incredicalculator_web\start-browser.bat`.
- The script will build the wasm bundle if needed, then start a local static server for the page.

### Vector graphics format

Both compiled apps and scripted apps use a vector graphics format called "vitmaps".

See here for authoring vitmaps: https://github.com/jiink/vitmap-tools

### To get a .uf2 file:
- cd into incredicalculator_rp and run `cargo uf2` (needs picotool on `PATH`)
- grab the uf2 file from target/thumbv8m.main-none-eabihf/release

### Debugging

See `incredicalculator_rp/.cargo/config.toml`

To debug the RP firmware in VS Code with a debug probe, install the probe-rs Debugger extension (`probe-rs.probe-rs-debugger`), then use one of the `incredicalculator_rp` configurations in `.vscode/launch.json`: "flash" builds, flashes and runs the firmware, and "Attach" connects to firmware already running on the chip. The extension only debugs one core per session, so both configurations debug core 0. To debug core 1 instead, change `"coreIndex"` to `1`.

## Nightly builds

The very latest UF2 is always at https://github.com/jiink/incredicalculator/releases/download/nightly/incredicalculator_rp.uf2.

## AI disclaimer

To be honest, the whole "scripting" thing is highly slopcoded. 

Other highly "vibe coded" aspects include the website, musical apps, the bitwise expression parsing, and the firmware's sleep behavior and audio inter-core stuff and USB device behavior and flash storage system.
