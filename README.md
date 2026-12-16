# GlassDock v2.2.0

A lightweight, native **Windows 10/11** desktop application built with **C# and WPF (.NET 8)** combining a 60–120+ FPS macOS-style Liquid Glass **Floating Dock**, an authentic two-phase GPU **Magic Lamp (Genie)** minimize/restore animation, an OLED **Dynamic Island**, and a full **Windows 11 Mica/Fluent Desktop Studio** (`WPF-UI`).

---

## What's New in v2.2.0

- **Liquid Glass v2.2 UI Redesign (Designed in Figma):**
  - Refreshed Dashboard Studio (`v2.2` accent badges, `#38BDF8` active navigation rail, `ENGINE LIVE` telemetry card, updated hero showcase & 5-icon live preview), elongated Liquid Glass Floating Dock with pill-shaped active app indicators, and refined OLED Dynamic Island proportions.
- **Elongated macOS Dock Length & Right-Side Utility Shelf:**
  - Configurable **Dock Length (`DockMinWidthPercent`, default `58%`)** with generous `24px` end padding and `13px` icon spacing for an authentic long macOS dock silhouette.
  - Built-in right-side **Utility Shelf** separated by a glass divider: **Downloads**, **GlassDock Studio** (1-click access even with the Windows taskbar hidden), and a **live Recycle Bin** (auto-updates empty/full icons + right-click *Empty Recycle Bin*).
- **True macOS Auto-Hide Feel:**
  - Enabled by default (`Always Auto-Hide` mode): glides 100% off-screen when unused and springs back up instantaneously via a 50ms (20 Hz) bottom-edge trigger with a `750ms` reveal grace window.
- **Bulletproof Complete Windows 10/11 Taskbar Hiding:**
  - Combines `ABM_SETSTATE` (`ABS_AUTOHIDE`), `ShowWindow(SW_HIDE)` on `Shell_TrayWnd` + `Shell_SecondaryTrayWnd`, **`SPI_SETWORKAREA`** full-screen work-area reclamation, and a scoped **`SetWinEventHook` (`EVENT_OBJECT_SHOW`)** on `explorer.exe` so the taskbar never flashes or leaves a 2px bottom line—with crash-safe restoration of both AppBar state and WorkArea on exit.
- **Desktop Overlay Stability Fixes:**
  - Scoped WPF-UI Mica backdrop strictly to `MainWindow` (preventing Mica/grey bar bleed onto `DockWindow` and `IslandWindow`), wired Win32 `WM_NCHITTEST` (`HTTRANSPARENT`) click-through outside active pills, fixed initial pill layout alignment, and replaced full-width `DropShadowEffect` with lightweight direct ambient shadows.

---

## Previous Release (v2.1.0)

- **Complete Windows Taskbar Hiding & Crash-Safe Recovery (`TaskbarAutoHideService`):**
  - Automatically reclaims the reserved taskbar `WorkArea` (`ABM_SETSTATE` / `ABS_AUTOHIDE`) **and** hides `Shell_TrayWnd` + `Shell_SecondaryTrayWnd` (`SW_HIDE`) while the Dock is active—eliminating Windows 11's bottom grey auto-hide peek bar and preventing the native taskbar from popping up over the Dock.
  - Crash-safe recovery marker (`taskbar-state.json`) and shutdown hooks (`OnExit`, `ProcessExit`, `SessionEnding`, unhandled exception handlers) guarantee the user's exact pre-GlassDock taskbar configuration is always restored.
- **Zero Desktop Grey Bar / DWM Artifact Elimination:**
  - Removed deprecated `DwmEnableBlurBehindWindow` calls on layered `AllowsTransparency` overlays and explicitly suppressed Windows 11 DWM non-client borders (`DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`, `DWMWA_NCRENDERING_POLICY = DWMNCRP_DISABLED`), completely removing greyish rectangle/bar artifacts on Windows 10/11 desktops.
- **Smart Auto-Tuck OLED Dynamic Island:**
  - Deep pitch-black OLED capsule (`#040508`) now smoothly tucks into the top bezel when idle (so it never leaves a grey bar on desktop wallpaper or blocks maximized browser tabs) and glides down automatically on media playback, CoreAudio volume/mute changes, battery alerts, or touching the top-center screen edge. Optional *"Show Capsule When Idle"* toggle available in Studio.
- **Refined Dock Physics, Hit-Testing & Context Menus:**
  - Expanded pill-scoped hit-testing (`GlassPillVisual.HitTestCore`) tracks horizontal neighbor spreading and magnified icon headroom so outer icons never prematurely collapse on hover.
  - Multi-window switcher in Dock icon right-click menus, direct right-click Studio/Quick-Settings menus on both the Dock pill and Dynamic Island (so Studio is always one click away even while the Windows taskbar & system tray are hidden), PerMonitorV2 DPI pixel accuracy, and `WindowsApps` alias matching (`wt.exe` ↔ `WindowsTerminal.exe`).
- **Redesigned Fluent Desktop Studio (`WPF-UI`):**
  - Refreshed hero showcase, live miniature desktop preview, smooth page transitions, and full high-contrast legibility across both **Dark** and **Light** Fluent themes.

---

## Building & Publishing

### Prerequisites
- Windows 10 (19041+) or Windows 11
- [.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0)

### Build locally
```powershell
dotnet build -c Release
```

### Publish standalone single-file `.exe`
```powershell
dotnet publish -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true
```

Standalone executable output:
```text
bin/Release/net8.0-windows10.0.19041.0/win-x64/publish/GlassDock.exe
```

---

## License & Releases
Download pre-built standalone `GlassDock.exe` binaries from **[GitHub Releases](https://github.com/Salman89007/GlassDock/releases)**.
