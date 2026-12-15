# GlassDock v2.0.0

A lightweight, native **Windows 10/11** desktop application built with **C# and WPF (.NET 8)** combining a 60–120+ FPS macOS-style frosted-glass **Floating Dock**, an authentic two-phase GPU **Magic Lamp (Genie)** minimize/restore animation, an Apple-style **Dynamic Island**, and a full **Windows 11 Mica/Fluent Dashboard Studio** (`WPF-UI`).

---

## What's New in v2.0.0

- **Zero-Layout-Thrash Vsync Spring Engine (`SpringPhysics`):** Replaced `DispatcherTimer` animations and layout-mutating hover scaling with vsync-locked `CompositionTarget.Rendering` + `Stopwatch` delta-time springs that automatically detach to **0% idle CPU**.
- **GPU-Only Dock Magnification (`RenderTransform`):** Smooth Gaussian/cosine bell curve magnification, horizontal neighbor spreading, vertical lift, and launch bounce via `ScaleTransform` + `TranslateTransform` over a custom GPU-drawn `GlassPillVisual`.
- **Two-Phase 24×24 Magic Lamp (Genie) Warp:** Upgraded to a 24×24 GPU `Viewport3D` textured mesh (`1,152` triangles) with authentic Phase 1 cosine S-curve funnel formation (`0.5 - 0.5 * cos(π * t)`) and Phase 2 liquid slide into the exact Dock icon coordinates, plus a live **"Test Magic Lamp"** preview button.
- **Standalone Fluent Dashboard (`WPF-UI`):** Full Windows 11 Mica/Acrylic application with left-sidebar navigation:
  - **Home & Dashboard:** Live module toggles, RAM/FPS/DPI telemetry, and live Magic Lamp test button.
  - **Dock Studio:** Live sliders for icon size, magnification scale & radius, spacing, glass opacity, position, auto-hide, and a visual **Pinned Apps Manager** (add/remove/reorder).
  - **Dynamic Island:** Per-module toggles (Media SMTC, CoreAudio Volume HUD, Battery Alerts), hover delay, pill scale, and live HUD preview buttons.
  - **Appearance:** Dark / Light / Auto (Windows Theme) frosted glass, corner radius, border glow intensity, and accent tint swatches.
  - **System & Updates:** Launch on Startup, Start Minimized to Tray, Fullscreen auto-hide, Genie curve tuning, config folder shortcut, and GitHub links.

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
