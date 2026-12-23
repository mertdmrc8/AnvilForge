# Anvil Forge v1.0.0 Implementation Plan

**Goal:** Build **Anvil Forge**, a lightweight native Rust (`eframe`/`egui`/`glow`) desktop launcher and package manager for **AnvilGrid**, **AnvilWrite**, and upcoming **AnvilPress**.

**Architecture:** Single modular Rust crate (`anvilforge`) with focused modules (`theme`, `settings`, `catalog`, `recent`, `updater`, `win_chrome`, `icons`, `fonts`, `app`, `tests`) matching the exact Fluent visual design, 5 shared themes, and borderless window chrome of AnvilGrid and AnvilWrite.

**Tech Stack:** Rust 2021, `eframe`/`egui` 0.31 (`glow`), `image` 0.25, `serde`/`serde_json` 1, `ureq` 2 + `native-tls`, `semver` 1, `rfd` 0.15, `memory-stats` 1.2, Inno Setup 6.

## Global Constraints
- Zero `"Anvil Office Suite"`, `"MS Word"`, `"MS Excel"`, or `"MS Office"` strings anywhere in UI, docs, or installers; brand strictly as **Anvil Forge** (+ **AnvilGrid**, **AnvilWrite**, **AnvilPress**).
- Unified borderless Fluent titlebar (`with_decorations(false)`) with crisp `−`, `□`/`❐`, `×` buttons, drag-to-move, double-click maximize, 8-way resize, and Windows 11 rounded corners.
- All 5 themes (`Dark`, `DarkGray`, `Light`, `White`, `Midnight`) must pass WCAG >= 4.5:1 text contrast and sync safely to `AnvilGrid` and `AnvilWrite` without clobbering existing fields in their `settings.json`.
- Zero emoji icons (pure anti-aliased vector icons + embedded 256×256 PNG squircle icons); `PointingHand` cursor on every clickable element; zero overlap from `820×540` to `1440×900`.
- Offline-clean build using cached crates, 0 compiler warnings in both test and release builds.

## Review Focus
- Corrupted or missing `%LOCALAPPDATA%\AnvilGrid\settings.json` / `AnvilWrite\settings.json` must never crash theme sync or recent-file loading.
- Theme sync must preserve every existing key in `AnvilGrid`/`AnvilWrite` settings JSON (never overwrite the whole file with defaults).
- Launching an app when the `.exe` is missing or moved must surface a clear Turkish error message and offer 1-click Install.
- Dragging unsupported file extensions onto Anvil Forge must show a friendly notice instead of failing silently.
- Narrow window (`820×540`) across all 4 tabs and all 5 themes must have zero overlap between topbar controls, sidebar, cards, and modals.
