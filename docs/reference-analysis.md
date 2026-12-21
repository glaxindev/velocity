# Reference analysis: `references/cra`

The reference is **not** a React app. It is *Cra*, an MIT-licensed
Swift/AppKit/SwiftUI browser for macOS that recreates Arc. Velocity copies its
layout and behaviour, not its code; the reference folder is never modified.

## Tokens taken from its source

| Token | Reference value | Source file | Velocity |
|---|---|---|---|
| Sidebar row height | 40 pt, 1 pt gap | `CraCore/SidebarDensity.swift` | `Metrics.tab-height` 40 px (28–44 in Settings) |
| Tab fill corner | (row − 4) / 3 = 12 | `SidebarDensity.swift` | 12 px |
| Title size | 14 pt; space name 13 pt semibold | `Theme.swift` | Same |
| Favorite tile | 47 pt high, 12 corner, 4 per row | `FavoritesLayout.swift` | Same |
| Page card margin | 10 (1–10) | `PageMargin.swift` | 10 px default, 0–10 |
| Sidebar width | 328 default | `SidebarModel.swift` | 328 px default, 200–480 drag |
| Theme | Auto: "Sky" `#DCEBFF`→`#F2F7FF` (0.55) on Light, "Graphite" `#1E1F24`→`#2C2E36` (0.9) on Dark | `SpaceTheme.swift` (`firstSpace`) | Auto by default; the first workspace's accent `#509BFF` gives Sky exactly |
| Light ground | each stop moved toward a 233 grey by lightShift(intensity) / 31.25 | `OpaqueThemeLight.swift`, `OpaqueThemeInactive.swift` | `velocity_core::palette` (tested) |
| Dark ground | stops pulled toward black by (1 − intensity) · 0.35 | `SpaceTheme.swift` | Same |
| Toolbar band | first colour in HSB: light s+0.10, b×0.46; dark s×0.6, b×0.8 | `SpaceTheme.toolbarColor` | Same, with white icons on it |
| Light ink | first colour, s+0.10, b×0.135 | `MobileSpacesLook.swift` | Same |
| Toolbar | 32 pt band, 26 pt buttons, 37 pt nav buttons, 15–16 pt glyphs, 7 pt corners | `PaneToolbarView.swift` | 36 px band (room for Windows caption buttons), 28 px buttons, 37 px nav buttons, ~15 px glyphs |
| Workspace colours | Brand swatches | `SpaceColorPresets.swift` | Editor swatches are Sky plus the Brand row |
| Dark text | white 92 / 60 / 38 % | `Theme.swift` | `Theme.text-1/2/3` |
| Hover / selected | white 7 % / 13 % | `Theme.swift` | Same |
| Light hover / selected | black 4.5 % / white 74 % | `Theme.swift` | Same |

## Behaviour reproduced

- Sidebar holds everything: favorites grid, workspace name, pinned tabs, a
  divider with "Clear", new-tab row, today's tabs, and a dock of workspaces.
- The page is an inset rounded card; the toolbar (sidebar toggle, back,
  forward, reload, centred host pill, actions) lives inside the card.
- The window's ground (behind the sidebar and around the card) is the active
  workspace's two-stop gradient, so switching workspaces changes the whole
  frame's tint; the sidebar has no background of its own.
- Pinned tabs remember the page they were pinned at; closing one resets it.

## Where Velocity differs on purpose

- Windows caption buttons (minimise, maximise, close) sit in the card's
  toolbar, right-aligned, because there are no traffic lights.
- Segoe UI Variable instead of SF Pro. (Velocity 0.1's violet ground and
  accent are gone: profiles that still had those defaults move to the
  reference's on first start, keeping anything the person chose.)
- A workspace has one accent; both its Light and Dark halves are derived from
  it, where Cra stores the two halves separately.
