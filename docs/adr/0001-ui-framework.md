# ADR 0001: Slint for the browser interface

Status: accepted (2026-12-20)

## Context

Velocity's interface must be native Rust on Windows x64, must not embed
WebView2, Chromium or Electron, and has to show pages rendered by Servo with
as little copying and latency as possible. Interface quality (motion, theming,
custom window chrome) is the first priority; memory use is the third.

## Options evaluated

| Framework | Servo integration | Windows | Notes |
|---|---|---|---|
| **Slint 1.19** (femtovg on wgpu) | Upstream `examples/servo` proves Servo 0.7 → ANGLE D3D11 → shared NT handle → wgpu D3D12 texture, zero CPU copies | First-class, AccessKit accessibility, frameless windows | Declarative `.slint` markup with animations; one renderer we can share a GPU device with |
| GPUI (Zed) | None; no hook for importing external GPU textures | Windows support is recent | Excellent text and performance, but we would have to build the texture bridge into a moving codebase |
| Iced 0.13 | No Servo example; `wgpu` shader widget could host a texture, but via its own device | Good | Elm architecture suits a browser, but more glue and no proven path |
| Dioxus desktop | Renders through WebView2 | — | Ruled out by the brief (hidden Chromium-family engine) |
| Floem | No Servo path | Works | Young; small widget set |

## Decision

Slint, pinned to git rev `5fa335de` (1.19), with `renderer-femtovg-wgpu` on
Direct3D 12, plus Servo 0.7.0. This is the only pairing where the full GPU
path already works upstream, and Slint's styling model let us reproduce the
reference's density tokens (40 px rows, 12 px tab corners, the inset page card)
directly.

## Consequences

- The Servo frame bridge (`crates/velocity-engine-servo/src/rendering`) is
  adapted from Slint's MIT-licensed example; its unsafe D3D code was reviewed
  and its reference-counting bug (`from_raw` on a borrowed ANGLE device) fixed.
- Slint renders with wgpu; the window requires a D3D12-capable GPU. A software
  fallback exists for Servo (CPU readback) but not for Slint's renderer choice.
- Upgrading Servo (0.9 exists) must be done together with the frame bridge.
- Slint's `PopupWindow` and text input cover menus and the command bar; a native
  context menu would need Win32 work later.
