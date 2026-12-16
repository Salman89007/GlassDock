use crate::canvas::{Canvas, Color, FontCache, LayeredSurface};
use crate::physics::{DampedSpring, step_exponential};
use crate::settings::AppSettings;
use crate::system_monitors::{AudioState, BatteryAlert, BatteryStatus, MediaInfo};
use crate::win32_apps::{get_cursor_pos, get_dpi_scale, get_primary_monitor_rect};
use std::cell::RefCell;
use std::sync::Once;
use tiny_skia::{FillRule, Paint, PathBuilder, Transform};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GWLP_USERDATA, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IDC_HAND, LoadCursorW,
    MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenuEx, WM_DPICHANGED,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NULL, WM_RBUTTONUP, WM_SETCURSOR,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const ISLAND_CLASS_NAME: PCWSTR = w!("GlassDock_IslandWindow_v3");
const WINDOW_W_DIP: f64 = 540.0;
const WINDOW_H_DIP: f64 = 230.0;
const PILL_TOP_MARGIN_DIP: f64 = 10.0;

const MENU_CMD_OPEN_STUDIO: usize = 1001;
const MENU_CMD_TOGGLE_EXPAND: usize = 1002;
const MENU_CMD_TOGGLE_SHOW_IDLE: usize = 1003;
const MENU_CMD_HIDE_ISLAND: usize = 1004;

static REGISTER_ISLAND_CLASS: Once = Once::new();

#[repr(C)]
#[derive(Default)]
struct LocalSystemTime {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(lp_system_time: *mut LocalSystemTime);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IslandAction {
    OpenStudio,
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    ToggleShowWhenIdle,
    HideIsland,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IslandMode {
    Idle,
    CompactMedia,
    ExpandedMedia,
    VolumeHud,
    BatteryAlert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IslandEvent {
    LeftClick(i32, i32),
    RightClick(i32, i32),
    DpiChanged,
}

#[derive(Debug, Clone, Copy, Default)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

struct IslandShared {
    events: RefCell<Vec<IslandEvent>>,
    cursor_phys: RefCell<Option<(i32, i32)>>,
    tracking_leave: RefCell<bool>,
    pointer_in_pill: RefCell<bool>,
    pill_bounds_phys: RefCell<RectF>,
}

impl IslandShared {
    fn new() -> Self {
        Self {
            events: RefCell::new(Vec::new()),
            cursor_phys: RefCell::new(None),
            tracking_leave: RefCell::new(false),
            pointer_in_pill: RefCell::new(false),
            pill_bounds_phys: RefCell::new(RectF::default()),
        }
    }
}

pub struct IslandWindow {
    hwnd: HWND,
    shared_ptr: *mut IslandShared,
    canvas: Canvas,
    surface: LayeredSurface,
    fonts: FontCache,

    dpi_scale: f64,
    screen_x: i32,
    screen_y: i32,
    phys_w: u32,
    phys_h: u32,

    mode: IslandMode,
    width_spring: DampedSpring,
    height_spring: DampedSpring,
    radius_spring: DampedSpring,
    tuck_y_spring: DampedSpring,

    pill_visibility: f64,
    pill_visibility_target: f64,
    content_opacity: f64,
    volume_bar_current: f64,
    volume_bar_target: f64,
    eq_phase: f64,

    media: MediaInfo,
    audio: AudioState,
    last_audio: AudioState,
    battery_status: BatteryStatus,
    battery_alert_title: String,
    battery_alert_subtitle: String,
    battery_alert_percent: i32,
    battery_alert_charging: bool,
    battery_alert_low: bool,

    is_pointer_inside: bool,
    is_pinned_expanded: bool,
    is_fullscreen_hidden: bool,
    is_window_shown: bool,
    is_context_menu_open: bool,

    hover_timer_secs: Option<f64>,
    transient_dismiss_secs: Option<f64>,
    top_edge_poll_accum: f64,
    clock_refresh_accum: f64,
    time_text: String,
    date_text: String,

    prev_btn_rect: RectF,
    play_btn_rect: RectF,
    next_btn_rect: RectF,
    hovered_btn: u8, // 0=none, 1=prev, 2=play, 3=next

    dirty: bool,
    presented_clear: bool,
    island_enabled: bool,
    show_when_idle: bool,
}

impl IslandWindow {
    pub fn new(
        settings: &AppSettings,
        audio: AudioState,
        battery: BatteryStatus,
    ) -> Result<Self, String> {
        let hmodule = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        };
        let hinstance = HINSTANCE(hmodule.0);

        REGISTER_ISLAND_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(island_wnd_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
                lpszClassName: ISLAND_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let dpi_scale = get_dpi_scale().clamp(1.0, 4.0);
        let phys_w = (WINDOW_W_DIP * dpi_scale).round().max(1.0) as u32;
        let phys_h = (WINDOW_H_DIP * dpi_scale).round().max(1.0) as u32;
        let (mon_l, mon_t, mon_r, _mon_b) = get_primary_monitor_rect();
        let screen_x = mon_l + ((mon_r - mon_l) - phys_w as i32) / 2;
        let screen_y = mon_t;

        let shared_ptr = Box::into_raw(Box::new(IslandShared::new()));

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                ISLAND_CLASS_NAME,
                w!("GlassDock Dynamic Island"),
                WS_POPUP,
                screen_x,
                screen_y,
                phys_w as i32,
                phys_h as i32,
                None,
                None,
                hinstance,
                None,
            )
            .map_err(|e| {
                drop(Box::from_raw(shared_ptr));
                format!("CreateWindowExW for IslandWindow failed: {e}")
            })?
        };

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared_ptr as isize);
        }

        let (time_text, date_text) = format_local_clock();
        let vol_frac = if audio.is_muted {
            0.0
        } else {
            (f64::from(audio.volume_percent) / 100.0).clamp(0.0, 1.0)
        };

        let mut island = Self {
            hwnd,
            shared_ptr,
            canvas: Canvas::new(phys_w, phys_h),
            surface: LayeredSurface::new(),
            fonts: FontCache::new(),

            dpi_scale,
            screen_x,
            screen_y,
            phys_w,
            phys_h,

            mode: IslandMode::Idle,
            width_spring: DampedSpring::new(136.0, 320.0, 27.2),
            height_spring: DampedSpring::new(34.0, 320.0, 27.9),
            radius_spring: DampedSpring::new(17.0, 340.0, 33.2),
            tuck_y_spring: DampedSpring::new(0.0, 300.0, 30.5),

            pill_visibility: 0.0,
            pill_visibility_target: 0.0,
            content_opacity: 1.0,
            volume_bar_current: vol_frac,
            volume_bar_target: vol_frac,
            eq_phase: 0.0,

            media: MediaInfo::default(),
            audio,
            last_audio: audio,
            battery_status: battery,
            battery_alert_title: String::new(),
            battery_alert_subtitle: String::new(),
            battery_alert_percent: battery.percent,
            battery_alert_charging: battery.is_charging,
            battery_alert_low: false,

            is_pointer_inside: false,
            is_pinned_expanded: false,
            is_fullscreen_hidden: false,
            is_window_shown: false,
            is_context_menu_open: false,

            hover_timer_secs: None,
            transient_dismiss_secs: None,
            top_edge_poll_accum: 0.0,
            clock_refresh_accum: 0.0,
            time_text,
            date_text,

            prev_btn_rect: RectF::default(),
            play_btn_rect: RectF::default(),
            next_btn_rect: RectF::default(),
            hovered_btn: 0,

            dirty: true,
            presented_clear: false,
            island_enabled: settings.island_enabled,
            show_when_idle: settings.island_show_when_idle,
        };

        let resting = island.resting_mode(settings);
        island.transition_to(resting, settings, false);
        island.update_window_visibility();
        island.render_and_present(settings);
        Ok(island)
    }

    #[allow(dead_code)]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn status_summary(&self) -> String {
        if !self.island_enabled {
            return "Disabled".to_string();
        }
        match self.mode {
            IslandMode::CompactMedia => format!("Playing · {}", self.track_title()),
            IslandMode::ExpandedMedia => {
                if self.media.has_media {
                    format!("Expanded · {}", self.track_title())
                } else {
                    "Expanded · Status".to_string()
                }
            }
            IslandMode::VolumeHud => format!("Volume · {}", self.volume_text()),
            IslandMode::BatteryAlert => self.battery_alert_title.clone(),
            IslandMode::Idle => {
                if self.show_when_idle {
                    "Idle · Visible".to_string()
                } else {
                    "Idle · Auto-Tucked".to_string()
                }
            }
        }
    }

    pub fn is_animating(&self) -> bool {
        if !self.is_window_shown {
            return false;
        }
        let springs_moving = !self.width_spring.is_settled(0.15, 0.6)
            || !self.height_spring.is_settled(0.15, 0.6)
            || !self.radius_spring.is_settled(0.1, 0.5)
            || !self.tuck_y_spring.is_settled(0.2, 0.6);
        let fades_moving = (self.pill_visibility - self.pill_visibility_target).abs() > 0.008
            || (1.0 - self.content_opacity).abs() > 0.008
            || (self.volume_bar_current - self.volume_bar_target).abs() > 0.002;
        let eq_active = self.needs_continuous_equalizer();
        springs_moving
            || fades_moving
            || eq_active
            || self.hover_timer_secs.is_some()
            || self.transient_dismiss_secs.is_some()
            || self.dirty
    }

    pub fn apply_settings(&mut self, settings: &AppSettings) {
        self.island_enabled = settings.island_enabled;
        self.show_when_idle = settings.island_show_when_idle;

        if !settings.island_enabled {
            self.is_pinned_expanded = false;
            self.hover_timer_secs = None;
            self.transient_dismiss_secs = None;
            let resting = self.resting_mode(settings);
            self.transition_to(resting, settings, false);
            self.update_window_visibility();
            self.dirty = true;
            return;
        }

        self.update_window_visibility();

        let showing_disabled_media = !settings.island_media_enabled
            && (self.mode == IslandMode::CompactMedia
                || (self.mode == IslandMode::ExpandedMedia && self.media.has_media));
        let showing_disabled_vol =
            !settings.island_volume_hud_enabled && self.mode == IslandMode::VolumeHud;
        let showing_disabled_bat =
            !settings.island_battery_alerts_enabled && self.mode == IslandMode::BatteryAlert;

        if showing_disabled_media || showing_disabled_vol || showing_disabled_bat {
            self.is_pinned_expanded = false;
            self.transient_dismiss_secs = None;
            let resting = self.resting_mode(settings);
            self.transition_to(resting, settings, true);
        } else if self.mode == IslandMode::Idle {
            self.sync_idle_tuck_target(settings, true);
        }

        self.dirty = true;
    }

    pub fn set_fullscreen_hidden(&mut self, hidden: bool) {
        if self.is_fullscreen_hidden == hidden {
            return;
        }
        self.is_fullscreen_hidden = hidden;
        self.update_window_visibility();
        if self.is_window_shown {
            self.dirty = true;
        }
    }

    pub fn preview_volume(&mut self, settings: &AppSettings) {
        let pct = if self.audio.volume_percent > 0 {
            self.audio.volume_percent
        } else {
            68
        };
        self.trigger_volume_hud(
            AudioState {
                volume_percent: pct,
                is_muted: false,
            },
            settings,
            true,
        );
    }

    pub fn preview_battery(&mut self, settings: &AppSettings) {
        let pct = if self.battery_status.has_battery {
            self.battery_status.percent
        } else {
            88
        };
        let alert = BatteryAlert {
            title: "Charging".to_string(),
            subtitle: format!("{pct}% · Power Connected"),
            percent: pct,
            is_charging: true,
            is_low: false,
        };
        self.trigger_battery_alert(alert, settings, true);
    }

    pub fn show_battery_alert(&mut self, alert: BatteryAlert, settings: &AppSettings) {
        self.trigger_battery_alert(alert, settings, false);
    }

    pub fn show_volume_hud(&mut self, state: AudioState, settings: &AppSettings) {
        self.trigger_volume_hud(state, settings, false);
    }

    pub fn tick(
        &mut self,
        dt: f64,
        settings: &AppSettings,
        media: &MediaInfo,
        audio: AudioState,
        battery: BatteryStatus,
    ) -> Vec<IslandAction> {
        let dt = dt.clamp(0.001, 0.05);
        self.island_enabled = settings.island_enabled;
        self.show_when_idle = settings.island_show_when_idle;
        self.battery_status = battery;

        // Detect live audio state change
        if audio != self.last_audio {
            self.last_audio = audio;
            self.trigger_volume_hud(audio, settings, false);
        }

        // Detect live media change
        if *media != self.media {
            self.media = media.clone();
            if settings.island_media_enabled
                && !matches!(
                    self.mode,
                    IslandMode::VolumeHud | IslandMode::BatteryAlert | IslandMode::ExpandedMedia
                )
            {
                let resting = self.resting_mode(settings);
                self.transition_to(resting, settings, true);
            }
            self.dirty = true;
        }

        // Refresh clock periodically when expanded in idle status
        self.clock_refresh_accum += dt;
        if self.clock_refresh_accum >= 1.0 {
            self.clock_refresh_accum = 0.0;
            let (new_t, new_d) = format_local_clock();
            if new_t != self.time_text || new_d != self.date_text {
                self.time_text = new_t;
                self.date_text = new_d;
                if self.mode == IslandMode::ExpandedMedia && !self.media.has_media {
                    self.dirty = true;
                }
            }
        }

        let mut actions = Vec::new();
        self.process_window_events(settings, &mut actions);

        // Top-center bezel hover peek when tucked idle
        if self.is_window_shown
            && settings.island_enabled
            && !self.is_fullscreen_hidden
            && !settings.island_show_when_idle
            && self.mode == IslandMode::Idle
            && !self.is_pointer_inside
            && !self.is_context_menu_open
        {
            self.top_edge_poll_accum += dt;
            if self.top_edge_poll_accum >= 0.14 {
                self.top_edge_poll_accum = 0.0;
                if let Some((cx, cy)) = get_cursor_pos() {
                    let (mon_l, mon_t, mon_r, _mon_b) = get_primary_monitor_rect();
                    let center_x = f64::from(mon_l + mon_r) * 0.5;
                    let top_band = f64::from(mon_t) + 5.0 * self.dpi_scale;
                    let half_zone = 110.0 * self.dpi_scale;
                    if f64::from(cy) <= top_band && (f64::from(cx) - center_x).abs() <= half_zone {
                        self.transition_to(IslandMode::ExpandedMedia, settings, true);
                        self.transient_dismiss_secs = Some(2.6);
                    }
                }
            }
        }

        // Hover-to-expand countdown
        if let Some(remaining) = self.hover_timer_secs {
            let next = remaining - dt;
            if next <= 0.0 {
                self.hover_timer_secs = None;
                if self.is_pointer_inside && self.mode != IslandMode::ExpandedMedia {
                    self.transition_to(IslandMode::ExpandedMedia, settings, true);
                }
            } else {
                self.hover_timer_secs = Some(next);
            }
        }

        // Transient HUD dismiss countdown
        if let Some(remaining) = self.transient_dismiss_secs {
            let next = remaining - dt;
            if next <= 0.0 {
                self.transient_dismiss_secs = None;
                self.return_to_resting_mode(settings);
            } else {
                self.transient_dismiss_secs = Some(next);
            }
        }

        if !self.is_window_shown {
            return actions;
        }

        // Advance springs & smooth fades
        let mut moved = false;
        if self.width_spring.step(dt, 0.15, 0.6) {
            moved = true;
        }
        if self.height_spring.step(dt, 0.15, 0.6) {
            moved = true;
        }
        if self.radius_spring.step(dt, 0.1, 0.5) {
            moved = true;
        }
        if self.tuck_y_spring.step(dt, 0.2, 0.6) {
            moved = true;
        }
        if step_exponential(
            &mut self.pill_visibility,
            self.pill_visibility_target,
            18.0,
            dt,
            0.008,
        ) {
            moved = true;
        }
        if step_exponential(&mut self.content_opacity, 1.0, 14.0, dt, 0.008) {
            moved = true;
        }
        if step_exponential(
            &mut self.volume_bar_current,
            self.volume_bar_target,
            20.0,
            dt,
            0.002,
        ) {
            moved = true;
        }

        if self.needs_continuous_equalizer() {
            self.eq_phase += dt * 7.2;
            moved = true;
        }

        if moved || self.dirty {
            self.render_and_present(settings);
            self.dirty = false;
        }

        actions
    }

    fn trigger_volume_hud(&mut self, state: AudioState, settings: &AppSettings, force_show: bool) {
        self.audio = state;
        self.volume_bar_target = if state.is_muted {
            0.0
        } else {
            (f64::from(state.volume_percent) / 100.0).clamp(0.0, 1.0)
        };

        if !force_show
            && (!settings.island_enabled
                || !settings.island_volume_hud_enabled
                || self.is_fullscreen_hidden)
        {
            self.dirty = true;
            return;
        }

        if force_show && !self.is_window_shown && !self.is_fullscreen_hidden {
            self.show_native_window();
        }

        self.transition_to(IslandMode::VolumeHud, settings, true);
        self.transient_dismiss_secs = Some(2.1);
        self.dirty = true;
    }

    fn trigger_battery_alert(
        &mut self,
        alert: BatteryAlert,
        settings: &AppSettings,
        force_show: bool,
    ) {
        self.battery_alert_title = alert.title;
        self.battery_alert_subtitle = alert.subtitle;
        self.battery_alert_percent = alert.percent;
        self.battery_alert_charging = alert.is_charging;
        self.battery_alert_low = alert.is_low;

        if !force_show
            && (!settings.island_enabled
                || !settings.island_battery_alerts_enabled
                || self.is_fullscreen_hidden)
        {
            return;
        }

        if force_show && !self.is_window_shown && !self.is_fullscreen_hidden {
            self.show_native_window();
        }

        self.transition_to(IslandMode::BatteryAlert, settings, true);
        self.transient_dismiss_secs = Some(3.2);
        self.dirty = true;
    }

    fn process_window_events(&mut self, settings: &AppSettings, actions: &mut Vec<IslandAction>) {
        // Check live hover state from cursor position
        let (cursor, pill_rect) = unsafe {
            let shared = &*self.shared_ptr;
            (*shared.cursor_phys.borrow(), *shared.pill_bounds_phys.borrow())
        };
        let in_pill = if self.pill_visibility > 0.05 {
            cursor
                .map(|(cx, cy)| pill_rect.contains(cx as f32, cy as f32))
                .unwrap_or(false)
        } else {
            false
        };
        unsafe {
            *(*self.shared_ptr).pointer_in_pill.borrow_mut() = in_pill;
        }

        if in_pill && !self.is_pointer_inside {
            self.is_pointer_inside = true;
            self.transient_dismiss_secs = None;
            let delay_s = f64::from(settings.island_hover_expand_delay_ms.max(0)) / 1000.0;
            if delay_s <= 0.001 {
                self.transition_to(IslandMode::ExpandedMedia, settings, true);
            } else {
                self.hover_timer_secs = Some(delay_s);
            }
            self.dirty = true;
        } else if !in_pill && self.is_pointer_inside {
            self.is_pointer_inside = false;
            self.hover_timer_secs = None;
            if !self.is_pinned_expanded && !self.is_context_menu_open {
                self.return_to_resting_mode(settings);
            }
            self.dirty = true;
        }

        // Update hovered media button in Expanded Media mode
        let new_hovered_btn = if self.mode == IslandMode::ExpandedMedia && self.media.has_media {
            if let Some((cx, cy)) = cursor {
                let fx = cx as f32;
                let fy = cy as f32;
                if self.prev_btn_rect.contains(fx, fy) {
                    1
                } else if self.play_btn_rect.contains(fx, fy) {
                    2
                } else if self.next_btn_rect.contains(fx, fy) {
                    3
                } else {
                    0
                }
            } else {
                0
            }
        } else {
            0
        };
        if new_hovered_btn != self.hovered_btn {
            self.hovered_btn = new_hovered_btn;
            self.dirty = true;
        }

        let queued: Vec<IslandEvent> = unsafe {
            (*self.shared_ptr).events.borrow_mut().drain(..).collect()
        };
        for ev in queued {
            match ev {
                IslandEvent::DpiChanged => {
                    self.update_dpi_and_position();
                    self.dirty = true;
                }
                IslandEvent::LeftClick(cx, cy) => {
                    if self.pill_visibility <= 0.05 {
                        continue;
                    }
                    let fx = cx as f32;
                    let fy = cy as f32;
                    if !pill_rect.contains(fx, fy) {
                        continue;
                    }

                    // Check media buttons first
                    if self.mode == IslandMode::ExpandedMedia && self.media.has_media {
                        if self.prev_btn_rect.contains(fx, fy) {
                            actions.push(IslandAction::PrevTrack);
                            continue;
                        }
                        if self.play_btn_rect.contains(fx, fy) {
                            actions.push(IslandAction::TogglePlayPause);
                            continue;
                        }
                        if self.next_btn_rect.contains(fx, fy) {
                            actions.push(IslandAction::NextTrack);
                            continue;
                        }
                    }

                    self.hover_timer_secs = None;
                    self.transient_dismiss_secs = None;
                    if self.mode == IslandMode::ExpandedMedia {
                        self.is_pinned_expanded = false;
                        let resting = self.resting_mode(settings);
                        self.transition_to(resting, settings, true);
                    } else {
                        self.is_pinned_expanded = true;
                        self.transition_to(IslandMode::ExpandedMedia, settings, true);
                    }
                }
                IslandEvent::RightClick(cx, cy) => {
                    if self.pill_visibility <= 0.05 || !pill_rect.contains(cx as f32, cy as f32) {
                        continue;
                    }
                    self.hover_timer_secs = None;
                    self.transient_dismiss_secs = None;
                    self.show_context_menu(settings, actions);
                }
            }
        }
    }

    fn show_context_menu(&mut self, settings: &AppSettings, actions: &mut Vec<IslandAction>) {
        self.is_context_menu_open = true;
        let cmd = unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                self.is_context_menu_open = false;
                return;
            };

            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_CMD_OPEN_STUDIO,
                w!("Open GlassDock Studio..."),
            );

            let expand_label = if self.mode == IslandMode::ExpandedMedia {
                w!("Collapse Dynamic Island")
            } else {
                w!("Expand Dynamic Island")
            };
            let _ = AppendMenuW(hmenu, MF_STRING, MENU_CMD_TOGGLE_EXPAND, expand_label);

            let idle_flags = MF_STRING
                | if settings.island_show_when_idle {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                };
            let _ = AppendMenuW(
                hmenu,
                idle_flags,
                MENU_CMD_TOGGLE_SHOW_IDLE,
                w!("Show Capsule When Idle"),
            );

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_CMD_HIDE_ISLAND,
                w!("Hide Dynamic Island"),
            );

            let mut pt = POINT::default();
            if let Some((x, y)) = get_cursor_pos() {
                pt.x = x;
                pt.y = y;
            }

            let _ = SetForegroundWindow(self.hwnd);
            let selected = TrackPopupMenuEx(
                hmenu,
                (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON).0,
                pt.x,
                pt.y,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            selected.0 as usize
        };
        self.is_context_menu_open = false;

        match cmd {
            MENU_CMD_OPEN_STUDIO => actions.push(IslandAction::OpenStudio),
            MENU_CMD_TOGGLE_EXPAND => {
                if self.mode == IslandMode::ExpandedMedia {
                    self.is_pinned_expanded = false;
                    let resting = self.resting_mode(settings);
                    self.transition_to(resting, settings, true);
                } else {
                    self.is_pinned_expanded = true;
                    self.transition_to(IslandMode::ExpandedMedia, settings, true);
                }
            }
            MENU_CMD_TOGGLE_SHOW_IDLE => actions.push(IslandAction::ToggleShowWhenIdle),
            MENU_CMD_HIDE_ISLAND => actions.push(IslandAction::HideIsland),
            _ => {}
        }

        if !self.is_pinned_expanded && !self.is_pointer_inside {
            self.return_to_resting_mode(settings);
        }
    }

    fn update_dpi_and_position(&mut self) {
        self.dpi_scale = get_dpi_scale().clamp(1.0, 4.0);
        self.phys_w = (WINDOW_W_DIP * self.dpi_scale).round().max(1.0) as u32;
        self.phys_h = (WINDOW_H_DIP * self.dpi_scale).round().max(1.0) as u32;
        let (mon_l, mon_t, mon_r, _mon_b) = get_primary_monitor_rect();
        self.screen_x = mon_l + ((mon_r - mon_l) - self.phys_w as i32) / 2;
        self.screen_y = mon_t;
        self.canvas.resize_if_needed(self.phys_w, self.phys_h);
    }

    fn show_native_window(&mut self) {
        self.update_dpi_and_position();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.is_window_shown = true;
        self.dirty = true;
    }

    fn hide_native_window(&mut self) {
        if self.is_window_shown {
            self.canvas.clear();
            self.surface.present_to_layered_window(
                self.hwnd,
                self.screen_x,
                self.screen_y,
                &self.canvas.pixmap,
            );
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.is_window_shown = false;
            self.presented_clear = true;
        }
    }

    fn update_window_visibility(&mut self) {
        let should_show = self.island_enabled && !self.is_fullscreen_hidden;
        if should_show {
            if !self.is_window_shown {
                self.show_native_window();
            }
        } else {
            self.hide_native_window();
        }
    }

    fn resting_mode(&self, settings: &AppSettings) -> IslandMode {
        if self.is_pinned_expanded {
            return IslandMode::ExpandedMedia;
        }
        if settings.island_media_enabled && self.media.has_media && self.media.is_playing {
            return IslandMode::CompactMedia;
        }
        IslandMode::Idle
    }

    fn return_to_resting_mode(&mut self, settings: &AppSettings) {
        if (self.is_pointer_inside || self.is_context_menu_open)
            && self.mode == IslandMode::ExpandedMedia
        {
            return;
        }
        let resting = self.resting_mode(settings);
        self.transition_to(resting, settings, true);
        if !settings.island_enabled {
            self.update_window_visibility();
        }
    }

    fn should_tuck_while_idle(&self, mode: IslandMode, settings: &AppSettings) -> bool {
        mode == IslandMode::Idle
            && !settings.island_show_when_idle
            && !self.is_pointer_inside
            && !self.is_context_menu_open
    }

    fn sync_idle_tuck_target(&mut self, settings: &AppSettings, animate: bool) {
        let tuck = self.should_tuck_while_idle(self.mode, settings);
        let target_y = if tuck { -54.0 } else { 0.0 };
        let target_vis = if tuck { 0.0 } else { 1.0 };

        if !animate || !self.is_window_shown {
            self.tuck_y_spring.snap(target_y);
            self.pill_visibility = target_vis;
            self.pill_visibility_target = target_vis;
        } else {
            self.tuck_y_spring.target = target_y;
            self.pill_visibility_target = target_vis;
        }
        self.dirty = true;
    }

    fn transition_to(&mut self, mode: IslandMode, settings: &AppSettings, animate: bool) {
        let mode_changed = self.mode != mode;
        self.mode = mode;

        if mode == IslandMode::ExpandedMedia {
            let (t, d) = format_local_clock();
            self.time_text = t;
            self.date_text = d;
            self.volume_bar_target = if self.audio.is_muted {
                0.0
            } else {
                (f64::from(self.audio.volume_percent) / 100.0).clamp(0.0, 1.0)
            };
        }

        let tuck = self.should_tuck_while_idle(mode, settings);
        let (target_w, target_h, target_r, is_expanding) = mode_target_dimensions(mode, tuck);

        let target_tuck_y = if tuck { -54.0 } else { 0.0 };
        let target_vis = if tuck { 0.0 } else { 1.0 };

        // Second-order spring damping c = 2 * zeta * sqrt(k)
        let (stiffness, damping) = if is_expanding {
            (320.0, 26.5) // zeta ~ 0.74 (subtle organic overshoot)
        } else {
            (360.0, 35.7) // zeta ~ 0.94 (crisp settle)
        };
        self.width_spring.configure(stiffness, damping);
        self.height_spring.configure(stiffness, damping);
        self.radius_spring.configure(340.0, 33.2);

        if !animate || !self.is_window_shown {
            self.width_spring.snap(target_w);
            self.height_spring.snap(target_h);
            self.radius_spring.snap(target_r);
            self.tuck_y_spring.snap(target_tuck_y);
            self.pill_visibility = target_vis;
            self.pill_visibility_target = target_vis;
            self.content_opacity = 1.0;
        } else {
            self.width_spring.target = target_w;
            self.height_spring.target = target_h;
            self.radius_spring.target = target_r;
            self.tuck_y_spring.target = target_tuck_y;
            self.pill_visibility_target = target_vis;
            if mode_changed && !tuck {
                self.content_opacity = 0.0;
            }
        }
        self.dirty = true;
    }

    fn needs_continuous_equalizer(&self) -> bool {
        self.is_window_shown
            && self.island_enabled
            && self.media.is_playing
            && matches!(self.mode, IslandMode::CompactMedia | IslandMode::ExpandedMedia)
    }

    fn track_title(&self) -> &str {
        if self.media.title.trim().is_empty() {
            "Nothing Playing"
        } else {
            self.media.title.trim()
        }
    }

    fn track_artist(&self) -> &str {
        if !self.media.artist.trim().is_empty() {
            self.media.artist.trim()
        } else if !self.media.source_app.trim().is_empty() {
            self.media.source_app.trim()
        } else {
            "Media"
        }
    }

    fn volume_text(&self) -> String {
        if self.audio.is_muted {
            "Muted".to_string()
        } else {
            format!("{}%", self.audio.volume_percent)
        }
    }

    fn battery_summary_text(&self) -> String {
        if !self.battery_status.has_battery {
            "AC Power".to_string()
        } else if self.battery_status.is_charging {
            format!("Charging · {}%", self.battery_status.percent)
        } else {
            format!("Battery · {}%", self.battery_status.percent)
        }
    }

    fn render_and_present(&mut self, settings: &AppSettings) {
        self.canvas.clear();

        let vis = self.pill_visibility.clamp(0.0, 1.0) as f32;
        if vis <= 0.01 {
            unsafe {
                *(*self.shared_ptr).pill_bounds_phys.borrow_mut() = RectF::default();
            }
            if !self.presented_clear {
                self.surface.present_to_layered_window(
                    self.hwnd,
                    self.screen_x,
                    self.screen_y,
                    &self.canvas.pixmap,
                );
                self.presented_clear = true;
            }
            return;
        }
        self.presented_clear = false;

        let s = (self.dpi_scale * settings.island_pill_scale.clamp(0.85, 1.25)) as f32;
        let dpi = self.dpi_scale as f32;
        let pill_w = (self.width_spring.value.max(60.0) as f32) * s;
        let pill_h = (self.height_spring.value.max(22.0) as f32) * s;
        let pill_r = (self.radius_spring.value as f32 * s)
            .clamp(11.0 * s, pill_w.min(pill_h) * 0.5);

        let canvas_w = self.canvas.width() as f32;
        let pill_x = (canvas_w - pill_w) * 0.5;
        let pill_y = ((PILL_TOP_MARGIN_DIP + self.tuck_y_spring.value) as f32) * dpi;

        unsafe {
            *(*self.shared_ptr).pill_bounds_phys.borrow_mut() = RectF {
                x: pill_x,
                y: pill_y,
                w: pill_w,
                h: pill_h,
            };
        }

        let (ar, ag, ab) = settings.accent_rgb();
        let accent = Color::rgb(ar, ag, ab);

        // 1. Soft multi-layer ambient drop shadow beneath the floating capsule
        for &(spread, y_off, alpha) in &[(10.0f32, 6.0f32, 22u8), (6.0, 4.0, 38), (3.0, 2.0, 56)] {
            let sp = spread * s;
            let yo = y_off * s;
            self.canvas.fill_rounded_rect(
                pill_x - sp,
                pill_y + yo - sp * 0.35,
                pill_w + sp * 2.0,
                pill_h + sp * 1.45,
                pill_r + sp * 0.65,
                Color::rgba(0, 0, 0, scale_alpha(alpha, vis)),
            );
        }

        // 2. Subtle outer accent halo when border_glow_intensity > 0
        let glow_strength = settings.border_glow_intensity.clamp(0.0, 1.0) as f32;
        if glow_strength > 0.01 {
            let halo_a = scale_alpha((glow_strength * 44.0) as u8, vis);
            self.canvas.stroke_rounded_rect(
                pill_x - 1.0 * s,
                pill_y - 1.0 * s,
                pill_w + 2.0 * s,
                pill_h + 2.0 * s,
                pill_r + 1.0 * s,
                2.5 * s,
                accent.with_alpha(halo_a),
            );
        }

        // 3. Pitch-black OLED hardware capsule (#04060A -> #080A0F)
        let body_a = scale_alpha(248, vis);
        self.canvas.fill_rounded_rect_gradient_v(
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_r,
            Color::rgba(4, 6, 10, body_a),
            Color::rgba(9, 12, 18, scale_alpha(252, vis)),
        );

        // 4. Delicate top-edge OLED specular sheen
        let sheen_h = (10.0 * s).min(pill_h * 0.4);
        self.canvas.fill_rounded_rect_gradient_v(
            pill_x + 1.5 * s,
            pill_y + 1.0 * s,
            (pill_w - 3.0 * s).max(1.0),
            sheen_h,
            (pill_r - 1.0 * s).max(2.0),
            Color::rgba(255, 255, 255, scale_alpha(18, vis)),
            Color::rgba(255, 255, 255, 0),
        );

        // 5. Crisp 1px specular border + inner accent rim
        self.canvas.stroke_rounded_rect(
            pill_x + 0.5 * s,
            pill_y + 0.5 * s,
            pill_w - 1.0 * s,
            pill_h - 1.0 * s,
            pill_r,
            1.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(64, vis)),
        );
        if glow_strength > 0.01 {
            let rim_a = scale_alpha((glow_strength * 110.0) as u8, vis);
            self.canvas.stroke_rounded_rect(
                pill_x + 1.2 * s,
                pill_y + 1.2 * s,
                (pill_w - 2.4 * s).max(1.0),
                (pill_h - 2.4 * s).max(1.0),
                (pill_r - 1.0 * s).max(2.0),
                1.0 * s,
                accent.with_alpha(rim_a),
            );
        }

        // 6. Mode-specific inner content
        let content_alpha = (vis * self.content_opacity.clamp(0.0, 1.0) as f32).clamp(0.0, 1.0);
        self.prev_btn_rect = RectF::default();
        self.play_btn_rect = RectF::default();
        self.next_btn_rect = RectF::default();

        if content_alpha > 0.02 {
            match self.mode {
                IslandMode::Idle => {
                    // Clean, quiet OLED notch with a tiny subtle camera/sensor lens glint
                    let lens_r = 3.2 * s;
                    let lens_x = pill_x + pill_w - 16.0 * s;
                    let lens_y = pill_y + pill_h * 0.5;
                    self.canvas.fill_circle(
                        lens_x,
                        lens_y,
                        lens_r,
                        Color::rgba(16, 24, 40, scale_alpha(200, content_alpha)),
                    );
                    self.canvas.fill_circle(
                        lens_x - 0.8 * s,
                        lens_y - 0.8 * s,
                        1.1 * s,
                        accent.with_alpha(scale_alpha(120, content_alpha)),
                    );
                }
                IslandMode::CompactMedia => {
                    self.draw_compact_media(pill_x, pill_y, pill_w, pill_h, s, content_alpha, accent);
                }
                IslandMode::ExpandedMedia => {
                    if self.media.has_media {
                        self.draw_expanded_media(
                            pill_x,
                            pill_y,
                            pill_w,
                            pill_h,
                            s,
                            content_alpha,
                            accent,
                        );
                    } else {
                        self.draw_expanded_idle(
                            pill_x,
                            pill_y,
                            pill_w,
                            pill_h,
                            s,
                            content_alpha,
                        );
                    }
                }
                IslandMode::VolumeHud => {
                    self.draw_volume_hud(pill_x, pill_y, pill_w, pill_h, s, content_alpha);
                }
                IslandMode::BatteryAlert => {
                    self.draw_battery_alert(pill_x, pill_y, pill_w, pill_h, s, content_alpha);
                }
            }
        }

        self.surface.present_to_layered_window(
            self.hwnd,
            self.screen_x,
            self.screen_y,
            &self.canvas.pixmap,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_compact_media(
        &mut self,
        px: f32,
        py: f32,
        pw: f32,
        ph: f32,
        s: f32,
        alpha: f32,
        accent: Color,
    ) {
        // Album art tile
        let art_sz = 24.0 * s;
        let art_x = px + 9.0 * s;
        let art_y = py + (ph - art_sz) * 0.5;
        self.canvas.fill_rounded_rect_gradient_diag(
            art_x,
            art_y,
            art_sz,
            art_sz,
            7.0 * s,
            Color::rgba(59, 130, 246, scale_alpha(210, alpha)),
            Color::rgba(139, 92, 246, scale_alpha(210, alpha)),
        );
        draw_music_note_glyph(
            &mut self.canvas,
            art_x + art_sz * 0.5,
            art_y + art_sz * 0.5,
            art_sz * 0.55,
            Color::rgba(255, 255, 255, scale_alpha(235, alpha)),
        );

        // 4-bar equalizer on right
        let eq_w = 18.0 * s;
        let eq_x = px + pw - 12.0 * s - eq_w;
        self.draw_equalizer(eq_x, py + ph * 0.5, 14.0 * s, 2.8 * s, 2.2 * s, alpha, accent);

        // Track title
        let text_x = art_x + art_sz + 9.0 * s;
        let max_text_w = (eq_x - text_x - 8.0 * s).max(12.0);
        let font_sz = 12.5 * s;
        let title = self.track_title().to_string();
        let (_, lh) = self.canvas.measure_text(&mut self.fonts, &title, font_sz, false);
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &title,
            text_x,
            py + (ph - lh) * 0.5,
            max_text_w,
            font_sz,
            Color::rgba(248, 250, 252, scale_alpha(250, alpha)),
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_expanded_media(
        &mut self,
        px: f32,
        py: f32,
        pw: f32,
        ph: f32,
        s: f32,
        alpha: f32,
        accent: Color,
    ) {
        let pad_x = 18.0 * s;
        let pad_y = 16.0 * s;

        // Large 60x60 album art tile
        let art_sz = 60.0 * s;
        let art_x = px + pad_x;
        let art_y = py + pad_y;
        self.canvas.fill_rounded_rect_gradient_diag(
            art_x,
            art_y,
            art_sz,
            art_sz,
            15.0 * s,
            Color::rgba(59, 130, 246, scale_alpha(240, alpha)),
            Color::rgba(139, 92, 246, scale_alpha(240, alpha)),
        );
        self.canvas.stroke_rounded_rect(
            art_x + 0.5 * s,
            art_y + 0.5 * s,
            art_sz - 1.0 * s,
            art_sz - 1.0 * s,
            15.0 * s,
            1.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(64, alpha)),
        );
        draw_music_note_glyph(
            &mut self.canvas,
            art_x + art_sz * 0.5,
            art_y + art_sz * 0.5,
            art_sz * 0.45,
            Color::rgba(255, 255, 255, scale_alpha(235, alpha)),
        );

        // Top-right equalizer
        let eq_w = 20.0 * s;
        let eq_x = px + pw - pad_x - eq_w;
        self.draw_equalizer(eq_x, art_y + 12.0 * s, 16.0 * s, 3.0 * s, 2.5 * s, alpha, accent);

        // Title, artist, source badge
        let tx = art_x + art_sz + 13.0 * s;
        let max_tw = (eq_x - tx - 10.0 * s).max(20.0);
        let title = self.track_title().to_string();
        let artist = self.track_artist().to_string();
        let source = if self.media.source_app.trim().is_empty() {
            "Media".to_string()
        } else {
            self.media.source_app.clone()
        };

        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &title,
            tx,
            art_y + 2.0 * s,
            max_tw,
            15.0 * s,
            Color::rgba(248, 250, 252, scale_alpha(255, alpha)),
            true,
        );
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &artist,
            tx,
            art_y + 23.0 * s,
            max_tw,
            12.0 * s,
            Color::rgba(203, 213, 225, scale_alpha(200, alpha)),
            false,
        );

        // Source app pill badge
        let badge_sz = 10.5 * s;
        let (bw, bh) = self.canvas.measure_text(&mut self.fonts, &source, badge_sz, false);
        let badge_w = (bw + 14.0 * s).min(max_tw);
        let badge_h = (bh + 4.0 * s).max(17.0 * s);
        let badge_y = art_y + 42.0 * s;
        self.canvas.fill_rounded_rect(
            tx,
            badge_y,
            badge_w,
            badge_h,
            6.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(28, alpha)),
        );
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &source,
            tx + 7.0 * s,
            badge_y + (badge_h - bh) * 0.5,
            (badge_w - 14.0 * s).max(8.0),
            badge_sz,
            Color::rgba(203, 213, 225, scale_alpha(215, alpha)),
            false,
        );

        // Media transport buttons centered along bottom row
        let center_x = px + pw * 0.5;
        let btn_cy = py + ph - 30.0 * s;
        let side_r = 17.0 * s;
        let play_r = 19.5 * s;
        let gap = 52.0 * s;

        let prev_cx = center_x - gap;
        let next_cx = center_x + gap;

        self.prev_btn_rect = RectF {
            x: prev_cx - side_r,
            y: btn_cy - side_r,
            w: side_r * 2.0,
            h: side_r * 2.0,
        };
        self.play_btn_rect = RectF {
            x: center_x - play_r,
            y: btn_cy - play_r,
            w: play_r * 2.0,
            h: play_r * 2.0,
        };
        self.next_btn_rect = RectF {
            x: next_cx - side_r,
            y: btn_cy - side_r,
            w: side_r * 2.0,
            h: side_r * 2.0,
        };

        let icon_col = Color::rgba(248, 250, 252, scale_alpha(250, alpha));

        // Prev button
        let prev_bg_a = if self.hovered_btn == 1 { 62 } else { 30 };
        self.canvas.fill_circle(
            prev_cx,
            btn_cy,
            side_r,
            Color::rgba(255, 255, 255, scale_alpha(prev_bg_a, alpha)),
        );
        draw_prev_glyph(&mut self.canvas, prev_cx, btn_cy, 12.0 * s, icon_col);

        // Play/Pause primary button
        let play_bg_a = if self.hovered_btn == 2 { 115 } else { 66 };
        self.canvas
            .fill_circle(center_x, btn_cy, play_r, accent.with_alpha(scale_alpha(play_bg_a, alpha)));
        self.canvas.stroke_circle(
            center_x,
            btn_cy,
            play_r - 0.5 * s,
            1.0 * s,
            accent.with_alpha(scale_alpha(190, alpha)),
        );
        if self.media.is_playing {
            draw_pause_glyph(&mut self.canvas, center_x, btn_cy, 13.0 * s, icon_col);
        } else {
            draw_play_glyph(&mut self.canvas, center_x + 1.0 * s, btn_cy, 13.0 * s, icon_col);
        }

        // Next button
        let next_bg_a = if self.hovered_btn == 3 { 62 } else { 30 };
        self.canvas.fill_circle(
            next_cx,
            btn_cy,
            side_r,
            Color::rgba(255, 255, 255, scale_alpha(next_bg_a, alpha)),
        );
        draw_next_glyph(&mut self.canvas, next_cx, btn_cy, 12.0 * s, icon_col);
    }

    fn draw_expanded_idle(
        &mut self,
        px: f32,
        py: f32,
        pw: f32,
        ph: f32,
        s: f32,
        alpha: f32,
    ) {
        let pad_x = 20.0 * s;
        let pad_y = 18.0 * s;

        // Live Clock + Date on top-left
        let time_s = self.time_text.clone();
        let date_s = self.date_text.clone();
        self.canvas.draw_text(
            &mut self.fonts,
            &time_s,
            px + pad_x,
            py + pad_y,
            24.0 * s,
            Color::rgba(248, 250, 252, scale_alpha(255, alpha)),
            true,
        );
        self.canvas.draw_text(
            &mut self.fonts,
            &date_s,
            px + pad_x,
            py + pad_y + 32.0 * s,
            12.5 * s,
            Color::rgba(203, 213, 225, scale_alpha(196, alpha)),
            false,
        );

        // Battery summary pill + "No active media" on top-right
        let bat_text = self.battery_summary_text();
        let bat_fs = 11.5 * s;
        let (bw, bh) = self.canvas.measure_text(&mut self.fonts, &bat_text, bat_fs, false);
        let pill_w = bw + 20.0 * s;
        let pill_h = (bh + 8.0 * s).max(24.0 * s);
        let pill_rx = px + pw - pad_x - pill_w;
        let pill_ry = py + pad_y + 4.0 * s;
        self.canvas.fill_rounded_rect(
            pill_rx,
            pill_ry,
            pill_w,
            pill_h,
            10.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(30, alpha)),
        );
        self.canvas.draw_text(
            &mut self.fonts,
            &bat_text,
            pill_rx + 10.0 * s,
            pill_ry + (pill_h - bh) * 0.5,
            bat_fs,
            Color::rgba(248, 250, 252, scale_alpha(245, alpha)),
            false,
        );

        let idle_note = "No active media";
        let (nw, _) = self.canvas.measure_text(&mut self.fonts, idle_note, 11.0 * s, false);
        self.canvas.draw_text(
            &mut self.fonts,
            idle_note,
            px + pw - pad_x - nw - 2.0 * s,
            pill_ry + pill_h + 7.0 * s,
            11.0 * s,
            Color::rgba(148, 163, 184, scale_alpha(195, alpha)),
            false,
        );

        // Bottom row: Volume label + gradient bar + percentage
        let row_y = py + ph - 32.0 * s;
        let lbl_fs = 11.5 * s;
        let (vol_lbl_w, lbl_h) = self.canvas.measure_text(&mut self.fonts, "Volume", lbl_fs, false);
        self.canvas.draw_text(
            &mut self.fonts,
            "Volume",
            px + pad_x,
            row_y + (16.0 * s - lbl_h) * 0.5,
            lbl_fs,
            Color::rgba(203, 213, 225, scale_alpha(195, alpha)),
            false,
        );

        let vol_val_text = self.volume_text();
        let (val_w, val_h) = self
            .canvas
            .measure_text(&mut self.fonts, &vol_val_text, lbl_fs, true);
        let val_x = px + pw - pad_x - val_w;
        self.canvas.draw_text(
            &mut self.fonts,
            &vol_val_text,
            val_x,
            row_y + (16.0 * s - val_h) * 0.5,
            lbl_fs,
            Color::rgba(248, 250, 252, scale_alpha(245, alpha)),
            true,
        );

        let bar_x = px + pad_x + vol_lbl_w + 12.0 * s;
        let bar_w = (val_x - bar_x - 12.0 * s).max(20.0);
        let bar_h = 6.0 * s;
        let bar_y = row_y + (16.0 * s - bar_h) * 0.5;
        self.canvas.fill_rounded_rect(
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            3.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(38, alpha)),
        );
        let fill_w = bar_w * (self.volume_bar_current.clamp(0.0, 1.0) as f32);
        if fill_w > 1.0 {
            self.canvas.fill_rounded_rect_gradient_h(
                bar_x,
                bar_y,
                fill_w,
                bar_h,
                3.0 * s,
                Color::rgba(56, 189, 248, scale_alpha(250, alpha)),
                Color::rgba(129, 140, 248, scale_alpha(250, alpha)),
            );
        }
    }

    fn draw_volume_hud(&mut self, px: f32, py: f32, pw: f32, ph: f32, s: f32, alpha: f32) {
        let pad_x = 15.0 * s;
        let cy = py + ph * 0.5;

        // Speaker / Muted icon
        let spk_x = px + pad_x + 9.0 * s;
        draw_speaker_glyph(
            &mut self.canvas,
            spk_x,
            cy,
            16.0 * s,
            self.audio.is_muted,
            Color::rgba(248, 250, 252, scale_alpha(245, alpha)),
            Color::rgba(248, 113, 113, scale_alpha(250, alpha)),
        );

        // Right percentage / Muted text
        let vol_text = self.volume_text();
        let fs = 12.0 * s;
        let (tw, th) = self.canvas.measure_text(&mut self.fonts, &vol_text, fs, true);
        let text_x = px + pw - pad_x - tw;
        let text_col = if self.audio.is_muted {
            Color::rgba(248, 113, 113, scale_alpha(250, alpha))
        } else {
            Color::rgba(248, 250, 252, scale_alpha(250, alpha))
        };
        self.canvas.draw_text(
            &mut self.fonts,
            &vol_text,
            text_x,
            cy - th * 0.5,
            fs,
            text_col,
            true,
        );

        // Cyan-to-violet volume bar
        let bar_x = px + pad_x + 28.0 * s;
        let bar_w = (text_x - bar_x - 12.0 * s).max(16.0);
        let bar_h = 6.5 * s;
        let bar_y = cy - bar_h * 0.5;
        self.canvas.fill_rounded_rect(
            bar_x,
            bar_y,
            bar_w,
            bar_h,
            3.25 * s,
            Color::rgba(255, 255, 255, scale_alpha(40, alpha)),
        );

        let fill_w = bar_w * (self.volume_bar_current.clamp(0.0, 1.0) as f32);
        if fill_w > 1.0 {
            self.canvas.fill_rounded_rect_gradient_h(
                bar_x,
                bar_y,
                fill_w,
                bar_h,
                3.25 * s,
                Color::rgba(56, 189, 248, scale_alpha(255, alpha)),
                Color::rgba(167, 139, 250, scale_alpha(255, alpha)),
            );
        }
    }

    fn draw_battery_alert(&mut self, px: f32, py: f32, pw: f32, ph: f32, s: f32, alpha: f32) {
        let pad_x = 14.0 * s;
        let cy = py + ph * 0.5;

        let bat_accent = if self.battery_alert_charging {
            Color::rgba(52, 211, 153, scale_alpha(255, alpha))
        } else if self.battery_alert_low {
            Color::rgba(248, 113, 113, scale_alpha(255, alpha))
        } else {
            Color::rgba(251, 191, 36, scale_alpha(255, alpha))
        };

        // Circular badge with lightning bolt
        let badge_r = 12.0 * s;
        let badge_cx = px + pad_x + badge_r;
        self.canvas.fill_circle(badge_cx, cy, badge_r, bat_accent);
        draw_bolt_glyph(
            &mut self.canvas,
            badge_cx,
            cy,
            12.0 * s,
            Color::rgba(11, 15, 26, scale_alpha(250, alpha)),
        );

        // Right percentage pill
        let pct_str = format!("{}%", self.battery_alert_percent);
        let pct_fs = 12.0 * s;
        let (pw_t, ph_t) = self.canvas.measure_text(&mut self.fonts, &pct_str, pct_fs, true);
        let pill_w = pw_t + 16.0 * s;
        let pill_h = (ph_t + 6.0 * s).max(22.0 * s);
        let pill_x = px + pw - pad_x - pill_w;
        let pill_y = cy - pill_h * 0.5;
        self.canvas.fill_rounded_rect(
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            10.0 * s,
            Color::rgba(255, 255, 255, scale_alpha(32, alpha)),
        );
        self.canvas.draw_text(
            &mut self.fonts,
            &pct_str,
            pill_x + 8.0 * s,
            pill_y + (pill_h - ph_t) * 0.5,
            pct_fs,
            bat_accent,
            true,
        );

        // Title + subtitle
        let tx = badge_cx + badge_r + 10.0 * s;
        let max_tw = (pill_x - tx - 8.0 * s).max(16.0);
        let title = self.battery_alert_title.clone();
        let subtitle = self.battery_alert_subtitle.clone();
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &title,
            tx,
            cy - 14.5 * s,
            max_tw,
            12.0 * s,
            Color::rgba(248, 250, 252, scale_alpha(250, alpha)),
            true,
        );
        self.canvas.draw_text_ellipsis(
            &mut self.fonts,
            &subtitle,
            tx,
            cy + 1.5 * s,
            max_tw,
            10.5 * s,
            Color::rgba(203, 213, 225, scale_alpha(196, alpha)),
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_equalizer(
        &mut self,
        x: f32,
        cy: f32,
        max_h: f32,
        bar_w: f32,
        gap: f32,
        alpha: f32,
        accent: Color,
    ) {
        let p = self.eq_phase;
        let scales = if self.media.is_playing {
            [
                (0.28 + 0.72 * (p * 1.00 + 0.2).sin().abs()) as f32,
                (0.28 + 0.72 * (p * 1.37 + 1.1).sin().abs()) as f32,
                (0.28 + 0.72 * (p * 0.89 + 2.4).sin().abs()) as f32,
                (0.28 + 0.72 * (p * 1.21 + 3.6).sin().abs()) as f32,
            ]
        } else {
            [0.32, 0.45, 0.36, 0.28]
        };

        let colors = [
            accent,
            Color::rgb(129, 140, 248),
            Color::rgb(56, 189, 248),
            Color::rgb(192, 132, 252),
        ];

        for (i, (&scale, &color)) in scales.iter().zip(colors.iter()).enumerate() {
            let h = (max_h * scale).max(bar_w);
            let bx = x + (i as f32) * (bar_w + gap);
            let by = cy - h * 0.5;
            self.canvas.fill_rounded_rect(
                bx,
                by,
                bar_w,
                h,
                bar_w * 0.5,
                color.with_alpha(scale_alpha(245, alpha)),
            );
        }
    }
}

impl Drop for IslandWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        if !self.shared_ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.shared_ptr));
            }
            self.shared_ptr = std::ptr::null_mut();
        }
    }
}

fn mode_target_dimensions(mode: IslandMode, tuck: bool) -> (f64, f64, f64, bool) {
    match mode {
        IslandMode::Idle => {
            if tuck {
                (96.0, 24.0, 12.0, false)
            } else {
                (136.0, 34.0, 17.0, false)
            }
        }
        IslandMode::CompactMedia => (252.0, 40.0, 20.0, true),
        IslandMode::ExpandedMedia => (386.0, 148.0, 30.0, true),
        IslandMode::VolumeHud => (262.0, 42.0, 21.0, true),
        IslandMode::BatteryAlert => (268.0, 44.0, 22.0, true),
    }
}

#[inline]
fn scale_alpha(base: u8, factor: f32) -> u8 {
    (f32::from(base) * factor.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8
}

fn format_local_clock() -> (String, String) {
    let mut st = LocalSystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    let hour12 = match st.w_hour % 12 {
        0 => 12,
        h => h,
    };
    let ampm = if st.w_hour < 12 { "AM" } else { "PM" };
    let time = format!("{}:{:02} {}", hour12, st.w_minute, ampm);

    let dow = match st.w_day_of_week {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        _ => "Sat",
    };
    let mon = match st.w_month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    };
    let date = format!("{}, {} {}", dow, mon, st.w_day);
    (time, date)
}

fn fill_poly(canvas: &mut Canvas, pts: &[(f32, f32)], color: Color) {
    if pts.len() < 3 || color.a == 0 {
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for &(x, y) in &pts[1..] {
        pb.line_to(x, y);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        canvas.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn draw_play_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let r = sz * 0.5;
    fill_poly(
        canvas,
        &[(cx - r * 0.65, cy - r * 0.85), (cx + r * 0.85, cy), (cx - r * 0.65, cy + r * 0.85)],
        color,
    );
}

fn draw_pause_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let bw = (sz * 0.26).max(2.0);
    let bh = sz * 0.86;
    let gap = sz * 0.16;
    canvas.fill_rounded_rect(cx - gap * 0.5 - bw, cy - bh * 0.5, bw, bh, bw * 0.35, color);
    canvas.fill_rounded_rect(cx + gap * 0.5, cy - bh * 0.5, bw, bh, bw * 0.35, color);
}

fn draw_prev_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let r = sz * 0.5;
    let bw = (sz * 0.17).max(1.5);
    canvas.fill_rounded_rect(cx - r * 0.85, cy - r * 0.72, bw, r * 1.44, bw * 0.4, color);
    fill_poly(
        canvas,
        &[
            (cx + r * 0.82, cy - r * 0.75),
            (cx - r * 0.42, cy),
            (cx + r * 0.82, cy + r * 0.75),
        ],
        color,
    );
}

fn draw_next_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let r = sz * 0.5;
    let bw = (sz * 0.17).max(1.5);
    canvas.fill_rounded_rect(cx + r * 0.85 - bw, cy - r * 0.72, bw, r * 1.44, bw * 0.4, color);
    fill_poly(
        canvas,
        &[
            (cx - r * 0.82, cy - r * 0.75),
            (cx + r * 0.42, cy),
            (cx - r * 0.82, cy + r * 0.75),
        ],
        color,
    );
}

fn draw_music_note_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let r = sz * 0.18;
    let stem_w = (sz * 0.11).max(1.3);
    let left_x = cx - sz * 0.22;
    let right_x = cx + sz * 0.22;
    let head_y = cy + sz * 0.28;
    let top_y = cy - sz * 0.34;
    canvas.fill_circle(left_x, head_y, r, color);
    canvas.fill_circle(right_x, head_y - sz * 0.06, r, color);
    canvas.fill_rect(left_x + r - stem_w, top_y, stem_w, head_y - top_y, color);
    canvas.fill_rect(right_x + r - stem_w, top_y - sz * 0.06, stem_w, head_y - top_y, color);
    fill_poly(
        canvas,
        &[
            (left_x + r - stem_w, top_y),
            (right_x + r, top_y - sz * 0.08),
            (right_x + r, top_y + sz * 0.09),
            (left_x + r - stem_w, top_y + sz * 0.17),
        ],
        color,
    );
}

fn draw_speaker_glyph(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    sz: f32,
    muted: bool,
    color: Color,
    muted_color: Color,
) {
    let c = if muted { muted_color } else { color };
    let r = sz * 0.5;
    fill_poly(
        canvas,
        &[
            (cx - r * 0.85, cy - r * 0.32),
            (cx - r * 0.35, cy - r * 0.32),
            (cx + r * 0.18, cy - r * 0.78),
            (cx + r * 0.18, cy + r * 0.78),
            (cx - r * 0.35, cy + r * 0.32),
            (cx - r * 0.85, cy + r * 0.32),
        ],
        c,
    );
    if muted {
        let lw = (sz * 0.12).max(1.5);
        canvas.draw_line(
            cx + r * 0.42,
            cy - r * 0.38,
            cx + r * 0.92,
            cy + r * 0.38,
            lw,
            muted_color,
        );
        canvas.draw_line(
            cx + r * 0.92,
            cy - r * 0.38,
            cx + r * 0.42,
            cy + r * 0.38,
            lw,
            muted_color,
        );
    } else {
        let lw = (sz * 0.1).max(1.3);
        canvas.draw_line(
            cx + r * 0.48,
            cy - r * 0.32,
            cx + r * 0.62,
            cy,
            lw,
            c,
        );
        canvas.draw_line(
            cx + r * 0.62,
            cy,
            cx + r * 0.48,
            cy + r * 0.32,
            lw,
            c,
        );
        canvas.draw_line(
            cx + r * 0.72,
            cy - r * 0.56,
            cx + r * 0.92,
            cy,
            lw,
            c.with_alpha((u16::from(c.a) * 3 / 4) as u8),
        );
        canvas.draw_line(
            cx + r * 0.92,
            cy,
            cx + r * 0.72,
            cy + r * 0.56,
            lw,
            c.with_alpha((u16::from(c.a) * 3 / 4) as u8),
        );
    }
}

fn draw_bolt_glyph(canvas: &mut Canvas, cx: f32, cy: f32, sz: f32, color: Color) {
    let r = sz * 0.5;
    fill_poly(
        canvas,
        &[
            (cx + r * 0.12, cy - r * 0.92),
            (cx - r * 0.65, cy + r * 0.08),
            (cx - r * 0.05, cy + r * 0.08),
            (cx - r * 0.20, cy + r * 0.92),
            (cx + r * 0.65, cy - r * 0.12),
            (cx + r * 0.04, cy - r * 0.12),
        ],
        color,
    );
}

#[inline]
fn get_x_lparam(lp: LPARAM) -> i32 {
    (lp.0 as u32 & 0xFFFF) as i16 as i32
}

#[inline]
fn get_y_lparam(lp: LPARAM) -> i32 {
    ((lp.0 as u32 >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn island_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const IslandShared;
    if !ptr.is_null() {
        let shared = &*ptr;
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let x = get_x_lparam(lparam);
                let y = get_y_lparam(lparam);
                *shared.cursor_phys.borrow_mut() = Some((x, y));
                let mut tracking = shared.tracking_leave.borrow_mut();
                if !*tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        *tracking = true;
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                *shared.tracking_leave.borrow_mut() = false;
                *shared.cursor_phys.borrow_mut() = None;
                *shared.pointer_in_pill.borrow_mut() = false;
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                if *shared.pointer_in_pill.borrow() {
                    if let Ok(cur) = LoadCursorW(HINSTANCE::default(), IDC_HAND) {
                        let _ = SetCursor(cur);
                        return LRESULT(1);
                    }
                }
            }
            WM_LBUTTONUP => {
                let x = get_x_lparam(lparam);
                let y = get_y_lparam(lparam);
                shared.events.borrow_mut().push(IslandEvent::LeftClick(x, y));
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let x = get_x_lparam(lparam);
                let y = get_y_lparam(lparam);
                shared
                    .events
                    .borrow_mut()
                    .push(IslandEvent::RightClick(x, y));
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                shared.events.borrow_mut().push(IslandEvent::DpiChanged);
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
    fn mode_dimensions_match_spec() {
        assert_eq!(mode_target_dimensions(IslandMode::CompactMedia, false), (252.0, 40.0, 20.0, true));
        assert_eq!(mode_target_dimensions(IslandMode::ExpandedMedia, false), (386.0, 148.0, 30.0, true));
        assert_eq!(mode_target_dimensions(IslandMode::VolumeHud, false), (262.0, 42.0, 21.0, true));
        assert_eq!(mode_target_dimensions(IslandMode::BatteryAlert, false), (268.0, 44.0, 22.0, true));
        assert_eq!(mode_target_dimensions(IslandMode::Idle, true), (96.0, 24.0, 12.0, false));
    }

    #[test]
    fn scale_alpha_clamps_properly() {
        assert_eq!(scale_alpha(255, 0.0), 0);
        assert_eq!(scale_alpha(200, 0.5), 100);
        assert_eq!(scale_alpha(255, 1.5), 255);
    }
}
