use crate::canvas::{Canvas, Color, FontCache, LayeredSurface};
use crate::physics::{DampedSpring, dock_bell_curve, step_exponential};
use crate::settings::{AppSettings, PinnedAppEntry};
use crate::win32_apps::{self, RunningWindow};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GWLP_USERDATA, GetForegroundWindow, GetWindowLongPtrW, HTCLIENT, HWND_TOPMOST, IDC_ARROW,
    IDC_HAND, IsIconic, IsWindow, LoadCursorW, MA_NOACTIVATE, MF_CHECKED, MF_GRAYED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DROPFILES, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_NULL,
    WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const DOCK_WINDOW_CLASS: PCWSTR = w!("GlassDockFloatingDockV3");
static REGISTER_DOCK_CLASS: Once = Once::new();

const SIID_RECYCLER: i32 = 31;
const SIID_RECYCLERFULL: i32 = 32;

const CMD_OPEN_OR_ACTIVATE: usize = 100;
const CMD_NEW_INSTANCE: usize = 101;
const CMD_TOGGLE_PIN: usize = 102;
const CMD_CLOSE_ALL: usize = 103;
const CMD_OPEN_STUDIO: usize = 104;
const CMD_OPEN_RECYCLE_BIN: usize = 105;
const CMD_EMPTY_RECYCLE_BIN: usize = 106;
const CMD_OPEN_DOWNLOADS: usize = 107;
const CMD_TOGGLE_AUTO_HIDE: usize = 108;
const CMD_TOGGLE_HIDE_TASKBAR: usize = 109;
const CMD_TOGGLE_ISLAND: usize = 110;
const CMD_RELOAD_DOCK: usize = 111;
const CMD_EXIT: usize = 112;
const CMD_WINDOW_BASE: usize = 1000;

/// High-level actions emitted by `DockWindow::tick` for the main application controller.
#[derive(Debug, Clone)]
pub enum DockAction {
    OpenStudio,
    MinimizeWithMagicLamp {
        hwnd: isize,
        icon_rect: (i32, i32, i32, i32),
    },
    RestoreWithMagicLamp {
        hwnd: isize,
        icon_rect: (i32, i32, i32, i32),
        title: String,
        icon: Option<Arc<Pixmap>>,
    },
    TogglePin {
        entry: PinnedAppEntry,
        pin: bool,
    },
    PinDroppedApp(PinnedAppEntry),
    ToggleAutoHide,
    ToggleHideTaskbar,
    ToggleIsland,
    ReloadDock,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DockItemKind {
    App,
    Separator { is_utility: bool },
    DownloadsFolder,
    StudioShortcut,
    RecycleBin,
}

impl DockItemKind {
    fn is_separator(self) -> bool {
        matches!(self, Self::Separator { .. })
    }

    fn is_utility(self) -> bool {
        matches!(
            self,
            Self::DownloadsFolder | Self::StudioShortcut | Self::RecycleBin
        )
    }
}

struct DockItem {
    id: String,
    kind: DockItemKind,
    title: String,
    executable_path: String,
    arguments: String,
    working_directory: String,
    icon_path: String,
    icon: Option<Arc<Pixmap>>,
    is_pinned: bool,
    is_running: bool,
    is_active: bool,
    is_minimized: bool,
    window_handles: Vec<isize>,
    window_titles: Vec<(isize, String)>,

    // Spring / exponential hover animation state
    render_scale: f64,
    target_scale: f64,
    render_offset_x: f64,
    target_offset_x: f64,
    current_lift: f64,
    target_lift: f64,
    bounce_phase: f64,

    // Layout coordinates in stage-local physical pixels
    slot_center_x: f64,
    visual_rect: (f32, f32, f32, f32),
}

impl DockItem {
    fn new(id: String, kind: DockItemKind, title: String) -> Self {
        Self {
            id,
            kind,
            title,
            executable_path: String::new(),
            arguments: String::new(),
            working_directory: String::new(),
            icon_path: String::new(),
            icon: None,
            is_pinned: false,
            is_running: false,
            is_active: false,
            is_minimized: false,
            window_handles: Vec::new(),
            window_titles: Vec::new(),
            render_scale: 1.0,
            target_scale: 1.0,
            render_offset_x: 0.0,
            target_offset_x: 0.0,
            current_lift: 0.0,
            target_lift: 0.0,
            bounce_phase: -1.0,
            slot_center_x: 0.0,
            visual_rect: (0.0, 0.0, 0.0, 0.0),
        }
    }
}

type DrainedInput = (Vec<(i32, i32)>, Vec<(i32, i32)>, Vec<String>);

struct DockInputState {
    hover_over_item: bool,
    pending_left_clicks: Vec<(i32, i32)>,
    pending_right_clicks: Vec<(i32, i32)>,
    pending_dropped_files: Vec<String>,
}

/// Pure native Win32 `UpdateLayeredWindow` Floating Dock with Liquid Glass v3.0 visuals,
/// Gaussian-cosine hover magnification, macOS Utility Shelf, Drag & Drop pinning,
/// native context menus, and true zero-pixel macOS Auto-Hide.
pub struct DockWindow {
    hwnd: HWND,
    input_ptr: *mut DockInputState,
    canvas: Canvas,
    surface: LayeredSurface,
    fallback_icon: Arc<Pixmap>,

    items: Vec<DockItem>,
    last_pinned_apps: Vec<PinnedAppEntry>,
    last_show_utility_shelf: bool,
    last_external_fg_hwnd: isize,

    // Recycle Bin auto-refresh state
    last_recycle_check: Instant,
    last_recycle_full: Option<bool>,
    last_recycle_count: u64,

    // Stage geometry in physical screen pixels
    stage_x: i32,
    stage_y: i32,
    stage_w: i32,
    stage_h: i32,
    dpi_scale: f64,

    // Animated pill geometry in stage-local physical pixels
    current_pill_left: f64,
    current_pill_top: f64,
    current_pill_width: f64,
    current_pill_height: f64,
    pill_initialized: bool,

    // Hover & floating glass tooltip animation state
    is_pointer_inside: bool,
    cursor_local_x: f64,
    cursor_local_y: f64,
    hovered_index: Option<usize>,
    tooltip_text: String,
    tooltip_x: f64,
    tooltip_target_x: f64,
    tooltip_y: f64,
    tooltip_target_y: f64,
    tooltip_opacity: f64,
    tooltip_target_opacity: f64,

    // Auto-hide spring & smart dodge state
    auto_hide_spring: DampedSpring,
    is_auto_hidden: bool,
    presented_fully_hidden: bool,
    auto_hide_trigger_at: Option<Instant>,
    reveal_grace_until: Option<Instant>,
    last_smart_dodge_check: Instant,
    cached_smart_dodge_hit: bool,

    // Window & lifecycle state
    is_context_menu_open: bool,
    is_fullscreen_hidden: bool,
    window_visible: bool,
    needs_redraw: bool,
    animating: bool,
}

impl DockWindow {
    pub fn new(settings: &AppSettings) -> Result<Self, String> {
        let hmodule = unsafe {
            GetModuleHandleW(PCWSTR::null()).map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        };
        let hinst = HINSTANCE(hmodule.0);

        REGISTER_DOCK_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dock_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
                lpszClassName: DOCK_WINDOW_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let input_state = Box::new(DockInputState {
            hover_over_item: false,
            pending_left_clicks: Vec::new(),
            pending_right_clicks: Vec::new(),
            pending_dropped_files: Vec::new(),
        });
        let input_ptr = Box::into_raw(input_state);

        let dpi_scale = win32_apps::get_dpi_scale().clamp(1.0, 3.0);
        let (stage_x, stage_y, stage_w, stage_h) = compute_stage_bounds(settings, dpi_scale);

        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                DOCK_WINDOW_CLASS,
                w!("GlassDock Floating Dock"),
                WS_POPUP,
                stage_x,
                stage_y,
                stage_w,
                stage_h,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .map_err(|e| {
                drop(Box::from_raw(input_ptr));
                format!("CreateWindowExW failed for DockWindow: {e}")
            })?
        };

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, input_ptr as isize);
            DragAcceptFiles(hwnd, true);
        }

        let fallback_icon = Arc::new(build_fallback_icon());

        let mut dock = Self {
            hwnd,
            input_ptr,
            canvas: Canvas::new(stage_w as u32, stage_h as u32),
            surface: LayeredSurface::new(),
            fallback_icon,
            items: Vec::new(),
            last_pinned_apps: Vec::new(),
            last_show_utility_shelf: settings.dock_show_utility_shelf,
            last_external_fg_hwnd: 0,
            last_recycle_check: Instant::now() - Duration::from_secs(10),
            last_recycle_full: None,
            last_recycle_count: 0,
            stage_x,
            stage_y,
            stage_w,
            stage_h,
            dpi_scale,
            current_pill_left: 0.0,
            current_pill_top: 0.0,
            current_pill_width: 0.0,
            current_pill_height: 0.0,
            pill_initialized: false,
            is_pointer_inside: false,
            cursor_local_x: 0.0,
            cursor_local_y: 0.0,
            hovered_index: None,
            tooltip_text: String::new(),
            tooltip_x: 0.0,
            tooltip_target_x: 0.0,
            tooltip_y: 0.0,
            tooltip_target_y: 0.0,
            tooltip_opacity: 0.0,
            tooltip_target_opacity: 0.0,
            // Critical damping for stiffness=290 is 2*sqrt(290) ≈ 34.06; ratio 0.88 => damping 30.0
            auto_hide_spring: DampedSpring::new(0.0, 290.0, 30.0),
            is_auto_hidden: false,
            presented_fully_hidden: false,
            auto_hide_trigger_at: None,
            reveal_grace_until: Some(Instant::now() + Duration::from_millis(1800)),
            last_smart_dodge_check: Instant::now() - Duration::from_secs(5),
            cached_smart_dodge_hit: false,
            is_context_menu_open: false,
            is_fullscreen_hidden: false,
            window_visible: false,
            needs_redraw: true,
            animating: true,
        };

        dock.rebuild_pinned_items(settings);
        dock.refresh_windows(settings);
        dock.sync_resting_layout(settings, true);
        dock.sync_window_visibility(settings);

        Ok(dock)
    }

    #[allow(dead_code)]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }

    pub fn running_apps_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| !i.kind.is_separator() && !i.kind.is_utility() && i.is_running)
            .count()
    }

    pub fn set_fullscreen_hidden(&mut self, hidden: bool) {
        if self.is_fullscreen_hidden == hidden {
            return;
        }
        self.is_fullscreen_hidden = hidden;
        if hidden {
            self.hide_window_cleanly();
        } else {
            self.needs_redraw = true;
            self.presented_fully_hidden = false;
        }
    }

    pub fn apply_settings(&mut self, settings: &AppSettings) {
        let pinned_changed = self.last_pinned_apps != settings.pinned_apps;
        let shelf_changed = self.last_show_utility_shelf != settings.dock_show_utility_shelf;

        if pinned_changed {
            self.rebuild_pinned_items(settings);
            self.refresh_windows(settings);
        } else if shelf_changed {
            self.last_show_utility_shelf = settings.dock_show_utility_shelf;
            self.sync_utility_shelf(settings);
        }

        if !settings.dock_auto_hide && self.is_auto_hidden {
            self.set_auto_hidden(false, settings);
        }

        self.sync_stage_bounds(settings);
        self.sync_resting_layout(settings, !self.is_pointer_inside);
        self.sync_window_visibility(settings);
        self.needs_redraw = true;
    }

    pub fn reload_icons(&mut self, settings: &AppSettings) {
        self.items.clear();
        self.last_pinned_apps.clear();
        self.last_recycle_full = None;
        self.rebuild_pinned_items(settings);
        self.refresh_windows(settings);
        self.sync_resting_layout(settings, true);
        self.needs_redraw = true;
    }

    pub fn refresh_windows(&mut self, settings: &AppSettings) {
        let running = win32_apps::enumerate_taskbar_windows();
        if let Some(fg) = running.iter().find(|w| w.is_foreground) {
            self.last_external_fg_hwnd = fg.hwnd;
        }

        let mut grouped: HashMap<String, Vec<RunningWindow>> = HashMap::new();
        let mut group_order: Vec<String> = Vec::new();
        for win in running {
            let key = if !win.exe_path.trim().is_empty() {
                normalize_path(&win.exe_path)
            } else {
                format!("hwnd:{}", win.hwnd)
            };
            if !grouped.contains_key(&key) {
                group_order.push(key.clone());
            }
            grouped.entry(key).or_default().push(win);
        }

        let mut structure_changed = false;
        let mut visual_state_changed = false;
        let mut matched_keys: HashSet<String> = HashSet::new();

        // Update pinned items
        for item in &mut self.items {
            if !item.is_pinned || item.kind != DockItemKind::App {
                continue;
            }
            let key = normalize_path(&item.executable_path);
            let matched = find_matching_group_key(&key, &grouped, &matched_keys);
            if let Some(gk) = matched {
                if let Some(wins) = grouped.get(&gk) {
                    matched_keys.insert(gk);
                    if update_item_from_windows(item, wins, &self.fallback_icon) {
                        visual_state_changed = true;
                    }
                }
            } else if item.is_running || item.is_active || item.is_minimized {
                item.window_handles.clear();
                item.window_titles.clear();
                item.is_running = false;
                item.is_active = false;
                item.is_minimized = false;
                visual_state_changed = true;
            }
        }

        // Remove closed unpinned items
        let before_len = self.items.len();
        self.items.retain(|item| {
            if item.kind == DockItemKind::App && !item.is_pinned {
                grouped.contains_key(&item.id)
            } else {
                true
            }
        });
        if self.items.len() != before_len {
            structure_changed = true;
        }

        // Add or update unpinned running apps
        for key in group_order {
            if matched_keys.contains(&key) {
                continue;
            }
            let Some(wins) = grouped.get(&key) else {
                continue;
            };
            if let Some(existing) = self
                .items
                .iter_mut()
                .find(|i| i.kind == DockItemKind::App && !i.is_pinned && i.id == key)
            {
                if update_item_from_windows(existing, wins, &self.fallback_icon) {
                    visual_state_changed = true;
                }
            } else if let Some(first) = wins.first() {
                let mut item = DockItem::new(
                    key,
                    DockItemKind::App,
                    friendly_app_name(&first.exe_path, &first.title),
                );
                item.executable_path = first.exe_path.clone();
                item.icon = resolve_icon("", &first.exe_path, &self.fallback_icon);
                update_item_from_windows(&mut item, wins, &self.fallback_icon);
                let insert_pos = self.find_utility_shelf_start_index();
                self.items.insert(insert_pos, item);
                structure_changed = true;
            }
        }

        // Maintain separator between pinned apps and running unpinned apps
        let has_pinned = self
            .items
            .iter()
            .any(|i| i.kind == DockItemKind::App && i.is_pinned);
        let has_unpinned = self
            .items
            .iter()
            .any(|i| i.kind == DockItemKind::App && !i.is_pinned);

        let existing_sep_idx = self
            .items
            .iter()
            .position(|i| matches!(i.kind, DockItemKind::Separator { is_utility: false }));

        if has_pinned && has_unpinned {
            let target_idx = self
                .items
                .iter()
                .take_while(|i| i.kind == DockItemKind::App && i.is_pinned)
                .count();
            match existing_sep_idx {
                None => {
                    self.items.insert(
                        target_idx,
                        DockItem::new(
                            "__separator__".to_string(),
                            DockItemKind::Separator { is_utility: false },
                            String::new(),
                        ),
                    );
                    structure_changed = true;
                }
                Some(idx) if idx != target_idx => {
                    let sep = self.items.remove(idx);
                    let new_target = self
                        .items
                        .iter()
                        .take_while(|i| i.kind == DockItemKind::App && i.is_pinned)
                        .count();
                    self.items.insert(new_target, sep);
                    structure_changed = true;
                }
                _ => {}
            }
        } else if let Some(idx) = existing_sep_idx {
            self.items.remove(idx);
            structure_changed = true;
        }

        if self.sync_utility_shelf(settings) {
            structure_changed = true;
        }

        if self.refresh_recycle_bin_if_due(settings, false) {
            visual_state_changed = true;
        }

        if structure_changed {
            self.sync_resting_layout(settings, !self.is_pointer_inside);
            self.needs_redraw = true;
        } else if visual_state_changed {
            self.needs_redraw = true;
        }
    }

    pub fn dock_center_screen_rect(&self) -> (i32, i32, i32, i32) {
        if self.current_pill_width > 16.0 && self.current_pill_height > 16.0 {
            let cx = self.stage_x as f64 + self.current_pill_left + self.current_pill_width * 0.5;
            let cy = self.stage_y as f64 + self.current_pill_top + self.current_pill_height * 0.5;
            let half = (28.0 * self.dpi_scale).round() as i32;
            let cxi = cx.round() as i32;
            let cyi = cy.round() as i32;
            return (cxi - half, cyi - half, cxi + half, cyi + half);
        }

        let mon = win32_apps::get_primary_monitor_rect();
        let cx = (mon.0 + mon.2) / 2;
        let cy = mon.3 - 48;
        (cx - 28, cy - 28, cx + 28, cy + 28)
    }

    /// Advances hover physics, auto-hide spring, clicks, context menus, drag-and-drop,
    /// and presents to `UpdateLayeredWindow` whenever visual state changes.
    pub fn tick(
        &mut self,
        dt: f64,
        settings: &AppSettings,
        fonts: &mut FontCache,
    ) -> Vec<DockAction> {
        let mut actions = Vec::new();
        let dt = dt.clamp(0.001, 0.05);

        self.sync_window_visibility(settings);
        if !self.window_visible {
            self.animating = false;
            return actions;
        }

        // 1. Drain dropped files from WM_DROPFILES
        let (left_clicks, right_clicks, dropped_files) = self.drain_input_queue();
        for file_path in dropped_files {
            if let Some(entry) = try_resolve_dropped_file(&file_path) {
                actions.push(DockAction::PinDroppedApp(entry));
            }
        }

        // 2. Refresh Recycle Bin icon periodically
        if self.refresh_recycle_bin_if_due(settings, false) {
            self.needs_redraw = true;
        }

        // 3. Evaluate cursor position & macOS Auto-Hide
        let now = Instant::now();
        self.update_pointer_and_auto_hide(now, settings);

        // 4. Process left & right clicks
        for (cx, cy) in left_clicks {
            self.handle_left_click(cx, cy, settings, &mut actions);
        }
        for (cx, cy) in right_clicks {
            self.handle_right_click(cx, cy, settings, fonts, &mut actions);
        }

        // 5. Advance springs & Gaussian-cosine hover magnification
        let mut any_moving = false;
        let hidden_offset = self.hidden_y_offset(settings);

        if self.auto_hide_spring.step(dt, 0.25, 0.5) {
            any_moving = true;
            self.needs_redraw = true;
            self.presented_fully_hidden = false;
        }

        // If 100% hidden and settled, present a single alpha=0 clear frame and sleep at 0% CPU.
        if self.is_auto_hidden && !any_moving && self.auto_hide_spring.value >= hidden_offset - 1.0
        {
            if !self.presented_fully_hidden {
                self.canvas.clear();
                let _ = self.surface.present_to_layered_window(
                    self.hwnd,
                    self.stage_x,
                    self.stage_y,
                    &self.canvas.pixmap,
                );
                self.presented_fully_hidden = true;
            }
            self.hovered_index = None;
            self.tooltip_opacity = 0.0;
            self.tooltip_target_opacity = 0.0;
            self.set_hover_cursor_flag(false);
            self.animating = false;
            return actions;
        }

        let metrics = self.compute_effective_metrics(settings);
        let base_size = metrics.icon_size_px;
        let spacing = metrics.spacing_px;
        let max_scale = settings.dock_magnification_scale;
        let radius = base_size * settings.dock_magnification_radius;

        let count = self.items.len();
        let mut extra_widths = vec![0.0f64; count];
        let mut hovered_idx: Option<usize> = None;
        let mut closest_visual_dist = f64::MAX;

        for (i, item) in self.items.iter_mut().enumerate() {
            if item.kind.is_separator() {
                item.target_scale = 1.0;
                item.target_lift = 0.0;
                continue;
            }

            let mut target_scale = 1.0;
            let mut target_lift = 0.0;

            if self.is_pointer_inside && !self.is_context_menu_open && !self.is_auto_hidden {
                if max_scale > 1.01 {
                    let dist = (self.cursor_local_x - item.slot_center_x).abs();
                    let bell = dock_bell_curve(dist, radius);
                    target_scale = 1.0 + (max_scale - 1.0) * bell;
                    target_lift = bell * (base_size * 0.20);
                }

                let visual_center = item.slot_center_x + item.render_offset_x;
                let visual_dist = (self.cursor_local_x - visual_center).abs();
                let hit_half_w =
                    (base_size * item.render_scale * 0.56).max((base_size + spacing) * 0.55);
                if visual_dist <= hit_half_w && visual_dist < closest_visual_dist {
                    closest_visual_dist = visual_dist;
                    hovered_idx = Some(i);
                }
            }

            item.target_scale = target_scale;
            item.target_lift = target_lift;
            extra_widths[i] = (target_scale - 1.0) * (base_size + spacing * 0.35);
        }

        if hovered_idx != self.hovered_index {
            self.hovered_index = hovered_idx;
            self.needs_redraw = true;
        }
        self.set_hover_cursor_flag(hovered_idx.is_some());

        let total_extra: f64 = extra_widths.iter().sum();
        let (resting_left, _, resting_w, _) =
            self.compute_target_pill_bounds(settings, &metrics, 0.0);
        let (target_left, target_top, target_w, target_h) =
            self.compute_target_pill_bounds(settings, &metrics, total_extra);
        let pill_center_bias =
            (target_left + target_w * 0.5) - (resting_left + resting_w * 0.5);

        let mut running_extra = 0.0;
        let mut hovered_center_x = 0.0;
        let mut hovered_top_y = 0.0;
        let base_bottom_y = (self.stage_h as f64) - (10.0 * self.dpi_scale) - (11.5 * self.dpi_scale);

        for (i, item) in self.items.iter_mut().enumerate() {
            let half_cur = extra_widths[i] * 0.5;
            item.target_offset_x =
                (running_extra + half_cur) - (total_extra * 0.5) + pill_center_bias;
            running_extra += extra_widths[i];

            if step_exponential(&mut item.render_scale, item.target_scale, 21.0, dt, 0.0015) {
                any_moving = true;
                self.needs_redraw = true;
            }
            if step_exponential(
                &mut item.render_offset_x,
                item.target_offset_x,
                21.0,
                dt,
                0.12,
            ) {
                any_moving = true;
                self.needs_redraw = true;
            }
            if step_exponential(&mut item.current_lift, item.target_lift, 21.0, dt, 0.12) {
                any_moving = true;
                self.needs_redraw = true;
            }

            if item.bounce_phase >= 0.0 {
                item.bounce_phase += dt / 0.56;
                if item.bounce_phase >= 1.0 {
                    item.bounce_phase = -1.0;
                } else {
                    any_moving = true;
                }
                self.needs_redraw = true;
            }

            if hovered_idx == Some(i) {
                hovered_center_x = item.slot_center_x + item.render_offset_x;
                let scaled_h = base_size * item.render_scale;
                hovered_top_y = base_bottom_y - scaled_h - item.current_lift;
            }
        }

        // Smoothly expand/contract glass pill width & left
        if !self.pill_initialized {
            self.current_pill_left = target_left;
            self.current_pill_top = target_top;
            self.current_pill_width = target_w;
            self.current_pill_height = target_h;
            self.pill_initialized = true;
            self.needs_redraw = true;
        } else {
            if step_exponential(&mut self.current_pill_left, target_left, 21.0, dt, 0.15) {
                any_moving = true;
                self.needs_redraw = true;
            }
            if step_exponential(&mut self.current_pill_width, target_w, 21.0, dt, 0.15) {
                any_moving = true;
                self.needs_redraw = true;
            }
            if (self.current_pill_top - target_top).abs() > 0.15
                || (self.current_pill_height - target_h).abs() > 0.15
            {
                self.current_pill_top = target_top;
                self.current_pill_height = target_h;
                self.needs_redraw = true;
            }
        }

        // Floating glass hover tooltip animation
        if let Some(idx) = hovered_idx {
            let title = self.items[idx].title.as_str();
            if !title.trim().is_empty() && !self.is_context_menu_open {
                if self.tooltip_text != title {
                    self.tooltip_text.clear();
                    self.tooltip_text.push_str(title);
                    self.needs_redraw = true;
                }
                let font_px = (12.5 * self.dpi_scale) as f32;
                let (tw, th) = fonts.measure_text(&self.tooltip_text, font_px, true);
                let tip_w = f64::from(tw) + 24.0 * self.dpi_scale;
                let tip_h = f64::from(th).max(16.0 * self.dpi_scale) + 12.0 * self.dpi_scale;
                let stage_wf = f64::from(self.stage_w);

                self.tooltip_target_x = (hovered_center_x - tip_w * 0.5)
                    .clamp(8.0 * self.dpi_scale, (stage_wf - tip_w - 8.0 * self.dpi_scale).max(8.0));
                self.tooltip_target_y = (hovered_top_y - tip_h - 12.0 * self.dpi_scale)
                    .max(4.0 * self.dpi_scale);
                self.tooltip_target_opacity = 1.0;

                if self.tooltip_opacity < 0.02 {
                    self.tooltip_x = self.tooltip_target_x;
                    self.tooltip_y = self.tooltip_target_y;
                }
            } else {
                self.tooltip_target_opacity = 0.0;
            }
        } else {
            self.tooltip_target_opacity = 0.0;
        }

        if step_exponential(&mut self.tooltip_x, self.tooltip_target_x, 26.0, dt, 0.2) {
            any_moving = true;
            self.needs_redraw = true;
        }
        if step_exponential(&mut self.tooltip_y, self.tooltip_target_y, 26.0, dt, 0.2) {
            any_moving = true;
            self.needs_redraw = true;
        }
        if step_exponential(
            &mut self.tooltip_opacity,
            self.tooltip_target_opacity,
            20.0,
            dt,
            0.01,
        ) {
            any_moving = true;
            self.needs_redraw = true;
        }

        // Render & present only when dirty
        if self.needs_redraw {
            self.render_and_present(settings, fonts, &metrics);
            self.needs_redraw = false;
        }

        self.animating = any_moving || self.is_pointer_inside;
        actions
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        if !self.input_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.input_ptr));
            }
            self.input_ptr = std::ptr::null_mut();
        }
        self.window_visible = false;
    }

    fn hide_window_cleanly(&mut self) {
        if self.window_visible && !self.hwnd.is_invalid() {
            self.canvas.clear();
            let _ = self.surface.present_to_layered_window(
                self.hwnd,
                self.stage_x,
                self.stage_y,
                &self.canvas.pixmap,
            );
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.window_visible = false;
        }
    }

    fn sync_window_visibility(&mut self, settings: &AppSettings) {
        let should_show = settings.dock_enabled && !self.is_fullscreen_hidden;
        if should_show {
            if !self.window_visible && !self.hwnd.is_invalid() {
                self.sync_stage_bounds(settings);
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        self.stage_x,
                        self.stage_y,
                        self.stage_w,
                        self.stage_h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                self.window_visible = true;
                self.presented_fully_hidden = false;
                self.needs_redraw = true;
            }
        } else {
            self.hide_window_cleanly();
        }
    }

    fn sync_stage_bounds(&mut self, settings: &AppSettings) {
        let new_dpi = win32_apps::get_dpi_scale().clamp(1.0, 3.0);
        let (sx, sy, sw, sh) = compute_stage_bounds(settings, new_dpi);
        if sx != self.stage_x
            || sy != self.stage_y
            || sw != self.stage_w
            || sh != self.stage_h
            || (new_dpi - self.dpi_scale).abs() > 0.01
        {
            self.dpi_scale = new_dpi;
            self.stage_x = sx;
            self.stage_y = sy;
            self.stage_w = sw;
            self.stage_h = sh;
            self.canvas.resize_if_needed(sw as u32, sh as u32);
            self.pill_initialized = false;
            self.needs_redraw = true;
            if !self.hwnd.is_invalid() && self.window_visible {
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        sx,
                        sy,
                        sw,
                        sh,
                        SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    fn rebuild_pinned_items(&mut self, settings: &AppSettings) {
        let mut existing_by_id: HashMap<String, DockItem> = HashMap::new();
        for item in self.items.drain(..) {
            if item.kind == DockItemKind::App && !item.id.is_empty() {
                existing_by_id.insert(item.id.clone(), item);
            }
        }

        let mut new_items = Vec::new();
        for pinned in &settings.pinned_apps {
            let id = normalize_app_id(&pinned.executable_path, &pinned.name);
            if let Some(mut existing) = existing_by_id.remove(&id) {
                existing.is_pinned = true;
                if !pinned.name.trim().is_empty() {
                    existing.title = pinned.name.clone();
                }
                existing.executable_path = pinned.executable_path.clone();
                existing.arguments = pinned.arguments.clone();
                existing.working_directory = pinned.working_directory.clone();
                existing.icon_path = pinned.icon_path.clone();
                if existing.icon.is_none() {
                    existing.icon =
                        resolve_icon(&pinned.icon_path, &pinned.executable_path, &self.fallback_icon);
                }
                new_items.push(existing);
            } else {
                let title = if pinned.name.trim().is_empty() {
                    friendly_app_name(&pinned.executable_path, "App")
                } else {
                    pinned.name.clone()
                };
                let mut item = DockItem::new(id, DockItemKind::App, title);
                item.executable_path = pinned.executable_path.clone();
                item.arguments = pinned.arguments.clone();
                item.working_directory = pinned.working_directory.clone();
                item.icon_path = pinned.icon_path.clone();
                item.icon =
                    resolve_icon(&pinned.icon_path, &pinned.executable_path, &self.fallback_icon);
                item.is_pinned = true;
                new_items.push(item);
            }
        }

        self.items = new_items;
        self.last_pinned_apps = settings.pinned_apps.clone();
        self.last_show_utility_shelf = settings.dock_show_utility_shelf;
        self.sync_utility_shelf(settings);
    }

    fn find_utility_shelf_start_index(&self) -> usize {
        self.items
            .iter()
            .position(|i| {
                matches!(i.kind, DockItemKind::Separator { is_utility: true }) || i.kind.is_utility()
            })
            .unwrap_or(self.items.len())
    }

    fn sync_utility_shelf(&mut self, settings: &AppSettings) -> bool {
        let mut changed = false;
        if !settings.dock_show_utility_shelf {
            let before = self.items.len();
            self.items.retain(|i| {
                !matches!(i.kind, DockItemKind::Separator { is_utility: true })
                    && !i.kind.is_utility()
            });
            return self.items.len() != before;
        }

        if !self
            .items
            .iter()
            .any(|i| matches!(i.kind, DockItemKind::Separator { is_utility: true }))
        {
            self.items.push(DockItem::new(
                "__utility_separator__".to_string(),
                DockItemKind::Separator { is_utility: true },
                String::new(),
            ));
            changed = true;
        }

        if !self
            .items
            .iter()
            .any(|i| i.kind == DockItemKind::DownloadsFolder)
        {
            let dl_path = win32_apps::get_downloads_folder();
            let mut item = DockItem::new(
                "__utility_downloads__".to_string(),
                DockItemKind::DownloadsFolder,
                "Downloads".to_string(),
            );
            item.executable_path = dl_path.clone();
            item.icon = win32_apps::extract_icon_for_file(&dl_path)
                .or_else(|| Some(Arc::clone(&self.fallback_icon)));
            self.items.push(item);
            changed = true;
        }

        if !self
            .items
            .iter()
            .any(|i| i.kind == DockItemKind::StudioShortcut)
        {
            let mut item = DockItem::new(
                "__utility_studio__".to_string(),
                DockItemKind::StudioShortcut,
                "GlassDock Studio".to_string(),
            );
            item.icon = win32_apps::extract_app_icon_from_exe()
                .or_else(|| Some(Arc::clone(&self.fallback_icon)));
            self.items.push(item);
            changed = true;
        }

        if !self.items.iter().any(|i| i.kind == DockItemKind::RecycleBin) {
            let count = win32_apps::get_recycle_bin_count();
            let is_full = count > 0;
            self.last_recycle_full = Some(is_full);
            self.last_recycle_count = count;
            self.last_recycle_check = Instant::now();

            let mut item = DockItem::new(
                "__utility_trash__".to_string(),
                DockItemKind::RecycleBin,
                recycle_bin_title(count),
            );
            item.icon = win32_apps::extract_stock_icon(if is_full {
                SIID_RECYCLERFULL
            } else {
                SIID_RECYCLER
            })
            .or_else(|| Some(Arc::clone(&self.fallback_icon)));
            self.items.push(item);
            changed = true;
        }

        changed
    }

    fn refresh_recycle_bin_if_due(&mut self, settings: &AppSettings, force: bool) -> bool {
        if !settings.dock_show_utility_shelf {
            return false;
        }
        if !force && self.last_recycle_check.elapsed() < Duration::from_millis(2500) {
            return false;
        }
        self.last_recycle_check = Instant::now();

        let count = win32_apps::get_recycle_bin_count();
        let is_full = count > 0;
        let state_changed =
            force || self.last_recycle_full != Some(is_full) || self.last_recycle_count != count;
        if !state_changed {
            return false;
        }

        self.last_recycle_full = Some(is_full);
        self.last_recycle_count = count;

        if let Some(trash) = self
            .items
            .iter_mut()
            .find(|i| i.kind == DockItemKind::RecycleBin)
        {
            trash.title = recycle_bin_title(count);
            trash.icon = win32_apps::extract_stock_icon(if is_full {
                SIID_RECYCLERFULL
            } else {
                SIID_RECYCLER
            })
            .or_else(|| Some(Arc::clone(&self.fallback_icon)));
            return true;
        }

        false
    }

    fn compute_effective_metrics(&self, settings: &AppSettings) -> EffectiveMetrics {
        let dpi = self.dpi_scale;
        let base_icon = settings.dock_icon_size * dpi;
        let base_spacing = settings.dock_icon_spacing * dpi;
        let base_sep_w = 18.0 * dpi;
        let end_pad = 16.0 * dpi;

        let mut natural_slots_w = 0.0;
        for item in &self.items {
            natural_slots_w += if item.kind.is_separator() {
                base_sep_w
            } else {
                base_icon + base_spacing
            };
        }

        // Prevent overflow on narrow screens if many apps are open
        let max_avail = (f64::from(self.stage_w) - 44.0 * dpi - end_pad * 2.0).max(160.0);
        let shrink = if natural_slots_w > max_avail && natural_slots_w > 1.0 {
            (max_avail / natural_slots_w).clamp(0.45, 1.0)
        } else {
            1.0
        };

        EffectiveMetrics {
            icon_size_px: base_icon * shrink,
            spacing_px: base_spacing * shrink,
            sep_width_px: base_sep_w * shrink,
            end_pad_px: end_pad,
            resting_content_w: natural_slots_w * shrink + end_pad * 2.0,
        }
    }

    fn compute_target_pill_bounds(
        &self,
        settings: &AppSettings,
        metrics: &EffectiveMetrics,
        total_extra: f64,
    ) -> (f64, f64, f64, f64) {
        let dpi = self.dpi_scale;
        let stage_w = f64::from(self.stage_w);
        let stage_h = f64::from(self.stage_h);
        let bottom_margin = 10.0 * dpi;
        let pill_h = metrics.icon_size_px + 22.0 * dpi;
        let pill_top = stage_h - bottom_margin - pill_h;

        let natural_w = metrics.resting_content_w + total_extra;
        let min_pct_w = if settings.dock_min_width_percent > 1.0 {
            (stage_w * (settings.dock_min_width_percent / 100.0)).min(stage_w - 36.0 * dpi)
        } else {
            0.0
        };

        let target_w = natural_w
            .max(min_pct_w + total_extra * 0.45)
            .min((stage_w - 24.0 * dpi).max(120.0 * dpi));

        let margin = 14.0 * dpi;
        let target_left = match settings.dock_position.as_str() {
            "BottomLeft" => margin,
            "BottomRight" => (stage_w - target_w - margin).max(margin),
            _ => (stage_w - target_w) * 0.5,
        };
        let clamped_left = target_left.clamp(
            12.0 * dpi,
            (stage_w - target_w - 12.0 * dpi).max(12.0 * dpi),
        );

        (clamped_left, pill_top, target_w, pill_h)
    }

    fn sync_resting_layout(&mut self, settings: &AppSettings, immediate: bool) {
        let metrics = self.compute_effective_metrics(settings);
        let (pill_left, pill_top, pill_w, pill_h) =
            self.compute_target_pill_bounds(settings, &metrics, 0.0);

        // Center items cleanly inside the resting pill
        let slots_w = metrics.resting_content_w - metrics.end_pad_px * 2.0;
        let start_x = pill_left + (pill_w - slots_w) * 0.5;
        let mut cursor_x = start_x;
        for item in &mut self.items {
            let slot_w = if item.kind.is_separator() {
                metrics.sep_width_px
            } else {
                metrics.icon_size_px + metrics.spacing_px
            };
            item.slot_center_x = cursor_x + slot_w * 0.5;
            cursor_x += slot_w;
        }

        if immediate || !self.pill_initialized {
            self.current_pill_left = pill_left;
            self.current_pill_top = pill_top;
            self.current_pill_width = pill_w;
            self.current_pill_height = pill_h;
            self.pill_initialized = true;
            self.needs_redraw = true;
        }
    }

    fn hidden_y_offset(&self, settings: &AppSettings) -> f64 {
        (settings.dock_icon_size + 96.0) * self.dpi_scale
    }

    fn set_auto_hidden(&mut self, hidden: bool, settings: &AppSettings) {
        if self.is_auto_hidden == hidden {
            return;
        }
        self.is_auto_hidden = hidden;
        self.auto_hide_spring.target = if hidden {
            self.hidden_y_offset(settings)
        } else {
            0.0
        };
        if !hidden {
            self.presented_fully_hidden = false;
        }
        self.needs_redraw = true;
    }

    fn current_pill_screen_rect(&self) -> (i32, i32, i32, i32) {
        let l = self.stage_x + self.current_pill_left.round() as i32;
        let t = self.stage_y + self.current_pill_top.round() as i32;
        let r = l + self.current_pill_width.round() as i32;
        let b = t + self.current_pill_height.round() as i32;
        (l, t, r, b)
    }

    fn update_pointer_and_auto_hide(&mut self, now: Instant, settings: &AppSettings) {
        let dpi = self.dpi_scale;
        let y_shift = self.auto_hide_spring.value;
        let bottom_anchor = self.stage_y + self.stage_h;

        let cursor_opt = win32_apps::get_cursor_pos();
        let mut inside_interactive = false;
        let mut at_bottom_edge = false;

        if let Some((gx, gy)) = cursor_opt {
            let lx = f64::from(gx - self.stage_x);
            let ly = f64::from(gy - self.stage_y);

            let reveal_left =
                (f64::from(self.stage_x) + self.current_pill_left - 80.0 * dpi)
                    .max(f64::from(self.stage_x));
            let reveal_right =
                (f64::from(self.stage_x) + self.current_pill_left + self.current_pill_width
                    + 80.0 * dpi)
                    .min(f64::from(self.stage_x + self.stage_w));
            at_bottom_edge = gy >= bottom_anchor - 4
                && f64::from(gx) >= reveal_left
                && f64::from(gx) <= reveal_right;

            if !self.is_auto_hidden && self.current_pill_width > 8.0 {
                let headroom = if self.is_pointer_inside {
                    (settings.dock_icon_size * (settings.dock_magnification_scale - 1.0).max(0.0)
                        + settings.dock_icon_size * 0.28)
                        * dpi
                } else {
                    10.0 * dpi
                };
                let box_top = (self.current_pill_top + y_shift - headroom).max(0.0);
                let box_bottom = self.current_pill_top + self.current_pill_height + y_shift + 14.0 * dpi;
                let box_left = self.current_pill_left - 8.0 * dpi;
                let box_right = self.current_pill_left + self.current_pill_width + 8.0 * dpi;

                if lx >= box_left && lx <= box_right && ly >= box_top && ly <= box_bottom {
                    inside_interactive = true;
                    if (self.cursor_local_x - lx).abs() > 0.25
                        || (self.cursor_local_y - ly).abs() > 0.25
                    {
                        self.cursor_local_x = lx;
                        self.cursor_local_y = ly;
                        self.needs_redraw = true;
                    }
                }
            }
        }

        if inside_interactive != self.is_pointer_inside {
            self.is_pointer_inside = inside_interactive;
            self.needs_redraw = true;
        }

        if !settings.dock_auto_hide {
            self.auto_hide_trigger_at = None;
            if self.is_auto_hidden {
                self.set_auto_hidden(false, settings);
            }
            return;
        }

        if self.is_pointer_inside || self.is_context_menu_open {
            self.auto_hide_trigger_at = None;
            if self.is_auto_hidden {
                self.set_auto_hidden(false, settings);
            }
            return;
        }

        if at_bottom_edge {
            self.auto_hide_trigger_at = None;
            if self.is_auto_hidden {
                self.reveal_grace_until = Some(now + Duration::from_millis(750));
                self.set_auto_hidden(false, settings);
            }
            return;
        }

        if !self.is_auto_hidden && self.reveal_grace_until.is_some_and(|grace| now < grace) {
            self.auto_hide_trigger_at = None;
            return;
        }

        let should_hide = if settings.dock_always_auto_hide {
            true
        } else {
            if self.last_smart_dodge_check.elapsed() >= Duration::from_millis(100) {
                self.last_smart_dodge_check = now;
                self.cached_smart_dodge_hit =
                    win32_apps::is_foreground_maximized_or_overlapping(self.current_pill_screen_rect());
            }
            self.cached_smart_dodge_hit
        };

        if should_hide {
            let started = *self.auto_hide_trigger_at.get_or_insert(now);
            let delay = Duration::from_millis(settings.dock_auto_hide_delay_ms.max(50) as u64);
            if now.duration_since(started) >= delay {
                self.set_auto_hidden(true, settings);
            }
        } else {
            self.auto_hide_trigger_at = None;
            if self.is_auto_hidden {
                self.set_auto_hidden(false, settings);
            }
        }
    }

    fn hit_test_item(&self, local_x: i32, local_y: i32) -> Option<usize> {
        let fx = local_x as f32;
        let fy = local_y as f32;
        let pad = (4.0 * self.dpi_scale) as f32;

        // First try exact visual icon rect (including lifted & magnified bounds)
        for (i, item) in self.items.iter().enumerate() {
            if item.kind.is_separator() {
                continue;
            }
            let (rx, ry, rw, rh) = item.visual_rect;
            if rw > 1.0
                && rh > 1.0
                && fx >= rx - pad
                && fx <= rx + rw + pad
                && fy >= ry - pad
                && fy <= ry + rh + (16.0 * self.dpi_scale) as f32
            {
                return Some(i);
            }
        }

        None
    }

    fn item_screen_rect(&self, idx: usize) -> (i32, i32, i32, i32) {
        if let Some(item) = self.items.get(idx) {
            let (rx, ry, rw, rh) = item.visual_rect;
            if rw > 4.0 && rh > 4.0 {
                let l = self.stage_x + rx.round() as i32;
                let t = self.stage_y + ry.round() as i32;
                let r = l + rw.round() as i32;
                let b = t + rh.round() as i32;
                return (l, t, r, b);
            }
        }
        self.dock_center_screen_rect()
    }

    fn handle_left_click(
        &mut self,
        local_x: i32,
        local_y: i32,
        settings: &AppSettings,
        actions: &mut Vec<DockAction>,
    ) {
        let Some(idx) = self.hit_test_item(local_x, local_y) else {
            return;
        };

        self.tooltip_target_opacity = 0.0;
        let icon_rect = self.item_screen_rect(idx);
        let kind = self.items[idx].kind;

        match kind {
            DockItemKind::Separator { .. } => {}
            DockItemKind::DownloadsFolder => {
                self.items[idx].bounce_phase = 0.0;
                self.needs_redraw = true;
                let target = self.items[idx].executable_path.clone();
                let _ = win32_apps::open_shell_target(&target);
            }
            DockItemKind::StudioShortcut => {
                self.items[idx].bounce_phase = 0.0;
                self.needs_redraw = true;
                actions.push(DockAction::OpenStudio);
            }
            DockItemKind::RecycleBin => {
                self.items[idx].bounce_phase = 0.0;
                self.needs_redraw = true;
                let _ = win32_apps::open_shell_target("shell:RecycleBinFolder");
            }
            DockItemKind::App => {
                let is_running = self.items[idx].is_running;
                if !is_running || self.items[idx].window_handles.is_empty() {
                    self.items[idx].bounce_phase = 0.0;
                    self.needs_redraw = true;
                    let exe = self.items[idx].executable_path.clone();
                    let args = self.items[idx].arguments.clone();
                    let dir = self.items[idx].working_directory.clone();
                    let _ = win32_apps::launch_app(&exe, &args, &dir);
                    return;
                }

                let current_fg = unsafe { GetForegroundWindow().0 as isize };
                let target_hwnd = self.items[idx]
                    .window_handles
                    .iter()
                    .copied()
                    .find(|&h| h == current_fg || h == self.last_external_fg_hwnd)
                    .unwrap_or(self.items[idx].window_handles[0]);

                let hwnd_obj = HWND(target_hwnd as *mut c_void);
                if hwnd_obj.is_invalid() || unsafe { !IsWindow(hwnd_obj).as_bool() } {
                    self.refresh_windows(settings);
                    return;
                }

                let is_min = unsafe { IsIconic(hwnd_obj).as_bool() };
                let is_fg = target_hwnd == current_fg;

                if is_min {
                    if settings.magic_lamp_enabled {
                        actions.push(DockAction::RestoreWithMagicLamp {
                            hwnd: target_hwnd,
                            icon_rect,
                            title: self.items[idx].title.clone(),
                            icon: self.items[idx].icon.clone(),
                        });
                    } else {
                        win32_apps::activate_window(target_hwnd);
                    }
                    self.last_external_fg_hwnd = target_hwnd;
                } else if is_fg {
                    if settings.magic_lamp_enabled {
                        actions.push(DockAction::MinimizeWithMagicLamp {
                            hwnd: target_hwnd,
                            icon_rect,
                        });
                    } else {
                        win32_apps::minimize_window_immediate(target_hwnd);
                    }
                    if self.last_external_fg_hwnd == target_hwnd {
                        self.last_external_fg_hwnd = 0;
                    }
                } else {
                    win32_apps::activate_window(target_hwnd);
                    self.last_external_fg_hwnd = target_hwnd;
                }
            }
        }
    }

    fn handle_right_click(
        &mut self,
        local_x: i32,
        local_y: i32,
        settings: &AppSettings,
        fonts: &mut FontCache,
        actions: &mut Vec<DockAction>,
    ) {
        let screen_x = self.stage_x + local_x;
        let screen_y = self.stage_y + local_y;

        // Clear hover tooltip before displaying the native Win32 popup menu
        self.tooltip_opacity = 0.0;
        self.tooltip_target_opacity = 0.0;
        let metrics = self.compute_effective_metrics(settings);
        self.render_and_present(settings, fonts, &metrics);

        if let Some(idx) = self.hit_test_item(local_x, local_y) {
            self.show_item_context_menu(idx, screen_x, screen_y, settings, actions);
        } else {
            self.show_pill_context_menu(screen_x, screen_y, settings, actions);
        }

        self.needs_redraw = true;
    }

    fn show_item_context_menu(
        &mut self,
        idx: usize,
        screen_x: i32,
        screen_y: i32,
        settings: &AppSettings,
        actions: &mut Vec<DockAction>,
    ) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        let kind = item.kind;
        let icon_rect = self.item_screen_rect(idx);

        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };

        let mut window_cmd_map: Vec<(usize, isize)> = Vec::new();

        unsafe {
            match kind {
                DockItemKind::RecycleBin => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_RECYCLE_BIN,
                        w!("Open Recycle Bin"),
                    );
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_EMPTY_RECYCLE_BIN,
                        w!("Empty Recycle Bin"),
                    );
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_STUDIO,
                        w!("Open GlassDock Studio..."),
                    );
                }
                DockItemKind::DownloadsFolder => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_DOWNLOADS,
                        w!("Open Downloads Folder"),
                    );
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_STUDIO,
                        w!("Open GlassDock Studio..."),
                    );
                }
                DockItemKind::StudioShortcut => {
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_STUDIO,
                        w!("Open GlassDock Studio"),
                    );
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                    let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, w!("Exit GlassDock"));
                }
                DockItemKind::App => {
                    if item.window_titles.len() > 1 {
                        for (offset, (hwnd_raw, title)) in item.window_titles.iter().enumerate() {
                            let cmd_id = CMD_WINDOW_BASE + offset;
                            let trimmed = truncate_chars(title, 42);
                            let label_w = to_wide(&format!("•  {trimmed}"));
                            let _ = AppendMenuW(
                                hmenu,
                                MF_STRING,
                                cmd_id,
                                PCWSTR(label_w.as_ptr()),
                            );
                            window_cmd_map.push((cmd_id, *hwnd_raw));
                        }
                        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                    }

                    let open_label = if item.is_running {
                        if item.is_minimized {
                            w!("Restore Window")
                        } else {
                            w!("Bring to Front")
                        }
                    } else {
                        w!("Open")
                    };
                    let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_OR_ACTIVATE, open_label);

                    let new_inst_flags = if item.executable_path.trim().is_empty() {
                        MF_STRING | MF_GRAYED
                    } else {
                        MF_STRING
                    };
                    let _ = AppendMenuW(
                        hmenu,
                        new_inst_flags,
                        CMD_NEW_INSTANCE,
                        w!("Open New Instance"),
                    );

                    let pin_flags = if item.executable_path.trim().is_empty() {
                        MF_STRING | MF_GRAYED
                    } else {
                        MF_STRING
                    };
                    let pin_label = if item.is_pinned {
                        w!("Unpin from Dock")
                    } else {
                        w!("Pin to Dock")
                    };
                    let _ = AppendMenuW(hmenu, pin_flags, CMD_TOGGLE_PIN, pin_label);

                    let close_flags = if item.is_running {
                        MF_STRING
                    } else {
                        MF_STRING | MF_GRAYED
                    };
                    let close_text = if item.window_handles.len() > 1 {
                        format!("Close All Windows ({})", item.window_handles.len())
                    } else {
                        "Close Window".to_string()
                    };
                    let close_w = to_wide(&close_text);
                    let _ = AppendMenuW(hmenu, close_flags, CMD_CLOSE_ALL, PCWSTR(close_w.as_ptr()));

                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        CMD_OPEN_STUDIO,
                        w!("Open GlassDock Studio..."),
                    );
                }
                DockItemKind::Separator { .. } => {
                    let _ = DestroyMenu(hmenu);
                    return;
                }
            }
        }

        self.is_context_menu_open = true;
        let selected = unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON)
                    .0,
                screen_x,
                screen_y,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            cmd.0 as usize
        };
        self.is_context_menu_open = false;

        if selected == 0 {
            return;
        }

        if let Some((_, target_hwnd)) = window_cmd_map.into_iter().find(|(c, _)| *c == selected) {
            let h = HWND(target_hwnd as *mut c_void);
            if !h.is_invalid() && unsafe { IsWindow(h).as_bool() } {
                if unsafe { IsIconic(h).as_bool() } && settings.magic_lamp_enabled {
                    if let Some(item) = self.items.get(idx) {
                        actions.push(DockAction::RestoreWithMagicLamp {
                            hwnd: target_hwnd,
                            icon_rect,
                            title: item.title.clone(),
                            icon: item.icon.clone(),
                        });
                    }
                } else {
                    win32_apps::activate_window(target_hwnd);
                }
                self.last_external_fg_hwnd = target_hwnd;
            }
            return;
        }

        match selected {
            CMD_OPEN_RECYCLE_BIN => {
                let _ = win32_apps::open_shell_target("shell:RecycleBinFolder");
            }
            CMD_EMPTY_RECYCLE_BIN => {
                win32_apps::empty_recycle_bin();
                self.refresh_recycle_bin_if_due(settings, true);
            }
            CMD_OPEN_DOWNLOADS => {
                if let Some(item) = self.items.get(idx) {
                    let _ = win32_apps::open_shell_target(&item.executable_path);
                }
            }
            CMD_OPEN_STUDIO => actions.push(DockAction::OpenStudio),
            CMD_EXIT => actions.push(DockAction::Exit),
            CMD_OPEN_OR_ACTIVATE => {
                if let Some(item) = self.items.get(idx) {
                    if !item.is_running || item.window_handles.is_empty() {
                        let exe = item.executable_path.clone();
                        let args = item.arguments.clone();
                        let dir = item.working_directory.clone();
                        self.items[idx].bounce_phase = 0.0;
                        let _ = win32_apps::launch_app(&exe, &args, &dir);
                    } else {
                        let target_hwnd = item.window_handles[0];
                        let h = HWND(target_hwnd as *mut c_void);
                        if !h.is_invalid() && unsafe { IsIconic(h).as_bool() } && settings.magic_lamp_enabled {
                            actions.push(DockAction::RestoreWithMagicLamp {
                                hwnd: target_hwnd,
                                icon_rect,
                                title: item.title.clone(),
                                icon: item.icon.clone(),
                            });
                        } else {
                            win32_apps::activate_window(target_hwnd);
                        }
                    }
                }
            }
            CMD_NEW_INSTANCE => {
                if let Some(item) = self.items.get_mut(idx) {
                    item.bounce_phase = 0.0;
                    let _ = win32_apps::launch_app(
                        &item.executable_path,
                        &item.arguments,
                        &item.working_directory,
                    );
                }
            }
            CMD_TOGGLE_PIN => {
                if let Some(item) = self.items.get(idx) {
                    actions.push(DockAction::TogglePin {
                        entry: PinnedAppEntry {
                            name: item.title.clone(),
                            executable_path: item.executable_path.clone(),
                            arguments: item.arguments.clone(),
                            working_directory: item.working_directory.clone(),
                            icon_path: item.icon_path.clone(),
                        },
                        pin: !item.is_pinned,
                    });
                }
            }
            CMD_CLOSE_ALL => {
                if let Some(item) = self.items.get(idx) {
                    for &hwnd_raw in &item.window_handles {
                        win32_apps::close_window(hwnd_raw);
                    }
                }
            }
            _ => {}
        }
    }

    fn show_pill_context_menu(
        &mut self,
        screen_x: i32,
        screen_y: i32,
        settings: &AppSettings,
        actions: &mut Vec<DockAction>,
    ) {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };

        unsafe {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_OPEN_STUDIO,
                w!("Open GlassDock Studio..."),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());

            let auto_hide_flag = if settings.dock_auto_hide {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | auto_hide_flag,
                CMD_TOGGLE_AUTO_HIDE,
                w!("Auto-Hide Dock"),
            );

            let taskbar_flag = if settings.hide_windows_taskbar {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | taskbar_flag,
                CMD_TOGGLE_HIDE_TASKBAR,
                w!("Hide Windows Taskbar"),
            );

            let island_flag = if settings.island_enabled {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                MF_STRING | island_flag,
                CMD_TOGGLE_ISLAND,
                w!("Dynamic Island"),
            );

            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_RELOAD_DOCK,
                w!("Reload Dock Icons"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, w!("Exit GlassDock"));
        }

        self.is_context_menu_open = true;
        let selected = unsafe {
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON)
                    .0,
                screen_x,
                screen_y,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            cmd.0 as usize
        };
        self.is_context_menu_open = false;

        match selected {
            CMD_OPEN_STUDIO => actions.push(DockAction::OpenStudio),
            CMD_TOGGLE_AUTO_HIDE => actions.push(DockAction::ToggleAutoHide),
            CMD_TOGGLE_HIDE_TASKBAR => actions.push(DockAction::ToggleHideTaskbar),
            CMD_TOGGLE_ISLAND => actions.push(DockAction::ToggleIsland),
            CMD_RELOAD_DOCK => actions.push(DockAction::ReloadDock),
            CMD_EXIT => actions.push(DockAction::Exit),
            _ => {}
        }
    }

    /// Renders the complete Liquid Glass v3.0 Floating Dock into `Canvas` (alpha=0 outside pill)
    /// and presents atomically via `UpdateLayeredWindow` (`ULW_ALPHA` + `AC_SRC_ALPHA`).
    fn render_and_present(
        &mut self,
        settings: &AppSettings,
        fonts: &mut FontCache,
        metrics: &EffectiveMetrics,
    ) {
        self.canvas.clear();

        let dpi = self.dpi_scale as f32;
        let y_shift = self.auto_hide_spring.value as f32;
        let px = self.current_pill_left as f32;
        let py = self.current_pill_top as f32 + y_shift;
        let pw = self.current_pill_width as f32;
        let ph = self.current_pill_height as f32;

        if pw > 8.0 && ph > 8.0 && py < (self.stage_h as f32) + 24.0 * dpi {
            let is_dark = settings.resolve_is_dark();
            let (ar, ag, ab) = settings.accent_rgb();
            let base_alpha = (settings.glass_opacity * 255.0).round().clamp(55.0, 248.0) as u8;
            let glow_alpha =
                (settings.border_glow_intensity * 145.0).round().clamp(0.0, 175.0) as u8;
            let radius = ((settings.dock_corner_radius as f32) * dpi).min(ph * 0.5).min(pw * 0.5);

            // 1. Soft multi-layer ambient drop shadow
            let shadow_rgb = if is_dark { (0, 0, 0) } else { (15, 23, 42) };
            self.canvas.fill_rounded_rect(
                px - 4.0 * dpi,
                py + 4.0 * dpi,
                pw + 8.0 * dpi,
                ph + 8.0 * dpi,
                radius + 4.0 * dpi,
                Color::rgba(shadow_rgb.0, shadow_rgb.1, shadow_rgb.2, 24),
            );
            self.canvas.fill_rounded_rect(
                px - 2.0 * dpi,
                py + 3.0 * dpi,
                pw + 4.0 * dpi,
                ph + 5.0 * dpi,
                radius + 2.0 * dpi,
                Color::rgba(shadow_rgb.0, shadow_rgb.1, shadow_rgb.2, 42),
            );
            self.canvas.fill_rounded_rect(
                px - 1.0 * dpi,
                py + 2.0 * dpi,
                pw + 2.0 * dpi,
                ph + 3.0 * dpi,
                radius + 1.0 * dpi,
                Color::rgba(shadow_rgb.0, shadow_rgb.1, shadow_rgb.2, 56),
            );

            // 2. Main Liquid Glass frosted vertical gradient (#1A243C -> #0B101D in Dark)
            let (surf_top, surf_bot, sheen_top, rim_outer, rim_top, sep_color) = if is_dark {
                let r1 = (22.0 + f64::from(ar) * 0.06).clamp(0.0, 255.0) as u8;
                let g1 = (30.0 + f64::from(ag) * 0.06).clamp(0.0, 255.0) as u8;
                let b1 = (48.0 + f64::from(ab) * 0.08).clamp(0.0, 255.0) as u8;
                (
                    Color::rgba(r1, g1, b1, base_alpha),
                    Color::rgba(11, 16, 29, base_alpha.saturating_add(20)),
                    Color::rgba(255, 255, 255, 44),
                    Color::rgba(255, 255, 255, 58),
                    Color::rgba(255, 255, 255, 148),
                    Color::rgba(255, 255, 255, 62),
                )
            } else {
                let r1 = (244.0 + f64::from(ar) * 0.03).clamp(0.0, 255.0) as u8;
                let g1 = (247.0 + f64::from(ag) * 0.03).clamp(0.0, 255.0) as u8;
                let b1 = (252.0 + f64::from(ab) * 0.03).clamp(0.0, 255.0) as u8;
                (
                    Color::rgba(r1, g1, b1, base_alpha),
                    Color::rgba(224, 231, 244, base_alpha.saturating_add(14)),
                    Color::rgba(255, 255, 255, 108),
                    Color::rgba(148, 163, 184, 108),
                    Color::rgba(255, 255, 255, 224),
                    Color::rgba(30, 41, 59, 72),
                )
            };

            self.canvas.fill_rounded_rect_gradient_v(
                px, py, pw, ph, radius, surf_top, surf_bot,
            );

            // 3. Subtle top specular glass sheen
            self.canvas.fill_rounded_rect_gradient_v(
                px + 1.0 * dpi,
                py + 1.0 * dpi,
                (pw - 2.0 * dpi).max(1.0),
                ph * 0.44,
                (radius - 1.0 * dpi).max(2.0),
                sheen_top,
                Color::TRANSPARENT,
            );

            // 4. Crisp 1px glass border + bright top specular highlight rim
            self.canvas.stroke_rounded_rect(
                px + 0.5 * dpi,
                py + 0.5 * dpi,
                (pw - 1.0 * dpi).max(1.0),
                (ph - 1.0 * dpi).max(1.0),
                radius,
                1.0 * dpi,
                rim_outer,
            );
            if pw > radius * 2.2 {
                self.canvas.draw_line(
                    px + radius,
                    py + 0.75 * dpi,
                    px + pw - radius,
                    py + 0.75 * dpi,
                    1.1 * dpi,
                    rim_top,
                );
            }

            // 5. Soft accent outer rim glow
            if glow_alpha > 2 {
                self.canvas.stroke_rounded_rect(
                    px - 0.5 * dpi,
                    py - 0.5 * dpi,
                    pw + 1.0 * dpi,
                    ph + 1.0 * dpi,
                    radius + 0.5 * dpi,
                    1.25 * dpi,
                    Color::rgba(ar, ag, ab, glow_alpha),
                );
            }

            // 6. Icons, frosted vertical dividers, and active/running indicators
            let base_size = metrics.icon_size_px as f32;
            let pill_bottom = py + ph;
            let icon_base_bottom = pill_bottom - 11.5 * dpi;
            let indicator_y = pill_bottom - 6.0 * dpi;

            for item in &mut self.items {
                let cx = (item.slot_center_x + item.render_offset_x) as f32;

                if item.kind.is_separator() {
                    let div_h = (base_size * 0.62).max(18.0 * dpi);
                    let div_w = (1.5 * dpi).max(1.0);
                    let div_y = py + (ph - div_h) * 0.5;
                    self.canvas.fill_rounded_rect(
                        cx - div_w * 0.5,
                        div_y,
                        div_w,
                        div_h,
                        div_w * 0.5,
                        sep_color,
                    );
                    item.visual_rect = (0.0, 0.0, 0.0, 0.0);
                    continue;
                }

                let scale = item.render_scale as f32;
                let lift = item.current_lift as f32;
                let bounce_y = if item.bounce_phase >= 0.0 {
                    let wave = (item.bounce_phase * PI * 2.0).sin().abs();
                    let decay = 1.0 - item.bounce_phase * 0.52;
                    (wave * decay * 20.0 * self.dpi_scale) as f32
                } else {
                    0.0
                };

                let draw_size = base_size * scale;
                let draw_x = cx - draw_size * 0.5;
                let draw_y = icon_base_bottom - draw_size - lift - bounce_y;
                item.visual_rect = (draw_x, draw_y, draw_size, draw_size);

                // Subtle soft shadow under lifted/magnified icons
                if lift > 0.5 || bounce_y > 0.5 {
                    let shadow_w = draw_size * 0.64;
                    let shadow_h = 4.5 * dpi;
                    self.canvas.fill_rounded_rect(
                        cx - shadow_w * 0.5,
                        icon_base_bottom - 2.0 * dpi,
                        shadow_w,
                        shadow_h,
                        shadow_h * 0.5,
                        Color::rgba(0, 0, 0, 52),
                    );
                }

                let icon_pm = item.icon.as_deref().unwrap_or(&self.fallback_icon);
                self.canvas
                    .draw_pixmap_scaled(icon_pm, draw_x, draw_y, draw_size, draw_size, 1.0);

                // Running / active indicator underneath icon
                if item.is_active {
                    let ind_w = 14.0 * dpi;
                    let ind_h = 4.0 * dpi;
                    // Soft glow halo
                    self.canvas.fill_rounded_rect(
                        cx - ind_w * 0.5 - 2.0 * dpi,
                        indicator_y - 1.0 * dpi,
                        ind_w + 4.0 * dpi,
                        ind_h + 2.0 * dpi,
                        (ind_h + 2.0 * dpi) * 0.5,
                        Color::rgba(ar, ag, ab, 78),
                    );
                    self.canvas.fill_rounded_rect(
                        cx - ind_w * 0.5,
                        indicator_y,
                        ind_w,
                        ind_h,
                        ind_h * 0.5,
                        Color::rgb(ar, ag, ab),
                    );
                } else if item.is_running {
                    let dot_w = 5.0 * dpi;
                    let dot_h = 4.0 * dpi;
                    let dot_color = if is_dark {
                        if item.is_minimized {
                            Color::rgba(255, 255, 255, 118)
                        } else {
                            Color::rgba(255, 255, 255, 185)
                        }
                    } else if item.is_minimized {
                        Color::rgba(30, 41, 59, 118)
                    } else {
                        Color::rgba(30, 41, 59, 185)
                    };
                    self.canvas.fill_rounded_rect(
                        cx - dot_w * 0.5,
                        indicator_y,
                        dot_w,
                        dot_h,
                        dot_h * 0.5,
                        dot_color,
                    );
                }
            }

            // 7. Floating glass hover tooltip pill above hovered icon
            if self.tooltip_opacity > 0.02 && !self.tooltip_text.is_empty() {
                let op = self.tooltip_opacity.clamp(0.0, 1.0) as f32;
                let font_px = 12.5 * dpi;
                let (tw, th) = self.canvas.measure_text(fonts, &self.tooltip_text, font_px, true);
                let pad_x = 12.0 * dpi;
                let pad_y = 6.0 * dpi;
                let tip_w = tw + pad_x * 2.0;
                let tip_h = th.max(15.0 * dpi) + pad_y * 2.0;
                let tip_x = self.tooltip_x as f32;
                let tip_y = self.tooltip_y as f32 + y_shift;
                let tip_r = 10.0 * dpi;

                let (tip_bg, tip_border, tip_fg) = if is_dark {
                    (
                        Color::rgba(15, 23, 42, (238.0 * op) as u8),
                        Color::rgba(255, 255, 255, (64.0 * op) as u8),
                        Color::rgba(248, 250, 252, (250.0 * op) as u8),
                    )
                } else {
                    (
                        Color::rgba(250, 252, 255, (242.0 * op) as u8),
                        Color::rgba(148, 163, 184, (118.0 * op) as u8),
                        Color::rgba(15, 23, 42, (245.0 * op) as u8),
                    )
                };

                self.canvas.fill_rounded_rect(
                    tip_x - 1.0 * dpi,
                    tip_y + 2.0 * dpi,
                    tip_w + 2.0 * dpi,
                    tip_h + 3.0 * dpi,
                    tip_r + 1.0 * dpi,
                    Color::rgba(0, 0, 0, (46.0 * op) as u8),
                );
                self.canvas
                    .fill_rounded_rect(tip_x, tip_y, tip_w, tip_h, tip_r, tip_bg);
                self.canvas.stroke_rounded_rect(
                    tip_x + 0.5 * dpi,
                    tip_y + 0.5 * dpi,
                    (tip_w - 1.0 * dpi).max(1.0),
                    (tip_h - 1.0 * dpi).max(1.0),
                    tip_r,
                    1.0 * dpi,
                    tip_border,
                );
                self.canvas.draw_text(
                    fonts,
                    &self.tooltip_text,
                    tip_x + pad_x,
                    tip_y + (tip_h - th) * 0.5,
                    font_px,
                    tip_fg,
                    true,
                );
            }
        }

        if !self.hwnd.is_invalid() {
            let _ = self.surface.present_to_layered_window(
                self.hwnd,
                self.stage_x,
                self.stage_y,
                &self.canvas.pixmap,
            );
        }
    }

    fn drain_input_queue(&self) -> DrainedInput {
        if self.input_ptr.is_null() {
            return (Vec::new(), Vec::new(), Vec::new());
        }
        unsafe {
            let st = &mut *self.input_ptr;
            (
                std::mem::take(&mut st.pending_left_clicks),
                std::mem::take(&mut st.pending_right_clicks),
                std::mem::take(&mut st.pending_dropped_files),
            )
        }
    }

    fn set_hover_cursor_flag(&self, over_item: bool) {
        if !self.input_ptr.is_null() {
            unsafe {
                (*self.input_ptr).hover_over_item = over_item;
            }
        }
    }
}

impl Drop for DockWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct EffectiveMetrics {
    icon_size_px: f64,
    spacing_px: f64,
    sep_width_px: f64,
    end_pad_px: f64,
    resting_content_w: f64,
}

fn compute_stage_bounds(settings: &AppSettings, dpi: f64) -> (i32, i32, i32, i32) {
    let mon = win32_apps::get_primary_monitor_rect();
    let work = win32_apps::get_primary_work_area();
    let bottom_anchor = if settings.hide_windows_taskbar {
        mon.3
    } else {
        work.3
    };
    let stage_w = (mon.2 - mon.0).max(320);
    let max_icon = settings.dock_icon_size * settings.dock_magnification_scale;
    let stage_h = ((max_icon + settings.dock_icon_size * 0.55 + 108.0) * dpi)
        .round()
        .clamp(200.0 * dpi, 420.0 * dpi) as i32;
    let stage_y = bottom_anchor - stage_h;
    (mon.0, stage_y, stage_w, stage_h)
}

unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DockInputState;

    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            if !state_ptr.is_null() {
                let x = i32::from((lparam.0 & 0xFFFF) as i16);
                let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as i16);
                (*state_ptr).pending_left_clicks.push((x, y));
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if !state_ptr.is_null() {
                let x = i32::from((lparam.0 & 0xFFFF) as i16);
                let y = i32::from(((lparam.0 >> 16) & 0xFFFF) as i16);
                (*state_ptr).pending_right_clicks.push((x, y));
            }
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let hit = (lparam.0 & 0xFFFF) as u32;
            if hit == HTCLIENT {
                let cursor_id = if !state_ptr.is_null() && (*state_ptr).hover_over_item {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                if let Ok(hcur) = LoadCursorW(HINSTANCE::default(), cursor_id) {
                    let _ = SetCursor(hcur);
                    return LRESULT(1);
                }
            }
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut c_void);
            if !state_ptr.is_null() {
                let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                for i in 0..count {
                    let len = DragQueryFileW(hdrop, i, None);
                    if len > 0 {
                        let mut buf = vec![0u16; (len as usize) + 1];
                        let copied = DragQueryFileW(hdrop, i, Some(&mut buf));
                        if copied > 0 {
                            let path = String::from_utf16_lossy(&buf[..copied as usize]);
                            (*state_ptr).pending_dropped_files.push(path);
                        }
                    }
                }
            }
            DragFinish(hdrop);
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn update_item_from_windows(
    item: &mut DockItem,
    wins: &[RunningWindow],
    fallback: &Arc<Pixmap>,
) -> bool {
    let old_running = item.is_running;
    let old_active = item.is_active;
    let old_min = item.is_minimized;

    item.window_handles.clear();
    item.window_titles.clear();
    for w in wins {
        item.window_handles.push(w.hwnd);
        if !w.title.trim().is_empty() {
            item.window_titles.push((w.hwnd, w.title.clone()));
        }
    }

    item.is_running = !wins.is_empty();
    item.is_active = wins.iter().any(|w| w.is_foreground);
    item.is_minimized = !wins.is_empty() && wins.iter().all(|w| w.is_minimized);

    if item.icon.is_none() && !wins.is_empty() {
        item.icon = resolve_icon(&item.icon_path, &item.executable_path, fallback);
    }

    old_running != item.is_running || old_active != item.is_active || old_min != item.is_minimized
}

fn resolve_icon(icon_path: &str, exe_path: &str, fallback: &Arc<Pixmap>) -> Option<Arc<Pixmap>> {
    if !icon_path.trim().is_empty() {
        if let Some(pm) = win32_apps::extract_icon_for_file(icon_path) {
            return Some(pm);
        }
    }
    if !exe_path.trim().is_empty() {
        if let Some(pm) = win32_apps::extract_icon_for_file(exe_path) {
            return Some(pm);
        }
    }
    Some(Arc::clone(fallback))
}

fn try_resolve_dropped_file(file_path: &str) -> Option<PinnedAppEntry> {
    let p = Path::new(file_path);
    if !p.is_file() {
        return None;
    }
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "lnk" => win32_apps::resolve_lnk(file_path),
        "exe" => {
            let name = friendly_app_name(
                file_path,
                p.file_stem().and_then(|s| s.to_str()).unwrap_or("App"),
            );
            let work_dir = p
                .parent()
                .and_then(|d| d.to_str())
                .unwrap_or_default()
                .to_string();
            Some(PinnedAppEntry {
                name,
                executable_path: file_path.to_string(),
                arguments: String::new(),
                working_directory: work_dir,
                icon_path: file_path.to_string(),
            })
        }
        _ => None,
    }
}

fn find_matching_group_key(
    pinned_norm: &str,
    grouped: &HashMap<String, Vec<RunningWindow>>,
    matched: &HashSet<String>,
) -> Option<String> {
    if pinned_norm.is_empty() {
        return None;
    }
    if !matched.contains(pinned_norm) && grouped.contains_key(pinned_norm) {
        return Some(pinned_norm.to_string());
    }

    let pinned_stem = Path::new(pinned_norm)
        .file_stem()
        .and_then(|s| s.to_str())?
        .to_ascii_lowercase();
    if pinned_stem.is_empty() {
        return None;
    }

    let alias: Option<&str> = match pinned_stem.as_str() {
        "wt" => Some("windowsterminal"),
        "windowsterminal" => Some("wt"),
        "calc" => Some("calculatorapp"),
        "calculatorapp" => Some("calc"),
        _ => None,
    };

    for gk in grouped.keys() {
        if matched.contains(gk) || gk.starts_with("hwnd:") {
            continue;
        }
        let running_stem = Path::new(gk)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if running_stem == pinned_stem || alias.is_some_and(|a| running_stem == a) {
            return Some(gk.clone());
        }
    }

    None
}

fn normalize_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

fn normalize_app_id(exe_path: &str, fallback_name: &str) -> String {
    let norm = normalize_path(exe_path);
    if norm.is_empty() {
        format!("pinned:{}", fallback_name.trim().to_ascii_lowercase())
    } else {
        norm
    }
}

fn friendly_app_name(exe_path: &str, fallback_title: &str) -> String {
    if let Some(stem) = Path::new(exe_path).file_stem().and_then(|s| s.to_str()) {
        let lower = stem.to_ascii_lowercase();
        let known = match lower.as_str() {
            "explorer" => Some("File Explorer"),
            "msedge" => Some("Microsoft Edge"),
            "chrome" => Some("Google Chrome"),
            "code" => Some("Visual Studio Code"),
            "wt" | "windowsterminal" => Some("Windows Terminal"),
            "calc" | "calculatorapp" => Some("Calculator"),
            "mspaint" => Some("Paint"),
            "notepad" => Some("Notepad"),
            "snippingtool" | "screenclippinghost" => Some("Snipping Tool"),
            "taskmgr" => Some("Task Manager"),
            "control" => Some("Control Panel"),
            "firefox" => Some("Firefox"),
            "discord" => Some("Discord"),
            "spotify" => Some("Spotify"),
            "slack" => Some("Slack"),
            "obs64" => Some("OBS Studio"),
            _ => None,
        };
        if let Some(k) = known {
            return k.to_string();
        }
        if !stem.trim().is_empty() {
            let mut chars = stem.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_uppercase(), chars.as_str());
            }
        }
    }

    if !fallback_title.trim().is_empty() {
        fallback_title.trim().to_string()
    } else {
        "App".to_string()
    }
}

fn recycle_bin_title(count: u64) -> String {
    if count == 0 {
        "Recycle Bin".to_string()
    } else if count == 1 {
        "Recycle Bin (1 item)".to_string()
    } else {
        format!("Recycle Bin ({count} items)")
    }
}

fn build_fallback_icon() -> Pixmap {
    let mut c = Canvas::new(64, 64);
    c.fill_rounded_rect_gradient_diag(
        4.0,
        4.0,
        56.0,
        56.0,
        14.0,
        Color::rgb(91, 140, 255),
        Color::rgb(139, 92, 246),
    );
    c.fill_circle(32.0, 32.0, 12.0, Color::rgba(255, 255, 255, 195));
    c.pixmap
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let kept: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{kept}...")
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_names_and_recycle_titles() {
        assert_eq!(
            friendly_app_name(r"C:\Windows\explorer.exe", "Explorer"),
            "File Explorer"
        );
        assert_eq!(
            friendly_app_name(r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\wt.exe", ""),
            "Windows Terminal"
        );
        assert_eq!(recycle_bin_title(0), "Recycle Bin");
        assert_eq!(recycle_bin_title(1), "Recycle Bin (1 item)");
        assert_eq!(recycle_bin_title(7), "Recycle Bin (7 items)");
    }

    #[test]
    fn alias_matching_handles_windows_terminal() {
        let mut grouped = HashMap::new();
        grouped.insert(
            r"c:\program files\windowsapps\windowsterminal.exe".to_string(),
            Vec::new(),
        );
        let matched = HashSet::new();
        let found = find_matching_group_key(
            r"c:\users\me\appdata\local\microsoft\windowsapps\wt.exe",
            &grouped,
            &matched,
        );
        assert_eq!(
            found.as_deref(),
            Some(r"c:\program files\windowsapps\windowsterminal.exe")
        );
    }

    #[test]
    fn truncate_chars_respects_unicode() {
        assert_eq!(truncate_chars("Hello", 10), "Hello");
        assert_eq!(truncate_chars("ABCDEFGHIJ", 7), "ABCD...");
    }
}
