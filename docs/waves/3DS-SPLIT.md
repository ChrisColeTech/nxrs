# 3DS-SPLIT - Split screens: the bottom screen in a window of its own (design)

Brief: owner via the lead, 2026-11-28. Design and plan only, no product code. Base `b20ae48`
(`gameplay-harness`), worktree `D:\Projects\RecompLauncherEngine-3DS-SPLIT`, branch `3DS-SPLIT`. No title, no GPU:
nothing was built or run, and Chrome was not launched (GPU safety rule, `nxrs-web-runs-gpu-safety`); browser
behaviour below is from the specs and vendor docs only, cited, and what they do not settle is listed under
**Unproven**. The design itself is `docs/36-3DS-PORT-PLAN.md` §6.1; the waves are §8 **3DS-W6b** (native) and
**3DS-W7b** (web); the risks R11-R15 in §10; the ledger rows in `docs/32-REMAINING-WORK-PLAN.md`'s 3DS section.

Concurrent work read (not edited): `3DS-RUN` (`git diff gameplay-harness 3DS-RUN`, at `2b3b975`): `src/front3ds`
(`lib.rs`, `present.rs`, `pad.rs`, `ctl.rs`), `docs/waves/3DS-RUN.md`. The design fits what it builds: the present
loop, the GDI blit, `touch_at` and the control pipe are extended, not replaced.

## 1. What exists today

**Native.** `nxfront3ds_main` runs `nxfront::setup` + `start` (the Switch front's window, ini, keys, pads, control
pipe), then boots the title. `front3ds/src/present.rs` (3DS-RUN) polls every 4 ms; on a guest buffer swap it reads
both LCDs back from guest memory (`Running::screens`), composes them with `front::ds::layout::compose` at a
constant `ARRANGEMENT = Stacked` (400x480), and blits the canvas with GDI `StretchDIBits` into
`nxfront::window::hwnd()`, letterboxed. gpu3ds renders on its own Vulkan device (`NXGFX_GPU`); the window has **no
swapchain**. Touch: `mouse_touch` reads the cursor and the left button (`GetAsyncKeyState`) and maps the client
position through `pad::touch_at(Stacked, ..)`. `ds_layout` is parsed by `Arrangement::parse` but nothing reads the
ini key (3DS-RUN "Unproven": "`ds_layout` setting ... not built").

The window (`front/src/window.rs`): one Win32 window on its own thread (`window` thread, `GetMessageW` loop),
per-monitor-DPI-aware v2 (`:538`), borderless fullscreen on the window's own monitor (`set_fullscreen`,
`monitor_rect(MonitorFromWindow)`), the choice kept in the ini (`fullscreen`). Hotkeys (`:456-490`): Esc quit, F1
help, F3 screenshot, F4 FPS limit, F5 diagnostic dump, F6 cheats, **F7 record video** (`rec.rs`), F8 full-res
capture, F11 / Alt+Enter fullscreen. `focused()` = the foreground window is this one; `WM_KILLFOCUS` clears
`keys::HELD`. `window_linux.rs` (winit) has the same keys.

**Web.** `gpu.js` makes one canvas (`#screen`, letterboxed 16:9), transfers it to the GPU worker
(`transferControlToOffscreen`, posted with the ring); `gpu-worker.js` owns the WebGPU device and one context
(`ctx.configure`, `:162`), presents the swap image at `:1236`. `input.js` writes keys into the engine's shared input
block, lets F5/F11/F12 pass to the browser (`PASS`, `:34`), and computes focus as `document.hasFocus()` (`:56`),
releasing every key on blur. `menu.js` (WEB-W9) keeps per-game settings in `localStorage['nxrs-settings/<titleId>']`
and shared ones in `nxrs-settings/shared`, sends changes through the input block's mailbox. `boot.js` already
waits for the first key or click (the audio unlock, `:260-266`). The launcher's server and `dev_server.py` send
COOP `same-origin` + COEP `require-corp` on every response (`src/launcher/src/constants/web.rs:37`,
`dev_server.py:97`).

## 2. Native design (summary; full text docs/36 §6.1)

- **Layout model**: `ds_layout = stacked | side | top | bottom | split` in the game ini; `Layout` = the four
  `Arrangement`s + `Split`; `windows(layout)` gives one surface or two (`Split` = main `TopOnly` + screen window
  `BottomOnly`). Geometry, composition and touch stay per surface and unchanged.
- **Second window**: an owned Win32 window created/destroyed on the existing window thread (posted
  `WM_APP_SCREENS`), so one message loop serves both. Owned: minimises with the game, one taskbar button, dies with
  the owner.
- **Present**: the present loop blits each surface's composition into its window in the same iteration after the
  same swap: both windows show the same guest frame. GDI through DWM: no tearing, no second vsync. If the present
  ever moves to Vulkan: a second `VkSurfaceKHR`/`VkSwapchainKHR` on the same gpu3ds device, both presented in one
  `vkQueuePresentKHR` (`VkPresentInfoKHR::swapchainCount`, [Vulkan spec][vk-present]); top FIFO, bottom MAILBOX where
  supported, so two monitors at different refresh rates do not pace each other.
- **Focus and input**: one key handler for both windows; focus = foreground is either window; `WM_KILLFOCUS` keeps
  the held keys when focus moves to the other game window (its `wParam`, [WM_KILLFOCUS][wm-killfocus]). Touch from
  the screen window's client area through `touch_at(BottomOnly, ..)`; the activating click is also a touch
  (`WM_MOUSEACTIVATE` default `MA_ACTIVATE`, [docs][wm-mouseactivate]).
- **Close**: the screen window's close re-merges to the previous layout; the main window's close quits (and takes
  the owned window with it). Owner question Q2.
- **DPI / placement**: `WM_DPICHANGED` suggested rectangle per window ([docs][wm-dpichanged]); placement kept as
  `ds_screen_window = x y w h` on `WM_EXITSIZEMOVE` and close, reused only if `MonitorFromRect(..,
  MONITOR_DEFAULTTONULL)` finds a monitor ([docs][monitorfromrect]).
- **Fullscreen per window**: `set_fullscreen(hwnd, on)`; F11 acts on the window in front; borderless on that
  window's monitor, so each screen can be fullscreen on its own monitor. `ds_screen_fullscreen` kept.
- **Hotkey F9** (Shift+F9 back): F7 is the recorder (`window.rs:488`, `help.rs:61`, Linux too); F10 opens the
  system menu as `WM_SYSKEYDOWN` ([WM_SYSKEYDOWN][wm-syskeydown]); F12 is reserved for the debugger
  ([RegisterHotKey][registerhotkey]: "The F12 key is reserved for use by the debugger at all times"); F2 and F9 are
  free; F9 chosen (it is also free in Chrome, below). Owner question Q1.
- **Settings path**: `ds_layout`, `ds_screen_window`, `ds_screen_fullscreen` in `src/config/src/options.rs`
  `[Display]`; the engine writes changes back (`nxconfig::set`); the launcher's Properties gets a 3DS-only
  "Screens" row via the existing `ini_file::write_key`. The contract already says the launcher writes the game's
  settings into `<name>.ini` (`docs/LAUNCHER_CONTRACT.md:30`): **no contract change**.
- **Harness**: `fullres` and fault captures keep the stacked canvas regardless of layout (route references
  unchanged); ctl `layout <name>` drives it; `shot` writes both windows when split.

## 3. Web options

The page is cross-origin isolated (COOP `same-origin` + COEP `require-corp`) because the engine needs
`SharedArrayBuffer` and pthreads; WebGPU runs in a dedicated GPU worker on an `OffscreenCanvas`. Every option must
keep the isolation in the window that holds the engine and must reach the game's input block.

**(a) `window.open` a same-origin popup, second canvas, same GPU worker — recommended.**

- *Isolation and the opener link.* COOP `same-origin` keeps an auxiliary window connected only when it holds
  "same origin documents that also have the same opener policy" ([HTML COOP][html-coop]; MDN's table: opener
  `same-origin` + popup `same-origin` from the same origin = same group, [MDN COOP][mdn-coop]). An `about:blank`
  popup clones the creator's policy container (COEP included) and opener policy and joins the opener's group
  ([HTML document sequences][html-docseq]), but no spec line states that it then reports
  `crossOriginIsolated === true`; a same-origin URL that serves COOP + COEP itself is isolated by the plain rule
  ("results from a combination of setting both" headers, [MDN crossOriginIsolated][mdn-coi]). **So the popup is a real
  page, `screen.html`, served like the other host files**: the launcher's server sends COOP/COEP/CORP on every
  response (`src/launcher/src/constants/web.rs:37`) and so does `dev_server.py` (`:97`, `:188`). The opener stays
  isolated (isolation is per document; it shares its group with same-origin popups, [MDN crossOriginIsolated][mdn-coi]).
- *The canvas to the worker.* `transferControlToOffscreen()` throws only when the canvas already has a context; it
  has no caller-realm rule, and the placeholder is updated by the OffscreenCanvas's agent's rendering update
  ([HTML canvas][html-canvas]). A same-origin popup in the same group is in the opener's agent cluster, so the opener
  (or the popup itself, calling `opener.NXRS_GPU`) can post it to the existing GPU worker. No document covers this
  exact case: **probe E1**.
- *One device, two contexts.* `configure()` has no device-uniqueness rule ([MDN configure][mdn-configure], [WebGPU
  canvas hooks][webgpu-canvas]); the official `multipleCanvases` sample configures 200 canvases from one device
  ([sample][webgpu-multi]). Both contexts' current textures expire and present at the worker's "update the
  rendering", so one frame's two presents go out together from the worker; how each window's compositor then shows
  it is the browser's (unproven: lock-step on screen).
- *Popup blockers.* `window.open` needs transient activation; `keydown` is activation-triggering "provided the key
  is neither the Esc key nor a shortcut key reserved by the user agent" ([HTML user activation][html-activation];
  [MDN user activation][mdn-activation]); `window.open` consumes it. F9's keydown or the menu's click is enough.
  A reload in `split` cannot open the popup by itself: it opens at the first key/click (boot.js's sound gesture).
- *Fullscreen per window.* An activation reaches only that document's window and its same-origin
  ancestors/descendants, not the opener or the popup ([HTML user activation][html-activation]): `requestFullscreen`
  in the popup needs a key or click in the popup. F11 (passed through by `input.js`) is the browser's own window
  fullscreen and needs nothing. Two windows fullscreen at once on two monitors: the Window Management use cases
  assume it; not stated for other browsers.
- *Input.* `screen.js` forwards `keydown`/`keyup` (same `VK` table, same `PASS`), `pointerdown/move/up` on its canvas
  (→ touch through the bottom viewport), `focus`/`blur`/`visibilitychange` and `pagehide` to `opener.NxrsInput`.
  `input.js`'s `focusState` becomes: 1 if either document is visible and focused, 2 if either is visible, else 3;
  keys are released only when focus leaves both. Esc in the popup opens the menu in the main window.
- *Throttling.* Chrome stops `requestAnimationFrame` for hidden pages and, on Windows, treats covered windows as
  hidden ([background tabs][chrome-bg]; [native window occlusion][chrome-occl]). The engine and the GPU worker do
  not run on rAF, but whether a covered popup's OffscreenCanvas keeps presenting is undocumented (E1 checks a
  covered and a minimised popup; a covered **main** window is already today's case).
- *Browsers.* Popups everywhere; `transferControlToOffscreen` Firefox 105+, Safari 16.4+; WebGPU Firefox 141
  (Windows), 145 (macOS ARM), Safari 26 ([web.dev][webdev-webgpu]; caniuse still marks Firefox off by default,
  [caniuse][caniuse-webgpu]).

**Fallback 1 (same popup, relay).** If E1 fails at the transfer or the second context: the worker renders the
bottom screen into a detached `OffscreenCanvas`, `transferToImageBitmap()` each swap, posts it transferred to the
page, which puts it in the popup canvas's `ImageBitmapRenderingContext` (`transferFromImageBitmap`). WebGPU then
never touches the popup's document; the cost is one 320x240 bitmap and one page-thread hop a frame.

**Fallback 2 (in-page, (d)).** Two viewports on one canvas (or two canvases) in the one page: always works, all
browsers, no gesture, no second window. These are W7's single-window layouts; `split` leaves the cycle with a menu
line saying why.

**(b) Window Management API — not the path, an optional extra (Q4).** `getScreenDetails()` behind the
`window-management` permission prompt, popup placement from `screens[i].left/top`, `requestFullscreen({screen})`
([Chrome docs][chrome-wm]); Chrome/Edge 100+ only, no Firefox/Safari/Android ([compat data][bcd-wm]); the
"fullscreen companion" window (fullscreen on one screen + a popup on another from one gesture) since M104
([blink-dev][blink-companion]). It would make "bottom screen on the other monitor" one click instead of one drag
whose result is kept; not needed for the feature.

**(c) Document Picture-in-Picture — rejected.** One per tab, always on top, "position cannot be set by the website",
`moveTo` ignored, and "the user agent must prevent the document picture-in-picture window from entering
fullscreen" ([spec][dpip-spec], [MDN][dpip-mdn], [Chrome][dpip-chrome]); Chrome/Edge 116+, Firefox 151+, no Safari.
It cannot be the bottom screen fullscreen on a second monitor, and its isolation is unspecified.

**Recommendation: (a) with E1 first; fallback 1 if the cross-document WebGPU present fails; fallback 2 where popups
fail.**

**Probe E1** (W7b's first step, runnable on any existing web build, Chrome on GPU 1 via `--use-adapter-luid`, one
Chrome game at a time): from the page, open `screen.html`; log `crossOriginIsolated` and `opener !== null` in both;
transfer its canvas to the GPU worker; configure a second context on the device; clear it to a colour each frame;
read it back with the dev server's `?shots` path; cover and minimise the popup and record whether presents continue;
close the popup and confirm the worker's context errors cleanly (not a lost device). Each result decides one branch
above.

## 4. Shared layout model and the menus

- One enum, one cycle, one geometry: `front::ds::layout` (Rust) is the reference; the page mirrors `Layout`,
  `next`, `viewports` in JS. A Rust test writes the viewport table (every layout at a few window sizes) to a fixture
  the node test (`src/front/web/tests`) compares against, so the two never drift.
- Native: the F1 page (`help.rs`) shows a fifth option "Screens" for 3DS titles (the four existing options are
  changed with the arrows; this is one more) and F9 in its hotkey table; ctl `layout`.
- Web: `menu.js` Picture group gets "Screens" (a `seg` of stacked / side / top / bottom / split), stored per game in
  `nxrs-settings/<titleId>` like `docked`; `split` appears only where the page's split path works (no dead choice).
  F9 on the page cycles the same list. The menu opens over the main window even when Esc is pressed in the popup.

## 5. Where it landed in the plan

- docs/36 §6.1 (design), §8 two new waves **3DS-W6b Screens (native)** and **3DS-W7b Screens (web)** plus a W7 row
  note (the page's single-window layouts and F9 stay in W7, which already owes the two-screen layout), §9 file rows,
  §10 R11-R15.
- Why separate small waves and not rows in W6/W7: W6's exit is a second title playing and W7's the title playing in
  Chrome, both judged on game runs; the layouts are judged on window/page behaviour and verify alone (docs/31 §8).
  W6b needs only 3DS-RUN's `front3ds` and touches no file W6 changes, so it can run beside W6 (Sonic owned by one at
  a time). W7b needs W7's page present; its probe E1 needs only the existing Switch web host.
- Ledger (`docs/32`): rows 3DS-SPLIT (this design), 3DS-W6b, 3DS-W7b; the W7 row's scope names the page layouts.

## 6. Owner questions

| # | Question | Sources checked | Recommendation |
|---|---|---|---|
| Q1 | The hotkey. The brief suggested F7, which is already Record video on both native fronts and caret browsing in Chrome/Firefox | `window.rs:456-490`, `window_linux.rs` header, `help.rs:55-65`, `input.js:34`; RegisterHotKey docs (F12); WM_SYSKEYDOWN (F10) | **F9** cycles stacked → side → top → bottom → split, Shift+F9 back; F7 stays the recorder |
| Q2 | Closing one of the split windows: re-merge or quit the game? | `window.rs` `WM_CLOSE` (closing the game window quits today) | Closing the **screen window re-merges** (back to the layout before split); closing the **main window quits** as today and takes the screen window with it. Same on the web (closing the popup re-merges; closing the game tab ends the game and closes the popup) |
| Q3 | Should the bottom screen be a full top-level window (own taskbar button, can sit behind the game window) instead of an owned one? | Win32 owned-window rules ([docs][owned-windows]) | **Owned**: one taskbar entry, minimises/restores together, never orphaned; it can still be on any monitor and fullscreen |
| Q4 | Web: is the Chrome-only multi-screen placement (Window Management API, a permission prompt) wanted as an extra "put the bottom screen on the other display" button? | §3 (b) | **Not in W7b**: the popup is moved by hand once and its placement is kept; revisit if the owner wants one-click placement |

The rest was settled from the sources (docs/31 §6): the setting's home (the ini, which both sides already write),
no contract change, the wave split, the native present path (extends 3DS-RUN's), the web path (§3).

## 7. Unproven

Nothing here was built or run; all of it is for W6b/W7b to prove.

- **Web, unsettled by the docs (E1 settles them):** whether Chrome lets a dedicated worker present through a
  WebGPU context on an `OffscreenCanvas` whose placeholder is in another document of the same group; whether the
  popup's `crossOriginIsolated` is true (designed around: a real URL with its own headers); what happens to the
  worker's context when the popup closes (the placeholder is a weak reference); whether presents continue while the
  popup is covered or minimised (Windows native occlusion); whether both windows show a frame on the same display
  refresh; two windows fullscreen at once on two monitors outside Chrome.
- **Web, other browsers:** Firefox WebGPU off Windows/macOS ARM and its state in late 2026 (newest source Nov
  2025); whether a 3DS build fits wasm32 at all (R10) — without it, other browsers are moot as for Switch titles.
- **Firefox F9:** not a Chrome shortcut; whether any Firefox platform binds F9 (Reader View on some platforms is a
  memory, not a cited fact) is unchecked; the page calls `preventDefault` on keys it handles.
- **Native:** the Vulkan two-swapchain path is a contingency (today's present is GDI); the MAILBOX-on-the-bottom
  choice is reasoning, not measured. Owned-window behaviour with per-window fullscreen across monitors is standard
  Win32 but not tried here. Linux second winit window not designed beyond "same event loop".
- **Harness:** whether `play.py`'s window `shot` path wants both windows or the stacked compose for route checks
  (designed: route checks stay on `fullres`/stacked).

[html-coop]: https://html.spec.whatwg.org/multipage/browsers.html#cross-origin-opener-policies
[mdn-coop]: https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Cross-Origin-Opener-Policy
[html-docseq]: https://html.spec.whatwg.org/multipage/document-sequences.html
[mdn-coi]: https://developer.mozilla.org/en-US/docs/Web/API/Window/crossOriginIsolated
[html-canvas]: https://html.spec.whatwg.org/multipage/canvas.html#dom-canvas-transfercontroltooffscreen
[mdn-configure]: https://developer.mozilla.org/en-US/docs/Web/API/GPUCanvasContext/configure
[webgpu-canvas]: https://gpuweb.github.io/gpuweb/#canvas-hooks
[webgpu-multi]: https://raw.githubusercontent.com/webgpu/webgpu-samples/main/sample/multipleCanvases/main.ts
[html-activation]: https://html.spec.whatwg.org/multipage/interaction.html#activation-triggering-input-event
[mdn-activation]: https://developer.mozilla.org/en-US/docs/Web/Security/User_activation
[chrome-bg]: https://developer.chrome.com/blog/background_tabs
[chrome-occl]: https://blog.chromium.org/2021/12/chrome-windows-performance-improvements-native-window-occlusion.html
[webdev-webgpu]: https://web.dev/blog/webgpu-supported-major-browsers
[caniuse-webgpu]: https://caniuse.com/webgpu
[chrome-wm]: https://developer.chrome.com/docs/capabilities/web-apis/window-management
[bcd-wm]: https://github.com/mdn/browser-compat-data/blob/main/api/ScreenDetailed.json
[blink-companion]: https://groups.google.com/a/chromium.org/g/blink-dev/c/Fv63upuTXMA
[dpip-spec]: https://wicg.github.io/document-picture-in-picture/
[dpip-mdn]: https://developer.mozilla.org/en-US/docs/Web/API/Document_Picture-in-Picture_API
[dpip-chrome]: https://developer.chrome.com/docs/web-platform/document-picture-in-picture

[vk-present]: https://registry.khronos.org/vulkan/specs/latest/man/html/VkPresentInfoKHR.html
[wm-killfocus]: https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-killfocus
[wm-mouseactivate]: https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-mouseactivate
[wm-dpichanged]: https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged
[monitorfromrect]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-monitorfromrect
[wm-syskeydown]: https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-syskeydown
[registerhotkey]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey
[owned-windows]: https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#owned-windows
