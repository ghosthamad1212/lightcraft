# LightCraft on phones: architecture

> **Last reviewed:** 2026-12-10 · **Status:** proposal, with Phase 2's first slice (`crates/ui-touch`) in this change

How LightCraft can run on iPhone and Android phones with a touch-first editor, while the engine stays
the one the desktop and web apps use. This page records what was checked, what blocks a phone build,
the design, and the phases. It states what was verified and how; nothing here has been run on a
phone.

## What already exists upstream

Four pull requests already bring LightCraft to mobile, and issue #707 is labelled *needs decision*:

| PR | Approach | Notes |
|---|---|---|
| #818 | `apps/lightcraft-mobile`: the desktop egui UI in thin eframe/winit shells for iOS, iPadOS and Android | System photo pickers, share-sheet export, device memory budget, soft keyboard and IME, Pencil. Screenshots from devices. Asks for a maintainer OK on `unsafe` FFI outside `crates/sysmem` |
| #2802 | `apps/lightcraft-android`: Gradle project hosting the desktop egui UI | SAF pickers, phone layout of the desktop panels, command palette |
| #2950 | `ios/`: Xcode project, Swift bridge, iPad touch layout | Swift code; iPad only |
| #5305 | iOS SwiftUI | Swift UI; no description |

#818 was last updated against a `main` about 2,850 commits older than today's; merging today's `main`
into it conflicts in 90 files (checked 2026-12-10). This proposal does not replace them. It adds what none of them has: an editor designed for a phone
screen rather than the desktop panels made to fit. The platform shell work in #818 (pickers,
lifecycle, keyboard, memory) is the part this design expects to reuse; see [Shell](#shell).

## Audit

### Crates

The layering (`docs/architecture.md`) already keeps the engine free of UI: nothing below L5 depends on
egui, eframe, winit or rfd, and `cargo xtask layers` enforces it. Everything from L0 to L4 is reusable
on a phone as it is:

- **Decode and develop** (`raw`, `codecs`, `meta`, `develop`, `pipeline`): pure Rust, no platform code.
- **GPU** (`gpu`): wgpu compute with Metal, Vulkan and DX12 compiled in, and a CPU fallback on any
  GPU error. Metal covers every iPhone. Vulkan covers most Android phones from Android 7 on; phones
  whose Vulkan driver is missing or broken fall back to the CPU pipeline, which is the reference.
- **Library** (`catalog`): journal and snapshots on the local file system, in the app's sandbox.
- **Engine** (`engine`): `Session`, the command registry, render jobs that are `Send`, import, export
  through `lightcraft_engine::export`.
- **UI building blocks** (`ui-egui`): theme tokens, fonts, the translation table and the headless
  renderer (`headless::HeadlessView` with the CPU rasterizer in `softpaint`).

### Cross-compile check (run for this proposal)

`cargo check` of `lightcraft-engine` and `lightcraft-ui-egui` for `aarch64-linux-android` and
`aarch64-apple-ios`, at `main` b7d0cd4a, on Linux with Rust 1.97:

| Target | Result | How the C dependency was handled |
|---|---|---|
| `aarch64-linux-android` | **passes**, no Rust errors | `ring` (via `rustls` in `lightcraft-fetch`) compiled with host clang and stand-in headers, because the Android NDK could not be downloaded here |
| `aarch64-apple-ios` | **passes**, no Rust errors | `ring`'s C was replaced by empty objects, because there is no iOS SDK on Linux. Type-checking needs no objects; linking does |

So the whole engine and the desktop UI crate type-check for both phone targets with no source
change. That was not tested: a link, a run, a GPU on a phone. A real build needs the Android NDK or
Xcode, which this check did not have.

### What blocks a phone build

1. **No shell.** There is no Android activity or iOS app entry point on `main`. eframe 0.37 builds
   for Android with its `android-native-activity` feature (#818 and #2802 use it) and for iOS through
   winit 0.30.
2. **The one C dependency.** `ring`, through `rustls` in `lightcraft-fetch` (model downloads), needs
   the NDK's or Xcode's C compiler. It supports both targets; it only needs the toolchain.
3. **Pickers and sharing.** Photos arrive through the system photo picker (Android
   `ACTION_PICK_IMAGES` / SAF, iOS `PHPickerViewController`), which hands over copies or content URIs
   rather than paths. The engine imports paths, so the shell copies a picked photo into the sandbox
   first (both #818 and #2802 do this).
4. **Lifecycle.** A phone app can be suspended and killed at any time. The library must be persisted
   when the app goes to the background, and textures released on a memory warning.
5. **`unsafe`.** iOS UIKit calls go through `objc2` and Android JNI through `jni`, and both need
   `unsafe` blocks. AGENTS.md allows `unsafe` only in `crates/sysmem` and `crates/wincolor`, so the
   FFI needs either a maintainer's OK for a new crate (the question #818 asks) or a place in one of those.
6. **Desktop-only defaults.** `sysmem::release_free_memory` handles macOS only; iOS uses the same
   allocator and could share it. `gpu` asks for `HighPerformance`; on a phone that is the only GPU,
   but long full-resolution renders should still yield to the thermal state (Phase 5).

### UI options

Repository rule 11 rules out Tauri, Electron, webviews and handwritten JavaScript or TypeScript, and
says apps should be Rust only. That leaves:

| Option | Mobile support | Fit |
|---|---|---|
| **egui** (eframe + winit + wgpu) | Android through `android-activity` (shown on devices by #818 and #2802); iOS through winit (shown by #818). AccessKit has an Android adapter; its iOS adapter is still in progress | Already the UI toolkit; theme tokens, fonts, translations and headless screenshots are shared. **Chosen** |
| SwiftUI / Jetpack Compose with a Rust core | Native | Two UIs in two non-Rust languages; against rule 11 and against one engine-driven UI |
| Another Rust toolkit (Makepad, Slint, Iced) | Varies | Means a second set of widgets, themes and translations; no gain over egui here |

The shell still needs a few hundred lines of platform glue (JNI calls, a small Java activity for
picker results on Android, `objc2` calls on iOS). That is glue, not UI.

## Design

```
apps/lightcraft-mobile        shell: Android / iOS entry points, pickers, share, lifecycle (from #818)
    │  calls
crates/ui-touch  (L5)         touch-first editor: library grid, full-screen viewer, gestures, edit tools
    │  commands + render jobs     │ theme, fonts, translations
crates/engine    (L4)  ◄──────────┘ crates/ui-egui (L5): tokens, i18n, headless renderer
    │
pipeline · gpu · catalog · raw · codecs …  (unchanged)
```

- **`crates/ui-touch`** is a new L5 crate beside `ui-egui`. It owns the phone screens and nothing
  platform-specific: it runs on the desktop, in tests and headlessly. It changes engine state only
  through commands (`library.import`, `library.select`, `develop.set`, …), so everything it does is
  also scriptable (rule 14), and it reuses `ui-egui`'s theme tokens, fonts and `tr` translations.
- **Host interface.** The shell tells the UI about the platform through a small `Host` trait: ask
  the picker for photos, share a file. The UI tells the shell what it wants, and the shell answers
  with paths it has copied into the sandbox. A host that cannot do something says so, and the UI shows
  that (rule 15).
- **Lifecycle.** `TouchApp::on_pause` persists the library; `TouchApp::on_memory_warning` drops all
  photo textures and the engine's source caches, and the next frame asks again for what it shows.

### Screens

1. **Library**: the imported photos in a grid sized for fingers (three columns on a phone, more on
   wider screens), newest first, with an Import button in the top bar. An empty library shows one
   Import action.
2. **Viewer**: the photo full screen on black; swipe left and right for the next and previous photo;
   pinch and double tap to zoom; drag to pan when zoomed; a thin top bar with Back and the position.
3. **Editor** (Phase 3): the viewer with a bottom toolbar of tool groups (Light, Color, Effects,
   Detail, Crop, Masks, Presets). Each opens a sheet of full-width sliders over the lower part of the
   photo, so the photo stays visible. Holding the photo shows the original.

### Rendering and memory

- The grid asks the engine for thumbnail jobs (`Session::thumb_job`) at the cell size, which use the
  thumbnail cache on disk.
- The viewer asks for a render at the screen's pixel size (`Session::render_job`), never the full
  resolution, and keeps at most the shown photo and its two neighbours as textures. A swipe shows the
  neighbour at once.
- Jobs run on one worker thread, newest request first; results for photos no longer wanted are
  dropped. Rendering at reduced resolution while a slider moves and at full screen resolution when it
  stops is the engine's existing draft and stage-cache path (Phase 3).
- Full-resolution pixels exist only during export, which the engine already renders in tiles when it
  is large (#818 adds a phone-sized cap).

## Phases

| Phase | Scope | State |
|---|---|---|
| 1. Audit | This page | done |
| 2. Foundation | `ui-touch`: library grid, import through the host, viewer with swipe, zoom and pan, lifecycle hooks; desktop runner for development; mobile shell | `ui-touch` and the desktop runner in this change. Shell: adopt #818's |
| 3. Core editing | Light, Color and Effects sliders through `develop.set` inside `develop.beginInteraction` / `endInteraction` (one drag, one undo step), a draft render while a finger moves, Before held down, Undo and Redo (`edit.undo` / `edit.redo`) | in this change; tone curves, colour grading and the colour mixer are Phase 4 |
| 4. Professional tools | Curves, color grading wheels, presets, crop, masks, raw specifics | |
| 5. Export and performance | Full-resolution export to the share sheet, background work, memory caps, GPU on device, thermal state, device testing | |

## Verification

What this change verifies, and how:

- `cargo test -p lightcraft-ui-touch`: the screens' behaviour, driven headlessly with real engine
  sessions (import, swipe, zoom, lifecycle).
- `cargo clippy -p lightcraft-ui-touch --all-targets -D warnings` and `cargo xtask layers`.
- `cargo check -p lightcraft-ui-touch` for `aarch64-linux-android` and `aarch64-apple-ios`, with the
  `ring` workaround above.
- Headless screenshots at phone sizes from the CPU renderer.

Imports run as the desktop app's do: the engine's `ImportJob` reads the files on a thread of its own
and each batch joins the library between frames through `library.import`, ending as one undo step.

Known limit of this first slice: a zoomed photo
is the screen-sized picture enlarged, so it softens past about 2× until the viewer asks the engine for
the zoomed window (the desktop loupe already does).

Not verified: any run on a phone or simulator, GPU rendering on phone hardware, the pickers, and the
app's behaviour when suspended. They need an Android NDK and SDK, Xcode, and devices.
