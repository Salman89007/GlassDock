# GlassDock v3.0.0 — Pure Native Rust

A blazing-fast, ultra-lightweight native **Windows 10/11** desktop experience rewritten from the ground up in **Pure Native Rust** (`windows` Win32/WinRT bindings + `tiny-skia` 2D vector compositor + `fontdue` typography). Combines a 60–120 FPS macOS-style Liquid Glass **Floating Dock**, an authentic two-phase **Magic Lamp (Genie)** minimize/restore warp, a pitch-black OLED **Dynamic Island**, and an **Obsidian Liquid Glass Desktop Studio** in a single tiny standalone executable with zero runtime dependencies.

---

## What's New in v3.0.0 (Pure Native Rust Rewrite)

- **Zero Desktop Bars or DWM Artifacts — True Per-Pixel Alpha (`UpdateLayeredWindow`):**
  - Replaced C# / WPF / .NET 8 with a 100% native Win32 compositor rendering directly into 32-bit premultiplied BGRA DIB sections (`CreateDIBSection` + `UpdateLayeredWindow` with `ULW_ALPHA` & `AC_SRC_ALPHA`).
  - Every pixel outside the floating glass Dock pill, Dynamic Island capsule, and Magic Lamp mesh has `alpha = 0`, guaranteeing **zero solid grey/white bars**, **zero DWM non-client borders**, and **100% OS-level click-through** on Windows 10 and Windows 11.
- **Tiny Footprint & Near-Zero Idle CPU:**
  - Single native `GlassDock.exe` binary (~1.1 MB, no `.NET` runtime, no `WebView2`, no Electron).
  - Adaptive Win32 message loop runs smoothly up to **120 FPS** during hover magnification, spring morphs, and Magic Lamp animations, then sleeps cleanly when idle for near-0% CPU usage and minimal working-set RAM.
- **Elongated Liquid Glass macOS Floating Dock & Utility Shelf:**
  - Configurable **Dock Length (`dock_min_width_percent`, default `58%`)** with generous end padding, crisp 1px specular top rim, frosted vertical gradient, ambient shadow, Gaussian-cosine hover magnification, horizontal neighbor spread, and launch bounce physics.
  - Built-in right-side **Utility Shelf** separated by a glass divider: **Downloads**, **GlassDock Studio** (1-click access even with the Windows taskbar hidden), and a **live Recycle Bin** (auto-updating empty/full icon + right-click *Empty Recycle Bin*).
  - **Drag & Drop Pinning** (`WM_DROPFILES` for `.exe` and `.lnk` shortcuts) and native Win32 context menus for window switching, pinning/unpinning, and quick toggles.
- **True macOS Auto-Hide & Crash-Safe Windows Taskbar Hiding:**
  - **Always Auto-Hide** mode glides 100% off-screen (clearing to `alpha = 0` so zero pixels peek) and springs back up instantaneously on bottom-edge cursor contact with a reveal grace window. Smart-dodge mode also available.
  - Complete Windows 10/11 taskbar hiding (`ABM_SETSTATE` `ABS_AUTOHIDE`, `ShowWindow(SW_HIDE)` on `Shell_TrayWnd` + `Shell_SecondaryTrayWnd`, `SPI_SETWORKAREA` reclamation, and `SetWinEventHook` watchdog on `explorer.exe`) backed by crash-safe `taskbar-state.json` persistence, `Drop` cleanup, `WM_ENDSESSION` handling, and a panic hook (`TaskbarService::restore_from_panic()`).
- **Two-Phase Magic Lamp (Genie) Minimize & Restore Animation:**
  - Real-time cosine S-curve (`0.5 - 0.5 * cos(pi * t)`) scanline mesh warping captured window snapshots (`PrintWindow` + `DWMWA_EXTENDED_FRAME_BOUNDS`) smoothly into and out of the target dock icon, plus an interactive live preview button in Studio.
- **OLED Dynamic Island:**
  - Pitch-black hardware-style capsule (`#04060A`) driven by second-order damped springs (`DampedSpring`), smoothly morphing between auto-tucked idle, **Live Media** (WinRT GSMTC playback controls + animated 4-bar equalizer), **CoreAudio Volume/Mute HUD**, **Battery Alerts**, and an expanded clock/media/status card.
- **Native Obsidian Liquid Glass Studio & System Tray:**
  - Flicker-free native Win32 dark-titlebar settings dashboard (`1180×780` DIPs) featuring Dashboard & Live Telemetry, Dock Studio & Pinned Apps Manager, Dynamic Island controls, Appearance & Accent Swatches, and System & Updates—plus single-instance IPC and a native system tray icon.

---

## Building from Source

### Prerequisites
- Windows 10 (19041+) or Windows 11
- [Rust stable toolchain](https://rustup.rs/) (`msvc` target)

### Check, Lint & Test
```powershell
cargo clippy --all-targets -- -D warnings
cargo test
```

### Build Native Release Executable
```powershell
cargo build --release
```

Standalone executable output:
```text
target/release/GlassDock.exe
```

Configuration is stored in `%APPDATA%\GlassDock\config_v3.json`.

---

## License & Releases
Download pre-built standalone `GlassDock.exe` binaries from **[GitHub Releases](https://github.com/Salman89007/GlassDock/releases)**.
