# GlassDock

A lightweight, native **Windows 10/11** desktop application built with **C# and WPF (.NET 8)** that combines a macOS-style frosted-glass **Floating Dock**, a GPU-accelerated **Magic Lamp (Genie)** minimize/restore warp animation, and an Apple-style **Dynamic Island** at the top center of your screen.

---

## Features

### Floating macOS-Style Dock
- **Frosted Glass Design:** Frameless, topmost, excluded from Alt+Tab (`WS_EX_TOOLWINDOW`), rounded glass pill with subtle top sheen, 1px translucent border, and ambient shadow.
- **Pinned + Running Apps:** Displays pinned apps (persisted in `%AppData%\GlassDock\config.json`) alongside active taskbar windows (`EnumWindows` / `DWMWA_CLOAKED` aware, including UWP apps), separated by a clean divider with glowing running indicators.
- **High-Resolution Icons:** Extracts crisp shell icons (`SHIL_JUMBO` / `SHIL_EXTRALARGE`) with automatic fallback and strict Win32 handle cleanup.
- **Cosine Hover Magnification:** Smooth, frame-rate-independent macOS-style magnification curve that unsubscribes from the render loop when idle for near-0% idle CPU/GPU usage.
- **Drag-and-Drop & Context Menu:** Drag `.exe` or `.lnk` shortcuts directly onto the dock to pin them; right-click any icon to Open/Focus, Open New Instance, Pin/Unpin, or Close Window.
- **Auto-Hide:** Optionally slides away when a window maximizes or overlaps the dock, revealing smoothly when the cursor touches the bottom edge.

### Magic Lamp (Genie) Minimize & Restore Effect
- Captures a fast window snapshot via Win32 `PrintWindow` (`PW_RENDERFULLCONTENT`) and animates a GPU-accelerated 3D subdivided Bézier funnel mesh (`Viewport3D` + `MeshGeometry3D`) seamlessly into or out of the exact clicked Dock icon coordinates.
- Toggleable in Settings with customizable animation duration (`180–900 ms`).

### Dynamic Island
- **Click-Through Floating Pill:** Anchored to the top center of the primary monitor with smooth Cubic/Spring morphing transitions.
- **Live Media Controls (WinRT SMTC):** Hooks into `GlobalSystemMediaTransportControlsSessionManager` (Spotify, Chrome, Edge, YouTube, VLC, etc.) showing album art, animated 4-bar equalizer, track/artist info, and Previous / Play-Pause / Next controls on hover or click.
- **System Volume & Mute HUD (CoreAudio):** Hooks into Windows CoreAudio via `NAudio` (`MMDeviceEnumerator` + `IMMNotificationClient`) to morph into a sleek volume bar whenever system volume or mute changes.
- **Battery & Charging Alerts:** Displays brief color-coded alerts when plugged in, unplugged, or hitting low/critical battery thresholds.

### System Integration & Settings
- **Fullscreen Detection:** Automatically hides both the Dock and Dynamic Island when fullscreen games or videos are active (`SHQueryUserNotificationState` + foreground monitor bounds check).
- **System Tray Icon:** Quick access to *Settings*, *Reload Dock*, *Toggle Dock*, *Toggle Island*, and *Exit*.
- **Windows 11 Acrylic Settings UI:** Customize icon size, magnification scale, auto-hide, Magic Lamp toggle/speed, Dynamic Island hover delay, Dark/Light glass theme, glass opacity, and *Launch on Windows Startup* (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

---

## Project Structure

```text
GlassDock/
├── Assets/                  # Application & tray icon
├── Models/                  # AppSettings, DockItem, MediaInfo, IslandMode
├── Native/                  # Win32 P/Invoke, Blur, IconExtractor, WindowEnumerator, Snapshot, Fullscreen
├── Services/                # Settings, MagicLamp, DockApp, Media, Audio, Battery, TrayIcon
├── ViewModels/              # DockViewModel, IslandViewModel, SettingsViewModel
├── Views/                   # DockWindow, IslandWindow, MagicLampOverlayWindow, SettingsWindow
├── App.xaml / App.xaml.cs   # Lifecycle, single-instance guard, fullscreen monitor
└── GlassDock.csproj         # .NET 8 WPF project (net8.0-windows10.0.19041.0)
```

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

The standalone executable will be generated at:
```text
bin/Release/net8.0-windows10.0.19041.0/win-x64/publish/GlassDock.exe
```

---

## Automated Releases
Pushing a semantic version tag (`v*.*.*`) triggers [`.github/workflows/release.yml`](.github/workflows/release.yml) on `windows-latest` to compile the self-contained single-file `GlassDock.exe` and publish it as a GitHub Release automatically.
