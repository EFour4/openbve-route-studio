# openBVE 3D Route & Asset Studio

**English** · [繁體中文（香港）](README.zh-Hant.md) · Author [rtxrwomsiaddon](https://www.facebook.com/rtxrwomsiaddon/)

![Rust](https://img.shields.io/badge/Rust-1.96%2B-934b25)
![Platforms](https://img.shields.io/badge/Windows%20%C2%B7%20macOS%20%C2%B7%20Linux-wgpu-126687)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-34794b)](#license)

Explore, edit and preview openBVE routes in a native bilingual 3D editor.
Inspect assets, lay out track, test platform doors and compare services on a
time–distance diagram. Review the changed source lines before saving.

> [!WARNING]
> **Early release. Expect bugs.** Work on a copy of your route and shared assets.
> [Report a bug in GitHub Issues](https://github.com/EFour4/openbve-route-studio/issues/new).
> Include the Studio version or commit, OS, GPU, steps to reproduce, and expected and actual results.
> **Help → Copy diagnostics** can help. Remove private paths and share only files you have permission to distribute.

## System requirements

| Component | What you need |
| --- | --- |
| Desktop | Windows x64, macOS on Apple Silicon or Intel, or Linux x64 with X11 or Wayland. Mac and Linux builds are experimental. |
| Graphics | A wgpu-compatible adapter and driver. Use Vulkan or Direct3D 12 on Windows, Metal on macOS, or Vulkan on Linux. The editor and offscreen rendering both require a working adapter. |
| Display | The window minimum is 1080 × 680 logical points. A 1600 × 900 workspace at 100% scale gives the docks and viewport more room. |
| Memory and storage | Allow space for route packs, textures, backups and converted copies. Requirements depend on the route. No minimum RAM or VRAM has been measured. |
| Content | Supply your own route and its Object, Sound and train libraries. Install a CJK font for Traditional Chinese. Rust is only needed when building from source. |

## Milestone status

**[Download v5.0.0](https://github.com/EFour4/openbve-route-studio/releases/tag/v5.0.0)** · [Local mesh and animation editing](#milestone-5--local-asset-editing) · [48 MCP tools and six resources on main](#inspect-preview-and-save)

| Platform | Package and launch |
| --- | --- |
| Windows x64 | Extract `windows-x64.zip` and run `bve-editor.exe`. |
| macOS | Choose `macos-arm64.zip` for Apple Silicon or `macos-x64.zip` for Intel. Extract and open `openBVE Route Studio.app`. The bundle is ad hoc signed and lacks Apple notarization. macOS may block it. |
| Linux x64 | Extract `linux-x64.tar.gz`, open the extracted directory and run `./bve-editor`. Use a Vulkan driver with X11 or Wayland. |

Each filename starts with `openBVE-Route-Studio-v5.0.0-`. The release provides SHA-256 checksums.
The desktop and real-route GPU checks ran on Windows. The Mac and Linux builds are experimental.
For Traditional Chinese on Linux, install Noto Sans CJK. When the editor cannot find a supported CJK font it opens in English.
Use **File → Open route…** to load your own CSV or RW route. Content packs are separate downloads.

[Previous Windows release v4.2.1](https://github.com/EFour4/openbve-route-studio/releases/tag/v4.2.1) · [Next station announcements](#next-station-announcements) · [MCP examples](#mcp-examples)

| Milestone | Scope | Status |
| --- | --- | --- |
| M1 | Route syntax and track geometry | Verified |
| M2 | Lossless route editing, asset formats and mesh operations | Verified |
| M3–M3.2.3 | 3D viewport, picking, rail joints, lighting, route browser and legacy CSV diagnostics | Verified |
| M4 | Placement tools, signalling, beacon payloads and undo history | Verified |
| M4.1 | Authoring workspaces, playback, import, splines and traffic | Verified |
| [M4.2.1](#milestone-421) | Rigid instancing, curve previews, turnouts, texture recovery, timetable, diagnostics and MCP | Verified |
| [M5](#milestone-5--local-asset-editing) | Local mesh, UV, normal, colour-key and animation editing, asset reload and MCP inspection | Verified on Windows |

[Build](#build-and-run) · [Studio Console](#studio-console-and-terminal) ·
[MCP setup](#connect-an-mcp-client) · [Verification](#verification) ·
[Route results](#real-route-checks) · [Known limitations](#scope-notes-and-known-limitations)

## Build and run

Use stable Rust 1.96+ and a current graphics driver. On Windows install the MSVC target, Visual Studio
Build Tools with Desktop development with C++ and the Windows SDK.
The editor and GPU tests need a wgpu adapter. Install Traditional Chinese
supplemental fonts if the system lacks Microsoft JhengHei. On macOS install Xcode Command Line Tools.
For Ubuntu, see the [native build dependencies](.github/workflows/release.yml).
The CLI inside the Mac bundle is `Contents/MacOS/bve-editor`.

```powershell
cargo build --release --locked
cargo run --release -p bve-editor
cargo run --release -p bve-editor -- --route "path/to/route.csv" --headless-check
```

Start the editor with the first two commands. The third runs a separate
offscreen check after you replace the example path with a local CSV.
Use **File → Open route…** to load a CSV or RW route. Route and train libraries are supplied separately.

## On main since v5.0.0

The following changes are in source builds. The v5.0.0 downloads still contain the original layout and 44 MCP tools.

### In-app tutorial

Press **F1** or choose **Help → Tutorial**. In the opening route chooser, **Tutorial** starts the first lesson. Follow the three numbered steps in the bottom panel, choose any of the 20 lessons from the list, or use **Current tool** to jump to a related lesson. Drag the top edge to resize the panel. **F1** hides it and preserves your place for this session.

For a first exercise, open a route and choose **Move an object and undo**. Select a free object, press **F**, then **W**, and drag an axis. Press **Ctrl+Z** to restore the position. The tutorial uses the open document. Practice edits are real, so use **Save a copy…** for work you want to keep.

![Moving an object with the tutorial open](docs/tutorial.png)

### Workspace and Outliner

Use the chevrons at the top of the tool shelf to switch between icons and labels. Hover an icon to see the action and shortcut. Save your choice in **Edit → Preferences → Interface**. **T** still hides the whole shelf.
The left dock switches between the route, asset catalogue and importer. Choose **Spline** for its controls. The turntable fits inside the dock. Drag the dividers to resize either dock.

**Edit → Preferences** (**Ctrl+,**) opens a movable, resizable window by default. Choose **Dock right** to use the Inspector area or **Float** to bring the Inspector back. Choose **Apply & save preferences** to remember the layout.

In **Route Outliner**, select **All entities** or a category such as free objects, walls, poles, rails, platforms or stops. Search the entire category by name, command or model path. **Nearby** uses distance from the last track-follow location. The list only draws the visible rows.

![Docked asset preview and floating Preferences](docs/workspace-docks.png)

### Editing for openBVE 1.14.1.4

These tools are on **main**. The v5.0.0 download predates them. See the [command list and preview limits](docs/openbve-compatibility.md).

- **Track & Traffic → Track commands** edits 77 active command names including aliases. Try `Fog`, enter its range and colour, then preview and apply. Move along the track to check the fog. Use **Ctrl+Z** to undo.
- **Track & Traffic → Route commands** edits 70 declarations including units, starting direction, train settings, structure references and cycles. Convert legacy RW to a CSV copy first.
- **File → Train & route files** edits XML, CFG, DAT, AI, animated, CSV and B3D text. Select a field or edit the source, apply it and save a new copy. Update references separately.
- The timetable supports TFO intervals, appearance limits and passing speeds. **Tab** adds animation scaling, damping and sound fields, plus CSV/B3D lighting, second UVs and signs. Test the saved copy in openBVE for runtime effects.

### Graphics settings

In **Edit → Preferences → Graphics**, check the active GPU and API. Save and restart after changing the API. Windows offers DirectX 12 and Vulkan, Linux offers Vulkan, and macOS uses Metal. **Auto** is the default. Scene detail sets a 1.5, 3 or 6 km draw distance. Use **Overlays** for finer control.

![Graphics preferences on Windows with the optional DLSS build](docs/graphics-en.png)

**Native** is the default. Choose Quality, Balanced or Performance for each upscaler. Editing a local mesh and exporting PNGs use native resolution.

- **FSR 1.0** scales and sharpens a single frame. **FSR 3.1** combines samples from successive frames using the [sp-fidelity Rust/WGSL port](https://github.com/stevepryde/sp-fidelity). It requires GPU subgroup operations and compatible texture formats. DirectX 12 also needs Shader Model 6 and DXC. If unavailable, try Vulkan or FSR 1.0.
- **DLSS 4.5 SR · M** requires the optional build below. It requests NVIDIA Preset M for all three quality settings. The driver can override that request. Both temporal upscalers use camera motion vectors, so moving objects can leave trails.
- **FSR 3.1 Frame Generation** is experimental and off by default. It uses optical flow to insert one intermediate frame between two rendered camera views, with any upscaler or Native. It adds latency and can smear edges. It pauses during editing, playback, loading and camera cuts. The editor draws its UI separately. NVIDIA Multi Frame Generation is unavailable.

[RTX 5070 Ti comparison and reproduction steps](docs/graphics-benchmark.md) · At Sha Tin, Native was fastest and DLSS Quality came closest to the supersampled reference. Frame generation reduced throughput in both test scenes.

<details>
<summary>Build with DLSS Super Resolution on x86-64 Windows or Linux</summary>

Use a supported RTX GPU and Vulkan. Install [NVIDIA SDK 310.5.3](https://github.com/NVIDIA/DLSS/tree/v310.5.3), the Vulkan SDK and libclang. Set `DLSS_SDK` and `VULKAN_SDK` to their SDK roots. Follow the [binding build and distribution instructions](https://docs.rs/crate/dlss_wgpu/4.0.0) and NVIDIA licence.

Use Python 3 to run the wrapper below. It stages SDK headers and link libraries under `target/ngx-preset-m`. A plain Cargo build with `--features dlss` uses the driver's default model selection.

```sh
python tools/dlss45.py build --locked --release -p bve-editor --features dlss
```

Place `lib/Windows_x86_64/rel/nvngx_dlss.dll` or `lib/Linux_x86_64/rel/libnvidia-ngx-dlss.so.310.5.3` from the SDK beside the executable. The repository contains no NVIDIA binaries. Only the Windows build was tested locally.

</details>

### Convert a legacy BVE route

1. Open an old `.rw` file with `[Object]` and `[Railway]` or `[Track]` sections. Choose **File → Convert legacy BVE route…**. You can also choose a file directly from this command.
2. Check the on-disk preview, station count, missing assets and warnings. Unsaved changes in the editor are excluded.
3. Choose **Save new CSV…** for a UTF-8 copy. Use a writable `Railway/Route` folder outside protected UserData, with the corresponding `Object` and `Sound` folders beside `Route`. The converter leaves the original untouched and does not copy assets or overwrite files. Reopen the CSV to check the scene before using it.

MCP `convert_legacy_route` previews a `path`. Supply `output_path` only to create a new CSV. This converts legacy RW notation. BVE5 scenarios are unsupported. The RW introduction becomes CSV comments and will not appear as a description in the simulator. In the KCR East Rail v2.5 test, Studio loaded 33.15 km and 12 stations. `Tr`, `Marker` and `Pattern` are preserved without simulation. The [openBVE editing inventory](docs/openbve-compatibility.md) lists supported commands and remaining preview limits.

![KCR East Rail and the RW conversion preview](docs/legacy-route.png)

**Architecture** — `bve-core` maintains the lossless route syntax tree and
track geometry. `bve-formats` reads meshes, materials and animation formulas.
`bve-mesh-ops` builds profiles and lofts. `bve-fidelity` handles temporal FSR upscaling and frame generation. `bve-editor` connects editing tools,
CPU picking and a camera-relative wgpu renderer through eframe.

## Milestone 5 — Local asset editing

Open a route and select a placed model. Press **Tab** or choose **Enter mesh
editing (Tab)** in the Inspector. The camera orbits the selected placement
while the surrounding route remains visible. The asset palette also has an **Enter mesh editing** button for declared objects. Press **Tab** again to return.
The mesh editor keeps up to 64 undo steps separate from route history.
A continuous drag counts as one step. Use **Ctrl+Z** to undo and **Ctrl+Y**
to redo. Leaving with unsaved changes prompts you to keep editing or discard them.

### Edit a static mesh

![Editing the Sha Tin station sign and checking its UVs](docs/m5-tab-mesh-uv-editor.png)

1. Press **1** for vertices, **2** for faces or **3** for submeshes.
   Click or drag a box in the viewport. Hold **Shift** to toggle items.
   **Ctrl+A** selects the current type, **Alt+A** clears it and **F** centres the camera.
   Use **Command** for Ctrl-based mesh shortcuts on macOS.
   Choose **W** to move, **E** to rotate or **R** to scale, then drag a coloured
   axis in local coordinates. **Esc** cancels the gesture.
2. Turn on **Show normals** to check face directions. Under **Faces & normals**,
   flip faces, rebuild normals or toggle two-sided faces (`AddFace2` / `Face2`).
   **Add geometry** appends a box, plane or cylinder with the dimensions you choose.
3. To add detail to a straight rail or wall, select the long quads and use
   **Subdivide along Z**. A 25 m quad with **Max Z spacing** set to 2.5 m
   becomes ten equal strips with interpolated UVs. Use 1 m for 25 strips.
4. Under **Builder material**, set the day texture relative to the model and
   apply the path. Adjust diffuse RGBA, emissive RGB, blending and glow.
   Click a texture pixel to use its exact RGB as the transparent colour key.
   **Ctrl+wheel** zooms, right-drag pans and the lower edge resizes the preview.
5. In **UV mapping**, offset or scale existing UVs, project along X, Y or Z,
   or use **Box UV**. Check the wireframe over the image. Shared vertices can
   store only one UV each, so the last projected face determines their UVs.

### Edit an animated assembly

![Previewing a passenger information display at Sha Tin](docs/m5-animated-formula-editor.png)

Open an `.animated` placement. Select an `[Object]` or `[Include]` block in
**Assembly** and drag a translation axis to position it. For an object, edit
the state mesh list, refresh interval and formula. The formula panel displays
the current result or the error location. Use the test bench to vary inputs,
force a state or return to automatic selection. **TrackFollower** previews use
a straight local +Z track. Apply or discard pending fields before saving.

### Choose what to save

- **Save asset** (**Ctrl+S**) updates the shared asset. Check the number of references and
  review the diff first. The editor keeps the first `.bak` for each overwritten
  file, checks for external changes and reloads affected assets after saving.
- **Save as…** writes a copy and keeps the original open. Choose CSV, B3D,
  OBJ with MTL, or text X for a static model. To edit a binary X model,
  save it under a new name. X output is always text.
  Assemblies stay in `.animated` format. Choose a destination outside
  protected `UserData` for a working copy.
- **Save new and replace placement…** applies to a single `Track.FreeObj`. Choose
  an unused filename in the route's Object library. The editor saves the
  asset, adds a structure definition and redirects that placement. Save the
  route separately to persist the reference. Route undo restores the old
  reference and leaves the new file on disk.

## Milestone 4.2.1

[Tai Wai](docs/m4_2_1-tmldn-taw.png) · [Platform exit](docs/m4_2_1-tmldn-smooth-viaduct.png) ·
[River viaduct](docs/m4_2_1-tmldn-river.png) · [Sha Tin PIDS](docs/m4_2_1-ver2022-sht-textures.png) ·
[Lok Ma Chau](docs/m4_2_1-ver2022-lmc.png) · [Whampoa](docs/m4_2_1-kwun-tong.png)

- **Edit → Preferences → Interface** changes language and scales the OS DPI
  by 75–200%. **Q** selects, **W/E/G** move, rotate or slide along a rail.
  **T** toggles the labelled tool shelf. Open the simulation drawer above
  the status strip for time, doors, distance, speed and signal controls.
- Rails, walls and dikes share source geometry across blocks. Each block
  follows the 3D chord of its own rail. For edited curves, **平滑直軌彎度預覽**
  in the overlay menu optionally bends existing vertices on symmetric,
  block-length Rail 0 meshes in the vertex shader. A mesh with only end
  vertices stays straight. Picking, saved geometry and secondary rails stay
  on the chord. Range edits of at least 75 m ease curvature and grade by default.
- **Crossover** starts on the main line. Click a start block, then a secondary
  rail at least 50 m ahead. Adjust the block mileages and target in the guide.
  The green ribbon shows the design path. Apply once and undo with **Ctrl+Z**.
  The solver fits native constant-radius blocks to a smooth offset, adjusts
  secondary rail offsets and projects FreeObj poses back into their local frames.
  Native blocks have fixed arc length. Exact longitudinal coincidence of every
  point on different radii is not generally possible. Inspect joints, especially
  where rail IDs end or change, and review the diff before saving.
- Select an animated placement or open its turntable to inspect formula inputs.
  Cycle doors and pages independently of the main clock. Reset individual inputs
  to return to simulation values. Automatic doors use nearby scheduled station
  stops and AI dwell periods within 325 m on the matching rail. Explicit test
  inputs take precedence.
- **Timetable & Traffic** fills the central workspace. Use **切換為浮動視窗**
  to float it over the route or **填滿工作區** to dock again. Drag the splitter
  to balance the graph and table. Use Ctrl+wheel to zoom, drag an axis to
  scale it, or pan with the middle or right button.
- Click a train line or pick a [service](docs/m4_2_1-timetable-tfo-selector.png)
  to open its waypoints. The [graph filter and 班次 selector](docs/m4_2_1-timetable-cbtc-names.png)
  show the XML filename without its extension. The service number
  distinguishes trains sharing an XML file. Hover over a dropdown entry
  for its route reference. Applying an edit preserves the other trains in that file.
  The [stop and timetable page](docs/m4_2_1-timetable-tfo-stops.png) previews
  day and night images and shows the original CSV command on hover.

### Next station announcements

Open **Timetable & Traffic → Next station announcements** (時間表與 AI 列車 → 下一站廣播).
This fifth tab edits active `Track.Announce` and `Track.AnnounceAll` commands.
Station arrival and departure sounds are separate. Commented-out cues stay
in the source. The editor changes the references and trigger points. Listen
to the result in openBVE.

For example, the East Rail TGMT-EX Lok Ma Chau → Hung Hom route
(`ver2022 R.csv`) loads its active announcements through
`$Include` from `RInfo_LMC-HUH2.csv`. The `.announce` lines in the main
file are comments. Use `list_announcements` to check each cue's source file
and line number.

1. Choose **New announcement** or select an existing cue. Set the **Next
   station** and **Distance before station** in metres. For example, 300 m
   before a station at 27,000 m places the cue at 26,700 m. Alternatively,
   choose **Absolute mileage** or **Use camera position**.
2. Choose **Browse sounds…** or enter a path relative to `Railway/Sound`.
   Set **Reference speed** in km/h. Zero keeps playback pitch fixed. Select
   **All cars** when creating an `AnnounceAll` cue. Existing commands retain
   their original variant.
3. Use **View in 3D** to check the location. Choose **Insert announcement**,
   **Apply changes** or **Delete announcement**. Use **Reset draft** to
   discard pending input. Applied changes share the route's undo history.
   Review the diff with **Ctrl+S** before saving.

### Studio Console and Terminal

Press **F12** or **Ctrl + backtick**, or choose **Window → Terminal** (視窗 → 終端機),
to open a separate terminal in the route directory or, if no route is open,
the editor's working directory. Windows uses Command Prompt, macOS uses
Terminal and Linux uses an installed terminal emulator. Unix terminals use
`/bin/bash`. The welcome message shows the route, mileage and MCP status.

Type `studio help` in that window to list editor commands. For example, on East Rail
`studio station SHT` focuses Sha Tin, `studio tp 27000` moves the camera to 27 km
and `studio status` reads the current selection, camera and load counts.
The `studio` command talks only to the editor that opened the window, through a
session-specific loopback connection. It works with the MCP bridge disabled.
Closing the editor ends this connection. Open a fresh terminal after restarting.

Other commands run in the system shell. Neither MCP nor the Studio command
language can launch a shell. The editor's UserData protection applies to
editor writes. It cannot protect files modified by programs you run in CMD or Bash.

**Ctrl+Shift+L** opens **Window → Studio Console** (視窗 → Studio 主控台).
Drag its upper border to resize it. The [console and full timetable](docs/m4_2_1-terminal-mcp-timetable.png)
can stay visible together.

- **Live Log** (即時日誌) shows the most recent 4,096 entries. Filter by severity
  or subsystem, search text, or copy the filtered lines. Clear affects only
  this view. Click a source link to inspect its line and jump to the mapped
  mileage when available. Changed source lines are flagged.
- **Studio REPL** (Studio 指令台) accepts the commands below. Use Tab for
  completion and ↑/↓ for history. Quote paths containing spaces.

| Task | Command |
| --- | --- |
| Help and diagnostics | `help`, `status`, `warnings [limit]`, `inspect-block 27000` |
| Route | `open "F:\Routes\My Route.csv"`, `reload` |
| Camera and selection | `tp 27000 [rail]`, `station SHT`, `select FreeObj 123` |
| Simulation | `set-time 10:54:42`, `play`, `pause` |
| Viewport and history | `snap "F:\Screenshots\SHT.png"`, `undo`, `redo` |

Positions are in metres. Use the scene entity ID from `inspect-block` for
selection. Choose a new PNG filename in an existing directory.

### Logs and diagnostics

GUI, headless checks and direct MCP sessions write UTC timestamps to
`session-YYYYMMDD-HHMMSS.log` and `latest.log`. By default, the editor looks
for `APPDATA`, `XDG_STATE_HOME` and `HOME` in that order and creates
`openBVE Studio/logs` under the first directory specified. If none is set,
it uses the system temporary directory as the base.
The ten newest automatic sessions are retained. **Help**, **Preferences →
System & MCP** and **Studio Console** provide **開啟日誌檔** and **複製診斷報告**.
Reports include local paths, startup and GPU details, and up to 100 recent entries.
Review them before sharing.

```powershell
.\target\release\bve-editor.exe --log-level debug --log-file ".\target\studio.log"
```

`--log-file` appends to the named session file and creates a fresh sibling
`latest.log`. Reserve `latest.log` and the automatic `session-…` naming
pattern for the logger. Other custom names are outside rotation. The default
level is `info`. Other choices are `trace`, `debug`, `warn` and `error`.
Warnings and errors are flushed immediately. The live proxy uses the GUI log
unless a proxy log path is supplied.

### Connect an MCP client

Build with `cargo build --release -p bve-editor`. The client starts the
executable over [MCP stdio](https://modelcontextprotocol.io/specification/2024-11-05/basic/transports).
Each UTF-8 line on stdout is JSON-RPC. The server negotiates
[2025-03-26](https://modelcontextprotocol.io/specification/2025-03-26/basic/lifecycle)
or 2024-11-05. After `initialize`, send `notifications/initialized` before
listing tools or reading resources.

- **Independent workspace** uses `--mcp`. Add `--route` and an absolute
  CSV path to load a route at startup. A wgpu adapter is required.
  Asset search and capture wait for decoding. Closing stdin ends the session.
- **Live desktop** uses `--mcp --connect-gui`. In the GUI open **Edit →
  Preferences → System & MCP** (編輯 → 偏好設定 → 系統與 MCP), then enable
  **啟用即時 MCP 橋接**. Default address is `127.0.0.1:19527`. For a custom
  port add `"--mcp-port", "19528"` to the client arguments and set the same
  port in Preferences. Only the port is saved. The bridge starts disabled.
  Local processes can issue domain calls while it is enabled, so use it on
  a trusted computer and turn it off when finished. The loopback port is a
  private proxy transport. Configure the client to start the executable.

#### [Codex](https://developers.openai.com/codex/mcp/) · `~/.codex/config.toml`

```toml
[mcp_servers.openbve]
command = 'F:\openBVE\target\release\bve-editor.exe'
args = ["--mcp", "--connect-gui"]
startup_timeout_sec = 60
tool_timeout_sec = 240
```

#### [Claude Code](https://code.claude.com/docs/en/mcp) · `.mcp.json` and [Cursor](https://cursor.com/docs/context/mcp) · `.cursor/mcp.json`

```json
{
  "mcpServers": {
    "openbve": {
      "command": "F:\\openBVE\\target\\release\\bve-editor.exe",
      "args": ["--mcp", "--connect-gui"]
    }
  }
}
```

Change the executable path for another checkout. For direct mode use
`["--mcp"]` or `["--mcp", "--route", "F:/Routes/demo.csv"]` in either client.

#### Inspect, preview and save

The current workspace exposes **48 tools and six resources**.
The URIs are `bve://logs/latest`, `bve://route/summary`, `bve://route/warnings`,
`bve://route/stations`, `bve://editor/selection` and `bve://asset/reload`.

For live asset changes, connect to the GUI bridge and send `resources/subscribe`
with `{"uri":"bve://asset/reload"}`. On `notifications/resources/updated`,
call `resources/read` with the same URI to retrieve the latest revision,
saved path and affected asset count. Local mesh and assembly edits stay in
the GUI. MCP clients can inspect them with `inspect_asset_mesh`.

| Tools | Arguments and results |
| --- | --- |
| `get_editor_status`, `open_route`, `reload` | Read selection, native camera, GPU and stream progress. Pass `path` to open. Opening and reloading refuse to discard unsaved changes. |
| `get_recent_logs`, `list_route_warnings` | Optional `limit`. Logs also accept `level` and `keyword`. |
| `get_diagnostics`, `jump_to_source` | Read the diagnostic report or jump to a loaded source by exact `file` and one-based `line`. |
| `get_route_settings`, `edit_route_settings` | Read units, gauge, block length, cant and section modes, lighting, object visibility, rail sound mappings and signal speeds. Use `edit_route_command` for visibility, sounds and signal speeds. Change gauge, block length, modes or lighting. |
| `query_track_frame`, `teleport_camera` | Pass `track_pos` in metres. Query returns native f64 pose, radius, pitch, cant and active rails. Teleport accepts an optional `rail`. |
| `inspect_block_entities` | Pass inclusive `start_m` and `end_m` for scene entities and source commands. |
| `select_entity`, `clear_selection`, `pick_viewport` | Select by scene entity `id`, clear the Inspector, or pick a pixel using `x`, `y`, `width` and `height`. A miss clears the selection. |
| `set_camera` | Choose `mode` from `free`, `orbit`, `cab`, `chase`, `focus` (selection) or `station` (name). Free and orbit positions use native left-handed metres and angles in degrees. |
| `convert_legacy_route` | Preview an RW file with `path` or write a new openBVE CSV with `output_path`. |
| `configure_view`, `configure_workspace` | Adjust `upscaling` (native, fsr (3.1), fsr1, dlss), `quality` (quality, balanced, performance), `frame_gen`, draw distance, exposure, overlays or layers. Switch workspace, timetable tab, console, snapping or Outliner settings. Changes apply to this session. |
| `set_playback`, `animation_bench`, `preview_signal` | Set time, play state, speed or doors. Override a selected animation's inputs. Preview an `aspect` on a zero-based `section`, using 0 to reset the aspect. |
| `get_timetable`, `edit_timetable` | Inspect schedules, stop points, train directives and services. Apply an array of `edits` as one transaction. |
| `edit_train_service` | Insert, update or duplicate a TrackFollowingObject (TFO) service. `remove_reference` removes the route's entire XML reference, including all services using that reference. |
| `list_announcements` | List active cues with `node_id`, `sound`, `track_pos`, `speed_kph`, `all_cars` and `next_station`. |
| `edit_announcement` | Preview or commit an `insert`, `update` or `delete` action. Updates and deletions require a cue's `node_id`. |
| `inspect_asset_mesh` | Pass an asset `path` or a scene entity `id`. Omit both for the open local draft or current selection. Returns geometry, materials, source lines and colour keys for meshes, or an assembly summary for animations. |
| `search_assets` | Filter decoded and missing meshes and textures by `keyword`, `missing_only` and `limit`. |
| `list_object_declarations`, `register_object` | Filter Structure entries by `kind` and `keyword`, page with `offset` and `limit`, or register an existing Object library `path` as a new FreeObj. |
| `preview_object_import` | Inspect a static model, open the temporary turntable in live mode and optionally return CSV or B3D text. |
| `convert_object_pack` | Convert and re-parse a model. Supplying `output_dir` immediately creates a new pack with `model.b3d` or `model.csv` and sidecar textures. |
| `list_route_commands`, `edit_route_command` | Inspect declarations and schemas. Insert by `kind`, or update or delete by `node_id`. Supply `indices` and `arguments` separately. |
| `edit_companion_fields` | Supply `format` and `source` to list fields. Add `index` and `value` to get the patched text. No file access. |
| `list_track_tools`, `edit_track_command` | Discover supported commands and fields. Insert by `kind` and `track_pos` or update, duplicate or delete by `node_id`. |
| `edit_alignment`, `create_crossover` | Edit an alignment range or fit a crossover to `target_rail` over whole blocks. |
| `edit_spline_run` | Preview or commit a FreeObj, Wall, Dike, Pole or Rail run. Loft returns a preview of the local mesh slices. |
| `capture_viewport_png` | Render the current camera or supply `track_pos` and optional `rail` for a cab view. Set `width` and `height` from 1 to 4,096 pixels. Provide a new `path` to save the full PNG. Without a path the result is a base64 PNG thumbnail up to 480×270. Set `thumbnail: true` to get both. |
| `decode_or_pack_beacon` | Pass a 32-bit `payload`, optional `schema` array of fields with `name`, `lsb`, `msb`, optional `scale`, `offset`, `labels`, and optional `values` keyed by field name. |
| `apply_route_cst_edit`, `undo`, `redo` | Preview a numeric Track argument edit or commit to the shared undo stack. |
| `review_changes`, `save_route_copy` | Inspect all pending diffs and companion names. Save to a new directory at `path` outside protected UserData. Includes and referenced TFO XML must fit inside the route package. |

The client can request the installed build's schemas with `tools/list`.
In live mode, wait for `route.streaming` to be `false` before capturing.
Logs, warnings and asset searches default to 100 results and accept a
`limit` up to 4,096.

For a route edit, inspect a small range first. Use the returned **command node ID**
and a zero-based argument index. For a Curve command the first argument is
the radius. Replace the example ID with the one from the current document.

```json
{"name":"apply_route_cst_edit","arguments":{"node_id":17,"argument_index":0,"value":400,"dry_run":true}}
```

Review the returned diff. Repeat with `dry_run: false` to commit in memory.
Use **Ctrl+Z** in the GUI or the `undo` tool to reverse it. Only an explicit
`save_route_copy` writes route files. It leaves the active document and
original files in place. Finish pending Inspector, service or announcement
drafts first. Review all pending changes with `review_changes`.

MCP cannot run shell commands, launch Blender, disable the UserData lock,
write arbitrary files or overwrite a route. In addition to a new route copy,
you can explicitly request a new viewport PNG or an object pack outside
protected UserData. Studio maintains its own logs
and temporary previews. Changing the view or workspace through MCP does
not automatically save GUI preferences.

For a new announcement, use a route station name and optional `before_m`,
or pass an absolute `track_pos` instead. Replace the example sound with a
file under the route's `Railway/Sound` folder. The optional `speed_kph`
sets the reference speed. Use `all_cars` only when inserting.

```json
{"name":"edit_announcement","arguments":{"action":"insert","station":"SHT","before_m":300,"sound":"announcements/SHT.wav","speed_kph":0,"all_cars":true,"dry_run":true}}
```

The default is a dry run. Review the diff before setting `dry_run` to
`false`. Run `list_announcements` again after moving a cue to get its
current node ID.

#### MCP examples

Each example shows the `params` object for one `tools/call` request.
Replace the sample paths, IDs and mileages with values from your route.
Route edits default to a dry run. Camera, playback and workspace controls
take effect immediately. Object pack exports are separate from route history.

**1. Timetable**

Use `get_timetable` to check the station order. This shifts arrivals and departures by 45 seconds from the third station onward. Other batch actions include `estimate` and `generate_pretrain`. Insert, update or delete individual `station`, `stop`, `pretrain`, `interval`, `folder`, `day` or `night` entries using `kind` and `action`. To update a specific interval, supply its zero-based `interval_index` alongside `node_id`.

```json
{"name":"edit_timetable","arguments":{"edits":[{"action":"shift","start_index":2,"seconds":45}],"dry_run":true}}
```

**2. AI train**

Choose a zero-based `service_index` from `get_timetable`. Duplicate a service with a new start time while keeping its consist and waypoints. A supplied `service.stops` array replaces the full waypoint list. Use `update` to revise one service within a shared XML file.

```json
{"name":"edit_train_service","arguments":{"action":"duplicate","service_index":0,"service":{"start":"10:42:30"},"dry_run":true}}
```

**3. Object import and export**

Convert an unencrypted OMSI O3D model and verify the result by parsing it again.
`units` accepts `m`, `cm` or `mm`. Use `flip_z` only if an extra reflection is
needed. `mesh_format` defaults to `b3d` and also accepts `csv`. Without
`output_dir` the result includes `mesh_text` up to 512 KiB. Larger outputs
set `inline_limit_exceeded`. For a pack with textures, add
`"output_dir":"F:/Models/ShelterPack"`. Its parent folder must already exist
and the destination must be new. For a temporary preview of a model such as
a static 3DS, use `preview_object_import` instead.

```json
{"name":"convert_object_pack","arguments":{"path":"F:/Models/shelter.o3d","units":"m","mesh_format":"b3d"}}
```

**4. Object placement**

Find a FreeObj ID with `list_object_declarations`. To use a new model already in `Railway/Object`, commit `register_object` first. The example places the object 2 m to the right of rail 0 with 20° yaw. Use `list_track_tools` for the other fields and `inspect_block_entities` to find the new node after committing.

```json
{"name":"edit_track_command","arguments":{"action":"insert","kind":"FreeObj","track_pos":25,"fields":{"rail":0,"structure":7,"x":2,"yaw":20},"dry_run":true}}
```

**5. Animation**

Pause at a known time with the doors open, then call `capture_viewport_png`. Use `doors` set to `auto` to restore scheduled behaviour. To test a specific animated placement, select it and call `animation_bench` with no arguments, then use the returned `names` in `variables`. Send `reset` set to `true` to remove overrides. Playback advances on live GUI frames only. Direct mode renders static frames.

```json
{"name":"set_playback","arguments":{"time":"10:54:42","playing":false,"doors":"open","speed_kph":0}}
```

**6. Route settings**

Read `get_route_settings` first. This previews a 1,435 mm gauge and signed cant. Other settings include `block_length_m`, `simplified_sections`, RGB triplets `ambient` and `diffuse`, and `light_direction` as pitch and yaw in degrees.

```json
{"name":"edit_route_settings","arguments":{"gauge_mm":1435,"signed_cant":true,"dry_run":true}}
```

**7. Track transition**

Align both endpoints to the route's block grid. On a 25 m grid this previews four blocks with a 300 m radius, 20 mm cant and 5‰ grade. Use `hard` set to `true` to skip easing. For a crossover, call `create_crossover` with `start_m`, `end_m` and an active secondary `target_rail`. Check the rail IDs with `query_track_frame` first.

```json
{"name":"edit_alignment","arguments":{"start_m":25,"end_m":125,"radius":300,"cant":20,"pitch":5,"hard":false,"dry_run":true}}
```

**8. Spline and loft**

Place a FreeObj every 5 m with a gradual lateral offset. For Wall, Dike, Pole or Rail runs supply the matching `structure_id`. Only FreeObj and Pole take `step_m`. For a preview-only loft, use `kind` set to `loft`, omit `structure_id` and choose `profile` from `box`, `trough`, `barrier`, `slab`, `platform` or 3–64 `x,y` pairs separated by semicolons. Each preview spans at most 2,000 m and 512 slices. Optional `mesh_format` returns local mesh text within the shared 512 KiB limit.

```json
{"name":"edit_spline_run","arguments":{"kind":"freeobj","start_m":25,"end_m":125,"rail":0,"structure_id":7,"step_m":5,"x0":2,"x1":3,"tangent":true,"dry_run":true}}
```

### Draw distance and performance

In **Layout → Overlays → Draw distance** (路線佈局 → 疊加層 → 繪製距離)
use the first slider on the second toolbar. The default is 3,000 m with
a 500–15,000 m range. The full timetable hides the 3D toolbar.
The renderer tests 3D bounds against the camera frustum and distance limit,
and culls back faces of single-sided meshes. Occlusion culling of entire
objects is not implemented. The draw distance stays unchanged during playback.

### Verification

**Main branch · 17 December 2026.** On Windows the workspace suite passed 537 tests with eight skipped by default. Separate MCP runs covered all 48 tools and six resources over stdio and the GUI bridge (229 and 228 requests respectively). On an RTX 5070 Ti, KCR East Rail v2.5 loaded all 181 assets with zero wgpu validation errors. Studio produced identical track frames and 1280 × 720 PNGs from the original RW and the exported CSV at 9.7 and 32.6 km. These checks cover Studio playback geometry only. Verify the converted route in openBVE before distributing it.

**Milestone 5** was checked on Windows with an RTX 5070 Ti using Vulkan.
The workspace suite passed 498 tests with five opt-in tests or examples skipped.
The separate MCP runs exercised all 44 tools and six resources over both stdio
and the GUI bridge (160 requests each). The external Studio client and both
Sha Tin captures also passed separately.
The local editor test drives Tab, all three gizmos, Escape, UV sampling, pixel-level
undo and redo, CSV and B3D saves, and reversible FreeObj replacement in a temporary
railway. The animation tests cover syntax errors, original encoding and byte-exact
undo. The read-only East Rail, TMLDN and Kwun Tong checks passed with zero wgpu
validation errors. Kwun Tong reported 17 asset warnings including missing source textures.

Set `BVE_EAST` to the East Rail ver2022 R route and `BVE_SMOKE_EXE` to the built
editor. Run `cargo test -p bve-editor --lib capture_m5 -- --ignored` for the two
Sha Tin captures or `cargo test -p bve-editor --lib external_studio_commands -- --ignored`
to check the desktop client without starting a system shell.

The Windows check for v4.2.1 on **2026-12-17** used Rust 1.98.1.
Formatting, Clippy, documentation and the release build passed.
**468 tests passed**, with zero failures and three exclusions by default.
The optional loopback MCP test passed separately. The screenshot test was
also run separately on the 22-service CBTC route. The remaining exclusion
is a lofting example. Earlier milestones report their own build results.

The v4.2.1 [MCP smoke test](crates/bve-editor/tests/mcp_smoke.py) exercised
all 43 tools and five resources then available through stdio and the isolated GUI bridge.
It checked that saving to an existing folder fails. A separate Save As test
on the Lo Wu → Admiralty CBTC route reopened a fresh copy and checked an
announcement, Sha Tin dwell time, AI train start time and ambient light.
All 22 services matched the edited session. The original route package's
132 CSV and XML files retained their SHA-256 hashes.

Of 120 locally sampled OMSI 2 models, 114 imported through MCP. Six encrypted
O3D files were rejected. Five plaintext O3D models were also converted to
both CSV and B3D, parsed again and checked for missing texture references.
No game content is bundled.

A separate [read-only library check](#m323--legacy-csv-loading-and-diagnostics)
loaded and integrated **562 CSV files**, including standalone fragments.
All **1,341** comparisons of route and include files with their original
bytes passed. The parser reported 22,381 warnings across the library.

Run these checks in PowerShell from the workspace root. The optional MCP
checks require Python 3 and a built editor.

```powershell
cargo build --release --locked -p bve-editor
$env:BVE_SMOKE_EXE = (Resolve-Path target/release/bve-editor.exe).Path
python crates/bve-editor/tests/mcp_smoke.py $env:BVE_SMOKE_EXE
cargo test -p bve-editor --lib all_tools_over_gui_bridge -- --ignored --nocapture
```

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
$env:RUSTDOCFLAGS = '-D warnings'
cargo doc --workspace --no-deps
cargo build --release --locked -p bve-editor
```

Run `cargo test -p bve-editor --test mcp_stdio` for the executable's JSON-RPC
handshake, resources, route editing, copy, undo and capture. Run
`cargo test -p bve-editor --lib repl_and_gui_dispatch_share_history` for
the shared Studio and bridge controls. Automated tests check terminal
shortcut handling without starting a shell. To check the Windows launch
manually, press F12 in the editor and confirm a new Command Prompt opens.

On the East Rail fixture, the in-memory turnout test applies the
22,675–22,750 m swap, rebuilds the scene, checks the FreeObj count and
undoes the transaction. Set `BVE_EAST_RAIL_ROUTE` to your local copy of the
2024 TGMT-EX **Lo Wu → Admiralty** route (`東鐵線南行 (羅湖→金鐘).csv`)
to include it in `cargo test --workspace`. The joint checks rely on that
branch's platform and tunnel placements. For screenshots, `BVE_EAST` uses
**Lok Ma Chau → Hung Hom** (`東鐵線南行 (落馬洲→紅磡) ver2022 R.csv`).
The synthetic tests also check 50, 75 and 100 m turnouts with a changing
offset, grade, curve and rotated FreeObj.

### Real-route checks

The release `--headless-check` runs used Vulkan on an RTX 5070 Ti with a
1600×900 target and a 3,000 m draw distance. All planned jobs completed.
All four runs had zero failed asset jobs, texture decode failures and wgpu
validation errors. Route diagnostics include unsupported commands kept in the CST.

| Route | Completed jobs | Uploaded textures | TFO services | Route diagnostics | Startup |
| --- | ---: | ---: | ---: | ---: | ---: |
| East Rail, Lok Ma Chau → Hung Hom ver2022 R | 1,381 / 1,381 | 4,279 | 19 | 247 | 123.3 ms |
| East Rail, Lo Wu → Admiralty CBTC | 1,471 / 1,471 | 3,835 | 22 | 257 | 128.8 ms |
| TMLDN 20144 | 2,957 / 2,957 | 7,581 | 36 | 505 | 312.6 ms |
| Kwun Tong Line (2016) | 324 / 324 | 986 | 0 | 205 | 32.5 ms |

Startup measures parsing, scene planning and the first skeleton frame with
the GPU already initialized. Background asset loading continues afterward.
TMLDN exceeded the 200 ms startup target. Service counts come from the
separate timetable capture runs.

Kwun Tong also reports 17 missing texture references on its C-Train models.
These references have no matching file in the route pack. The loader keeps
the diagnostic and avoids substituting artwork from other rolling stock.

Set `BVE_EAST` to the Lok Ma Chau CSV, `BVE_TML` to `TMLDN 20144.csv` and
`BVE_KW` to `Kwun Tong Line(2016).csv`. Run
`cargo test --release -p bve-editor --lib capture_real -- --ignored --nocapture`
to refresh the screenshots in `docs/`. Only configured routes run. With no
fixture paths set, this test can pass without loading a route. Check the
output for the expected job and service counts. The routes are read-only.

With `BVE_EAST` set, the test checks for checkerboard draws at Sha Tin and
Lok Ma Chau, selects the second service and exercises the live bridge with
the console and timetable visible. Optionally set
`BVE_CBTC` to `東鐵線南行 (羅湖→金鐘) [CBTC移動閉塞前車跟馳].csv` to verify
that selecting YH0147 in the graph filter displays it in both controls.

### Viewport benchmarks

These uncapped offscreen measurements are from the M4.2.1 performance
pass (`fd01780`). Display refresh, streaming and scene complexity affect
interactive frame rates. The moving test measures the full workspace with playback
active. The camera advances 0.35 m per frame. Each run measures 120 frames
after 30 warm-up frames. The renderer now reuses instance batches and
skips redundant animation and picking work.

| Starting point | Before optimization | After optimization |
| --- | ---: | ---: |
| Sha Tin 27.047 km | 77.2 FPS | 108.1 FPS |
| Tai Wai 47.000 km | 64.0 FPS | 83.1 FPS |

The fixed-camera tests measure two different workloads.
Full redraws include culling, per-frame instance uploads and GPU rendering
at a fixed camera with the clock paused. The renderer reuses wgpu commands
when the draw list matches. Each sample uses 120 frames after 90 warm-up
frames. CPU time covers the renderer only. The paused workspace column
measures 60 complete egui frames compositing a retained 3D target.
It measures UI compositing speed while the viewport image stays unchanged.

| Location | Full redraw FPS | Mean CPU ms | Paused workspace FPS |
| --- | ---: | ---: | ---: |
| Tai Wai 46.850 km | 163.0 | 6.01 | 1,453.2 |
| Tai Wai 47.000 km | 147.7 | 6.63 | 1,165.0 |
| River viaduct 47.250 km | 189.6 | 5.15 | 1,322.6 |
| Sha Tin 27.047 km | 272.5 | 3.61 | 2,189.0 |
| Lok Ma Chau 0.340 km | 1,354.7 | 0.71 | 2,060.2 |
| Whampoa 0.840 km | 856.4 | 1.14 | 1,734.0 |

## Workspace layout

- `Cargo.toml` — workspace manifest, shared lints, and pinned dependency set.
- `.cargo/config.toml` — Windows `rust-lld` linker configuration for fast iteration.
- `crates/bve-core/` — route CST, lossless encodings, asset dictionaries, route domain
  models, exact openBVE block-grid integration, and the `f64` track spline.
- `crates/bve-formats/` — openBVE MeshBuilder `.csv`, `.b3d`, Wavefront `.obj`/`.mtl`,
  `.animated` documents/expressions, and colour-key texture processing.
- `crates/bve-mesh-ops/` — in-editor mesh operations and track-spline lofting.
- `crates/bve-fidelity/` — FSR 3.1 upscaling and optical flow interpolation for wgpu.
- `crates/bve-editor/` — native `eframe`/`egui` workspace with an offscreen `wgpu`
  route viewport, `f64` camera-relative-origin rendering, background asset streaming,
  CPU BVH picking, editing panels, logging, Studio commands, MCP and GPU checks.
- `crates/bve-core/examples/smoke_real_route.rs` — read-only real-route compatibility
  diagnostic CLI.

## Domain invariants enforced in M2

- **Native left-handed coordinates in the domain.** Positions use openBVE's
  `+X` right, `+Y` up, `+Z` forward convention. No renderer Z-flip or winding reversal
  exists in `bve-core`, `bve-formats`, or `bve-mesh-ops`. Wavefront `.obj` files are
  read and written in the same native coordinates openBVE uses by default. M3's
  renderer converts **only at the GPU boundary**: vertices/normals are mirrored once on
  upload (`z -> -z`, winding reversed), and each frame computes
  `M_rh_rel = S * T(-camera_lh) * M_lh_world * S` in `f64` before casting to `f32`.
- **`f64` geometry.** Spline integration, route frames, mesh vertices/normals/UVs, and
  lofting all use `f64` (`glam::DVec3`/`DVec2`). The route integration and 50 km loft
  tests verify sub-micrometre frame fidelity. Conversion to `f32` happens only at the
  GPU boundary, after subtracting the camera position in `f64`.
- **Lossless source preservation.** Route files keep byte-exact CSTs (BOM, terminators,
  comments, directives, unsupported commands) and their detected legacy encoding.
  `.animated` keeps raw lines, terminators, comments, unknown keys, `[Sound]` and
  `[StateChangeSound]` bodies, and its original encoding.
- **No `unsafe`, `.unwrap()`, or `.expect()`** in workspace code, including tests.
  `bve-editor` derives `bytemuck::Pod`/`Zeroable` for GPU structs without handwriting
  any `unsafe`. Libraries use `thiserror` with path/line diagnostics; the editor uses
  `anyhow::Result` where appropriate.

## Milestone 2 — Part A: `bve-core` boundary hardening

### Legacy route encoding round-trip

- `RouteDocument::load` auto-detects UTF-8 with or without BOM, Big5 / Big5-HKSCS, and
  Shift-JIS for the root route and every `$Include` file. `encoding_rs` provides the
  WHATWG codecs; `chardetng` plus strict-codec validation resolves Big5 versus Shift-JIS.
- Each loaded `CstFile` stores its detected `TextEncoding` (`file.encoding()`), including
  `Utf8` versus `Utf8Bom`. File/token spans remain UTF-8 byte spans in the rendered CST.
- `CstFile::render_bytes()` and `RouteDocument::save_file` / `save_all` write the original
  encoding. `save_file_utf8` / `save_all_utf8` and `encode_file(id, encoding)` are explicit
  exports. A legacy save that would need to replace an unrepresentable character returns
  `CoreError::Encoding` instead of corrupting bytes.
- `RouteLoadOptions { encoding, object_root, strict }` supports an explicit root encoding
  (`load_with_options`) and an explicit object root. Includes are auto-detected
  individually, matching openBVE's per-file encoding handling; nested includes also fall
  back to root-route-relative paths for real routes that rely on that layout.
- `$Chr(n)` expands Unicode scalar values after decoding and `Options.*` are parsed from
  decoded text — verified with Big5 and Shift-JIS routes and mixed-encoding includes.
- Measured on eight real legacy CSV routes (6 Big5, 1 UTF-8, 1 UTF-8 BOM) plus one `.rw`
  file preserved textually: every root file re-encodes **byte-for-byte identically** to its source.

### Asset dictionaries and path resolution

`RouteIndex::assets` exposes typed lookups for the tables openBVE routes use:

- `StructureKind`: `Rail`, `FreeObj`, `WallL`, `WallR`, `DikeL`, `DikeR`, `FormL`,
  `FormR`, `FormCL`, `FormCR`, `RoofL`, `RoofR`, `RoofCL`, `RoofCR`, `CrackL`, `CrackR`,
  `Ground`, `Beacon` and `Pole(RailIndex)`. The parser accepts both
  `.Rail(0) path` under `With Structure` and `Structure.Rail(0).Load path`.
  Pole tables use the number of additional rails and a structure index.
- Backgrounds from `Texture.Background(i)`, `Structure.Background(i)`/`Structure.Back(i)`,
  and indexed `Track.Back(i).Load` (plain `Track.Back 0` selection remains untouched in
  the CST).
  `Structure.Weather` is preserved outside the exposed dictionary set.
- `Signal(i).Load`: both `.animated` (mesh/animated signal) and legacy lamp-texture forms
  (`Signal(i).Load base; glow`), classified by `SignalAssetForm`; the optional glow path
  is resolved separately.
- `AssetEntry` keeps the authored path, resolved path, existence, signal classification,
  glow fields, and CST origin. Lookup uses `StructureId`, `SignalIndex`, or
  `BackgroundIndex`; `RouteIndex::resolve_*` returns existing paths directly.
- Resolution accepts `\` and `/`, collapses `.`/`..`, walks components case-insensitively
  on every platform (so Windows-authored casing resolves on Linux/macOS), tries
  `Railway/Object` roots before the route directory, discovers conventional object roots
  from the route location, and retries extensionless paths with `.b3d`, `.csv`,
  `.animated`, `.x`, then `.obj`.
- `AssetRoots::discover` walks parent directories from the route file and records both the
  sibling `Railway/Object` root and the `Railway/Sound` root. `RouteDocument::asset_roots()`
  exposes `object_roots()` and `sound_roots()` (the Sound roots are available for audio
  tooling; object tables resolve against Object roots and the route directory).
- Manual real-content check: across eight routes in the M2 sample, **7,550 of 7,614**
  declared asset entries resolved to real files; the two routes with missing entries
  still loaded without error and report `exists = false` with candidate paths.

### Exact openBVE block-grid integration

- `IntegrationMode::OpenBveBlock` is now the default. It reproduces the official
  `CsvRwRouteParser` block array and `TrackFollower`:
  - Commands snap to `floor(track_pos / block_length + 0.001)`. After stable
    mileage sorting, the last value for each field in a block wins. State
    carries forward. Pitch and curve radius are constant per block.
  - the reverse cant post-process (zero inherits previous, same-sign keeps larger
    magnitude, opposite signs average) is applied before sampling;
  - block boundaries use the official `c`/`h`/half-angle `a` closed forms; positions,
    arbitrary `follow()` queries and direction/cant interpolation are evaluated directly
    from the containing block start (zero-tangent cubic cant, block pitch);
  - `RouteIndex::integrate` applies the route's `Options.BlockLength` (default 25 m).
- `IntegrationMode::SmoothPchip` retains the M1 PCHIP profile as an explicit opt-in only.
- Independent reference parity tests (their expected values do not call production
  helpers) over 50 km with curves, pitch, cant, duplicates and non-block-aligned commands
  report maximum **lateral drift 3.7e-10 m** and **vertical drift 5.6e-10 m** over 62,002
  queries; boundaries agree to 3.7e-10 m in position. At sub-millimetre offsets the
  literal C# `sqrt(2r²(1−cos b))` chord loses digits (~1e-7 m longitudinal residual);
  production uses the algebraically identical stable half-angle chord inside a block
  while boundaries use the literal official expression.
- `Track.Height` stays a linearly interpolated ground reference (it does not add to world
  Y), as established in M1.

## Milestone 2 — Part B: `bve-formats`

### Shared mesh model and encodings

- `Mesh` = ordered `SubMesh` material batches. Each has `f64` vertices (position, normal,
  UV), convex polygon faces with a double-sided flag, one `Material`, and
  `BuilderProvenance` (source builder/material index, format, source path, line range).
- `Material` stores RGBA diffuse, RGB emissive, blend/glow settings, daytime/nighttime
  textures, exact RGB colour key, and OBJ-only emissive/opacity map paths.
- Text readers/writers share `text.rs`: auto-detected UTF-8/Big5/Shift-JIS for every
  asset format, original-encoding round-trip, and explicit-encoding export. Legacy
  unrepresentable characters are errors, never replacement characters. Real legacy
  assets saved as UTF-16LE/BE with a BOM are accepted on read (decoded to normal UTF-8
  text; writes use the requested output encoding).
- `Mesh::validate` checks finite attributes, polygon arity, and index bounds before writes.

### `.csv` MeshBuilder and `.b3d`

- Full builder execution in both syntaxes: `CreateMeshBuilder`/`[MeshBuilder]`,
  `AddVertex`/`Vertex`, `AddFace`/`Face`, `AddFace2`/`Face2`, `Cube`, `Cylinder`,
  `Translate[All]`, `Scale[All]`, `Rotate[All]`, `Shear[All]`, `Mirror[All]`,
  `SetColor`/`Color`, `SetEmissiveColor`/`EmissiveColor`, `SetBlendMode`/`BlendMode`,
  `LoadTexture`/`Load`, `SetDecalTransparentColor`/`Transparent`,
  `SetTextureCoordinates`/`Coordinates`, and `GenerateNormals`/`Normals`.
- CSV/B3D material commands affect every face in their current builder. Changing
  colour or emission retains the loaded texture, transparency and blend settings.
  Source builder boundaries survive parsing. The editor batches matching opaque
  materials within each mesh part for rendering.
- Transforms follow the official formulas: Rodrigues rotation (degrees, zero axis treated
  as `(1,0,0)`), inverse-transpose normals and winding reversal for negative-determinant
  scale, mirror flipping, and the quadratic shear map. `All` variants also transform
  previously closed builders.
- `Cube`/`Cylinder` reproduce openBVE's vertex/face layout, cap rules, sign handling and
  face order. `GenerateNormals`/`Normals` are an editor extension: area-weighted smooth
  normals over the faces present in the current builder (openBVE itself ignores the
  command; the original normals remain zero until generated).
- Writers emit canonical structured `.csv` or `.b3d`: one `CreateMeshBuilder` per
  submesh, material commands, explicit vertex normals, UVs, and `AddFace`/`AddFace2`
  (B3D `Face`/`Face2`). Transform state is baked, so a read→write→read cycle is
  semantically stable. CSV/B3D cannot express OBJ-only emissive/opacity texture maps;
  those fields are documented as not round-tripped through MeshBuilder formats.
- `parse_csv`/`parse_b3d` stay strict and report the first path:line problem. File
  readers (`read_csv`, `read_b3d`, `read_mesh_file`) retry with an internal compatibility
  pass for real legacy content that openBVE tolerates: VB6-style longest numeric prefix
  parsing (`25.2.` → 25.2), truncated vector/coordinate lists default to zero, invalid or
  out-of-range face indices skip that face, colour channels are clamped, and incomplete
  colour/transparency commands are ignored. The compatibility pass never weakens the
  strict diagnostic API.
- Tests cover CSV and B3D round-trips, Cube/Cylinder/cone and negative-height
  orientation, quarter-turn rotation, `All` transforms, negative scale, shear, mirror
  winding, material ordering, UV/normals and line-numbered malformed input, plus
  Big5/Shift-JIS round-trip and the legacy-compatible read path. A real-content sweep
  parsed **18,265 / 18,265** CSV/B3D files under `Railway/Object` using the file readers
  (1,348 needed the compatibility pass; strict parsing alone rejects those malformed
  legacy files), and **6,362 / 6,362** mesh files referenced by the eight large probe
  routes.

### Wavefront `.obj` + `.mtl`

- Reads `v`/`vt`/`vn`, 1-based and negative indices, all `f` index forms, and fans any
  polygon into triangles. `o`/`g` and `usemtl` split submeshes; provenance is retained.
  Missing normals receive per-corner geometric normals.
- MTL supports `newmtl`, `Kd`, `Ke`, `d`, legacy `Tr`, and `map_Kd`/`map_Ke`/`map_d`
  (`map_D`), with option-token and quote handling. `mtllib` handles multiple names,
  quoted/unquoted spaces, and case-insensitive lookup. Missing libraries/materials and
  invalid indices produce path + line diagnostics.
- Writes triangulated `.obj` + a sibling `<stem>.mtl` (or a supplied serialization pair),
  one `material_N` per submesh, unique `vn` for zero normal corners, and no handedness or
  UV flip. The header avoids exporter names that openBVE's heuristic would treat as a
  request to flip axes/winding. MTL-only loss of blend/glow/colour-key/night fields is
  documented.
- Verified native `+X`/`+Z` and face winding survive round-trip; multiple objects, mixed
  face forms, Unicode names, legacy encodings and zero-normal export are tested.

### `.animated` documents and formulas

- `AnimatedDocument` is a lossless line document with structured views:
  `[Include]` (`Position`, file list), `[Object]` (`Position`, `States`, all 13 supported
  `*Function` formulas with parsed `FunctionExpr` + source text, `RefreshRate`), and
  source-preserving blocks for `[Sound]`, `[StateChangeSound]`, unknown sections and
  leading comments. `FunctionKey` addresses each formula.
- Patchers rewrite only the selected value bytes (`set_object_position`,
  `set_object_states`, `set_object_refresh_rate`, `set_object_function`, generic
  `set_object_value`, `set_include_position`), preserving key casing, spacing, inline
  comments, terminators (CRLF/LF/CR/EOF), untouched lines and encoding. Missing keys are
  inserted at section end; all patches validate on a scratch copy and are atomic.
- RPN/`*Script` and legacy direction/damping keys are preserved raw and never validated as
  infix formulas. `.animated` also has a local UTF-16LE/BE-with-BOM fallback so 3 real
  UTF-16 assets load/save losslessly; UTF-16 is outside the required encoding set.
- `function.rs` provides `tokenize_function`, `parse_function`, `validate_function`, and
  `FunctionExpr::{evaluate, evaluate_zero, evaluate_state, evaluate_state_zero}` with
  `FunctionContext` variable overrides (including indexed variables and `pi`).
  - Infix operators follow openBVE precedence (`unary -`, `/`, `*`, `+ -`, comparisons,
    `!`, `&`, `^` as XOR, `|`) and functional notation (`Plus[...]`, `If[...]`, `Min[...]`,
    `Mod[...]`, `Power[...]`, …). All 36 documented functions are implemented.
  - Comparisons/logicals return `1`/`0`; non-finite/indeterminate results become `0`;
    divide/modulo/quotient by zero become `0`; `Power` and ties-to-even `Round` follow the
    documented rules; `If` evaluates only the selected branch.
  - The static evaluator defaults every variable to `0` (`Random` returns its minimum for
    deterministic static values), and state evaluation rounds ties-to-even and returns an
    index only for `0 <= index < state_count`.
  - Syntax errors carry byte position; animated parsing maps them to `FormatError::Parse`
    with exact file and 1-based line. Real-content validation parsed **3,283 / 3,283**
    `.animated` files (34,807 objects, 513 includes).

### Texture loader and exact colour-key cutout

- `load_texture` and `decode_texture` inspect file contents so a JPEG named
  `.png` can load correctly. Supported formats include PNG, BMP, JPEG, GIF
  (first frame), TGA, TIFF and a subset of DDS. Recovery paths handle some
  malformed BMP headers and PNG checksums. The output is top-left row-major
  **RGBA8** with a per-pixel `cutout_mask` (`255` opaque, `0` keyed) and a
  `uses_cutout` flag.
- `ColorKey(R,G,B)` is an exact byte comparison on RGB, ignoring alpha. Matching pixels
  get `Alpha = 0`; all other bytes, including existing PNG/GIF alpha, are untouched.
  `load_texture_with_key`, `load_texture_with_transparent`, and
  `apply_color_key_rgba`/`TextureImage::apply_color_key` expose the operation; applying
  the same key is idempotent. Replacing a different key is documented as non-reversible
  (previously keyed alpha cannot be restored). Tests cover misnamed files, legacy BMP and DDS,
  alpha preservation, channel-edge near misses, masks and error paths.

## Milestone 2 — Part C: `bve-mesh-ops`

### In-editor editing primitives

- `Selection` tracks explicit submesh, `FaceId`, and `VertexId` sets; selected submeshes
  imply their faces/vertices and selected faces imply their vertices. Every operation
  validates all indices before mutating.
- `translate`, `rotate` (axis + radians + pivot), and `scale` (pivot, inverse-transpose
  normals, negative-determinant winding reversal) transform exactly the selected
  geometry and leave everything else untouched.
- `face_normal` (Newell), `recompute_normals` (area-weighted smooth normals over selected
  submeshes/faces/vertex-adjacent faces, no double weighting), and `flip_faces` (reverse
  winding + negate referenced normals). `set_double_sided`/`toggle_double_sided` map to
  `AddFace` ↔ `AddFace2` serialization.
- UV editing: `offset_uv`, `scale_uv` (pivot), `set_uv`, `project_planar_uv` (exact
  X/Y/Z mappings), and `project_box_uv` (dominant-normal axis with orientation-aware
  mappings). Shared-vertex UV limitations are documented.
- Procedural primitives: `create_box` (24 verts / 6 quads, per-face flat normals and
  0..1 UVs), `create_plane` (XY plane, +Z front, optional double-sided), and
  `create_cylinder` (upright Y, smooth normals, seamless side UVs, optional cap fans).
  All carry `Generated` provenance and outward winding.
- 57 edit tests cover selection resolution, pivot math, normal transforms/reflection,
  normals/flip, both UV projections, primitives and validation errors.

### Track-spline lofting

- `LoftOptions::new(rail, start, end, profile, material)` plus `with_step`,
  `with_closed_profile`, `with_caps`, `with_double_sided`, `with_v_scale`, `with_name`.
  `profile` is `Vec<(Vec2, f32)>` where `Vec2 = glam::DVec2` is local `(x right, y up)` in
  the rail frame and the scalar is the profile `u` coordinate. Material carries texture
  information.
- `loft_track_spline(&TrackSpline, &LoftOptions)` samples start + `step` grid + end, plus
  openBVE block boundaries (default mode) or curvature-change samples (PCHIP mode), so
  the step really controls ring density while state breaks stay exact. Each ring uses
  `spline.follow` (rail 0) or `spline.secondary_rail_at` (any secondary rail); profile
  points map to `origin + side*x + up*y`, following exact curve, cant and pitch frames
  including secondary-rail offsets.
- Side quads use smooth analytic profile normals and per-profile-point `u`;
  `v = (track_pos − start) × v_scale`. Closed CCW profiles are expected for outward
  normals; open profiles run bottom→top and face right of the profile tangent. Optional
  start/end caps use dedicated vertices with ±direction normals, normalized 0..1 planar
  UVs, and fan triangulation (profiles must be convex/simple).
- Output is one `Generated` `SubMesh` in a `bve-formats::Mesh`, directly writable as
  `.obj` or `.csv`. Tests cover straight walls, curved + canted + pitched tubes, caps,
  secondary rails, sampling/step behavior, validation errors, OBJ and CSV export
  round-trips, and **50 km `f64` precision** (every ring vertex compared with the exact
  frame; coordinates exceed `f32` accuracy by a large margin).

## Milestone 3 — 3D viewport, `wgpu` renderer and CPU ray picking

`crates/bve-editor` is a native `eframe`/`egui` application with a real depth-tested
`wgpu` viewport, `f64` cameras and RTE transforms, background asset streaming, CPU BVH
picking, and the original read-only inspection tools. Milestone 4 adds editing to this viewport.

![Release GUI at LOW station: platform, canopy, running rails, track alignment overlay and station Inspector](docs/m3-low-station.png)

*Release build on the supplied MTR East Rail Line route, LOW station (4.275 km):
13,688 visible instances, 2,506 draw calls, ~82–88 FPS on the RTX 5070 Ti.*

### Launch

```powershell
cargo run --release -p bve-editor -- --route "path/to/route.csv"
```

Without `--route` the window opens the in-app **Open Route…** dialog; a route can also
be dropped onto the window. `--help` lists options. The headless GPU smoke check is:

```powershell
cargo run --release -p bve-editor -- --route "<same route.csv>" --headless-check --width 1280 --height 720
```

### Dependency discipline

- `eframe 0.35.0` with its `wgpu` backend is the only source of `wgpu`; the renderer
  imports `eframe::wgpu` (`egui_wgpu::wgpu`) directly. `cargo tree -p bve-editor -i wgpu`
  shows exactly **one** `wgpu v29.0.4`, and `cargo tree -p bve-editor -i glam` shows
  exactly one `glam v0.34.3` shared with `bve-core`, `bve-formats` and `bve-mesh-ops`.
  There is no standalone `wgpu` dependency.
- `glam 0.34` removed the old inherent `look_to_rh` / `perspective_rh` helpers; the
  camera uses their exact replacements `glam::dcamera::rh::view::look_to_mat4` and
  `glam::camera::rh::proj::directx::perspective` (right-handed, Y-up, NDC depth 0..1).
- No `.unwrap()`, `.expect()` or hand-written `unsafe` exists in `crates/bve-editor`;
  `bytemuck::Pod`/`Zeroable` are derived for GPU vertex/instance/uniform structs only.

### RTE and handedness

- Camera eye, forward/up/right basis, orbit target, `TrackSpline` followers and all
  placed world transforms stay in `f64` (`DVec3`/`DMat4`). No global `f32` world
  position is uploaded.
- Asset vertices are converted once at upload: `pos_rh = [x, y, -z]`,
  `normal_rh = [nx, ny, -nz]`, and triangle winding is reversed
  `[i0, i1, i2] -> [i0, i2, i1]`. Procedural geometry uses the same rule.
- Per frame, each visible instance matrix is computed in `f64` as
  `M_rh_rel = S * T(-camera_lh) * M_lh_world * S` (`S = diag(1, 1, -1)`) and only then
  cast to `Mat4` for the instance buffer. The GPU view is the rotation-only part of the
  camera view matrix, because instances are already camera-relative; the full world-space
  view-projection stays in the camera/picking API. A test verifies that the
  camera-relative path and the world-space `view_projection_rh` path agree in NDC at
  45 km (within f32 world-space precision).
- Unit tests cover right-hand curves (yaw `+90° -> +X`), positive pitch climbing
  (`+Z -> +Y`), cant roll preserving the track frame's up/side, view-space forward
  `-Z`, pixel-ray round-trips, and 45 km precision (`pixel_ray_roundtrip_at_45_km_is_sub_micrometre`).

### Renderer and streaming architecture

- **Pipelines:** eight instanced mesh pipelines — Opaque / Cutout / AlphaBlend /
  Additive × Single-sided (`FrontFace::Ccw`, `CullMode::Back`) / Double-sided
  (`AddFace2` -> `CullMode::None`). Cutout discards `alpha < 0.5` and writes depth;
  alpha-blended draws are depth-tested without depth writes and sorted far-to-near
  within each batch and by batch; additive draws use `One/One` with read-only depth.
  The WGSL shader supplies diffuse colour, emissive colour, texture sampling with
  repeating UVs, gamma-space ambient and directional lighting, and double-sided normal
  flipping via `front_facing`. Four additional rail variants resolve coplanar trackbeds
  in the opaque and cutout passes. The GPU uses reversed floating-point depth.
- **Batching and culling:** CPU view-frustum + nearest-point draw-distance culling
  (configurable 500–15,000 m, default 3,000 m) feeds instanced `draw_indexed` batches
  keyed by `(GpuMeshId, SubMeshPipelineKey)`. The full-route Track 0 alignment polyline
  and the selected-entity wireframe AABB are rendered as always-visible overlays; the
  grid is depth-tested and toggleable.
- **Textures:** deduplicated by `(canonical_path, Option<TransparentColorKey>)`; exact
  RGB colour keys are applied with `bve-formats`; untextured geometry binds a 1x1 white
  texture and missing/failed textures bind a generated checkerboard. A corrupt or
  missing real texture therefore never blocks geometry rendering.
- **Scene coverage:** `Track.FreeObj`; 25 m block `Rail` structures on primary and
  secondary rails (with a procedural two-rail ribbon fallback, or overlay when toggled);
  `WallL/R`, `DikeL/R`, `FormL/R/CL/CR`, `RoofL/R/CL/CR`, `CrackL/R`, and `Ground`
  blocks, poles and preview `.animated` assemblies (recursive `[Include]`, `[Object]`,
  `StateFunction` state selection, translation, rotation and texture shifts) for all
  `SigF` assets and referenced objects; procedural 3D markers for every `Beacon`
  (on-rail balise boxes, including `StructureIndex == -1`), `SigF`, `FunctionalSignal`,
  `Section` block gates, `Limit`, `Stop`, and `Sta`.
  `Track.Ground` and `Track.Crack` use the active, expanded commands in
  `RouteIndex`, including conditions and include offsets. Ground persists, while each crack
  spans its authored block and uses a procedural slab only if the asset is unresolved.
- **Startup path:** route load, spline integration, scene planning and the skeleton
  frame (full-route alignment + procedural rails/markers, no meshes) happen
  synchronously; asset parsing then runs on a background `rayon` pool and results are
  delivered over crossbeam channels. GPU uploads are progressive with a ~6 ms/frame
  budget. In `bve-core`, case-insensitive asset resolution now caches directory
  listings for the duration of one dictionary build, deduplicates dictionary entries
  through a hash map instead of an O(n²) scan, and avoids both a redundant metadata
  stat and `GetFullPathName` on absolute candidates. That reduced resolution of the
  route's 1,703 asset declarations from ~300 ms (uncached walk) to ~30 ms and brought
  the measured release skeleton path to ~140 ms.
- **Original M3 asset scale:** 1,446 background jobs produce 59,553 GPU meshes
  and 3,832 uploaded textures; 1,111,793 triangles are loaded (more than the 2,275
  referenced source files because `.animated` assemblies expand to multiple states and
  submeshes).

### Cameras, picking and UI

- **Track-Follow:** mileage field, `RailIndex` selector, Cab / Chase toggle, and a
  Station Jump dropdown (teleports to the station's edited start and selects its
  marker; current Cab/Chase mode is preserved).
- **Free-Fly:** hold the right mouse button and use `W/A/S/D` to move or `Q/E` to descend/ascend. Drag to look (left-drag also
  accepted as a trackpad-friendly alternative; a click still picks), wheel adjusts
  fly speed from 5 m/s fine detail to 500 m/s, hold `Shift` for a 4× boost.
- **Orbit:** `F` frames the selected entity/marker and switches to Orbit; Alt+left drag
  (or plain left drag) rotates; wheel zooms; clicking another object in Orbit re-targets
  and frames it.
- **Picking:** a BVH over one world-space AABB per placement plus procedural marker is
  queried with a `f64` world ray, pruned by exact distance, then refined with
  Möller–Trumbore in native local coordinates after inverse-transforming the ray by the
  placement (and animated part) transform. Both triangle sides are accepted. The
  selected entity is highlighted by a yellow 3D wireframe AABB.
- Open and reload routes from **File**. The 3D toolbar contains
  camera controls, station jumps and **Overlays**. Filter the Route Outliner
  by stations, sections, signals, beacons or nearby objects. The Inspector
  shows the source path, line, raw command, asset status and mesh counts.
  Supported commands have [editable fields](#milestone-4--interactive-route-editing).

### Original M3 real-route headless wgpu smoke check

Run with `--headless-check` against the supplied `MTR East Rail Line ver2024 - TGMT-EX`
route. Final result: **PASS (exit 0), 0 wgpu validation errors**, on
`NVIDIA GeForce RTX 5070 Ti (Vulkan, DiscreteGpu)`.

| Metric | Result |
| --- | --- |
| Adapter / encoding | NVIDIA GeForce RTX 5070 Ti (Vulkan, DiscreteGpu) · Big5-HKSCS |
| Scene | **20,695 entities**, **20,621 placements**, **1,446 unique asset jobs**, 5,472 procedural instances |
| Composition | rails 4,486 · walls 1,390 · dikes 6,623 · forms 0 · roofs 0 · cracks 417 · ground 1,697 · FreeObj 5,662 · beacons 331 · `SigF` 29 · sections 30 · limits 0 · stops 15 · stations 15 |
| Startup (release, GUI-equivalent with GPU already initialised) | route load **59.8 ms** + scene plan **73.1 ms** + skeleton frame **5.5 ms** = **138.4 ms**; repeat run **149.2 ms** (< 200 ms) |
| Headless harness one-time cost | adapter/device init 470.7 ms; total time-to-skeleton-frame 620.7 ms (not part of route-open in an already-running GUI) |
| Skeleton frame | 8,339 / 921,600 non-background pixels (0.905% coverage), 16 colour buckets; full-route alignment + procedural rails/markers only |
| Assets | **1,446 / 1,446 loaded, 0 failed**, 1,111,793 triangles, 59,553 GPU meshes; worker decode 1,092 ms, GPU upload 1,164 ms; textures uploaded 3,832, 1 failed |
| Decoder warnings | 2: corrupt PNG CRC (`TAP-UNI\cu_staff_front.png`) and one unresolved texture (`...\road\cement_001.png` in `LOW-SHS\swhsewege1b.b3d`); both render with checkerboard fallback, no mesh failures |
| Last rendered frame | 1280×720; 483 visible instances (120 placements + 4 markers), 58 draw calls, 2,304 submitted triangles; CPU cull 3.8 ms, CPU total 5.39 ms; 24.041% non-background coverage |
| Culling (last frame) | 1,524 frustum-culled, 19,524 distance-culled, 449 empty, 0 hidden-layer, 0 pending upload |
| Picking | **25,644 shapes**, build **14.1 ms**, BVH 25,644 items / 8,191 nodes / 4,096 leaves / depth 12; initial centre pick: `FreeObj #553` (`low_013n.b3d`) at 431.30 m, asset-mesh hit |
| wgpu validation | **0 errors** (scope captured, none) |

Interactive GUI verification (release binary, 1482×952 window, real route):

- at the initial 4.165 km cab view: **82–90 FPS**, 13,424 visible instances, 2,460 draw
  calls, last-frame CPU ~9–12 ms; at LOW station (4.275 km): **~84 FPS**, 13,688 visible
  instances, 2,506 draws;
- after framing a beacon in Orbit at LOW: **156 FPS**, 704 visible instances, 464 draws;
- checked interactively: station jump/teleport, platform and `FreeObj` picking, beacon
  picking through the outliner, Inspector fields (including raw CST and provenance),
  `F` framing, Orbit drag/zoom, Free-Fly switching and `W` movement. FPS is
  GPU/view-dependent and is reported as observed on the RTX 5070 Ti above.

### Mandatory headless GPU integration test

`crates/bve-editor/tests/headless_gpu.rs::headless_wgpu_multimaterial_render_and_picking_at_45km`
creates a temporary route at **45,000 m** containing an opaque cube, a colour-keyed
cutout quad, an `AddFace2` double-sided panel, a zero-state `.animated` object, and a
`Track.Beacon` with `StructureIndex = -1`. It initialises a real `wgpu` device/queue
(skipping only if no adapter exists), renders offscreen with the production
`RouteRenderer`, checks zero validation errors, asserts non-background pixels and
multiple material colours, then builds the BVH and verifies:

- a pixel ray through the `AddFace2` panel centre hits the correct entity with world
  point and distance errors below 2 mm at 45 km;
- opaque and animated-assembly hits resolve to their correct entities;
- the procedural beacon balise at exactly 45,000 m is pickable as a marker;
- a miss ray returns `None`.

It **ran and passed on this machine** on the RTX 5070 Ti/Vulkan adapter. The test is
part of the normal `cargo test --workspace` run.

### Historical M3 verification

See the [current PowerShell checks](#verification) for the latest build.

Final M3 verification results:

| Gate | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass, zero warnings |
| `cargo test --workspace` | **362 passed, 0 failed**, 1 ignored doc-test (includes the headless GPU integration test) |
| Rustdoc with warnings denied | Pass |
| `cargo build --release -p bve-editor` | Pass (exit 0) |
| Real-route `--headless-check` | **PASS**, 0 wgpu validation errors, route-open-equivalent **138.4 ms** (repeat 149.2 ms) |
| 60 km @ 1 m release rebuild (carried from M2) | Curved + grade **1.53 ms**, straight **1.21 ms** average (repeated runs 1.5–1.8 / 1.1–1.4 ms) |
| Source / tests (non-blank Rust lines) | 41 library source files / **32,485** lines + smoke example 978 = **33,463**; 15 test files / **17,841** lines; **51,304** lines total |

Test breakdown: `bve-core` 79, `bve-editor` **83** (82 unit tests + 1 headless GPU
integration test), `bve-formats` 130 (including 2 doc-tests), `bve-mesh-ops` 70
(including 1 passing doc-test; 1 long example doc-test ignored). The two release
performance tests are part of `bve-core`'s 79.

## Milestone 3.1 — Block joints

`TrackSpline::follow` still samples the primary arc. In block mode, `rail_block`
returns the selected rail's two joint positions and an orthonormal, canted LH basis.
The scene scales only local Z by chord length divided by block length, preserving
authored overlaps beyond the nominal ends. Ground uses horizontal chord yaw and
world-vertical height. Rail-aligned point objects use a rigid, unbanked block
frame. Their local offsets and authored rotation share that frame. See the
M3.2.1 notes below for the difference between point placement and following.

Secondary rails inherit missing offsets and interpolate to the next joint over
one block. As in [OpenBVE's route builder](https://github.com/leezer3/OpenBVE/blob/master/source/Plugins/Route.CsvRw/CsvRwRouteParser.ApplyRouteData.cs#L564-L762),
offset X follows the horizontal chord side and Y follows world up. The next
joint uses the next block's heading, including its own pitch and radius.

Run `cargo test -p bve-editor --test block_seams -- --nocapture` with
`BVE_EAST_RAIL_ROUTE` set to `東鐵線南行 (羅湖→金鐘).csv` to include the real-route
case. The synthetic cases run without external files. All 94 measured rail joints
on this route met the 1 µm centreline tolerance. This measures the transformed
nominal endpoints, not every vertex of adjacent meshes.

RTX 5070 Ti offscreen views show [LOW looking into the curve](docs/m3_1-low.png),
[TAW](docs/m3_1-taw.png), [the NHUH approach](docs/m3_1-nhuh.png) and
[MKK](docs/m3_1-mkk.png). The NHUH capture uses brighter ambient lighting
to reveal the tunnel surfaces. This CSV includes `NSL2023.csv` at +3,900 m.

## Milestone 3.2 — Visual checks and route browser

The default language is 繁體中文 when a supported CJK font is available.
Otherwise the editor starts in English. Change languages in Edit → Preferences → Interface.
**開啟路線… / Open Route…** offers the system picker, a folder browser, known
`Railway/Route` folders and ten recent routes. Paste a quoted or unquoted path
and press Enter to load it. Recent paths are stored in the user's local state
directory under `openBVE-RouteStudio/recent.txt`. Both text families use system
CJK fallback fonts when available.

The renderer uses gamma-space lighting with white emission preserving texture
detail. Brightness ranges from 0.5× to 2.5× and resets to 1×. Fullbright bypasses
shading. Sky follows `Track.Back` with a gradient fallback. Gradient forces that
fallback even when a background is available. The headless check exercises sky
rendering on intermediate views and measures geometry coverage with the sky off.

### East Rail Line verification

These 1600×900 views were rendered offscreen on an RTX 5070 Ti with Vulkan.
The camera locations follow the visible scenery in the reference views. The
UNI station command itself is at 22,600 m.

- [UNI curve and building, 22,929 m](docs/m3_2-uni-curve-building.png).
  At UNI, wide dikes carry the ballast. Applying 100 mm of cant across their
  five-metre width lifted an edge by about 35 cm. Static objects now follow
  unbanked, pitched chords while the follower and procedural overlay retain
  cant. The 87 crack placements each span one authored block. Synthetic
  fixtures cover centre forms because the route has none.
- [UNI PIDS, 22,879.5 m](docs/m3_2-uni-pids.png). A fixed preview time of
  18:27:08, track distance of 5 m and next-station distance of 100 m show the
  four-row arrivals page. Each animated object has independent UV shifts.
- [TAW covered approach, 28,192 m](docs/m3_2-taw-catenary-daylight.png) and
  [open-air comparison, 29,663 m](docs/m3_2-taw-open-air.png). The route uses
  seven B3D pole definitions. At 28,100 m, rails 0 and 1 both specify a 50 m
  interval and location −1. The wires are part of the rail assets. There are
  1,295 pole placements route-wide.
- [TAW skylight concourse, 28,720 m](docs/m3_2-taw-skylight.png).
  `skylightdown.csv` contains 43 builders with several distinct materials.
  The editor combines compatible batches and retains all 204 triangles.

| TAW comparison | M3.1 (`4f4c249`) | M3.2 | M3.2.2 |
| --- | ---: | ---: | ---: |
| Skylight render submeshes | 43 | 13 | 13 |
| Visible instances | 14,798 | 4,048 | 3,969 |
| Frame draw calls | 7,590 | 2,259 | 2,271 |
| GPU meshes across the route | 59,552 | 17,349 | 18,367 |

All three runs use the same camera and 1,100 m draw distance with marker
layers hidden. The camera is at (28,720, −13, 3.5) looking at (28,714, −19, 3.7)
in metres (track position, side offset, vertical offset) with a 72° vertical
field of view. M3.1 draws the alignment overlay. M3.2 hides that overlay and
draws the sky. These figures measure the full scene, including the added poles.

M3.2.2 loaded all 1,476 asset jobs without warnings, with 3,843 successful texture
uploads and no failures. The decoder retries a PNG with invalid checksums
after strict decoding fails and applies exact colour keys to the recovered
pixels. The legacy `...\road\cement_001.png` path ascends two folders.

### M3.2.1 — Curved platforms

[ApplyRouteData](https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/CsvRwRouteParser.ApplyRouteData.cs#L585-L619)
turns the heading through half of the block angle before constructing the
unbanked primary frame. Rail 0 uses this heading and the authored grade.
Each secondary rail uses its own 3D chord. As in
[FreeObj.CreateRailAligned](https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Structures/Route/FreeObject.cs#L28-L43),
the origin advances by `TrackPos − block_start` metres along the unit forward
axis. Signs and PIDS therefore share the deck frame. The follower still
samples the arc.

The 15 modules at [LOW](docs/m3_2-low-platforms.png) start at 4,275 m
(IDs 541–555). The curve starts at 4,450 m with radius −500 m. The
[UNI approach](docs/m3_2-uni-approach.png) shows the −300 m curve beginning
at 22,600 m (IDs 641–655). The real-route test checks all 28 nominal joints
for lateral steps below 1 µm. Rigid 25 m modules overhang the chord by about
7.23 mm along the track at a 300 m radius. Authored edge bevels and overlaps
are preserved.

### M3.2.2 — Spur portal and trackbed depth

The [7,441 m view towards the buses](docs/m3_2-spur-concrete-slab.png) looks
back at the final trough block, 7,400–7,425 m. Rail 7 rises from −0.3125 m
to grade there. The buses are at 7,275 and 7,300 m. Two stale `crackR.b3d`
dikes occupied the same five-metre strip at Y = −0.25 m. One survived a
left-only update on rail 0. The other fell back to rail 0 after rail 4
ended at 6,525 m. Each wall or dike update now replaces the direction on
that rail, and `RailEnd` closes both runs. The final block contains no
`Track.Crack`. Its slab, steel and gravel all use normal textured cutouts
without colour keys.

For cracks and centre panels, [StaticObject.Transform](https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBveApi/Objects/ObjectTypes/StaticObject.cs#L231-L415)
uses signed X spacing at the two joints. The first four vertices define
the reference edges when possible, with the full mesh as fallback. Only X
changes. The opposite edge preserves the face inset from the second rail.

The renderer clears reversed `Depth32Float` to zero and compares with
`GreaterEqual`. Ground and fillers receive a small relative setback. When
two rail surfaces coincide, the surface closer to its own centreline takes
priority. Remaining ties follow rail index and builder order. Only adjacent
compatible rail builders merge, accounting for the higher GPU mesh count.
`headless_gpu` checks slab, steel and colour-keyed ballast pixels from
10 to 3,000 m. `block_seams` checks the real rail heights and platform chains
when `BVE_EAST_RAIL_ROUTE` is set.

### M3.2.3 — Legacy CSV loading and diagnostics

`RouteDocument::load` and `from_text` collect recoverable problems in
`RouteIndex::warnings`. Each `RouteWarning` identifies the source file, one-based
line, command and recovery. Clear the selection and open **解碼診斷 / Decoder
diagnostics** in the Inspector. Hover over a row for the full path and message.
Unsupported commands stay in the CST. The headless report counts route warnings
separately from asset failures. For fail-fast checks use `load_strict`,
`from_text_strict` or `RouteLoadOptions.strict`. Root read and lossless decoding
errors remain fatal in both modes.

- Disneyland line 519 declares `.Pole(0)`. The number specifies additional
  rails and the omitted structure index is zero. Both `.Pole(0;3)` and
  `.Pole(0,3)` select structure 3. On the track, `.Pole 0;0;-1;50` uses
  structure zero every 50 m. Bare `.PoleEnd` ends the run on rail zero.
  The editor defaults an omitted interval to one block. The
  [upstream track parser](https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/Plugins/Route.CsvRw/Namespaces/Track/Track.cs)
  can inherit a prior interval and initializes newly allocated rail slots to two blocks.
- [OpenBVE number conversion](https://github.com/leezer3/OpenBVE/blob/53eecb218882bf58d9c0ad2329cda4ce9b6c85a2/source/OpenBveApi/Math/Math.cs)
  accepts internal whitespace and leading numeric prefixes. Integer slots check
  the signed 32-bit range before rounding ties to even. At TMLDN 20144 line
  5882, rail 2 uses type 1 while the CST retains `0.9`. A bad type on a rail
  update leaves the previous type and still applies valid offsets.
- Ground cycles follow the absolute block number. Rail cycles restart on
  explicit type changes. Position markers such as `41325;;DIH`, full-width
  semicolons and one-sided L/R forms retain their source spelling.
  Standalone fragments can infer a missing `With Track` or `With Structure`
  context with a warning. Includes inherit the parent's active namespace.

Run the read-only library check against a specific route directory in PowerShell.

```powershell
$env:BVE_ROUTE_LIBRARY = 'path/to/Railway/Route'
cargo test --release -p bve-core --test legacy_routes read_only_route_library -- --nocapture
```

The historical M3.2.3 sweep covered **562/562 CSV files**, including hidden files and
standalone configuration fragments. Every file loaded, integrated and found
the sibling `Railway\Object`. All **1,341** root and include comparisons
were byte-exact, counting repeat loads. The old checkout-local
`UserData/` directory was absent.

Two TMLDN 20481 Evening variants reference missing `60C.csv` and `60S.csv`
in `TMLTFO2025\20481`. The loader skips missing alternatives and reports them.
The Kwun Tong 2016 variants use rail IDs 10000–10002. The M3.2.3 sweep skipped
those IDs. Milestone 4 widens the type and removes that limitation.

The M3.2.3 sweep recorded 22,882 diagnostics. Of these, 22,373 cover unsupported
commands or unrecognized expressions retained in the CST, including repeated
simulation commands. Another 398 describe inferred namespaces in standalone
fragments. The remaining 111 cover numeric conversions, invalid fields and
missing includes. See [the regression tests](crates/bve-core/tests/legacy_routes.rs).

The M3.2.3 release checks at 1280×720 used an RTX 5070 Ti with Vulkan. Each check passed
with zero asset failures, texture failures and GPU validation errors. Startup
includes parsing, scene planning and the first skeleton frame on an initialized
GPU. TMLDN exceeded the 200 ms startup target.

| Route | Assets loaded | Textures uploaded | Route warnings | Startup |
| --- | ---: | ---: | ---: | ---: |
| Disneyland Resort Line for Depot (DIS-SHD) | 229 | 500 | 86 | 32.8 ms |
| TMLDN 20144 | 2,958 | 7,581 | 505 | 355.9 ms |
| East Rail TGMT-EX | 1,476 | 3,843 | 257 | 121.4 ms |

Formatting, Clippy with warnings denied, workspace tests (388 passed, one
ignored doctest) and rustdoc with warnings denied all passed.

## Milestone 4 — Interactive route editing

Choose an object in the viewport or the Outliner. The Inspector edits the
original command. Numeric fields support dragging and typed values. The title,
toolbar and Outliner show `*`, file ID and filename for each modified CST.

| Action | Control |
| --- | --- |
| Move, rotate, slide along the rail | **W**, **E**, **G** with a selection. Drag a coloured axis or ring. Hold the right mouse button to use Free-Fly movement keys. |
| Orientation and snapping | **Track chord / 軌道弦線** or **Local / 物件本地**. **Snap** offers 0.01, 0.1, 0.5 or 1 m and 1°, 5° or 15°. Slide follows the selected rail. |
| Alignment | Enable **Track handles / 線形控制點**. Select a red radius, green grade, blue ground height or gold secondary rail diamond. Use the Inspector for cant, exact numbers and rail offsets. |
| Place an object | Open **Asset palette / 物件庫面板**, search by ID or path, choose a declaration and click a rail. Selecting a declaration opens its turntable preview. |
| Place a beacon | Choose **Add → Beacon / 新增 → 應答器** and click a rail for its mileage. Native beacons are relative to rail 0. |
| Duplicate and remove | **Ctrl+D** duplicates a FreeObj at the same position. Move the selected copy. **Delete** removes a FreeObj or beacon. **Esc** cancels placement or a drag. |
| Inspect signalling | **Section colors / 閉塞區間分色** highlights blocks. The signals layer shows links to gates. Select a beacon for its target. Edit a section's semicolon-separated aspects or use **Live signal aspect / 信號燈號即時預覽** on a section or SigF. |
| History | **Ctrl+Z** undoes. **Ctrl+Y** or **Ctrl+Shift+Z** redoes. A finished drag or scrub is one step. History retains up to 64 transactions in memory. |
| Review and save | **Ctrl+S** opens **Review changes / 檢視變更差異**. Review the original and revised lines before selecting **Save** or **Save a copy… / 另存副本…**. |

### File safety and compatibility

The editor never auto-saves. In-place saves preflight all modified sources for
external changes and encoding errors, keep the first sibling `.bak` by default,
and replace each file via a temporary file in its own directory. Replacement
is atomic per file. A disk failure partway through a multi-file save can leave
the remaining files dirty. A copy exports the root, loaded includes
and referenced TFO XML into a **new folder** you name, preserving relative
paths. By default the editor opens the saved package with a fresh history.
Clear **Switch active route to saved copy**
to stay on the original with its unsaved changes.
Includes outside the route folder require separate handling. Object and sound
libraries stay in their existing locations. The GUI protects
`F:\openBVE UserData` and `F:\openBVE\UserData`
by default. MCP route saves require a new folder outside both trees.

Patches retain original encodings, comments and untouched tokens such as
`0.9`. Relocation emits a self-contained Track command in the root file.
Moving a source expanded multiple times is rejected. Native Limit, Stop
and Sta commands have mileage but no pose arguments. Their visual X, Y, yaw,
pitch and roll persist in an adjacent `;@studio-pose` comment for the editor.
OpenBVE ignores this metadata. Signal preview changes only the selected
section's animated state, transforms and UV shifts. Preview changes stay out
of the route and undo history.

### Beacon payload schemas

Signed decimal, unsigned decimal, hex and the 32 bit buttons share the same
word. Bit 31 alone gives `0x80000000` or −2147483648. Expand **JSON schema**
to edit the session definition or load a JSON file. This example is illustrative.
Use the bit assignments supplied by the train plugin for each CBTC, TGMT or ATS route.

```json
[
  {"name":"Speed (km/h)", "lsb":0, "msb":7, "scale":0.5},
  {"name":"Distance (m)", "lsb":8, "msb":23, "offset":-100},
  {"name":"PSD", "lsb":31, "msb":31, "labels":{"0":"Closed", "1":"Open"}}
]
```

Each non-overlapping slice uses inclusive bit numbers 0 through 31. The
display value is `raw × scale + offset`, with defaults 1 and 0. Edits invert
that formula, round to the nearest code and clamp to the slice. Labels use
unsigned raw codes. Unassigned bits retain their exact values.

### Geometry and verification

Rail IDs use `RailIndex(u32)`. Binary lookup in the sorted dense lifetime
table and sparse active maps keep storage proportional to authored entries.
The camera menu lists actual rails. Native gizmos use the unbanked attachment
frame at the command's mileage. All new lines use the camera-relative
reversed-depth pass. Alignment previews solve analytic blocks at joint
spacing, update downstream placements and refit the picking BVH. Release
reindexes the CST and rebuilds the full scene while retaining loaded assets.

Run `cargo test -p bve-editor --lib authoring_tests -- --nocapture` for
the 42 km timing fixture, sparse rail selection, multi-file save and undo,
and red → green → red GPU readback. The timing measures integration alone.
The fixture includes a 300 m curve, a 30‰ grade and rail 10002. The full
workspace suite also checks bit 31, schema packing and sparse-rail lofting.

## Milestone 4.1 — Route authoring workspaces

Use Rust 1.96 or newer for the pinned Polysmelt importer. The workspace builds
with one version each of eframe and egui (0.35.0), wgpu (29.0.4 via eframe) and
glam (0.34.3). The UI opens in 繁體中文 unless the saved language is English.

[Layout](docs/m4_1-blender-shell.png) · [Preferences](docs/m4_1-preferences.png) ·
[Import and turntable](docs/m4_1-asset-importer.png) · [Timetable and AI traffic](docs/m4_1-timetable-ai-trains.png)

### Navigation, playback and saving

- **T** toggles the left shelf. **W / E / G** select translation, rotation
  and rail slide. The top tabs switch between 路線佈局, 線形與換軌, 信號與應答器,
  時間表與 AI 列車, 連續樣條 and 物件與轉檔. The viewport header contains the
  camera, station jumps and overlays.
- **Ctrl+,** opens 偏好設定. Search the eight categories and choose **Apply &
  save preferences**. On Windows the file is `%APPDATA%/openBVE Studio/preferences.json`.
  **Save & Load** controls the UserData lock, first backup and copy switching.
- **Ctrl+S** opens a review of changed route lines and newly referenced traffic
  XML. **Unlock & Overwrite with .bak** authorises one direct save with backup.
  The saved preference stays locked. **Save a copy…** opens a destination picker.
  Use an unused package name. The active copy can reuse the original Object
  root and neighbouring Train library. Libraries are not duplicated.
- **Space** or **Play** advances the clock at 0.25×, 1×, 2×, 5×, 10× or 30×.
  The initial clock uses the first station's arrival or departure, falling back
  to 18:27:08. Drag or type the time and adjust distance, speed, doors and
  section in the footer. The turntable shares this clock. Dynamic layers cache
  their state, local transform and UV shift between refreshes. The signal
  inspector can override traffic-driven aspects.

### Alignment and placement

- Click a rail to edit its containing block. Edit the range in metres for a
  longer run. The end is the first restored block. Radius, cant, pitch and
  ground height affect the common alignment. Drag the red or green handle for
  curve or grade. **在此軌道試乘** selects the rail for Track-Follow. Play with
  a nonzero cruise speed to advance the cab.
- See [Milestone 4.2.1](#milestone-421) for the two-click crossover workflow.
- **物件庫面板** groups declarations by path and allows registration from the
  Object library. Drag the preview to orbit and scroll to zoom. In the viewport,
  rotate the ghost by wheel or **[ / ]**, offset it with **Shift+drag**, then
  click repeatedly to stamp. **Esc** ends placement.
- **File → Import / Convert 3D Object** reads static DirectX X, glTF/GLB,
  3DS, FBX, OBJ/MTL, USD, unencrypted OMSI O3D and native CSV/B3D. Select metres, centimetres
  or millimetres, check orientation in the turntable, then export to a new pack
  as B3D, CSV or text X. Enable registration to start placing. For complex FBX,
  USD or Blend input, configure Blender in **File Paths** and enable the CLI
  bridge. It runs in the background with auto-execution disabled.
  Conversion flattens rest geometry and base-colour textures. Rigs, animation
  tracks and full PBR materials do not round-trip. The O3D reader accepts
  v1–3 and unencrypted v4, v5 and v7 with the key field `FF FF FF FF`.
  Other keys, including zero, are rejected before geometry is read.
  **Auto-convert O3D on Browse** is enabled by default. Browse to a model,
  then confirm or edit the suggested folder name and choose B3D or CSV.
  For `Sceneryobjects\kelvin1324\model\…`, the suggestion is `kelvin1324`,
  even for nested O3D files. MCP reports this as `suggested_folder`.
  If the destination already exists, choose a new name.
  The prompt offers `UserData\LegacyContent\Railway\Object\<folder name>`
  when available. Check the full path before choosing **Allow once and export**.
  This creates one new folder with the model and available textures. Cancel
  to keep the preview without exporting. MCP cannot confirm this prompt.
  The [OMSI format reference](https://openomsi.org/docs/formats/models-cfg-and-o3d/)
  describes the local pivot and parent-space vertex coordinates.
- In **Spline**, pick two rail blocks or type the start and end. FreeObj
  runs support interval, offset taper and tangent/chord orientation. Wall and
  Dike runs use left-side definitions, Pole uses the zero-additional-rail table,
  and Rail changes the structure type. Wall, Dike and Pole runs emit end
  commands. Check for existing runs before overlapping them. **Loft** accepts
  five presets or custom pairs such as `-2,0;2,0;2,-0.3;-2,-0.3`. Enable
  live preview and commit to export slices in the local attachment frame.
  Route edits undo together. Exported object packs remain on disk.

### Schedule and traffic

Times use whole seconds. For example, `18.5930` plus 45 seconds gives
`19.0015`. The editor accepts `HH:MM:SS` and supports hours beyond 23.
Use explicit next-day hours for overnight runs. Scroll the timetable
horizontally to reach sounds, alarms, system and timetable index. **↗**
moves the camera and sets the clock 15 seconds before arrival. Shift an
entire service, enable ripple for downstream edits, or estimate run times
from line limits. Red run times indicate schedule or speed conflicts.
Drag the graph to scrub. The headway check compares player and preceding
waypoints within 25 m and 60 seconds. It is a preview heuristic.

**前車跟馳** edits Train.Folder, Train.Interval and Track.PreTrain. Generate
waypoints using a signed offset in seconds. Preceding trains drive section
occupancy in the animated preview. **沿線 AI 列車** loads route references
or a selected [TrackFollowingObject XML](https://openbve-project.net/documentation_hugo/en/routes/xml/trackfollowingobject.html).
Choose a consist, pick rail waypoints and edit direction, dwell, speed and
acceleration. Apply to create a versioned UTF-8 XML companion and change the
route reference in one history step. The new XML is written on reviewed
save. Existing XML versions remain available. Playback uses per-leg
acceleration, cruise and braking. Cars follow their axle chords with
`train.dat` and `extensions.cfg` dimensions or procedural fallback bodies.
Pass-through speed transitions and train signalling are approximations.

### Verification scope

The M4.1 East Rail read-only check on an RTX 5070 Ti loaded 1,476 assets with
zero failed uploads and zero wgpu validation errors. The route reported 257
non-fatal parser diagnostics. The release 42 km fixture averaged about 0.11 ms
for integration alone. Full scene rebuild, BVH and sustained playback across
all routes have no verified 2 ms or 60 FPS guarantee. Tests exercise mocked
library locks, copy/undo, day rollover, TFO and consist sampling, GPU PIDS
page changes, translucent placement, alignment, lofting and format conversions.
The optional Blender bridge and complex production assets still need manual
compatibility checks.

## Real-content validation

The original M2 checks against `UserData/LegacyContent` used
temporary probe tests (not shipped, so the workspace suite has no dependency on
local content):

- **Routes:** 8 real CSV routes loaded and integrated with zero failures
  (9.7–57.5 km extents, 6 Big5 / 1 UTF-8 / 1 UTF-8 BOM; 4 routes exercise
  includes, up to 12 files). All 8 roots re-encoded byte-for-byte identically.
  **7,550 / 7,614** declared asset entries resolved to files. A legacy `.rw`
  file also round-tripped byte-exactly as text during that earlier check. See [current RW support](#convert-a-legacy-bve-route).
- **Mesh assets:** **18,265 / 18,265** CSV/B3D files under `Railway/Object` read
  and validated; **6,362 / 6,362** meshes referenced by the eight probe routes
  read and validated (1,348 of the full library needed the compatibility read
  pass; strict parse diagnostics remain available separately).
- **Animated assets:** **3,283 / 3,283** `.animated` files parsed and validated,
  covering 34,807 `[Object]` blocks and 513 `[Include]` blocks.

## Read-only real-route diagnostic (`smoke_real_route`)

`crates/bve-core/examples/smoke_real_route.rs` is a read-only compatibility CLI. It snapshots
the route directory metadata before/after the run (and re-reads the root bytes) to prove no
writes occurred, checks byte-exact CST round-trip for the root and every loaded include,
reports syntax/index stress metrics, verifies object/Sound root discovery, and parses every
resolved `.csv`, `.b3d`, `.obj`, and `.animated` asset reachable from the route, including
transitive `.animated` States/Include references. It exits non-zero on any byte mismatch,
parse error, root-discovery failure, integration failure, or survival at or below 99%.

```powershell
cargo run -p bve-core --example smoke_real_route -- "<full path to route.csv>"
```

Historical result before M3.2.3 for the supplied `MTR East Rail Line ver2024 - TGMT-EX` /
`東鐵線南行 (羅湖→金鐘) [CBTC移動閉塞前車跟馳].csv`:

| Check | Result |
| --- | --- |
| Read-only safety | 149 route-directory files / 27,373,325 bytes unchanged; root bytes unchanged; 0 writes |
| Lossless CST | 188,990 bytes → 188,990 bytes; root **PASS**; loaded files **12/12** byte-exact; no differing byte |
| Index | **42.425 km**, 15 stations, 30 sections, 331 beacons, 8,437 commands, 5,662 free objects, 29 `SigF`, 15 stops |
| Stateful syntax | 1 `With Structure` + 5 `With Track` blocks; **430** included-file Structure assets and **3,664** included-file Track commands parsed under inherited `With` context; 9,037 space-form commands (all **5,662** `.FreeObj` commands use the parenthesis-free form); **59** `;;;` sequences; 619 full-line comment expressions, 0 inline-after-comma comment expressions; 0 errors/warnings |
| Roots and assets | sibling `Railway/Object` and `Railway/Sound` found; `Structure.*` **1663/1663**, `Signal` **35/35** (all `.animated`), backgrounds 5/5; 0 missing |
| Batch mesh/animated | direct refs 1,677 (468 `.csv`, 1,021 `.b3d`, 188 `.animated`); closure **2,275** (823 `.csv`, 1,262 `.b3d`, 190 `.animated`); **2,275 parsed, 0 failed**, 0 unresolved; **100.00% survival** |
| Block-grid integration | 42,426 samples; end `(-3589.186, -21.261, 32606.462)` |
| CLI result | **PASS** (exit 0) |

The route has no comma-separated inline comment expressions (all 619 comments are full-line);
the comma-comment form (`25, Track.Pitch(10), ; note`) is covered by the `route_cst` tests.
No parser, path-resolution, or mesh-command discrepancy remained after the Sound-root
discovery addition.

## Scope notes and known limitations

- Local editing works on source assets. Only single FreeObj placements support replacement. The local TrackFollower preview assumes a straight +Z track.
- Headless route snapshots retain the deterministic preview context. GUI playback
  and the dedicated GPU playback test use a variable clock. Distant audio is outside this editor.
- Centre forms and cracks use a four-corner fit. Meshes with irregular edge
  profiles may require manual inspection.
- `.obj`/MTL mesh and OBJ texture paths resolve through `bve-formats`; DirectX X also loads natively.
  DDS support covers DXT1/3/5 and selected 16-, 24- and 32-bit RGB layouts.
- Texture uploads use a single mip level with linear filtering. Alpha-blended
  batches use approximate back-to-front ordering. Animated parts retain authored
  object order. Additive draws use read-only depth.
- Culling is CPU AABB frustum + nearest-point draw-distance culling at placement/
  procedural granularity; the full-route alignment polyline is intentionally exempt
  from culling and always drawn as an editor overlay. FPS figures depend on GPU/driver
  and are measured on the RTX 5070 Ti; no lower-end GPU benchmark is claimed.
- On Windows, close any running copy of `target\release\bve-editor.exe` before
  rebuilding it. Windows can deny access when Cargo replaces the executable.
- Legacy RW import covers the supported route commands. Check conversion warnings for unsupported extensions and inspect the converted route before driving.
- UTF-16 with a BOM is accepted on read for mesh and `.animated` assets, but the recorded
  encoding model and route pipeline remain the required UTF-8/Big5/Shift-JIS set.
- CSV/B3D material fields are a subset of the shared `Material`; OBJ-only emissive/opacity
  maps are not expressible in MeshBuilder formats and are documented as such.
- Track cap triangulation assumes convex/simple closed profiles; shared-vertex UV
  projections use last-writer-wins per vertex; the procedural box uses 24 vertices to
  keep per-face normals/UVs.
- Legacy type-1 `Transparent` colour keys are exact RGB only; fuzzy/compatible transparency
  modes are an openBVE runtime option and not part of M2.
- `RouteIndex` stably sorts Track commands by track position before building the
  alignment (as in M1). For routes authored out of position order, block-grid "last command
  in a block wins" therefore follows sorted order rather than file order; no validated
  real route depends on this edge case.

## License

The code is available under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE)
at your option. Third-party routes, trains and artwork remain with their
respective owners. See [Contributing](CONTRIBUTING.md) and [CI](.github/workflows/ci.yml).
