# GlassDock v2.1.0

A lightweight, native **Windows 10/11** desktop application built with **C# and WPF (.NET 8)** combining a 60–120+ FPS macOS-style frosted-glass **Floating Dock**, an authentic two-phase GPU **Magic Lamp (Genie)** minimize/restore animation, an OLED **Dynamic Island**, and a full **Windows 11 Mica/Fluent Desktop Studio** (`WPF-UI`).

---

## What's New in v2.1.0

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
