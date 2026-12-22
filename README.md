# SlicerCam

CAM for GRBL and FluidNC CNC routers, laid out like a 3D-printer slicer. Open a model, set the stock and how it's held, pick cutting steps (or let it plan them from your tools), check the toolpaths in a stock-removal preview, then save the G-code or send it to the machine.

It runs on Windows and macOS (Apple silicon). Linux may build from source but isn't tested.

## Download

Installers are on the [Releases](https://github.com/xorl/slicercam/releases) page.

- **Windows:** run the `-setup.exe`, or the `.msi` if you prefer. SmartScreen may warn about an unknown publisher: click **More info → Run anyway**.
- **macOS:** open the `.dmg` and drag SlicerCam to Applications. The app isn't notarized, so the first launch is blocked: open System Settings → Privacy & Security and click **Open Anyway**.

## What it does

- **Opens** STL, STEP, IGES, OBJ, 3MF and glTF models, 2D DXF outlines, and whole-setup STEP files (part, stock and vise in one file).
- **Job tabs:** open several jobs at once, each in its own tab on its own machine, and run them side by side. A machine connected in one tab is taken for the others; tabs behind keep calculating, opening and running.
- **Prepare:** place, turn, scale, mirror and array the part. Set the stock, and hold it in simple vise jaws or your own vise model.
- **Cutting steps:** facing, roughing, wall contours, 3D finishing, drilling, helical boring, countersinks and a cutout with tabs. Auto plan picks them from the part and the tools you have.
- **Roughing in rings,** one stepover at a time (half the tool at most unless you set more), climb milling. It spirals into material instead of plunging. Each pocket is cut to its floor before moving on, and the feed slows where the tool meets extra material.
- **Setups:** a scan finds holes and openings running sideways through the part and cuts them first, with a side of the stock up, while it is still a block; then the top, and the bottom for two-sided jobs. Holes too long for your tools are cut from both ends. You can reorder, add or drop setups and their steps; the preview turns the stock between them, and the job pauses (M0) so you can re-zero.
- **Tool and material libraries,** with imports from Fusion 360 and CamCraft tool libraries.
- **Preview:** a stock-removal simulation with a warning when a rapid would hit stock.
- **G-code** for GRBL 1.1 and FluidNC, with arcs: one file with `M6` tool changes (for gSender and ncSender), or one file per tool.
- **Machine:** connect over USB, FluidNC Wi-Fi, gSender or ncSender (with its remote control turned on). Jog, zero, probe, run and resume a job from a line. Watch it through an RTSP or ONVIF network camera.

## Before you cut

SlicerCam hasn't been proven on many machines yet. Check every program in the preview and run new programs in the air above the stock first. Its output is your responsibility.

## Build from source

You need:

- **Rust**, installed with [rustup](https://rustup.rs). The repository pins the Rust version in `rust-toolchain.toml`, and rustup fetches it on the first build.
- **Windows:** the Visual Studio C++ build tools. rustup's installer offers them; otherwise install "Desktop development with C++" from the Visual Studio Build Tools.
- **macOS:** the Xcode command line tools: `xcode-select --install`.

Then clone the repository and run the build script for your system:

```sh
git clone https://github.com/xorl/slicercam.git
cd slicercam
```

| | Build | Build and start | Make installers |
|---|---|---|---|
| **Windows** | double-click `build.cmd`, or run `build.cmd` | `build.cmd -Run` | `build.cmd -Installer` |
| **macOS, Linux** | `scripts/build.sh` | `scripts/build.sh --run` | `scripts/build.sh --installer` (macOS only) |

The app is built to `target/release/slicercam` (`slicercam.exe` on Windows). The first build compiles more than 600 crates and takes a while. Later builds take under a minute.

To build by hand, run `cargo build --release`.

### Installers

The installer option uses [cargo-packager](https://github.com/crabnebula-dev/cargo-packager), which the scripts install if it's missing. On Windows it makes `-setup.exe` and `.msi` installers, and on macOS a `.dmg`, all in `target/packages`.

The installers bundle a small ffmpeg for the camera, built from pinned, checksum-verified source by `scripts/build-ffmpeg.sh`:

- **macOS:** the script builds it for you.
- **Windows:** ffmpeg is cross-compiled on Linux or WSL with `bash scripts/build-ffmpeg.sh x86_64-pc-windows-msvc`. You can also copy any `ffmpeg.exe` to `binaries/ffmpeg-x86_64-pc-windows-msvc.exe` instead.

The release installers are built the same way by `.github/workflows/release.yml`.

### The camera in a source build

A source build doesn't include ffmpeg. Put `ffmpeg` on your `PATH`, or set its path under **Settings**.

## Headless use

`slicercam mcp` runs SlicerCam without its window. It acts as a [Model Context Protocol](https://modelcontextprotocol.io) server on standard input and output, so an AI assistant or a script can use it. Its tools:

- **`slice`:** turns a model into G-code for a machine and material, either with the cutting steps given or planned from the part.
- **Machines and tools:** `list_machines`, `add_machine`, `add_tool`, `set_cutting`, `remove_tool` and `import_tool_library` manage the machines and their tool libraries.

## Project layout

| Path | What it is |
|---|---|
| `src/cam.rs` | The planner: heightmaps, roughing, finishing, drilling, contours, tabs |
| `src/io.rs` | Model import and the G-code writer |
| `src/sim.rs` | The stock-removal preview and the save dialog |
| `src/main.rs`, `src/workspace.rs`, `src/ops_ui.rs`, `src/home.rs` | The app and the Prepare tab |
| `src/device.rs`, `src/sender.rs`, `src/camera.rs` | The Machine tab: connection, streaming jobs, the camera |
| `src/tools.rs`, `src/library.rs` | Machines, tool libraries and cutting data |
| `src/mcp.rs` | Headless mode |
| `scripts/` | Build scripts, the ffmpeg build, and the third-party notices generator |

Run the tests with `cargo test --release`.

## Licence

SlicerCam is licensed under either the [MIT](LICENSE-MIT) or the [Apache 2.0](LICENSE-APACHE) licence, at your option. `THIRD_PARTY_NOTICES.txt` lists every bundled component and its licence, including FFmpeg (LGPL-2.1) in the installers.
