# Velocity

A Windows browser written in Rust, with [Servo](https://servo.org) as its web
engine and an Arc-style sidebar: workspaces, pinned tabs and favorites, a
command bar, and a page that sits in an inset card. No WebView2, Chromium or
Electron.

Status: early. Real sites load and render on the GPU, but Servo's
compatibility is limited. See [docs/servo-status.md](docs/servo-status.md) for
what works, what doesn't, and what isn't built yet.

## Build (Windows x64)

Needs Rust (MSVC toolchain), Visual Studio Build Tools with the C++ workload
and Windows SDK, LLVM (for `libclang`) and Python 3.

```powershell
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
cargo build -p velocity
.\target\debug\velocity.exe
```

The first build compiles Servo and SpiderMonkey and takes a long time. The
build copies ANGLE's `libEGL.dll` and `libGLESv2.dll` next to the executable.
Set `VELOCITY_DATA_DIR` to keep data somewhere other than
`%LOCALAPPDATA%\Velocity`, and `VELOCITY_LOG` (for example `debug`) for more logging.

## Layout

| Crate | Purpose |
|---|---|
| `apps/desktop` | The executable: controller wiring the interface, storage and engine |
| `velocity-ui` | Slint interface (`ui/*.slint`) |
| `velocity-engine-servo` | Servo, GPU frame sharing, input translation |
| `velocity-engine-api` | Engine-neutral events and commands |
| `velocity-core` | Tabs, workspaces, settings, address-bar parsing |
| `velocity-tab-manager` / `velocity-workspaces` | Tab and workspace rules |
| `velocity-storage` | SQLite: history, bookmarks, session, settings |
| `velocity-platform-windows` | Data folders, theme, memory readout |

Docs: [UI framework decision](docs/adr/0001-ui-framework.md),
[reference analysis](docs/reference-analysis.md),
[keyboard shortcuts](docs/shortcuts.md).

## License

MIT. The Servo frame bridge is adapted from Slint's MIT-licensed Servo example.
