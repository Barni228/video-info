# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

Video Info: a small Rust desktop app built with [Slint](https://slint.rs/) that uses the MediaInfo library to display metadata (container, codecs, resolution, bitrate, chapters, subtitles) for a video / audio file.
It has to be cross-platform (works with Mac and Windows)

## Commands

- Build: `cargo build`
- Run: `cargo run`
- Release build: `cargo build --release`
- Check without building: `cargo check`
- Test: `cargo test` (unit tests for the pure formatting/parsing helpers only — there is no UI test harness)
- Lint: `cargo clippy --all-targets`
- Package as `.app`/`.dmg` (macOS): `cargo packager --release` (uses `[package.metadata.packager]` in [Cargo.toml](Cargo.toml); runs `cargo build --release` first via `before-packaging-command`)

## Architecture

Data flows in one direction: a file arrives (drag-drop, file picker, "Open With", or CLI arg) → MediaInfo reads it on a background thread → its JSON report is deserialized → that becomes sections of label/value rows → the sections are pushed into the Slint UI.

### Rust ([src/](src/))

- **[main.rs](src/main.rs)** — startup path only: select the `winit` backend (required for native OS drag-and-drop via `WindowEvent::DroppedFile`), turn off macOS window tabs (their menu items break Slint's updates to the View menu), create both windows, call `ui::wire`, handle the "opened via CLI arg" case, run the event loop.
- **[file_kind.rs](src/file_kind.rs)** — the video/audio extension lists, used both for the file picker's filters and to word errors: an unreadable `.mp4` is a damaged video, an unreadable `.pdf` was never media at all.
- **[settings.rs](src/settings.rs)** — the persisted `Settings` (font size, theme, always-on-top, update interval), where the JSON file lives per-platform, and `SettingsStore`, which holds them in memory and writes through to disk on every change. `ThemeSetting::ALL` and `UpdateInterval::ALL` are the single source of truth for their dropdowns' contents and ordering — the Settings window gets both lists from Rust rather than hardcoding them. The store is a `Mutex` rather than a `RefCell` because the update check records its result from the background thread it runs on.
- **[libmediainfo.rs](src/libmediainfo.rs)** — all the `unsafe` code for MediaInfo: finding the library (next to the executable, in the `.app`'s `Frameworks`, in `binaries/` under `cargo run`, then Homebrew), loading it at runtime, and `read`, which returns a file's report as JSON. Reads are serialized behind a `Mutex`, because concurrent ones fail now and then. It only ever tries full paths: a bare `MediaInfo.dll` would also be looked up in the current folder, i.e. next to whatever video was opened.
- **[mediainfo.rs](src/mediainfo.rs)** — deserializes that JSON into `Report`/`Track`. A `Track` keeps MediaInfo's field names in a map, and accessor methods (codec name, speaker layout, bitrates, chapters) turn them into something usable. It also owns every user-facing failure message: `run` checks the path first (missing, folder, empty, unreadable), then `interpret` decides whether the report describes media at all, since MediaInfo reports on any file, and picks the `Error` variant if not. `headline`/`detail` are the two lines the UI shows. A file that is cut short but still readable comes back as `Analysis { report, warning }` rather than an error.
- **[report.rs](src/report.rs)** — turns a `Report` into what the UI displays, in display order: `summary` (the one-line gist under the file name) and `sections` (titled groups of `InfoRow`s), plus `as_text` for the raw-text view and the Copy button. The `human_*` formatting helpers live here. A row with an empty label is a section's only remark ("None"). A lone audio track gets a row per detail; several get one row each. Its `Media` enum (movie / audio / image, the last split by whether it animates) decides which sections appear: an absence is only worth mentioning where the thing could have been there, so "Audio: None" shows for a movie but not a GIF, and a still image gets no duration or frame rate.
- **[update.rs](src/update.rs)** — asks the GitHub releases API whether a newer version exists, compares it against `CARGO_PKG_VERSION`, and opens the releases page in the browser. It only ever *notifies*: nothing is downloaded or installed, because the app ships unsigned. Every network failure is `None` — an update check isn't worth an error message.
- **[ui.rs](src/ui.rs)** — everything that touches the Slint windows: pushing stored settings in, applying the theme to both windows' `Theme` global and title bars, wiring drag-and-drop/browse/copy/settings callbacks, and `analyze_file`, which spawns the background probe and marshals the result back via `slint::invoke_from_event_loop`.
- **[macos_open.rs](src/macos_open.rs)** — macOS-only. Receives files from Finder "Open With" by adding `application:openURLs:` to winit's existing `NSApplicationDelegate` class at runtime (winit crashes if the delegate is replaced). Raw libobjc FFI; read the file header before touching it.

### Slint ([ui/](ui/))

[build.rs](build.rs) compiles [ui/app.slint](ui/app.slint), which is only a set of re-exports — anything Rust needs to reach must be exported from there.

On Windows it also embeds the app's display name and [icons/icon.ico](icons/icon.ico) into the `.exe`; without them Windows shows the file name, `video-info.exe`, instead of "Video Info".

- **[ui/theme.slint](ui/theme.slint)** — the `Theme` global (Catppuccin Mocha/Latte palette) and `ThemeMode` enum. Globals are per top-level component, so Rust must set `mode`/`system-is-dark` on _both_ windows (`ui::apply_theme` does). It also holds `ThemeBridge`, a zero-sized element each Window places once: it copies `Theme.is-dark` into the std-widgets `Palette.color-scheme`, so the std-widgets still in use (`ScrollView`'s scroll bars) — which draw from that palette, not from `Theme` — follow the chosen theme instead of the OS's. Blue (`accent-color`) is kept for things that can be clicked.
- **[ui/widgets.slint](ui/widgets.slint)** — the app's own controls (`ThemedButton`, `ResetButton`, `ThemedSwitch`, `ThemedSlider`, `Dropdown`), used instead of the std-widgets ones because those can't take `Theme`'s colors. Also `SelectableText`, the read-only `TextInput` used wherever text should be selectable/copyable. Sizes are in `rem`, so they follow both the font-size setting and zoom.
- **[ui/info-view.slint](ui/info-view.slint)** — the report: the `InfoRow`/`InfoSection` structs, and the cards that show them. Clicking a row copies its value while dragging selects text. A `TextInput` keeps clicks to itself, so Rust counts them (`PlainClicks` in `ui.rs`) and the row under the pointer reacts to the count changing.
- **[ui/main-window.slint](ui/main-window.slint)** — `AppWindow`, with the start screen and the "Drop to open" overlay. State comes in as `in-out property`s set from Rust; user actions go out as callbacks. Everything is sized in `rem`: `zoom` (View menu) and `base-font-size` both feed `default-font-size`.
- **[ui/settings-window.slint](ui/settings-window.slint)** — `SettingsWindow`, plus its `SettingRow` component. Defaults for the reset buttons and the theme/update-interval lists are supplied by Rust so they aren't duplicated here. Its `preferred-height` does **not** decide the size it opens at: the content is in a `ScrollView`, which reports a small preferred height of its own and wins, so the window would open at `min-height`. `ui::size_settings_window` sets the starting size from the `content-height` property instead, leaving `min-height` as the floor the user can shrink to.

### Editing the UI

Use the Slint LSP extension (`Slint.slint`, listed in [.vscode/extensions.json](.vscode/extensions.json)) for `.slint` editing. Any new UI property or callback must be mirrored with corresponding `app.set_*`/`app.on_*` calls in [src/ui.rs](src/ui.rs).
