use crate::canvas::{Canvas, Color, FontCache, LayeredSurface};
use crate::physics::RenderTelemetry;
use crate::settings::{AppSettings, PinnedAppEntry, SettingsStore};
use crate::win32_apps::{
    extract_icon_for_file, get_dpi_scale, get_primary_work_area, get_window_dpi_scale, resolve_lnk,
};
use std::ffi::c_void;
use std::path::Path;
use std::sync::Once;
use windows::core::{PCWSTR, PWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyWindow, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW, HICON, ICON_BIG, ICON_SMALL,
    IDC_ARROW, IDC_HAND, IDI_APPLICATION, IMAGE_ICON, IsIconic, IsWindowVisible, LR_DEFAULTCOLOR,
    LoadCursorW, LoadIconW, LoadImageW, MINMAXINFO, RegisterClassExW, SW_HIDE, SW_RESTORE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetCursor, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SETICON, WM_SIZE, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

const STUDIO_CLASS_NAME: PCWSTR = w!("GlassDock_StudioWindow_v3");
const DEFAULT_W_DIP: f32 = 1180.0;
const DEFAULT_H_DIP: f32 = 780.0;
const MIN_W_DIP: f32 = 960.0;
const MIN_H_DIP: f32 = 680.0;
const SIDEBAR_W: f32 = 248.0;

static REGISTER_STUDIO_CLASS: Once = Once::new();

const ACCENT_SWATCHES: [(&str, &str); 7] = [
    ("Ocean Blue", "#5B8CFF"),
    ("Violet Glass", "#A78BFA"),
    ("Cyan Frost", "#38BDF8"),
    ("Emerald Mint", "#34D399"),
    ("Rose Quartz", "#FB7185"),
    ("Amber Gold", "#FBBF24"),
    ("Pure Silver", "#E2E8F0"),
];

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum StudioAction {
    UpdateSettings(AppSettings),
    PreviewMagicLamp,
    ReloadDock,
    PreviewVolume,
    PreviewBattery,
    OpenGitHub,
    OpenReleases,
    OpenConfigFolder,
    ResetDefaults,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Dashboard,
    DockStudio,
    DynamicIsland,
    Appearance,
    SystemUpdates,
}

impl Page {
    const ALL: [Page; 5] = [
        Page::Dashboard,
        Page::DockStudio,
        Page::DynamicIsland,
        Page::Appearance,
        Page::SystemUpdates,
    ];

    fn title(self) -> &'static str {
        match self {
            Page::Dashboard => "Home & Dashboard",
            Page::DockStudio => "Dock Studio",
            Page::DynamicIsland => "Dynamic Island",
            Page::Appearance => "Appearance",
            Page::SystemUpdates => "System & Updates",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonId {
    PreviewMagicLamp,
    ReloadDock,
    AddPinnedApp,
    PreviewVolume,
    PreviewBattery,
    OpenGitHub,
    OpenReleases,
    OpenConfigFolder,
    ResetDefaults,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToggleId {
    DockEnabled,
    IslandEnabled,
    MagicLampEnabled,
    HideWindowsTaskbar,
    DockAutoHide,
    DockAlwaysAutoHide,
    DockShowUtilityShelf,
    IslandMediaEnabled,
    IslandVolumeHudEnabled,
    IslandBatteryAlertsEnabled,
    IslandShowWhenIdle,
    LaunchOnStartup,
    StartMinimizedToTray,
    HideInFullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderId {
    MagicLampDuration,
    MagicLampCurveTension,
    DockIconSize,
    DockMagnificationScale,
    DockMagnificationRadius,
    DockIconSpacing,
    DockMinWidthPercent,
    GlassOpacity,
    IslandHoverExpandDelay,
    IslandPillScale,
    DockCornerRadius,
    BorderGlowIntensity,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ControlKind {
    NavTab(Page),
    Button(ButtonId),
    Toggle(ToggleId),
    Slider {
        id: SliderId,
        min: f64,
        max: f64,
        step: f64,
    },
    DockPosition(usize),
    GlassTheme(usize),
    AccentSwatch(usize),
    PinnedMoveUp(usize),
    PinnedMoveDown(usize),
    PinnedRemove(usize),
}

#[derive(Debug, Clone, Copy, Default)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy)]
struct HitTarget {
    rect: RectF,
    kind: ControlKind,
}

#[derive(Debug, Clone, Copy)]
struct ActiveSliderDrag {
    id: SliderId,
    track_x: f32,
    track_w: f32,
    min: f64,
    max: f64,
    step: f64,
}

struct StudioInner {
    canvas: Canvas,
    surface: LayeredSurface,
    fonts: FontCache,

    dpi_scale: f64,
    client_w: u32,
    client_h: u32,

    active_page: Page,
    scroll_y: f32,
    max_scroll_y: f32,

    cursor_dip: Option<(f32, f32)>,
    tracking_leave: bool,
    pointer_on_interactive: bool,
    active_slider: Option<ActiveSliderDrag>,
    hit_targets: Vec<HitTarget>,

    settings: AppSettings,
    dock_status: String,
    island_status: String,
    fps_label: String,
    mem_label: String,
    dpi_label: String,

    pending_actions: Vec<StudioAction>,
    open_file_picker_requested: bool,
    force_closing: bool,
    dirty: bool,
}

impl StudioInner {
    fn new(settings: &AppSettings, dpi_scale: f64, client_w: u32, client_h: u32) -> Self {
        Self {
            canvas: Canvas::new(client_w.max(1), client_h.max(1)),
            surface: LayeredSurface::new(),
            fonts: FontCache::new(),

            dpi_scale,
            client_w: client_w.max(1),
            client_h: client_h.max(1),

            active_page: Page::Dashboard,
            scroll_y: 0.0,
            max_scroll_y: 0.0,

            cursor_dip: None,
            tracking_leave: false,
            pointer_on_interactive: false,
            active_slider: None,
            hit_targets: Vec::with_capacity(64),

            settings: settings.clone(),
            dock_status: "Active".to_string(),
            island_status: "Idle".to_string(),
            fps_label: "60 FPS".to_string(),
            mem_label: "—".to_string(),
            dpi_label: format!("{}%", (dpi_scale * 100.0).round() as i32),

            pending_actions: Vec::new(),
            open_file_picker_requested: false,
            force_closing: false,
            dirty: true,
        }
    }

    fn emit_settings(&mut self) {
        self.settings.sanitize();
        self.pending_actions
            .push(StudioAction::UpdateSettings(self.settings.clone()));
        self.dirty = true;
    }

    fn get_toggle(&self, id: ToggleId) -> bool {
        match id {
            ToggleId::DockEnabled => self.settings.dock_enabled,
            ToggleId::IslandEnabled => self.settings.island_enabled,
            ToggleId::MagicLampEnabled => self.settings.magic_lamp_enabled,
            ToggleId::HideWindowsTaskbar => self.settings.hide_windows_taskbar,
            ToggleId::DockAutoHide => self.settings.dock_auto_hide,
            ToggleId::DockAlwaysAutoHide => self.settings.dock_always_auto_hide,
            ToggleId::DockShowUtilityShelf => self.settings.dock_show_utility_shelf,
            ToggleId::IslandMediaEnabled => self.settings.island_media_enabled,
            ToggleId::IslandVolumeHudEnabled => self.settings.island_volume_hud_enabled,
            ToggleId::IslandBatteryAlertsEnabled => self.settings.island_battery_alerts_enabled,
            ToggleId::IslandShowWhenIdle => self.settings.island_show_when_idle,
            ToggleId::LaunchOnStartup => self.settings.launch_on_startup,
            ToggleId::StartMinimizedToTray => self.settings.start_minimized_to_tray,
            ToggleId::HideInFullscreen => self.settings.hide_in_fullscreen,
        }
    }

    fn flip_toggle(&mut self, id: ToggleId) {
        match id {
            ToggleId::DockEnabled => self.settings.dock_enabled = !self.settings.dock_enabled,
            ToggleId::IslandEnabled => self.settings.island_enabled = !self.settings.island_enabled,
            ToggleId::MagicLampEnabled => {
                self.settings.magic_lamp_enabled = !self.settings.magic_lamp_enabled;
            }
            ToggleId::HideWindowsTaskbar => {
                self.settings.hide_windows_taskbar = !self.settings.hide_windows_taskbar;
            }
            ToggleId::DockAutoHide => self.settings.dock_auto_hide = !self.settings.dock_auto_hide,
            ToggleId::DockAlwaysAutoHide => {
                self.settings.dock_always_auto_hide = !self.settings.dock_always_auto_hide;
            }
            ToggleId::DockShowUtilityShelf => {
                self.settings.dock_show_utility_shelf = !self.settings.dock_show_utility_shelf;
            }
            ToggleId::IslandMediaEnabled => {
                self.settings.island_media_enabled = !self.settings.island_media_enabled;
            }
            ToggleId::IslandVolumeHudEnabled => {
                self.settings.island_volume_hud_enabled = !self.settings.island_volume_hud_enabled;
            }
            ToggleId::IslandBatteryAlertsEnabled => {
                self.settings.island_battery_alerts_enabled =
                    !self.settings.island_battery_alerts_enabled;
            }
            ToggleId::IslandShowWhenIdle => {
                self.settings.island_show_when_idle = !self.settings.island_show_when_idle;
            }
            ToggleId::LaunchOnStartup => {
                self.settings.launch_on_startup = !self.settings.launch_on_startup;
            }
            ToggleId::StartMinimizedToTray => {
                self.settings.start_minimized_to_tray = !self.settings.start_minimized_to_tray;
            }
            ToggleId::HideInFullscreen => {
                self.settings.hide_in_fullscreen = !self.settings.hide_in_fullscreen;
            }
        }
        self.emit_settings();
    }

    fn get_slider(&self, id: SliderId) -> f64 {
        match id {
            SliderId::MagicLampDuration => f64::from(self.settings.magic_lamp_duration_ms),
            SliderId::MagicLampCurveTension => self.settings.magic_lamp_curve_tension,
            SliderId::DockIconSize => self.settings.dock_icon_size,
            SliderId::DockMagnificationScale => self.settings.dock_magnification_scale,
            SliderId::DockMagnificationRadius => self.settings.dock_magnification_radius,
            SliderId::DockIconSpacing => self.settings.dock_icon_spacing,
            SliderId::DockMinWidthPercent => self.settings.dock_min_width_percent,
            SliderId::GlassOpacity => self.settings.glass_opacity,
            SliderId::IslandHoverExpandDelay => {
                f64::from(self.settings.island_hover_expand_delay_ms)
            }
            SliderId::IslandPillScale => self.settings.island_pill_scale,
            SliderId::DockCornerRadius => self.settings.dock_corner_radius,
            SliderId::BorderGlowIntensity => self.settings.border_glow_intensity,
        }
    }

    fn set_slider(&mut self, id: SliderId, val: f64) -> bool {
        let changed = match id {
            SliderId::MagicLampDuration => {
                let v = val.round().clamp(180.0, 900.0) as i32;
                let diff = self.settings.magic_lamp_duration_ms != v;
                self.settings.magic_lamp_duration_ms = v;
                diff
            }
            SliderId::MagicLampCurveTension => {
                let v = (val * 20.0).round() / 20.0;
                let diff = (self.settings.magic_lamp_curve_tension - v).abs() > 1e-4;
                self.settings.magic_lamp_curve_tension = v;
                diff
            }
            SliderId::DockIconSize => {
                let v = val.round();
                let diff = (self.settings.dock_icon_size - v).abs() > 1e-4;
                self.settings.dock_icon_size = v;
                diff
            }
            SliderId::DockMagnificationScale => {
                let v = (val * 20.0).round() / 20.0;
                let diff = (self.settings.dock_magnification_scale - v).abs() > 1e-4;
                self.settings.dock_magnification_scale = v;
                diff
            }
            SliderId::DockMagnificationRadius => {
                let v = (val * 10.0).round() / 10.0;
                let diff = (self.settings.dock_magnification_radius - v).abs() > 1e-4;
                self.settings.dock_magnification_radius = v;
                diff
            }
            SliderId::DockIconSpacing => {
                let v = val.round();
                let diff = (self.settings.dock_icon_spacing - v).abs() > 1e-4;
                self.settings.dock_icon_spacing = v;
                diff
            }
            SliderId::DockMinWidthPercent => {
                let v = val.round();
                let diff = (self.settings.dock_min_width_percent - v).abs() > 1e-4;
                self.settings.dock_min_width_percent = v;
                diff
            }
            SliderId::GlassOpacity => {
                let v = (val * 100.0).round() / 100.0;
                let diff = (self.settings.glass_opacity - v).abs() > 1e-4;
                self.settings.glass_opacity = v;
                diff
            }
            SliderId::IslandHoverExpandDelay => {
                let v = ((val / 20.0).round() * 20.0).clamp(0.0, 800.0) as i32;
                let diff = self.settings.island_hover_expand_delay_ms != v;
                self.settings.island_hover_expand_delay_ms = v;
                diff
            }
            SliderId::IslandPillScale => {
                let v = (val * 20.0).round() / 20.0;
                let diff = (self.settings.island_pill_scale - v).abs() > 1e-4;
                self.settings.island_pill_scale = v;
                diff
            }
            SliderId::DockCornerRadius => {
                let v = val.round();
                let diff = (self.settings.dock_corner_radius - v).abs() > 1e-4;
                self.settings.dock_corner_radius = v;
                diff
            }
            SliderId::BorderGlowIntensity => {
                let v = (val * 20.0).round() / 20.0;
                let diff = (self.settings.border_glow_intensity - v).abs() > 1e-4;
                self.settings.border_glow_intensity = v;
                diff
            }
        };
        if changed {
            self.emit_settings();
        }
        changed
    }

    fn apply_slider_drag(&mut self, cursor_x_dip: f32) {
        let Some(drag) = self.active_slider else {
            return;
        };
        let t = ((cursor_x_dip - drag.track_x) / drag.track_w.max(1.0)).clamp(0.0, 1.0) as f64;
        let raw = drag.min + t * (drag.max - drag.min);
        let snapped = if drag.step > 0.0 {
            (drag.min + ((raw - drag.min) / drag.step).round() * drag.step)
                .clamp(drag.min, drag.max)
        } else {
            raw.clamp(drag.min, drag.max)
        };
        self.set_slider(drag.id, snapped);
    }

    /// Handles a left click at `(x_dip, y_dip)`. Returns `true` if the caller should `SetCapture(hwnd)`.
    fn handle_click(&mut self, x_dip: f32, y_dip: f32) -> bool {
        // Iterate in reverse so top-most controls match first
        let target = self
            .hit_targets
            .iter()
            .rev()
            .find(|t| t.rect.contains(x_dip, y_dip))
            .copied();

        let Some(hit) = target else {
            return false;
        };

        match hit.kind {
            ControlKind::NavTab(page) => {
                if self.active_page != page {
                    self.active_page = page;
                    self.scroll_y = 0.0;
                    self.dirty = true;
                }
            }
            ControlKind::Button(btn) => match btn {
                ButtonId::PreviewMagicLamp => {
                    self.pending_actions.push(StudioAction::PreviewMagicLamp);
                }
                ButtonId::ReloadDock => self.pending_actions.push(StudioAction::ReloadDock),
                ButtonId::AddPinnedApp => {
                    self.open_file_picker_requested = true;
                }
                ButtonId::PreviewVolume => self.pending_actions.push(StudioAction::PreviewVolume),
                ButtonId::PreviewBattery => self.pending_actions.push(StudioAction::PreviewBattery),
                ButtonId::OpenGitHub => self.pending_actions.push(StudioAction::OpenGitHub),
                ButtonId::OpenReleases => self.pending_actions.push(StudioAction::OpenReleases),
                ButtonId::OpenConfigFolder => {
                    self.pending_actions.push(StudioAction::OpenConfigFolder);
                }
                ButtonId::ResetDefaults => self.pending_actions.push(StudioAction::ResetDefaults),
            },
            ControlKind::Toggle(tid) => {
                self.flip_toggle(tid);
            }
            ControlKind::Slider { id, min, max, step } => {
                // Track inset matches draw_slider_card
                let track_x = hit.rect.x + 8.0;
                let track_w = (hit.rect.w - 16.0).max(20.0);
                self.active_slider = Some(ActiveSliderDrag {
                    id,
                    track_x,
                    track_w,
                    min,
                    max,
                    step,
                });
                self.apply_slider_drag(x_dip);
                return true;
            }
            ControlKind::DockPosition(idx) => {
                let pos = match idx {
                    1 => "BottomLeft",
                    2 => "BottomRight",
                    _ => "BottomCenter",
                };
                if self.settings.dock_position != pos {
                    self.settings.dock_position = pos.to_string();
                    self.emit_settings();
                }
            }
            ControlKind::GlassTheme(idx) => {
                let theme = match idx {
                    1 => "Light",
                    2 => "Auto",
                    _ => "Dark",
                };
                if self.settings.glass_theme != theme {
                    self.settings.glass_theme = theme.to_string();
                    self.emit_settings();
                }
            }
            ControlKind::AccentSwatch(idx) => {
                if let Some(&(_, hex)) = ACCENT_SWATCHES.get(idx) {
                    if !self.settings.accent_tint_hex.eq_ignore_ascii_case(hex) {
                        self.settings.accent_tint_hex = hex.to_string();
                        self.emit_settings();
                    }
                }
            }
            ControlKind::PinnedMoveUp(idx) => {
                if idx > 0 && idx < self.settings.pinned_apps.len() {
                    self.settings.pinned_apps.swap(idx, idx - 1);
                    self.emit_settings();
                }
            }
            ControlKind::PinnedMoveDown(idx) => {
                if idx + 1 < self.settings.pinned_apps.len() {
                    self.settings.pinned_apps.swap(idx, idx + 1);
                    self.emit_settings();
                }
            }
            ControlKind::PinnedRemove(idx) => {
                if idx < self.settings.pinned_apps.len() {
                    self.settings.pinned_apps.remove(idx);
                    self.emit_settings();
                }
            }
        }
        false
    }

    fn is_hovered(&self, rect: RectF) -> bool {
        self.cursor_dip
            .map(|(cx, cy)| rect.contains(cx, cy))
            .unwrap_or(false)
    }

    fn render(&mut self) {
        self.canvas.resize_if_needed(self.client_w, self.client_h);
        self.hit_targets.clear();

        let s = self.dpi_scale.clamp(1.0, 4.0) as f32;
        let win_w = self.client_w as f32 / s;
        let win_h = self.client_h as f32 / s;

        // Deep Obsidian canvas background
        self.canvas.fill_color(Color::rgb(10, 14, 25));

        // Subtle ambient top-right liquid aurora wash
        self.canvas.fill_rounded_rect_gradient_diag(
            SIDEBAR_W * s,
            0.0,
            (win_w - SIDEBAR_W).max(1.0) * s,
            260.0 * s,
            0.0,
            Color::rgba(30, 58, 138, 28),
            Color::rgba(10, 14, 25, 0),
        );

        // Render active page content in the right scrollable pane
        let pad_x = 34.0;
        let content_x = SIDEBAR_W + pad_x;
        let content_w = (win_w - SIDEBAR_W - pad_x * 2.0).max(400.0);

        let content_end_y = match self.active_page {
            Page::Dashboard => self.draw_dashboard_page(content_x, content_w, win_h, s),
            Page::DockStudio => self.draw_dock_studio_page(content_x, content_w, win_h, s),
            Page::DynamicIsland => self.draw_island_page(content_x, content_w, win_h, s),
            Page::Appearance => self.draw_appearance_page(content_x, content_w, win_h, s),
            Page::SystemUpdates => self.draw_system_page(content_x, content_w, win_h, s),
        };

        let total_content_h = content_end_y + 36.0;
        self.max_scroll_y = (total_content_h - win_h).max(0.0);
        if self.scroll_y > self.max_scroll_y {
            self.scroll_y = self.max_scroll_y;
        }

        // Scrollbar indicator if page overflows
        if self.max_scroll_y > 1.0 && total_content_h > 0.0 {
            let track_h = (win_h - 24.0).max(40.0);
            let thumb_h = ((win_h / total_content_h) * track_h).clamp(32.0, track_h);
            let frac = (self.scroll_y / self.max_scroll_y).clamp(0.0, 1.0);
            let thumb_y = 12.0 + frac * (track_h - thumb_h);
            self.canvas.fill_rounded_rect(
                (win_w - 10.0) * s,
                thumb_y * s,
                5.0 * s,
                thumb_h * s,
                2.5 * s,
                Color::rgba(148, 163, 184, 95),
            );
        }

        // Draw left sidebar on top so it always stays crisp and clean
        self.draw_sidebar(win_h, s);

        // Update hover-interactive cursor state
        self.pointer_on_interactive = self
            .cursor_dip
            .map(|(cx, cy)| self.hit_targets.iter().any(|t| t.rect.contains(cx, cy)))
            .unwrap_or(false);

        self.dirty = false;
    }

    fn draw_sidebar(&mut self, win_h: f32, s: f32) {
        // Sidebar surface
        self.canvas
            .fill_rect(0.0, 0.0, SIDEBAR_W * s, win_h * s, Color::rgb(13, 18, 33));
        self.canvas.draw_line(
            SIDEBAR_W * s,
            0.0,
            SIDEBAR_W * s,
            win_h * s,
            1.0 * s,
            Color::rgba(255, 255, 255, 22),
        );

        let (ar, ag, ab) = self.settings.accent_rgb();
        let accent = Color::rgb(ar, ag, ab);

        // Brand card
        let bx = 16.0;
        let by = 18.0;
        let bw = SIDEBAR_W - 32.0;
        let bh = 62.0;
        self.canvas.fill_rounded_rect(
            bx * s,
            by * s,
            bw * s,
            bh * s,
            12.0 * s,
            Color::rgba(255, 255, 255, 11),
        );
        self.canvas.stroke_rounded_rect(
            bx * s,
            by * s,
            bw * s,
            bh * s,
            12.0 * s,
            1.0 * s,
            Color::rgba(255, 255, 255, 22),
        );

        // Icon badge inside Brand card
        let ix = bx + 12.0;
        let iy = by + 13.0;
        self.canvas.fill_rounded_rect(
            ix * s,
            iy * s,
            36.0 * s,
            36.0 * s,
            10.0 * s,
            Color::rgba(59, 130, 246, 46),
        );
        self.canvas.stroke_rounded_rect(
            ix * s,
            iy * s,
            36.0 * s,
            36.0 * s,
            10.0 * s,
            1.0 * s,
            Color::rgba(96, 165, 250, 90),
        );
        // Mini dock glyph inside brand icon
        self.canvas.fill_rounded_rect(
            (ix + 6.0) * s,
            (iy + 21.0) * s,
            24.0 * s,
            8.0 * s,
            4.0 * s,
            Color::rgb(96, 165, 250),
        );
        self.canvas.fill_rounded_rect(
            (ix + 10.0) * s,
            (iy + 9.0) * s,
            16.0 * s,
            4.0 * s,
            2.0 * s,
            Color::rgb(56, 189, 248),
        );

        self.canvas.draw_text(
            &mut self.fonts,
            "GLASSDOCK",
            (ix + 46.0) * s,
            (by + 14.0) * s,
            10.0 * s,
            Color::rgb(148, 163, 184),
            true,
        );
        self.canvas.draw_text(
            &mut self.fonts,
            "Desktop Studio",
            (ix + 46.0) * s,
            (by + 28.0) * s,
            13.5 * s,
            Color::rgb(248, 250, 252),
            true,
        );

        // v3.0 badge on top-right of brand card
        let vx = bx + bw - 40.0;
        let vy = by + 11.0;
        self.canvas.fill_rounded_rect(
            vx * s,
            vy * s,
            32.0 * s,
            16.0 * s,
            5.0 * s,
            Color::rgba(91, 140, 255, 45),
        );
        self.canvas.draw_text(
            &mut self.fonts,
            "v3.0",
            (vx + 6.0) * s,
            (vy + 2.0) * s,
            9.5 * s,
            Color::rgb(125, 211, 252),
            true,
        );

        // Section label
        self.canvas.draw_text(
            &mut self.fonts,
            "STUDIO",
            24.0 * s,
            98.0 * s,
            10.0 * s,
            Color::rgb(100, 116, 139),
            true,
        );

        // 5 Nav tabs
        let mut ny = 118.0;
        for page in Page::ALL {
            let tab_rect = RectF::new(14.0, ny, SIDEBAR_W - 28.0, 42.0);
            let active = self.active_page == page;
            let hovered = self.is_hovered(tab_rect);

            if active {
                self.canvas.fill_rounded_rect(
                    tab_rect.x * s,
                    tab_rect.y * s,
                    tab_rect.w * s,
                    tab_rect.h * s,
                    10.0 * s,
                    Color::rgba(91, 140, 255, 44),
                );
                self.canvas.stroke_rounded_rect(
                    tab_rect.x * s,
                    tab_rect.y * s,
                    tab_rect.w * s,
                    tab_rect.h * s,
                    10.0 * s,
                    1.0 * s,
                    Color::rgba(91, 140, 255, 92),
                );
                // Crisp #38BDF8 left accent bar
                self.canvas.fill_rounded_rect(
                    (tab_rect.x + 5.0) * s,
                    (tab_rect.y + 12.0) * s,
                    3.0 * s,
                    18.0 * s,
                    1.5 * s,
                    Color::rgb(56, 189, 248),
                );
            } else if hovered {
                self.canvas.fill_rounded_rect(
                    tab_rect.x * s,
                    tab_rect.y * s,
                    tab_rect.w * s,
                    tab_rect.h * s,
                    10.0 * s,
                    Color::rgba(255, 255, 255, 14),
                );
            }

            // Tab icon dot/glyph
            let icon_col = if active {
                Color::rgb(56, 189, 248)
            } else if hovered {
                Color::rgb(226, 232, 240)
            } else {
                Color::rgb(148, 163, 184)
            };
            self.draw_nav_icon(page, tab_rect.x + 22.0, tab_rect.y + 21.0, s, icon_col, accent);

            let text_col = if active || hovered {
                Color::rgb(248, 250, 252)
            } else {
                Color::rgb(148, 163, 184)
            };
            self.canvas.draw_text(
                &mut self.fonts,
                page.title(),
                (tab_rect.x + 38.0) * s,
                (tab_rect.y + 13.0) * s,
                13.5 * s,
                text_col,
                active,
            );

            self.hit_targets.push(HitTarget {
                rect: tab_rect,
                kind: ControlKind::NavTab(page),
            });
            ny += 46.0;
        }

        // ENGINE LIVE footer card
        let fh = 96.0;
        let fy = (win_h - fh - 16.0).max(ny + 16.0);
        let fx = 16.0;
        let fw = SIDEBAR_W - 32.0;

        self.canvas.fill_rounded_rect(
            fx * s,
            fy * s,
            fw * s,
            fh * s,
            12.0 * s,
            Color::rgba(255, 255, 255, 10),
        );
        self.canvas.stroke_rounded_rect(
            fx * s,
            fy * s,
            fw * s,
            fh * s,
            12.0 * s,
            1.0 * s,
            Color::rgba(255, 255, 255, 20),
        );

        self.canvas.draw_text(
            &mut self.fonts,
            "ENGINE LIVE",
            (fx + 14.0) * s,
            (fy + 13.0) * s,
            9.5 * s,
            Color::rgb(148, 163, 184),
            true,
        );
        self.canvas.fill_circle(
            (fx + fw - 17.0) * s,
            (fy + 18.0) * s,
            3.8 * s,
            Color::rgb(52, 211, 153),
        );

        // Render Loop row
        self.canvas.draw_text(
            &mut self.fonts,
            "Render Loop",
            (fx + 14.0) * s,
            (fy + 39.0) * s,
            11.5 * s,
            Color::rgb(148, 163, 184),
            false,
        );
        let fps_str = self.fps_label.clone();
        let (fps_w, _) = self.canvas.measure_text(&mut self.fonts, &fps_str, 11.5 * s, true);
        self.canvas.draw_text(
            &mut self.fonts,
            &fps_str,
            (fx + fw - 14.0) * s - fps_w,
            (fy + 39.0) * s,
            11.5 * s,
            Color::rgb(56, 189, 248),
            true,
        );

        // Working Set row
        self.canvas.draw_text(
            &mut self.fonts,
            "Working Set",
            (fx + 14.0) * s,
            (fy + 62.0) * s,
            11.5 * s,
            Color::rgb(148, 163, 184),
            false,
        );
        let mem_str = self.mem_label.clone();
        let (mem_w, _) = self.canvas.measure_text(&mut self.fonts, &mem_str, 11.5 * s, true);
        self.canvas.draw_text(
            &mut self.fonts,
            &mem_str,
            (fx + fw - 14.0) * s - mem_w,
            (fy + 62.0) * s,
            11.5 * s,
            Color::rgb(241, 245, 249),
            true,
        );
    }

    fn draw_nav_icon(&mut self, page: Page, cx: f32, cy: f32, s: f32, col: Color, accent: Color) {
        match page {
            Page::Dashboard => {
                // 2x2 grid icon
                let d = 5.5;
                self.canvas
                    .fill_rounded_rect((cx - d) * s, (cy - d) * s, 4.5 * s, 4.5 * s, 1.2 * s, col);
                self.canvas
                    .fill_rounded_rect((cx + 1.0) * s, (cy - d) * s, 4.5 * s, 4.5 * s, 1.2 * s, col);
                self.canvas
                    .fill_rounded_rect((cx - d) * s, (cy + 1.0) * s, 4.5 * s, 4.5 * s, 1.2 * s, col);
                self.canvas
                    .fill_rounded_rect((cx + 1.0) * s, (cy + 1.0) * s, 4.5 * s, 4.5 * s, 1.2 * s, col);
            }
            Page::DockStudio => {
                self.canvas.stroke_rounded_rect(
                    (cx - 7.0) * s,
                    (cy - 5.5) * s,
                    14.0 * s,
                    11.0 * s,
                    2.5 * s,
                    1.3 * s,
                    col,
                );
                self.canvas.fill_rounded_rect(
                    (cx - 4.5) * s,
                    (cy + 1.5) * s,
                    9.0 * s,
                    2.5 * s,
                    1.2 * s,
                    col,
                );
            }
            Page::DynamicIsland => {
                self.canvas.fill_rounded_rect(
                    (cx - 7.5) * s,
                    (cy - 3.5) * s,
                    15.0 * s,
                    7.0 * s,
                    3.5 * s,
                    col,
                );
                self.canvas
                    .fill_circle((cx + 3.5) * s, cy * s, 1.5 * s, Color::rgb(13, 18, 33));
            }
            Page::Appearance => {
                self.canvas.stroke_circle(cx * s, cy * s, 6.2 * s, 1.4 * s, col);
                self.canvas.fill_circle(cx * s, cy * s, 2.8 * s, accent);
            }
            Page::SystemUpdates => {
                self.canvas.stroke_circle(cx * s, cy * s, 5.5 * s, 1.5 * s, col);
                self.canvas.fill_circle(cx * s, cy * s, 2.0 * s, col);
            }
        }
    }

    // ─── PAGE 1: HOME & DASHBOARD ────────────────────────────────────────────
    fn draw_dashboard_page(&mut self, x: f32, w: f32, win_h: f32, s: f32) -> f32 {
        let mut y = 28.0;

        // Top Header + STUDIO READY pill
        let hy = y - self.scroll_y;
        self.canvas.draw_text(
            &mut self.fonts,
            "Good to see you",
            x * s,
            hy * s,
            12.0 * s,
            Color::rgb(148, 163, 184),
            false,
        );
        self.canvas.draw_text(
            &mut self.fonts,
            "Your desktop, in motion.",
            x * s,
            (hy + 17.0) * s,
            28.0 * s,
            Color::rgb(248, 250, 252),
            true,
        );

        let badge_w = 116.0;
        let badge_h = 28.0;
        let bx = x + w - badge_w;
        let by = hy + 16.0;
        self.canvas.fill_rounded_rect(
            bx * s,
            by * s,
            badge_w * s,
            badge_h * s,
            14.0 * s,
            Color::rgba(16, 185, 129, 34),
        );
        self.canvas.stroke_rounded_rect(
            bx * s,
            by * s,
            badge_w * s,
            badge_h * s,
            14.0 * s,
            1.0 * s,
            Color::rgba(16, 185, 129, 90),
        );
        self.canvas.fill_circle(
            (bx + 15.0) * s,
            (by + badge_h * 0.5) * s,
            3.5 * s,
            Color::rgb(16, 185, 129),
        );
        self.canvas.draw_text(
            &mut self.fonts,
            "STUDIO READY",
            (bx + 25.0) * s,
            (by + 8.0) * s,
            10.0 * s,
            Color::rgb(52, 211, 153),
            true,
        );
        y += 66.0;

        // Hero Banner
        let hero_h = 236.0;
        let hero_y = y - self.scroll_y;
        if hero_y + hero_h > -10.0 && hero_y < win_h + 10.0 {
            self.canvas.fill_rounded_rect_gradient_diag(
                x * s,
                hero_y * s,
                w * s,
                hero_h * s,
                20.0 * s,
                Color::rgba(23, 37, 84, 245),
                Color::rgba(15, 23, 42, 252),
            );
            // Soft aurora highlight wash
            self.canvas.fill_rounded_rect_gradient_h(
                (x + w * 0.25) * s,
                hero_y * s,
                (w * 0.55) * s,
                hero_h * s,
                20.0 * s,
                Color::rgba(79, 70, 229, 44),
                Color::rgba(56, 189, 248, 20),
            );
            self.canvas.stroke_rounded_rect(
                x * s,
                hero_y * s,
                w * s,
                hero_h * s,
                20.0 * s,
                1.0 * s,
                Color::rgba(96, 165, 250, 95),
            );

            // Left Column of Hero
            let lx = x + 26.0;
            let pill_y = hero_y + 24.0;
            self.canvas.fill_rounded_rect(
                lx * s,
                pill_y * s,
                182.0 * s,
                22.0 * s,
                11.0 * s,
                Color::rgba(56, 189, 248, 42),
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "GLASSDOCK · PURE RUST v3.0",
                (lx + 11.0) * s,
                (pill_y + 5.0) * s,
                9.5 * s,
                Color::rgb(186, 230, 253),
                true,
            );

            self.canvas.draw_text(
                &mut self.fonts,
                "A calmer way to move",
                lx * s,
                (hero_y + 56.0) * s,
                24.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "through your desktop.",
                lx * s,
                (hero_y + 84.0) * s,
                24.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );

            self.canvas.draw_text(
                &mut self.fonts,
                "Frosted floating dock, OLED Dynamic Island, and vsync-locked",
                lx * s,
                (hero_y + 120.0) * s,
                12.0 * s,
                Color::rgb(203, 213, 225),
                false,
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "Magic Lamp Genie animations — zero WPF, pure native Rust.",
                lx * s,
                (hero_y + 137.0) * s,
                12.0 * s,
                Color::rgb(203, 213, 225),
                false,
            );

            // Hero CTA Buttons
            let btn_y = hero_y + 174.0;
            self.draw_button(
                RectF::new(lx, btn_y, 152.0, 36.0),
                "Preview Magic Lamp",
                ButtonStyle::Primary,
                ButtonId::PreviewMagicLamp,
                s,
            );
            self.draw_button(
                RectF::new(lx + 162.0, btn_y, 118.0, 36.0),
                "Refresh Dock",
                ButtonStyle::Glass,
                ButtonId::ReloadDock,
                s,
            );

            // Right Column: Miniature Desktop Preview
            let px = x + w * 0.54;
            let pw = (w * 0.46 - 20.0).max(200.0);
            let py = hero_y + 18.0;
            let ph = hero_h - 36.0;
            self.canvas.fill_rounded_rect(
                px * s,
                py * s,
                pw * s,
                ph * s,
                15.0 * s,
                Color::rgba(9, 13, 24, 215),
            );
            self.canvas.stroke_rounded_rect(
                px * s,
                py * s,
                pw * s,
                ph * s,
                15.0 * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 45),
            );

            self.canvas.draw_text(
                &mut self.fonts,
                "DESKTOP PREVIEW",
                (px + 14.0) * s,
                (py + 12.0) * s,
                9.0 * s,
                Color::rgb(148, 163, 184),
                true,
            );
            self.canvas
                .fill_circle((px + pw - 34.0) * s, (py + 16.0) * s, 3.0 * s, Color::rgb(248, 113, 113));
            self.canvas
                .fill_circle((px + pw - 24.0) * s, (py + 16.0) * s, 3.0 * s, Color::rgb(251, 191, 36));
            self.canvas
                .fill_circle((px + pw - 14.0) * s, (py + 16.0) * s, 3.0 * s, Color::rgb(52, 211, 153));

            // Inner wallpaper canvas
            let wx = px + 12.0;
            let wy = py + 32.0;
            let ww = pw - 24.0;
            let wh = ph - 62.0;
            self.canvas.fill_rounded_rect_gradient_v(
                wx * s,
                wy * s,
                ww * s,
                wh * s,
                11.0 * s,
                Color::rgba(40, 63, 96, 60),
                Color::rgba(15, 23, 42, 120),
            );
            self.canvas.stroke_rounded_rect(
                wx * s,
                wy * s,
                ww * s,
                wh * s,
                11.0 * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 28),
            );

            // Mini OLED Dynamic Island
            let mi_w = 134.0;
            let mi_h = 22.0;
            let mi_x = wx + (ww - mi_w) * 0.5;
            let mi_y = wy + 14.0;
            self.canvas.fill_rounded_rect(
                mi_x * s,
                mi_y * s,
                mi_w * s,
                mi_h * s,
                11.0 * s,
                Color::rgba(4, 5, 8, 245),
            );
            self.canvas.stroke_rounded_rect(
                mi_x * s,
                mi_y * s,
                mi_w * s,
                mi_h * s,
                11.0 * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 50),
            );
            self.canvas.fill_circle(
                (mi_x + 14.0) * s,
                (mi_y + mi_h * 0.5) * s,
                3.0 * s,
                Color::rgb(56, 189, 248),
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "Now Playing · Live EQ",
                (mi_x + 23.0) * s,
                (mi_y + 5.0) * s,
                9.5 * s,
                Color::rgb(226, 232, 240),
                false,
            );

            // Mini 5-icon Frosted Dock
            let md_w = 176.0;
            let md_h = 38.0;
            let md_x = wx + (ww - md_w) * 0.5;
            let md_y = wy + wh - md_h - 14.0;
            self.canvas.fill_rounded_rect(
                md_x * s,
                md_y * s,
                md_w * s,
                md_h * s,
                14.0 * s,
                Color::rgba(20, 26, 41, 225),
            );
            self.canvas.stroke_rounded_rect(
                md_x * s,
                md_y * s,
                md_w * s,
                md_h * s,
                14.0 * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 62),
            );

            let tile_colors = [
                Color::rgb(99, 102, 241),
                Color::rgb(59, 130, 246),
                Color::rgb(16, 185, 129),
                Color::rgb(245, 158, 11),
                Color::rgb(236, 72, 153),
            ];
            let start_tx = md_x + 12.0;
            for (i, &c) in tile_colors.iter().enumerate() {
                let tx = start_tx + (i as f32) * 32.0;
                let ty = md_y + 6.0;
                self.canvas.fill_rounded_rect(
                    tx * s,
                    ty * s,
                    24.0 * s,
                    24.0 * s,
                    7.0 * s,
                    c.with_alpha(120),
                );
                self.canvas.stroke_rounded_rect(
                    tx * s,
                    ty * s,
                    24.0 * s,
                    24.0 * s,
                    7.0 * s,
                    1.0 * s,
                    c.with_alpha(200),
                );
            }

            // Preview footer
            self.canvas.draw_text(
                &mut self.fonts,
                "FLOATING DOCK + ISLAND",
                (px + 14.0) * s,
                (py + ph - 20.0) * s,
                8.5 * s,
                Color::rgb(148, 163, 184),
                true,
            );
            let eng = "VSYNC SPRING ENGINE";
            let (ew, _) = self.canvas.measure_text(&mut self.fonts, eng, 8.5 * s, true);
            self.canvas.draw_text(
                &mut self.fonts,
                eng,
                (px + pw - 14.0) * s - ew,
                (py + ph - 20.0) * s,
                8.5 * s,
                Color::rgb(52, 211, 153),
                true,
            );
        }
        y += hero_h + 24.0;

        // "Your setup" + 3 Module Toggle Cards
        y = self.draw_section_header(
            x,
            y,
            w,
            "Your setup",
            "Everything you need, close at hand.",
            "3 MODULES",
            s,
        );

        let gap = 14.0;
        let card_w = (w - gap * 2.0) / 3.0;
        let card_h = 114.0;
        let dock_sub = self.dock_status.clone();
        let island_sub = self.island_status.clone();
        let lamp_sub = if self.settings.magic_lamp_enabled {
            format!("Active · {} ms", self.settings.magic_lamp_duration_ms)
        } else {
            "Disabled".to_string()
        };

        self.draw_module_card(
            RectF::new(x, y - self.scroll_y, card_w, card_h),
            "Floating Dock",
            &dock_sub,
            Color::rgb(96, 165, 250),
            ToggleId::DockEnabled,
            s,
        );
        self.draw_module_card(
            RectF::new(x + card_w + gap, y - self.scroll_y, card_w, card_h),
            "Dynamic Island",
            &island_sub,
            Color::rgb(56, 189, 248),
            ToggleId::IslandEnabled,
            s,
        );
        self.draw_module_card(
            RectF::new(x + (card_w + gap) * 2.0, y - self.scroll_y, card_w, card_h),
            "Magic Lamp Genie",
            &lamp_sub,
            Color::rgb(167, 139, 250),
            ToggleId::MagicLampEnabled,
            s,
        );
        y += card_h + 24.0;

        // "Performance" + 3 Live Telemetry Cards
        y = self.draw_section_header(
            x,
            y,
            w,
            "Performance",
            "A quick look at how GlassDock is running.",
            "LIVE TELEMETRY",
            s,
        );

        let tele_h = 74.0;
        let fps_val = self.fps_label.clone();
        let mem_val = self.mem_label.clone();
        let dpi_val = self.dpi_label.clone();

        self.draw_telemetry_card(
            RectF::new(x, y - self.scroll_y, card_w, tele_h),
            "RENDER RATE",
            &fps_val,
            Color::rgb(96, 165, 250),
            s,
        );
        self.draw_telemetry_card(
            RectF::new(x + card_w + gap, y - self.scroll_y, card_w, tele_h),
            "WORKING SET",
            &mem_val,
            Color::rgb(52, 211, 153),
            s,
        );
        self.draw_telemetry_card(
            RectF::new(x + (card_w + gap) * 2.0, y - self.scroll_y, card_w, tele_h),
            "DISPLAY SCALE",
            &dpi_val,
            Color::rgb(167, 139, 250),
            s,
        );
        y += tele_h + 20.0;

        // Quick Magic Lamp Timing slider
        let dur_lbl = format!("{} ms", self.settings.magic_lamp_duration_ms);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Magic Lamp timing",
            "Set the pace, then preview the minimize animation.",
            SliderId::MagicLampDuration,
            180.0,
            900.0,
            20.0,
            &dur_lbl,
            s,
        );

        y
    }

    // ─── PAGE 2: DOCK STUDIO ─────────────────────────────────────────────────
    fn draw_dock_studio_page(&mut self, x: f32, w: f32, win_h: f32, s: f32) -> f32 {
        let mut y = self.draw_page_title(
            x,
            28.0,
            "Dock Studio",
            "Fine-tune magnification springs, geometry, behavior, and pinned apps live.",
            s,
        );

        y = self.draw_small_section_label(x, y, "GEOMETRY & SPRING PHYSICS", s);

        let icon_lbl = format!("{} px", self.settings.dock_icon_size.round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Icon Size",
            "Base icon dimensions (scales smoothly under cursor magnification)",
            SliderId::DockIconSize,
            32.0,
            80.0,
            1.0,
            &icon_lbl,
            s,
        );

        let mag_lbl = format!("{:.2}x", self.settings.dock_magnification_scale);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Magnification Scale",
            "Peak Gaussian-cosine zoom factor directly under the cursor",
            SliderId::DockMagnificationScale,
            1.0,
            2.2,
            0.05,
            &mag_lbl,
            s,
        );

        let rad_lbl = format!("{:.1} icons", self.settings.dock_magnification_radius);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Magnification Radius",
            "How wide the hover magnification bell spreads across neighboring icons",
            SliderId::DockMagnificationRadius,
            1.5,
            4.2,
            0.1,
            &rad_lbl,
            s,
        );

        let spc_lbl = format!("{} px", self.settings.dock_icon_spacing.round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Dock Spacing",
            "Horizontal breathing room between adjacent Dock icons",
            SliderId::DockIconSpacing,
            4.0,
            28.0,
            1.0,
            &spc_lbl,
            s,
        );

        let span_val = self.settings.dock_min_width_percent.round() as i32;
        let span_lbl = if span_val <= 0 {
            "Auto".to_string()
        } else {
            format!("{span_val}%")
        };
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Dock Length (Minimum Span)",
            "Elongates the glass dock bar across the bottom of the screen (0% = auto-fit)",
            SliderId::DockMinWidthPercent,
            0.0,
            85.0,
            1.0,
            &span_lbl,
            s,
        );

        let op_lbl = format!("{}%", (self.settings.glass_opacity * 100.0).round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Glass Opacity",
            "Surface translucency of the frosted Dock backdrop",
            SliderId::GlassOpacity,
            0.25,
            0.95,
            0.01,
            &op_lbl,
            s,
        );

        // Position selector
        let pos_idx = match self.settings.dock_position.as_str() {
            "BottomLeft" => 1,
            "BottomRight" => 2,
            _ => 0,
        };
        y = self.draw_segmented_card(
            x,
            y,
            w,
            win_h,
            "Dock Position",
            "Horizontal anchor alignment along the bottom screen edge",
            &["Bottom Center", "Bottom Left", "Bottom Right"],
            pos_idx,
            ControlKind::DockPosition,
            s,
        );

        // Behavior Toggles
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Hide Windows Taskbar",
            "Completely hides the Windows taskbar while GlassDock is active, restoring on exit",
            ToggleId::HideWindowsTaskbar,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Auto-Hide Dock",
            "Slide completely off-screen when unused; touch the bottom edge to spring up",
            ToggleId::DockAutoHide,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Always Auto-Hide (macOS Mode)",
            "Hide even on empty desktop when cursor leaves (off = only dodge overlapping windows)",
            ToggleId::DockAlwaysAutoHide,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "macOS Utility Shelf",
            "Show Downloads folder, GlassDock Studio shortcut, and live Recycle Bin on the right",
            ToggleId::DockShowUtilityShelf,
            s,
        );

        y += 12.0;

        // Pinned Apps Manager header + Add button
        let hy = y - self.scroll_y;
        if hy + 36.0 > -10.0 && hy < win_h + 10.0 {
            self.canvas.draw_text(
                &mut self.fonts,
                "PINNED APPS MANAGER",
                (x + 2.0) * s,
                (hy + 8.0) * s,
                11.0 * s,
                Color::rgb(148, 163, 184),
                true,
            );
            self.draw_button(
                RectF::new(x + w - 164.0, hy, 164.0, 32.0),
                "+ Add App (.exe / .lnk)",
                ButtonStyle::Primary,
                ButtonId::AddPinnedApp,
                s,
            );
        }
        y += 42.0;

        // Pinned Apps List Card
        let apps = self.settings.pinned_apps.clone();
        let row_h = 54.0;
        let card_pad = 10.0;
        let list_h = (apps.len().max(1) as f32) * row_h + card_pad * 2.0;
        let card_y = y - self.scroll_y;
        if card_y + list_h > -10.0 && card_y < win_h + 10.0 {
            self.draw_card_bg(RectF::new(x, card_y, w, list_h), s);

            if apps.is_empty() {
                self.canvas.draw_text(
                    &mut self.fonts,
                    "No pinned apps yet. Click '+ Add App (.exe / .lnk)' to pin your favorites.",
                    (x + 20.0) * s,
                    (card_y + 26.0) * s,
                    12.5 * s,
                    Color::rgb(148, 163, 184),
                    false,
                );
            } else {
                for (idx, app) in apps.iter().enumerate() {
                    let ry = card_y + card_pad + (idx as f32) * row_h;
                    if ry + row_h < -10.0 || ry > win_h + 10.0 {
                        continue;
                    }
                    let row_rect = RectF::new(x + card_pad, ry + 2.0, w - card_pad * 2.0, row_h - 4.0);
                    let hovered = self.is_hovered(row_rect);
                    self.canvas.fill_rounded_rect(
                        row_rect.x * s,
                        row_rect.y * s,
                        row_rect.w * s,
                        row_rect.h * s,
                        9.0 * s,
                        Color::rgba(255, 255, 255, if hovered { 18 } else { 10 }),
                    );

                    // App Icon (cached via win32_apps::extract_icon_for_file)
                    let icon_x = row_rect.x + 12.0;
                    let icon_y = row_rect.y + (row_rect.h - 28.0) * 0.5;
                    let icon_src = if !app.icon_path.trim().is_empty() {
                        app.icon_path.as_str()
                    } else {
                        app.executable_path.as_str()
                    };
                    if let Some(pm) = extract_icon_for_file(icon_src) {
                        self.canvas.draw_pixmap_scaled(
                            &pm,
                            icon_x * s,
                            icon_y * s,
                            28.0 * s,
                            28.0 * s,
                            1.0,
                        );
                    } else {
                        self.canvas.fill_rounded_rect(
                            icon_x * s,
                            icon_y * s,
                            28.0 * s,
                            28.0 * s,
                            7.0 * s,
                            Color::rgba(91, 140, 255, 70),
                        );
                    }

                    // Name + Path
                    let tx = icon_x + 40.0;
                    let btn_zone_w = 114.0;
                    let max_tw = (row_rect.w - 64.0 - btn_zone_w).max(60.0);
                    self.canvas.draw_text_ellipsis(
                        &mut self.fonts,
                        &app.name,
                        tx * s,
                        (row_rect.y + 8.0) * s,
                        max_tw * s,
                        13.0 * s,
                        Color::rgb(248, 250, 252),
                        true,
                    );
                    self.canvas.draw_text_ellipsis(
                        &mut self.fonts,
                        &app.executable_path,
                        tx * s,
                        (row_rect.y + 27.0) * s,
                        max_tw * s,
                        11.0 * s,
                        Color::rgb(148, 163, 184),
                        false,
                    );

                    // Move Up / Move Down / Remove buttons
                    let bx_right = row_rect.x + row_rect.w - 10.0;
                    let by_btn = row_rect.y + (row_rect.h - 28.0) * 0.5;
                    let del_r = RectF::new(bx_right - 30.0, by_btn, 30.0, 28.0);
                    let dn_r = RectF::new(bx_right - 66.0, by_btn, 30.0, 28.0);
                    let up_r = RectF::new(bx_right - 102.0, by_btn, 30.0, 28.0);

                    self.draw_small_action_btn(up_r, "^", false, ControlKind::PinnedMoveUp(idx), s);
                    self.draw_small_action_btn(dn_r, "v", false, ControlKind::PinnedMoveDown(idx), s);
                    self.draw_small_action_btn(del_r, "x", true, ControlKind::PinnedRemove(idx), s);
                }
            }
        }
        y += list_h + 12.0;

        y
    }

    // ─── PAGE 3: DYNAMIC ISLAND ──────────────────────────────────────────────
    fn draw_island_page(&mut self, x: f32, w: f32, win_h: f32, s: f32) -> f32 {
        let top_y = 28.0 - self.scroll_y;
        if top_y + 48.0 > -10.0 && top_y < win_h + 10.0 {
            self.draw_button(
                RectF::new(x + w - 274.0, top_y + 10.0, 132.0, 34.0),
                "Preview Volume",
                ButtonStyle::Glass,
                ButtonId::PreviewVolume,
                s,
            );
            self.draw_button(
                RectF::new(x + w - 134.0, top_y + 10.0, 134.0, 34.0),
                "Preview Battery",
                ButtonStyle::Glass,
                ButtonId::PreviewBattery,
                s,
            );
        }

        let mut y = self.draw_page_title(
            x,
            28.0,
            "Dynamic Island",
            "Configure OLED pill modules, live HUDs, and hover timing.",
            s,
        );

        y = self.draw_small_section_label(x, y, "LIVE MODULES", s);

        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Enable Dynamic Island",
            "Show top-center OLED hardware pill with click-through surrounding canvas",
            ToggleId::IslandEnabled,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Live Media Controls (WinRT SMTC)",
            "Animated 4-bar equalizer and Play/Pause/Skip for Spotify, Chrome, Edge & more",
            ToggleId::IslandMediaEnabled,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "System Volume & Mute HUD",
            "Briefly morph into a glowing CoreAudio volume pill whenever volume changes",
            ToggleId::IslandVolumeHudEnabled,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Battery & Charging Alerts",
            "Show charging, unplugged, and low-battery alerts automatically",
            ToggleId::IslandBatteryAlertsEnabled,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Show Capsule When Idle",
            "Keep the black notch visible when idle (off = touch top-center bezel to peek)",
            ToggleId::IslandShowWhenIdle,
            s,
        );

        y += 10.0;
        y = self.draw_small_section_label(x, y, "INTERACTION & SIZE", s);

        let delay_lbl = format!("{} ms", self.settings.island_hover_expand_delay_ms);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Hover-to-Expand Delay",
            "Time cursor must rest over the pill before expanding into the interactive card",
            SliderId::IslandHoverExpandDelay,
            0.0,
            800.0,
            20.0,
            &delay_lbl,
            s,
        );

        let scale_lbl = format!("{}%", (self.settings.island_pill_scale * 100.0).round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Pill Size Scale",
            "Scale the Dynamic Island proportionally for ultrawide or compact screens",
            SliderId::IslandPillScale,
            0.85,
            1.25,
            0.05,
            &scale_lbl,
            s,
        );

        y
    }

    // ─── PAGE 4: APPEARANCE ──────────────────────────────────────────────────
    fn draw_appearance_page(&mut self, x: f32, w: f32, win_h: f32, s: f32) -> f32 {
        let mut y = self.draw_page_title(
            x,
            28.0,
            "Appearance",
            "Customize frosted glass theme, corner curvature, border glow, and accent tint.",
            s,
        );

        y = self.draw_small_section_label(x, y, "FROSTED GLASS THEME", s);

        let theme_idx = match self.settings.glass_theme.as_str() {
            "Light" => 1,
            "Auto" => 2,
            _ => 0,
        };
        y = self.draw_segmented_card(
            x,
            y,
            w,
            win_h,
            "Glass Theme Mode",
            "Choose Dark Frosted Glass, Light Frosted Glass, or Auto (follow Windows)",
            &["Dark", "Light", "Auto"],
            theme_idx,
            ControlKind::GlassTheme,
            s,
        );

        let op_lbl = format!("{}%", (self.settings.glass_opacity * 100.0).round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Surface Opacity",
            "Balance crisp readability against desktop wallpaper bleed-through",
            SliderId::GlassOpacity,
            0.25,
            0.95,
            0.01,
            &op_lbl,
            s,
        );

        let rad_lbl = format!("{} px", self.settings.dock_corner_radius.round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Dock Corner Radius",
            "Roundness of the floating Dock pill edges",
            SliderId::DockCornerRadius,
            12.0,
            34.0,
            1.0,
            &rad_lbl,
            s,
        );

        let glow_lbl = format!("{}%", (self.settings.border_glow_intensity * 100.0).round() as i32);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Border Glow Intensity",
            "Subtle accent-tinted luminous rim surrounding the Dock and Dynamic Island",
            SliderId::BorderGlowIntensity,
            0.0,
            1.0,
            0.05,
            &glow_lbl,
            s,
        );

        y += 10.0;
        y = self.draw_small_section_label(x, y, "ACCENT TINT", s);

        // Accent Swatches Card
        let card_h = 162.0;
        let cy = y - self.scroll_y;
        if cy + card_h > -10.0 && cy < win_h + 10.0 {
            self.draw_card_bg(RectF::new(x, cy, w, card_h), s);

            self.canvas.draw_text(
                &mut self.fonts,
                "Select Accent Glow & Indicator Tint",
                (x + 20.0) * s,
                (cy + 16.0) * s,
                14.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "Tints running app indicator pills, Dynamic Island equalizer, and frosted glass rim.",
                (x + 20.0) * s,
                (cy + 36.0) * s,
                12.0 * s,
                Color::rgb(148, 163, 184),
                false,
            );

            let mut sx = x + 20.0;
            let mut sy = cy + 66.0;
            let sw_h = 36.0;
            for (idx, &(name, hex)) in ACCENT_SWATCHES.iter().enumerate() {
                let (tw, _) = self.canvas.measure_text(&mut self.fonts, name, 12.0 * s, false);
                let sw_w = (tw / s) + 46.0;
                if sx + sw_w > x + w - 18.0 {
                    sx = x + 20.0;
                    sy += sw_h + 10.0;
                }
                let rect = RectF::new(sx, sy, sw_w, sw_h);
                let selected = self.settings.accent_tint_hex.eq_ignore_ascii_case(hex);
                let hovered = self.is_hovered(rect);
                let sw_col = Color::from_hex(hex, 255);

                self.canvas.fill_rounded_rect(
                    rect.x * s,
                    rect.y * s,
                    rect.w * s,
                    rect.h * s,
                    10.0 * s,
                    if selected {
                        sw_col.with_alpha(44)
                    } else if hovered {
                        Color::rgba(255, 255, 255, 22)
                    } else {
                        Color::rgba(255, 255, 255, 11)
                    },
                );
                self.canvas.stroke_rounded_rect(
                    rect.x * s,
                    rect.y * s,
                    rect.w * s,
                    rect.h * s,
                    10.0 * s,
                    if selected { 1.8 * s } else { 1.0 * s },
                    if selected {
                        sw_col
                    } else {
                        Color::rgba(255, 255, 255, 28)
                    },
                );

                self.canvas
                    .fill_circle((rect.x + 17.0) * s, (rect.y + sw_h * 0.5) * s, 7.5 * s, sw_col);
                self.canvas.stroke_circle(
                    (rect.x + 17.0) * s,
                    (rect.y + sw_h * 0.5) * s,
                    7.5 * s,
                    1.0 * s,
                    Color::rgba(255, 255, 255, 110),
                );
                self.canvas.draw_text(
                    &mut self.fonts,
                    name,
                    (rect.x + 31.0) * s,
                    (rect.y + 10.0) * s,
                    12.0 * s,
                    Color::rgb(241, 245, 249),
                    selected,
                );

                self.hit_targets.push(HitTarget {
                    rect,
                    kind: ControlKind::AccentSwatch(idx),
                });
                sx += sw_w + 10.0;
            }
        }
        y += card_h + 12.0;

        y
    }

    // ─── PAGE 5: SYSTEM & UPDATES ────────────────────────────────────────────
    fn draw_system_page(&mut self, x: f32, w: f32, win_h: f32, s: f32) -> f32 {
        let mut y = self.draw_page_title(
            x,
            28.0,
            "System & Updates",
            "Startup behavior, fullscreen detection, Magic Lamp tuning, and GitHub releases.",
            s,
        );

        y = self.draw_small_section_label(x, y, "STARTUP & WINDOWING", s);

        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Launch GlassDock on Windows Startup",
            "Registers GlassDock under HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            ToggleId::LaunchOnStartup,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Start Minimized to System Tray",
            "Keep Studio closed on launch while Dock & Dynamic Island start immediately",
            ToggleId::StartMinimizedToTray,
            s,
        );
        y = self.draw_toggle_card(
            x,
            y,
            w,
            win_h,
            "Auto-Hide in Fullscreen Apps & Games",
            "Automatically hides Dock and Dynamic Island during fullscreen playback or gaming",
            ToggleId::HideInFullscreen,
            s,
        );

        y += 10.0;
        y = self.draw_small_section_label(x, y, "MAGIC LAMP TUNING", s);

        let dur_lbl = format!("{} ms", self.settings.magic_lamp_duration_ms);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Magic Lamp Duration",
            "Total duration of the two-phase cosine Genie minimize/restore warp",
            SliderId::MagicLampDuration,
            180.0,
            900.0,
            20.0,
            &dur_lbl,
            s,
        );

        let curve_lbl = format!("{:.2}x", self.settings.magic_lamp_curve_tension);
        y = self.draw_slider_card(
            x,
            y,
            w,
            win_h,
            "Genie Funnel Curve Intensity",
            "Adjusts how tightly the cosine S-curve pinches into the target Dock icon",
            SliderId::MagicLampCurveTension,
            0.70,
            1.45,
            0.05,
            &curve_lbl,
            s,
        );

        y += 10.0;
        y = self.draw_small_section_label(x, y, "CONFIGURATION & REPOSITORY", s);

        let card_h = 146.0;
        let cy = y - self.scroll_y;
        if cy + card_h > -10.0 && cy < win_h + 10.0 {
            self.draw_card_bg(RectF::new(x, cy, w, card_h), s);

            // Top row: Version + Repo/Releases
            self.canvas.draw_text(
                &mut self.fonts,
                "GlassDock v3.0.0 · Pure Native Rust",
                (x + 20.0) * s,
                (cy + 18.0) * s,
                15.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text(
                &mut self.fonts,
                "https://github.com/Salman89007/GlassDock",
                (x + 20.0) * s,
                (cy + 39.0) * s,
                12.0 * s,
                Color::rgb(96, 165, 250),
                false,
            );

            self.draw_button(
                RectF::new(x + w - 266.0, cy + 20.0, 114.0, 34.0),
                "GitHub Repo",
                ButtonStyle::Glass,
                ButtonId::OpenGitHub,
                s,
            );
            self.draw_button(
                RectF::new(x + w - 144.0, cy + 20.0, 124.0, 34.0),
                "Check Releases",
                ButtonStyle::Primary,
                ButtonId::OpenReleases,
                s,
            );

            // Divider
            self.canvas.draw_line(
                (x + 20.0) * s,
                (cy + 74.0) * s,
                (x + w - 20.0) * s,
                (cy + 74.0) * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 20),
            );

            // Bottom row: Config path + Open Folder / Reset Defaults
            let cfg_path = SettingsStore::config_path().to_string_lossy().to_string();
            self.canvas.draw_text(
                &mut self.fonts,
                "Configuration File",
                (x + 20.0) * s,
                (cy + 88.0) * s,
                13.5 * s,
                Color::rgb(241, 245, 249),
                true,
            );
            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                &cfg_path,
                (x + 20.0) * s,
                (cy + 109.0) * s,
                (w - 300.0).max(120.0) * s,
                11.5 * s,
                Color::rgb(148, 163, 184),
                false,
            );

            self.draw_button(
                RectF::new(x + w - 266.0, cy + 92.0, 114.0, 34.0),
                "Open Folder",
                ButtonStyle::Glass,
                ButtonId::OpenConfigFolder,
                s,
            );
            self.draw_button(
                RectF::new(x + w - 144.0, cy + 92.0, 124.0, 34.0),
                "Reset Defaults",
                ButtonStyle::Danger,
                ButtonId::ResetDefaults,
                s,
            );
        }
        y += card_h + 12.0;

        y
    }

    // ─── REUSABLE WIDGET PRIMITIVES ──────────────────────────────────────────

    fn draw_page_title(&mut self, x: f32, y: f32, title: &str, subtitle: &str, s: f32) -> f32 {
        let sy = y - self.scroll_y;
        self.canvas.draw_text(
            &mut self.fonts,
            title,
            x * s,
            sy * s,
            24.0 * s,
            Color::rgb(248, 250, 252),
            true,
        );
        self.canvas.draw_text(
            &mut self.fonts,
            subtitle,
            x * s,
            (sy + 32.0) * s,
            13.0 * s,
            Color::rgb(148, 163, 184),
            false,
        );
        y + 66.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_section_header(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        title: &str,
        subtitle: &str,
        right_tag: &str,
        s: f32,
    ) -> f32 {
        let sy = y - self.scroll_y;
        self.canvas.draw_text(
            &mut self.fonts,
            title,
            (x + 2.0) * s,
            sy * s,
            17.0 * s,
            Color::rgb(248, 250, 252),
            true,
        );
        self.canvas.draw_text(
            &mut self.fonts,
            subtitle,
            (x + 2.0) * s,
            (sy + 21.0) * s,
            11.5 * s,
            Color::rgb(148, 163, 184),
            false,
        );
        let (rw, _) = self.canvas.measure_text(&mut self.fonts, right_tag, 9.5 * s, true);
        self.canvas.draw_text(
            &mut self.fonts,
            right_tag,
            (x + w - 2.0) * s - rw,
            (sy + 14.0) * s,
            9.5 * s,
            Color::rgb(148, 163, 184),
            true,
        );
        y + 46.0
    }

    fn draw_small_section_label(&mut self, x: f32, y: f32, text: &str, s: f32) -> f32 {
        let sy = y - self.scroll_y;
        self.canvas.draw_text(
            &mut self.fonts,
            text,
            (x + 2.0) * s,
            sy * s,
            11.0 * s,
            Color::rgb(148, 163, 184),
            true,
        );
        y + 24.0
    }

    fn draw_card_bg(&mut self, rect: RectF, s: f32) {
        self.canvas.fill_rounded_rect(
            rect.x * s,
            rect.y * s,
            rect.w * s,
            rect.h * s,
            14.0 * s,
            Color::rgb(18, 25, 43),
        );
        self.canvas.stroke_rounded_rect(
            rect.x * s,
            rect.y * s,
            rect.w * s,
            rect.h * s,
            14.0 * s,
            1.0 * s,
            Color::rgba(255, 255, 255, 22),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_module_card(
        &mut self,
        rect: RectF,
        title: &str,
        subtitle: &str,
        tint: Color,
        toggle_id: ToggleId,
        s: f32,
    ) {
        self.draw_card_bg(rect, s);

        // Colored icon tile
        self.canvas.fill_rounded_rect(
            (rect.x + 16.0) * s,
            (rect.y + 15.0) * s,
            34.0 * s,
            34.0 * s,
            10.0 * s,
            tint.with_alpha(44),
        );
        self.canvas.fill_circle(
            (rect.x + 33.0) * s,
            (rect.y + 32.0) * s,
            6.5 * s,
            tint,
        );

        let enabled = self.get_toggle(toggle_id);
        let toggle_rect = RectF::new(rect.x + rect.w - 60.0, rect.y + 20.0, 44.0, 24.0);
        self.draw_toggle_switch(toggle_rect, enabled, toggle_id, s);

        self.canvas.draw_text(
            &mut self.fonts,
            title,
            (rect.x + 16.0) * s,
            (rect.y + 62.0) * s,
            14.0 * s,
            Color::rgb(248, 250, 252),
            true,
        );
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            subtitle,
            (rect.x + 16.0) * s,
            (rect.y + 84.0) * s,
            (rect.w - 32.0) * s,
            11.5 * s,
            Color::rgb(148, 163, 184),
            false,
        );
    }

    fn draw_telemetry_card(
        &mut self,
        rect: RectF,
        label: &str,
        value: &str,
        tint: Color,
        s: f32,
    ) {
        self.draw_card_bg(rect, s);

        self.canvas.fill_rounded_rect(
            (rect.x + 15.0) * s,
            (rect.y + 20.0) * s,
            34.0 * s,
            34.0 * s,
            10.0 * s,
            tint.with_alpha(36),
        );
        self.canvas.fill_circle(
            (rect.x + 32.0) * s,
            (rect.y + 37.0) * s,
            5.5 * s,
            tint,
        );

        self.canvas.draw_text(
            &mut self.fonts,
            label,
            (rect.x + 60.0) * s,
            (rect.y + 18.0) * s,
            9.5 * s,
            Color::rgb(148, 163, 184),
            true,
        );
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            value,
            (rect.x + 60.0) * s,
            (rect.y + 34.0) * s,
            (rect.w - 72.0) * s,
            17.5 * s,
            tint,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_card(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        win_h: f32,
        title: &str,
        subtitle: &str,
        toggle_id: ToggleId,
        s: f32,
    ) -> f32 {
        let h = 68.0;
        let cy = y - self.scroll_y;
        if cy + h > -10.0 && cy < win_h + 10.0 {
            let rect = RectF::new(x, cy, w, h);
            self.draw_card_bg(rect, s);

            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                title,
                (x + 20.0) * s,
                (cy + 15.0) * s,
                (w - 100.0) * s,
                14.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                subtitle,
                (x + 20.0) * s,
                (cy + 37.0) * s,
                (w - 100.0) * s,
                11.8 * s,
                Color::rgb(148, 163, 184),
                false,
            );

            let enabled = self.get_toggle(toggle_id);
            let toggle_rect = RectF::new(x + w - 64.0, cy + (h - 24.0) * 0.5, 44.0, 24.0);
            self.draw_toggle_switch(toggle_rect, enabled, toggle_id, s);
        }
        y + h + 10.0
    }

    fn draw_toggle_switch(&mut self, rect: RectF, on: bool, id: ToggleId, s: f32) {
        let (ar, ag, ab) = self.settings.accent_rgb();
        let accent = Color::rgb(ar, ag, ab);
        let hovered = self.is_hovered(rect);

        let track_col = if on {
            if hovered {
                Color::rgba(ar.saturating_add(16), ag.saturating_add(16), ab.saturating_add(16), 255)
            } else {
                accent
            }
        } else if hovered {
            Color::rgba(255, 255, 255, 52)
        } else {
            Color::rgba(255, 255, 255, 34)
        };

        self.canvas.fill_rounded_rect(
            rect.x * s,
            rect.y * s,
            rect.w * s,
            rect.h * s,
            (rect.h * 0.5) * s,
            track_col,
        );

        let knob_r = (rect.h * 0.5 - 3.5) * s;
        let knob_cx = if on {
            (rect.x + rect.w - rect.h * 0.5) * s
        } else {
            (rect.x + rect.h * 0.5) * s
        };
        let knob_cy = (rect.y + rect.h * 0.5) * s;
        self.canvas.fill_circle(knob_cx, knob_cy, knob_r, Color::WHITE);

        self.hit_targets.push(HitTarget {
            rect,
            kind: ControlKind::Toggle(id),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider_card(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        win_h: f32,
        title: &str,
        subtitle: &str,
        slider_id: SliderId,
        min: f64,
        max: f64,
        step: f64,
        value_label: &str,
        s: f32,
    ) -> f32 {
        let h = 68.0;
        let cy = y - self.scroll_y;
        if cy + h > -10.0 && cy < win_h + 10.0 {
            let rect = RectF::new(x, cy, w, h);
            self.draw_card_bg(rect, s);

            let right_area_w = 278.0;
            let max_text_w = (w - right_area_w - 30.0).max(120.0);

            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                title,
                (x + 20.0) * s,
                (cy + 15.0) * s,
                max_text_w * s,
                14.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                subtitle,
                (x + 20.0) * s,
                (cy + 37.0) * s,
                max_text_w * s,
                11.8 * s,
                Color::rgb(148, 163, 184),
                false,
            );

            // Value readout right-aligned
            let (vw, vh) = self
                .canvas
                .measure_text(&mut self.fonts, value_label, 12.5 * s, true);
            self.canvas.draw_text(
                &mut self.fonts,
                value_label,
                (x + w - 20.0) * s - vw,
                (cy + h * 0.5) * s - vh * 0.5,
                12.5 * s,
                Color::rgb(226, 232, 240),
                true,
            );

            // Slider hit rect & track
            let hit_w = 196.0;
            let hit_h = 28.0;
            let hit_x = x + w - 92.0 - hit_w;
            let hit_y = cy + (h - hit_h) * 0.5;
            let hit_rect = RectF::new(hit_x, hit_y, hit_w, hit_h);

            let track_x = hit_x + 8.0;
            let track_w = hit_w - 16.0;
            let track_h = 5.0;
            let track_y = cy + (h - track_h) * 0.5;

            let val = self.get_slider(slider_id);
            let frac = ((val - min) / (max - min).max(1e-6)).clamp(0.0, 1.0) as f32;

            self.canvas.fill_rounded_rect(
                track_x * s,
                track_y * s,
                track_w * s,
                track_h * s,
                2.5 * s,
                Color::rgba(255, 255, 255, 34),
            );

            let (ar, ag, ab) = self.settings.accent_rgb();
            let fill_w = (track_w * frac).max(0.0);
            if fill_w > 0.5 {
                self.canvas.fill_rounded_rect_gradient_h(
                    track_x * s,
                    track_y * s,
                    fill_w * s,
                    track_h * s,
                    2.5 * s,
                    Color::rgb(56, 189, 248),
                    Color::rgb(ar, ag, ab),
                );
            }

            let dragging = self
                .active_slider
                .map(|d| d.id == slider_id)
                .unwrap_or(false);
            let hovered = self.is_hovered(hit_rect);
            let thumb_r = if dragging {
                8.5
            } else if hovered {
                7.8
            } else {
                7.0
            };
            let thumb_cx = track_x + track_w * frac;
            let thumb_cy = cy + h * 0.5;

            self.canvas.fill_circle(
                thumb_cx * s,
                thumb_cy * s,
                (thumb_r + 2.0) * s,
                Color::rgba(ar, ag, ab, if dragging { 95 } else { 42 }),
            );
            self.canvas
                .fill_circle(thumb_cx * s, thumb_cy * s, thumb_r * s, Color::WHITE);

            self.hit_targets.push(HitTarget {
                rect: hit_rect,
                kind: ControlKind::Slider {
                    id: slider_id,
                    min,
                    max,
                    step,
                },
            });
        }
        y + h + 10.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_segmented_card<F>(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        win_h: f32,
        title: &str,
        subtitle: &str,
        options: &[&str],
        selected_idx: usize,
        make_kind: F,
        s: f32,
    ) -> f32
    where
        F: Fn(usize) -> ControlKind,
    {
        let h = 72.0;
        let cy = y - self.scroll_y;
        if cy + h > -10.0 && cy < win_h + 10.0 {
            let rect = RectF::new(x, cy, w, h);
            self.draw_card_bg(rect, s);

            let seg_total_w = if options.len() == 3 { 300.0 } else { 220.0 };
            let max_text_w = (w - seg_total_w - 44.0).max(120.0);

            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                title,
                (x + 20.0) * s,
                (cy + 16.0) * s,
                max_text_w * s,
                14.0 * s,
                Color::rgb(248, 250, 252),
                true,
            );
            self.canvas.draw_text_ellipsis(
                &mut self.fonts,
                subtitle,
                (x + 20.0) * s,
                (cy + 38.0) * s,
                max_text_w * s,
                11.8 * s,
                Color::rgb(148, 163, 184),
                false,
            );

            // Segmented container
            let seg_x = x + w - 20.0 - seg_total_w;
            let seg_y = cy + (h - 34.0) * 0.5;
            let seg_h = 34.0;
            self.canvas.fill_rounded_rect(
                seg_x * s,
                seg_y * s,
                seg_total_w * s,
                seg_h * s,
                10.0 * s,
                Color::rgba(255, 255, 255, 10),
            );
            self.canvas.stroke_rounded_rect(
                seg_x * s,
                seg_y * s,
                seg_total_w * s,
                seg_h * s,
                10.0 * s,
                1.0 * s,
                Color::rgba(255, 255, 255, 20),
            );

            let (ar, ag, ab) = self.settings.accent_rgb();
            let item_w = (seg_total_w - 6.0) / (options.len().max(1) as f32);
            for (idx, &opt) in options.iter().enumerate() {
                let ir = RectF::new(seg_x + 3.0 + (idx as f32) * item_w, seg_y + 3.0, item_w, seg_h - 6.0);
                let active = idx == selected_idx;
                let hovered = self.is_hovered(ir);
                if active {
                    self.canvas.fill_rounded_rect(
                        ir.x * s,
                        ir.y * s,
                        ir.w * s,
                        ir.h * s,
                        7.0 * s,
                        Color::rgba(ar, ag, ab, 72),
                    );
                    self.canvas.stroke_rounded_rect(
                        ir.x * s,
                        ir.y * s,
                        ir.w * s,
                        ir.h * s,
                        7.0 * s,
                        1.0 * s,
                        Color::rgba(ar, ag, ab, 150),
                    );
                } else if hovered {
                    self.canvas.fill_rounded_rect(
                        ir.x * s,
                        ir.y * s,
                        ir.w * s,
                        ir.h * s,
                        7.0 * s,
                        Color::rgba(255, 255, 255, 18),
                    );
                }

                let (tw, th) = self.canvas.measure_text(&mut self.fonts, opt, 11.5 * s, active);
                self.canvas.draw_text(
                    &mut self.fonts,
                    opt,
                    (ir.x + ir.w * 0.5) * s - tw * 0.5,
                    (ir.y + ir.h * 0.5) * s - th * 0.5,
                    11.5 * s,
                    if active {
                        Color::rgb(248, 250, 252)
                    } else {
                        Color::rgb(148, 163, 184)
                    },
                    active,
                );

                self.hit_targets.push(HitTarget {
                    rect: ir,
                    kind: make_kind(idx),
                });
            }
        }
        y + h + 10.0
    }

    fn draw_button(
        &mut self,
        rect: RectF,
        label: &str,
        style: ButtonStyle,
        id: ButtonId,
        s: f32,
    ) {
        let hovered = self.is_hovered(rect);
        let (ar, ag, ab) = self.settings.accent_rgb();
        let (bg, border, fg) = match style {
            ButtonStyle::Primary => (
                if hovered {
                    Color::rgba(ar.saturating_add(16), ag.saturating_add(16), ab.saturating_add(16), 240)
                } else {
                    Color::rgba(ar, ag, ab, 215)
                },
                Color::rgba(255, 255, 255, 55),
                Color::WHITE,
            ),
            ButtonStyle::Glass => (
                Color::rgba(255, 255, 255, if hovered { 34 } else { 18 }),
                Color::rgba(255, 255, 255, if hovered { 68 } else { 42 }),
                Color::rgb(241, 245, 249),
            ),
            ButtonStyle::Danger => (
                Color::rgba(239, 68, 68, if hovered { 185 } else { 130 }),
                Color::rgba(248, 113, 113, 160),
                Color::WHITE,
            ),
        };

        self.canvas
            .fill_rounded_rect(rect.x * s, rect.y * s, rect.w * s, rect.h * s, 9.0 * s, bg);
        self.canvas.stroke_rounded_rect(
            rect.x * s,
            rect.y * s,
            rect.w * s,
            rect.h * s,
            9.0 * s,
            1.0 * s,
            border,
        );

        let fs = 12.0 * s;
        let (tw, th) = self.canvas.measure_text(&mut self.fonts, label, fs, true);
        self.canvas.draw_text(
            &mut self.fonts,
            label,
            (rect.x + rect.w * 0.5) * s - tw * 0.5,
            (rect.y + rect.h * 0.5) * s - th * 0.5,
            fs,
            fg,
            true,
        );

        self.hit_targets.push(HitTarget {
            rect,
            kind: ControlKind::Button(id),
        });
    }

    fn draw_small_action_btn(
        &mut self,
        rect: RectF,
        label: &str,
        danger: bool,
        kind: ControlKind,
        s: f32,
    ) {
        let hovered = self.is_hovered(rect);
        let bg = if danger {
            Color::rgba(239, 68, 68, if hovered { 180 } else { 75 })
        } else {
            Color::rgba(255, 255, 255, if hovered { 36 } else { 16 })
        };
        let fg = if danger {
            Color::rgb(254, 202, 202)
        } else {
            Color::rgb(226, 232, 240)
        };
        self.canvas
            .fill_rounded_rect(rect.x * s, rect.y * s, rect.w * s, rect.h * s, 7.0 * s, bg);
        let fs = 12.0 * s;
        let (tw, th) = self.canvas.measure_text(&mut self.fonts, label, fs, true);
        self.canvas.draw_text(
            &mut self.fonts,
            label,
            (rect.x + rect.w * 0.5) * s - tw * 0.5,
            (rect.y + rect.h * 0.5) * s - th * 0.5,
            fs,
            fg,
            true,
        );
        self.hit_targets.push(HitTarget { rect, kind });
    }
}

#[derive(Debug, Clone, Copy)]
enum ButtonStyle {
    Primary,
    Glass,
    Danger,
}

pub struct StudioWindow {
    hwnd: HWND,
    inner_ptr: *mut StudioInner,
    icon_big: HICON,
    icon_small: HICON,
    owns_icons: bool,
}

impl StudioWindow {
    pub fn new(settings: &AppSettings) -> Result<Self, String> {
        let hmodule = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        };
        let hinst = HINSTANCE(hmodule.0);

        let (icon_big, icon_small, owns_icons) = unsafe {
            let big = LoadImageW(
                hinst,
                PCWSTR(std::ptr::without_provenance::<u16>(1)),
                IMAGE_ICON,
                32,
                32,
                LR_DEFAULTCOLOR,
            )
            .ok()
            .filter(|h| !h.is_invalid())
            .map(|h| HICON(h.0));
            let small = LoadImageW(
                hinst,
                PCWSTR(std::ptr::without_provenance::<u16>(1)),
                IMAGE_ICON,
                16,
                16,
                LR_DEFAULTCOLOR,
            )
            .ok()
            .filter(|h| !h.is_invalid())
            .map(|h| HICON(h.0));

            if let (Some(b), Some(sm)) = (big, small) {
                (b, sm, true)
            } else {
                if let Some(b) = big {
                    let _ = DestroyIcon(b);
                }
                if let Some(sm) = small {
                    let _ = DestroyIcon(sm);
                }
                let fallback = LoadIconW(HINSTANCE::default(), IDI_APPLICATION).unwrap_or_default();
                (fallback, fallback, false)
            }
        };

        REGISTER_STUDIO_CLASS.call_once(|| unsafe {
            let class_icon = LoadIconW(HINSTANCE::default(), IDI_APPLICATION).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(studio_wnd_proc),
                hInstance: hinst,
                hIcon: class_icon,
                hIconSm: class_icon,
                hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
                lpszClassName: STUDIO_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let dpi_scale = get_dpi_scale().clamp(1.0, 4.0);
        let desired_client_w = (f64::from(DEFAULT_W_DIP) * dpi_scale).round() as i32;
        let desired_client_h = (f64::from(DEFAULT_H_DIP) * dpi_scale).round() as i32;

        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: desired_client_w,
            bottom: desired_client_h,
        };
        unsafe {
            let _ = AdjustWindowRectEx(&mut win_rect, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0));
        }
        let win_w = win_rect.right - win_rect.left;
        let win_h = win_rect.bottom - win_rect.top;
        let (wa_l, wa_t, wa_r, wa_b) = get_primary_work_area();
        let pos_x = wa_l + ((wa_r - wa_l) - win_w) / 2;
        let pos_y = wa_t + ((wa_b - wa_t) - win_h) / 2;

        let inner_ptr = Box::into_raw(Box::new(StudioInner::new(
            settings,
            dpi_scale,
            desired_client_w.max(1) as u32,
            desired_client_h.max(1) as u32,
        )));

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                STUDIO_CLASS_NAME,
                w!("GlassDock Studio v3.0"),
                WS_OVERLAPPEDWINDOW,
                pos_x.max(wa_l),
                pos_y.max(wa_t),
                win_w,
                win_h,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| {
                drop(Box::from_raw(inner_ptr));
                if owns_icons {
                    if !icon_big.is_invalid() {
                        let _ = DestroyIcon(icon_big);
                    }
                    if !icon_small.is_invalid() && icon_small != icon_big {
                        let _ = DestroyIcon(icon_small);
                    }
                }
                format!("CreateWindowExW for StudioWindow failed: {e}")
            })?
        };

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner_ptr as isize);
            if !icon_big.is_invalid() {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_BIG as usize),
                    LPARAM(icon_big.0 as isize),
                );
            }
            if !icon_small.is_invalid() {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_SMALL as usize),
                    LPARAM(icon_small.0 as isize),
                );
            }

            // Enable dark immersive titlebar & Windows 11 rounded corners
            let dark_mode: i32 = 1;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_mode as *const i32).cast::<c_void>(),
                std::mem::size_of::<i32>() as u32,
            );
            let corner_pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner_pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast::<c_void>(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );

            let mut cr = RECT::default();
            if GetClientRect(hwnd, &mut cr).is_ok() {
                let inner = &mut *inner_ptr;
                inner.client_w = (cr.right - cr.left).max(1) as u32;
                inner.client_h = (cr.bottom - cr.top).max(1) as u32;
            }
        }

        let actual_dpi = get_window_dpi_scale(hwnd.0 as isize).clamp(1.0, 4.0);
        unsafe {
            let inner = &mut *inner_ptr;
            inner.dpi_scale = actual_dpi;
            inner.dpi_label = format!("{}%", (actual_dpi * 100.0).round() as i32);
            inner.render();
        }

        Ok(Self {
            hwnd,
            inner_ptr,
            icon_big,
            icon_small,
            owns_icons,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn show_and_activate(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        if !self.inner_ptr.is_null() {
            unsafe {
                (*self.inner_ptr).dirty = true;
            }
        }
        unsafe {
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    #[allow(dead_code)]
    pub fn hide(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn force_close(&mut self) {
        if !self.inner_ptr.is_null() {
            unsafe {
                (*self.inner_ptr).force_closing = true;
            }
        }
        if !self.hwnd.is_invalid() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }

    pub fn handle_ui_tick(
        &mut self,
        settings: &AppSettings,
        dock_status: &str,
        island_status: &str,
        telemetry: &RenderTelemetry,
    ) -> Vec<StudioAction> {
        if self.inner_ptr.is_null() {
            return Vec::new();
        }

        // Handle deferred modal file picker cleanly without holding &mut StudioInner across modal loop
        let wants_picker = unsafe {
            let inner = &mut *self.inner_ptr;
            let req = inner.open_file_picker_requested;
            inner.open_file_picker_requested = false;
            req
        };
        if wants_picker {
            if let Some(entry) = open_app_file_dialog(self.hwnd) {
                unsafe {
                    let inner = &mut *self.inner_ptr;
                    inner.settings.pinned_apps.push(entry);
                    inner.emit_settings();
                }
            }
        }

        let (needs_invalidate, actions) = unsafe {
            let inner = &mut *self.inner_ptr;

            // Sync external settings changes (when not actively dragging a slider)
            if inner.active_slider.is_none() && !settings_equal(&inner.settings, settings) {
                inner.settings = settings.clone();
                inner.dirty = true;
            }

            // Update live status strings & telemetry
            let new_fps = format!("{} FPS", telemetry.fps().round() as i32);
            let new_mem = format!("{:.1} MB", telemetry.cached_working_set_mb());
            let new_dpi = format!("{}%", (inner.dpi_scale * 100.0).round() as i32);

            if inner.dock_status != dock_status
                || inner.island_status != island_status
                || inner.fps_label != new_fps
                || inner.mem_label != new_mem
                || inner.dpi_label != new_dpi
            {
                inner.dock_status = dock_status.to_string();
                inner.island_status = island_status.to_string();
                inner.fps_label = new_fps;
                inner.mem_label = new_mem;
                inner.dpi_label = new_dpi;
                inner.dirty = true;
            }

            (inner.dirty, std::mem::take(&mut inner.pending_actions))
        };

        if needs_invalidate && self.is_visible() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }

        actions
    }
}

impl Drop for StudioWindow {
    fn drop(&mut self) {
        self.force_close();
        if !self.inner_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.inner_ptr));
            }
            self.inner_ptr = std::ptr::null_mut();
        }
        if self.owns_icons {
            unsafe {
                if !self.icon_big.is_invalid() {
                    let _ = DestroyIcon(self.icon_big);
                }
                if !self.icon_small.is_invalid() && self.icon_small != self.icon_big {
                    let _ = DestroyIcon(self.icon_small);
                }
            }
            self.owns_icons = false;
        }
    }
}

fn open_app_file_dialog(owner: HWND) -> Option<PinnedAppEntry> {
    let mut file_buf = vec![0u16; 1024];
    let filter: Vec<u16> = "Applications & Shortcuts (*.exe;*.lnk)\0*.exe;*.lnk\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Add Application to GlassDock\0".encode_utf16().collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
        ..Default::default()
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if !ok {
        return None;
    }

    let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    if path_str.trim().is_empty() {
        return None;
    }

    if path_str.to_ascii_lowercase().ends_with(".lnk") {
        if let Some(resolved) = resolve_lnk(&path_str) {
            return Some(resolved);
        }
    }

    let name = Path::new(&path_str)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Application")
        .to_string();

    Some(PinnedAppEntry {
        name,
        executable_path: path_str,
        arguments: String::new(),
        working_directory: String::new(),
        icon_path: String::new(),
    })
}

fn settings_equal(a: &AppSettings, b: &AppSettings) -> bool {
    a.dock_enabled == b.dock_enabled
        && (a.dock_icon_size - b.dock_icon_size).abs() < 1e-4
        && (a.dock_magnification_scale - b.dock_magnification_scale).abs() < 1e-4
        && (a.dock_magnification_radius - b.dock_magnification_radius).abs() < 1e-4
        && (a.dock_icon_spacing - b.dock_icon_spacing).abs() < 1e-4
        && (a.dock_min_width_percent - b.dock_min_width_percent).abs() < 1e-4
        && a.dock_show_utility_shelf == b.dock_show_utility_shelf
        && a.dock_position == b.dock_position
        && a.dock_auto_hide == b.dock_auto_hide
        && a.dock_always_auto_hide == b.dock_always_auto_hide
        && a.dock_auto_hide_delay_ms == b.dock_auto_hide_delay_ms
        && a.hide_windows_taskbar == b.hide_windows_taskbar
        && a.magic_lamp_enabled == b.magic_lamp_enabled
        && a.magic_lamp_duration_ms == b.magic_lamp_duration_ms
        && (a.magic_lamp_curve_tension - b.magic_lamp_curve_tension).abs() < 1e-4
        && a.island_enabled == b.island_enabled
        && a.island_media_enabled == b.island_media_enabled
        && a.island_volume_hud_enabled == b.island_volume_hud_enabled
        && a.island_battery_alerts_enabled == b.island_battery_alerts_enabled
        && a.island_show_when_idle == b.island_show_when_idle
        && a.island_hover_expand_delay_ms == b.island_hover_expand_delay_ms
        && (a.island_pill_scale - b.island_pill_scale).abs() < 1e-4
        && a.glass_theme == b.glass_theme
        && (a.glass_opacity - b.glass_opacity).abs() < 1e-4
        && (a.dock_corner_radius - b.dock_corner_radius).abs() < 1e-4
        && a.accent_tint_hex == b.accent_tint_hex
        && (a.border_glow_intensity - b.border_glow_intensity).abs() < 1e-4
        && a.hide_in_fullscreen == b.hide_in_fullscreen
        && a.launch_on_startup == b.launch_on_startup
        && a.start_minimized_to_tray == b.start_minimized_to_tray
        && a.pinned_apps == b.pinned_apps
}

#[inline]
fn get_x_lparam(lp: LPARAM) -> i32 {
    (lp.0 as u32 & 0xFFFF) as i16 as i32
}

#[inline]
fn get_y_lparam(lp: LPARAM) -> i32 {
    ((lp.0 as u32 >> 16) & 0xFFFF) as i16 as i32
}

#[inline]
fn get_wheel_delta(wp: WPARAM) -> i16 {
    ((wp.0 >> 16) & 0xFFFF) as u16 as i16
}

unsafe extern "system" fn studio_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut StudioInner;
    if !ptr.is_null() {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_GETMINMAXINFO => {
                let mmi = lparam.0 as *mut MINMAXINFO;
                if !mmi.is_null() {
                    let s = (*ptr).dpi_scale.clamp(1.0, 4.0);
                    (*mmi).ptMinTrackSize = POINT {
                        x: (f64::from(MIN_W_DIP) * s).round() as i32,
                        y: (f64::from(MIN_H_DIP) * s).round() as i32,
                    };
                }
                return LRESULT(0);
            }
            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if w > 0 && h > 0 {
                    {
                        let inner = &mut *ptr;
                        inner.client_w = w;
                        inner.client_h = h;
                        inner.dirty = true;
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f64;
                if new_dpi >= 96.0 {
                    let inner = &mut *ptr;
                    inner.dpi_scale = (new_dpi / 96.0).clamp(1.0, 4.0);
                    inner.dpi_label = format!("{}%", (inner.dpi_scale * 100.0).round() as i32);
                    inner.dirty = true;
                }
                let suggested = lparam.0 as *const RECT;
                if !suggested.is_null() {
                    let r = *suggested;
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                {
                    let inner = &mut *ptr;
                    if inner.dirty {
                        inner.render();
                    }
                    let _ = inner
                        .surface
                        .present_to_opaque_hdc(hdc, &inner.canvas.pixmap);
                }
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let need_track = {
                    let inner = &mut *ptr;
                    let s = inner.dpi_scale.clamp(1.0, 4.0) as f32;
                    let x_dip = get_x_lparam(lparam) as f32 / s;
                    let y_dip = get_y_lparam(lparam) as f32 / s;
                    inner.cursor_dip = Some((x_dip, y_dip));
                    if inner.active_slider.is_some() {
                        inner.apply_slider_drag(x_dip);
                    }
                    inner.dirty = true;
                    !inner.tracking_leave
                };
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        (*ptr).tracking_leave = true;
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                {
                    let inner = &mut *ptr;
                    inner.tracking_leave = false;
                    inner.cursor_dip = None;
                    inner.pointer_on_interactive = false;
                    inner.dirty = true;
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                let hit_client = (lparam.0 & 0xFFFF) as u32 == 1; // HTCLIENT
                let hand = hit_client
                    && ((*ptr).pointer_on_interactive || (*ptr).active_slider.is_some());
                if hand {
                    if let Ok(cur) = LoadCursorW(HINSTANCE::default(), IDC_HAND) {
                        let _ = SetCursor(cur);
                        return LRESULT(1);
                    }
                }
            }
            WM_LBUTTONDOWN => {
                let want_capture = {
                    let inner = &mut *ptr;
                    let s = inner.dpi_scale.clamp(1.0, 4.0) as f32;
                    let x_dip = get_x_lparam(lparam) as f32 / s;
                    let y_dip = get_y_lparam(lparam) as f32 / s;
                    inner.cursor_dip = Some((x_dip, y_dip));
                    let cap = inner.handle_click(x_dip, y_dip);
                    inner.dirty = true;
                    cap
                };
                if want_capture {
                    let _ = SetCapture(hwnd);
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let had_slider = {
                    let inner = &mut *ptr;
                    let had = inner.active_slider.is_some();
                    if had {
                        inner.active_slider = None;
                        inner.dirty = true;
                    }
                    had
                };
                if had_slider {
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                let had_slider = {
                    let inner = &mut *ptr;
                    let had = inner.active_slider.is_some();
                    if had {
                        inner.active_slider = None;
                        inner.dirty = true;
                    }
                    had
                };
                if had_slider {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                {
                    let inner = &mut *ptr;
                    let delta = f32::from(get_wheel_delta(wparam)) / 120.0;
                    inner.scroll_y = (inner.scroll_y - delta * 48.0).clamp(0.0, inner.max_scroll_y);
                    inner.dirty = true;
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            WM_CLOSE => {
                let force = (*ptr).force_closing;
                if force {
                    let _ = DestroyWindow(hwnd);
                } else {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_equality_detects_changes() {
        let a = AppSettings::default();
        let mut b = a.clone();
        assert!(settings_equal(&a, &b));
        b.dock_icon_size = 64.0;
        assert!(!settings_equal(&a, &b));
    }

    #[test]
    fn seven_accent_swatches_valid_hex() {
        assert_eq!(ACCENT_SWATCHES.len(), 7);
        for &(name, hex) in &ACCENT_SWATCHES {
            assert!(!name.is_empty());
            assert!(hex.starts_with('#') && hex.len() == 7);
        }
    }
}
