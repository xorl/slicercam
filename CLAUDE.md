# SlicerCam

CNC CAM laid out like a 3D-printer slicer (Rust, egui), for GRBL, FluidNC, gSender and ncSender. One binary: the app, and `slicercam mcp` (an MCP server on stdio used for headless checks).

## Where things are

The files are big: grep for the function, then read only that range (`sed -n a,bp`). Don't read whole files.

| File | What's in it |
|---|---|
| `src/main.rs` | `App` struct and its `ui()` loop; `Project` (the .scjob format); `Model` (part, xforms, holes); `Stock`; `Sliced` and `Up`; `slice_job` (plans every setup and posts G-code); loading, autosave, `job_key` |
| `src/cam.rs` | The planner: `Heightmap`, `Cutter` (drop-cutter), `plan()` and every op (rough rings, face, waterline, finish rows, drill, bore, chamfer, contour); `Setup` (planner settings, incl. `region` mask); `Face`; `views`/`advise`; tabs |
| `src/setups.rs` | Side setups: `Frame` (stock frame to a face-up frame), `openings()` scan, `propose()`, `prepare()`, `Stage` |
| `src/jobs.rs` | Job tabs: `job_state!` lists every per-job field; `Job`, `with_job`, `switch_to`, tabs behind polled in `tabs_behind` |
| `src/sim.rs` | Preview sim (top/bottom heightmaps, side maps, surface-nets solid), playback bar, turn reminder, export dialog |
| `src/tools.rs` | Machines, tools, cutting data; `resolve()` (ops to passes), `auto_ops()`, `side_ops()`, `corner_tool()`; `from_gcode()` reads speeds and feeds back out of old programs |
| `src/io.rs` | Model loading (STL; STEP etc. via SolidCraft engine), hole features, `post()` G-code with arc fitting |
| `src/steps.rs` | The CAM workspace's four steps (Import, Setup, Paths, Export) over the view: step bar, each step's list and card, Make paths; `look()` finds top faces, pockets, steps, outside walls, round holes, countersinks and rounded inside corners from a mesh's triangles (`areas()` is its areas, `circle()` the shared circle fit); the tight-corner choice card |
| `src/commands.rs` | The command bar under the view: the commands, matching, Ctrl/Cmd+K |
| `src/ops_ui.rs` | Cutting steps list, op editor, sides and setups, which-way-up card |
| `src/workspace.rs` | Top bar, tool rail, 3D view overlays, status bar |
| `src/device.rs` | Machine page: connect, jog, run, wizard, camera, gSender, ncSender |
| `src/sender.rs` | GRBL/FluidNC streaming (own thread per connection), gSender watch |
| `src/ncsender.rs` | ncSender: WebSocket watch, job upload, start, stop |
| `src/pathcache.rs` | Toolpaths kept between sessions, keyed by `job_key` |
| `src/mcp.rs` | MCP tools (`slice` takes `two_sided`, `side_setups`, `ops`, `tabs`, `pace`...) |
| others | `home.rs` home screen, `library.rs` materials/tool library window (and its Read old G-code dialogs), `settings.rs`, `theme.rs` (colours, painter icons, `RENAMED` maps old theme ids to their new names, the Saira fonts in `assets/fonts`), `view.rs`, `camera.rs`, `space_mouse.rs` |

Adding a per-job field to `App`: add it to `job_state!` in `jobs.rs` too, or it will be shared by every tab.

## Rules

- **Never run `cargo fmt` or rustfmt.** The code is hand-formatted in a wide, single-line style. Match the code around it.
- Comments and UI text are plain prose sentences in the same voice as the existing ones. Doc comments say what, not how.
- The egui font has no emoji: ✕ ✓ ⧉ ↳ render as boxes. Use plain text or draw with `theme::Icon`.
- Edit files with the Edit tool or a Python script. Never rewrite sources with PowerShell 5.1 (it double-encodes UTF-8).
- The UI's look and names are SlicerCam's own. Don't name or copy other products in code, UI, commits or PRs.
- Values the user or a file didn't give stay empty. Never invent cutting data.

## Build and test

- cargo is in `$USERPROFILE/.cargo/bin` (Bash: `export PATH="$USERPROFILE/.cargo/bin:$PATH"`).
- While working: `cargo test` (about 10 s to run once built).
- Avoid plain `cargo build` (debug). It builds every dependency a second time and takes over 10 minutes.
- At the end of a task: one `cargo build --release`, so `target/release/slicercam.exe` is current for the user to try. If the exe is locked, the app is open: ask the user to close it.
- To check planner changes on real jobs, use the `check-toolpaths` skill.

## Workflow

- Commit, push or open PRs only when asked. One branch per PR, off `main`, and the user merges.
- Commit and PR text ends with the attribution lines the session gives.
- Releases: see the `release` skill.
