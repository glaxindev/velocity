# Servo integration status

Engine: **Servo 0.7.0** (crates.io), multiprocess off, on Windows 11 x64,
Intel UHD 630 + NVIDIA Quadro T1000. Everything below was checked by running
`target/debug/velocity.exe` on 2026-12-20, unless marked otherwise.

## Works (verified by running it)

| Area | Result |
|---|---|
| Start-up | Servo starts from Slint's first frame; log: `GPU: ANGLE (Direct3D 11) texture shared with Direct3D 12, no copies through the CPU` |
| Real sites | en.wikipedia.org renders and runs its scripts (hover previews); duckduckgo.com home renders |
| Mouse | Link clicks navigate; hover shows the link in the status bubble |
| Keyboard | Typing into a page's search box and pressing Enter submits the form |
| Scroll | Wheel scrolling |
| Navigation state | Back/forward enable correctly; Alt+Left returns and restores scroll position; title, host and favicon update the tab and toolbar |
| Resize | Dragging the window edge and maximising reflow the page (Wikipedia switches to its wide layout) |
| Multiple webviews | Two tabs, each with its own live page; switching keeps page state |
| Session | Closing saves workspaces and tabs; relaunch restores them, loading only the active tab |
| Shutdown | Close exits cleanly in about 0.3 s |
| Storage | Cookies and site data live in `%LOCALAPPDATA%\Velocity\profiles\default\site-data` |

## Known gaps in Servo 0.7 (what users will see)

- **Compatibility:** CSS `mask-image` icons draw as solid squares (Google's
  logo, mic and lens buttons; Wikipedia's toolbar). Stylo only parses `mask` /
  `mask-image` when Servo's `layout.unimplemented` preference is on, and Servo
  0.7 has no mask painting even then, so turning it on does not help.
  Google's results page lays its left rail over the start of the results
  (the "black bar" beside the sidebar in dark mode); that is Servo's layout of
  the page, not Velocity's viewport, which is measured in physical pixels on
  both sides. DuckDuckGo's results page renders largely unstyled. Expect more
  breakage on heavy web apps; there is no compatibility test suite yet.
- **Preferences Velocity changes:** container queries, multi-column layout,
  IntersectionObserver and the FontFace API are implemented in Servo but off
  by default; Velocity turns them on. Gamepad polling and WebXR are turned off.
- **No stop button:** `WebView` has no way to cancel a load. The toolbar shows
  Reload only.
- **No per-tab mute:** there is no audio control API. "Mute" says so.
- **No downloads:** Servo does not hand downloads to the embedder. The
  Downloads page says so instead of showing a fake list.
- **Back/forward history is not restored** after restart (only the URL).

## Not built yet (Velocity's side)

- Tracker blocking. Servo's `load_web_resource` delegate hook can intercept
  requests, so adblock-rust can be wired in. The setting exists but is
  labelled inactive.
- Permission prompts: Servo's `request_permission` is not handled yet, so
  requests fall to Servo's default.
- Private windows, multiple windows, profiles UI, split view, reader mode,
  picture-in-picture.
- Credential storage (DPAPI / Credential Manager): nothing stores passwords
  today, so nothing is stored in plain text.
- Discarding: idle background tabs (setting, default 30 min) release their
  page, but media playback can't be detected, so a playing tab can still be
  discarded.
- Benchmarks against Chrome, Firefox and Brave have **not** been run. No
  performance claims are made.

## Fixed on 2026-12-21

- **Laggy scrolling.** `WebView::notify_scroll_event` only queues the scroll in
  Servo's painter; it is applied in `spin_event_loop`. Velocity spun Servo only
  when Servo woke it, so a scroll waited for some unrelated wake-up (a timer,
  the network, a script). Measured on the release build before the fix: page
  frames arrived at 3 to 12 per second. Input (scroll, pointer, keys) and
  resizes now wake the loop at once, as servoshell does after every window
  event. *Not yet re-measured after the fix: the workstation was locked.*
- **Cookies in the log file.** Servo's network crate logs request headers,
  cookies included, at info level, and the default filter only quietened the
  `servo` target. Velocity's own crates now log at info and everything else
  at error only (warnings carry page URLs, search queries included). Logs
  written before this fix may contain cookies: delete
  `%LOCALAPPDATA%\Velocity\logs\velocity.log`.
- **No continuous redraws while loading.** The loading shimmer in the toolbar
  and on the tab used `animation-tick()`, which repaints the window every
  frame for as long as a page loads. Both are static lines now.
- **Settings figures only while Settings is open.** The 3-second timer no
  longer reads process memory in the background; it also follows Windows'
  light/dark switch when the theme is Auto.

## Test notes

- During testing another (masked) window sat over the top-right of the screen
  and swallowed physical clicks on the caption buttons. The same buttons work
  through accessibility, and the handlers run. Recheck by hand on a clear
  desktop.
- Debug build, working set: about 440 MB after Servo starts with one page,
  1.1 GB after several pages and searches. This is not a benchmark: a release
  build and a fixed page set are needed before any comparison.
