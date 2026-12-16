#![windows_subsystem = "windows"]

mod canvas;
mod dock_window;
mod island_window;
mod magic_lamp;
mod physics;
mod settings;
mod studio_window;
mod system_monitors;
mod taskbar;
mod tray;
mod win32_apps;

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT,
    RegisterClassExW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DISPLAYCHANGE,
    WM_ENDSESSION, WM_QUERYENDSESSION, WM_QUIT, WM_SETTINGCHANGE, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

use crate::canvas::FontCache;
use crate::dock_window::{DockAction, DockWindow};
use crate::island_window::{IslandAction, IslandWindow};
use crate::magic_lamp::MagicLampOverlay;
use crate::physics::RenderTelemetry;
use crate::settings::{AppSettings, PinnedAppEntry, SettingsStore};
use crate::studio_window::{StudioAction, StudioWindow};
use crate::system_monitors::{AudioMonitor, BatteryMonitor, MediaMonitor};
use crate::taskbar::TaskbarService;
use crate::tray::{TrayAction, TrayIcon};

const SINGLE_INSTANCE_MUTEX: PCWSTR = w!("Local\\GlassDock_SingleInstance_v3");
const SHOW_DASHBOARD_EVENT: PCWSTR = w!("Local\\GlassDock_ShowDashboard_v3");
const SESSION_CLASS_NAME: PCWSTR = w!("GlassDockSessionHostV3");

static REGISTER_SESSION_CLASS: Once = Once::new();
static SESSION_ENDING: AtomicBool = AtomicBool::new(false);
static DISPLAY_OR_THEME_CHANGED: AtomicBool = AtomicBool::new(false);

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct ComGuard(bool);

impl ComGuard {
    fn init_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct SessionHost {
    hwnd: HWND,
}

impl SessionHost {
    fn new() -> Option<Self> {
        let hmodule = unsafe { GetModuleHandleW(PCWSTR::null()).ok()? };
        let hinst = HINSTANCE(hmodule.0);

        REGISTER_SESSION_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(session_wnd_proc),
                hInstance: hinst,
                lpszClassName: SESSION_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                SESSION_CLASS_NAME,
                w!("GlassDock Session Host"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .ok()?
        };

        Some(Self { hwnd })
    }
}

impl Drop for SessionHost {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

unsafe extern "system" fn session_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                TaskbarService::restore_from_panic();
                SESSION_ENDING.store(true, Ordering::SeqCst);
                unsafe {
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            DISPLAY_OR_THEME_CHANGED.store(true, Ordering::SeqCst);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn acquire_single_instance() -> Option<(HandleGuard, HandleGuard)> {
    let mutex = unsafe { CreateMutexW(None, true, SINGLE_INSTANCE_MUTEX).ok()? };
    let mutex_guard = HandleGuard(mutex);
    let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

    if already_exists {
        unsafe {
            if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_DASHBOARD_EVENT) {
                let _ = SetEvent(ev);
                let _ = CloseHandle(ev);
            }
        }
        return None;
    }

    let ipc_event = unsafe { CreateEventW(None, false, false, SHOW_DASHBOARD_EVENT).ok()? };
    Some((mutex_guard, HandleGuard(ipc_event)))
}

fn install_taskbar_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        TaskbarService::restore_from_panic();
        previous(info);
    }));
}

fn same_exe_path(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

fn pin_entry(settings: &mut AppSettings, entry: PinnedAppEntry) -> bool {
    if entry.executable_path.trim().is_empty() {
        return false;
    }
    if settings
        .pinned_apps
        .iter()
        .any(|p| same_exe_path(&p.executable_path, &entry.executable_path))
    {
        return false;
    }
    settings.pinned_apps.push(entry);
    true
}

fn unpin_entry(settings: &mut AppSettings, exe_path: &str) -> bool {
    let before = settings.pinned_apps.len();
    settings
        .pinned_apps
        .retain(|p| !same_exe_path(&p.executable_path, exe_path));
    settings.pinned_apps.len() != before
}

fn apply_settings_to_subsystems(
    settings: &AppSettings,
    taskbar: &mut TaskbarService,
    dock: &mut DockWindow,
    island: &mut IslandWindow,
    tray: Option<&mut TrayIcon>,
) {
    taskbar.set_hidden(settings.dock_enabled && settings.hide_windows_taskbar);
    dock.apply_settings(settings);
    island.apply_settings(settings);
    if let Some(t) = tray {
        t.set_toggles(settings.dock_enabled, settings.island_enabled);
    }
}

fn run_app() {
    // 1. Per-Monitor V2 DPI awareness before creating any windows.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // 2. Single-instance guard + IPC event to wake Studio in existing instance.
    let Some((_mutex_guard, ipc_event_guard)) = acquire_single_instance() else {
        return;
    };

    // 3. Always restore Windows taskbar on panic.
    install_taskbar_panic_hook();

    // 4. Initialize STA COM for Shell, CoreAudio, and common dialogs.
    let _com_guard = ComGuard::init_sta();

    // 5. Hidden top-level session watcher for WM_ENDSESSION / WM_DISPLAYCHANGE.
    let _session_host = SessionHost::new();

    // 6. Load settings & core subsystems.
    let mut settings_store = SettingsStore::load();
    let mut fonts = FontCache::new();
    let mut telemetry = RenderTelemetry::new();

    let mut taskbar = TaskbarService::new(SettingsStore::config_dir());
    taskbar.set_hidden(
        settings_store.current.dock_enabled && settings_store.current.hide_windows_taskbar,
    );

    let mut audio_monitor = AudioMonitor::new();
    let mut battery_monitor = BatteryMonitor::new();
    let media_monitor = MediaMonitor::new();
    let mut current_media = media_monitor.poll();

    let Ok(mut magic_lamp) = MagicLampOverlay::new() else {
        taskbar.restore();
        return;
    };
    let Ok(mut dock) = DockWindow::new(&settings_store.current) else {
        magic_lamp.destroy();
        taskbar.restore();
        return;
    };
    let Ok(mut island) = IslandWindow::new(
        &settings_store.current,
        audio_monitor.current(),
        battery_monitor.status(),
    ) else {
        dock.destroy();
        magic_lamp.destroy();
        taskbar.restore();
        return;
    };
    let Ok(mut studio) = StudioWindow::new(&settings_store.current) else {
        dock.destroy();
        magic_lamp.destroy();
        taskbar.restore();
        return;
    };

    let mut tray = TrayIcon::new().ok();
    if let Some(ref mut t) = tray {
        t.set_toggles(
            settings_store.current.dock_enabled,
            settings_store.current.island_enabled,
        );
    }

    dock.refresh_windows(&settings_store.current);

    if !settings_store.current.start_minimized_to_tray {
        studio.show_and_activate();
    }

    let mut running = true;
    let mut is_fullscreen = false;
    let mut last_frame = Instant::now();
    let mut last_windows_poll = Instant::now();
    let mut last_watchdog_poll = Instant::now();
    let mut last_audio_poll = Instant::now();
    let mut last_battery_poll = Instant::now();
    let mut last_media_poll = Instant::now();

    let mut msg = MSG::default();

    while running {
        // Drain all queued Win32 messages without blocking.
        while unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                running = false;
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if !running || SESSION_ENDING.load(Ordering::SeqCst) {
            break;
        }

        // Check IPC signal from a secondary launch attempt -> open Studio.
        if unsafe { WaitForSingleObject(ipc_event_guard.0, 0) } == WAIT_OBJECT_0 {
            studio.show_and_activate();
        }

        // React to display resolution/DPI or Windows theme changes.
        if DISPLAY_OR_THEME_CHANGED.swap(false, Ordering::SeqCst) {
            taskbar.ensure_applied();
            dock.apply_settings(&settings_store.current);
            island.apply_settings(&settings_store.current);
        }

        let now = Instant::now();
        let raw_dt = now.duration_since(last_frame).as_secs_f64();
        last_frame = now;
        let dt = raw_dt.clamp(0.001, 0.05);

        // Periodic polling timers.
        if now.duration_since(last_windows_poll) >= Duration::from_millis(450) {
            last_windows_poll = now;
            dock.refresh_windows(&settings_store.current);
        }

        if now.duration_since(last_watchdog_poll) >= Duration::from_millis(500) {
            last_watchdog_poll = now;
            let fs = settings_store.current.hide_in_fullscreen
                && win32_apps::is_fullscreen_app_active();
            if fs != is_fullscreen {
                is_fullscreen = fs;
                dock.set_fullscreen_hidden(is_fullscreen);
                island.set_fullscreen_hidden(is_fullscreen);
            }
            taskbar.ensure_applied();
        }

        if now.duration_since(last_audio_poll) >= Duration::from_millis(120) {
            last_audio_poll = now;
            if let Some(audio_state) = audio_monitor.poll() {
                if settings_store.current.island_enabled
                    && settings_store.current.island_volume_hud_enabled
                {
                    island.show_volume_hud(audio_state, &settings_store.current);
                }
            }
        }

        if now.duration_since(last_battery_poll) >= Duration::from_millis(1000) {
            last_battery_poll = now;
            if let Some(alert) = battery_monitor.poll() {
                if settings_store.current.island_enabled
                    && settings_store.current.island_battery_alerts_enabled
                {
                    island.show_battery_alert(alert, &settings_store.current);
                }
            }
        }

        if now.duration_since(last_media_poll) >= Duration::from_millis(350) {
            last_media_poll = now;
            current_media = media_monitor.poll();
        }

        // Tick animations & UI overlays.
        let dock_actions = dock.tick(dt, &settings_store.current, &mut fonts);
        let island_actions = island.tick(
            dt,
            &settings_store.current,
            &current_media,
            audio_monitor.current(),
            battery_monitor.status(),
        );
        let lamp_active = magic_lamp.tick(dt);

        let dock_status = if !settings_store.current.dock_enabled {
            "Disabled".to_string()
        } else if is_fullscreen {
            "Paused (Fullscreen)".to_string()
        } else {
            format!("Active · {} apps", dock.running_apps_count())
        };
        let island_status = island.status_summary();
        let studio_actions = studio.handle_ui_tick(
            &settings_store.current,
            &dock_status,
            &island_status,
            &telemetry,
        );
        let tray_actions = tray
            .as_mut()
            .map(TrayIcon::poll_actions)
            .unwrap_or_default();

        // Dispatch Dock actions.
        for action in dock_actions {
            match action {
                DockAction::OpenStudio => studio.show_and_activate(),
                DockAction::MinimizeWithMagicLamp { hwnd, icon_rect } => {
                    if settings_store.current.magic_lamp_enabled {
                        magic_lamp.start_minimize(
                            hwnd,
                            icon_rect,
                            settings_store.current.magic_lamp_duration_ms,
                            settings_store.current.magic_lamp_curve_tension,
                        );
                    } else {
                        win32_apps::minimize_window_immediate(hwnd);
                    }
                }
                DockAction::RestoreWithMagicLamp {
                    hwnd,
                    icon_rect,
                    title,
                    icon,
                } => {
                    if settings_store.current.magic_lamp_enabled {
                        magic_lamp.start_restore(
                            hwnd,
                            icon_rect,
                            &title,
                            icon,
                            settings_store.current.magic_lamp_duration_ms,
                            settings_store.current.magic_lamp_curve_tension,
                        );
                    } else {
                        win32_apps::activate_window(hwnd);
                    }
                }
                DockAction::TogglePin { entry, pin } => {
                    let changed = if pin {
                        pin_entry(&mut settings_store.current, entry)
                    } else {
                        unpin_entry(&mut settings_store.current, &entry.executable_path)
                    };
                    if changed {
                        settings_store.save();
                        dock.apply_settings(&settings_store.current);
                        dock.refresh_windows(&settings_store.current);
                    }
                }
                DockAction::PinDroppedApp(entry) => {
                    if pin_entry(&mut settings_store.current, entry) {
                        settings_store.save();
                        dock.apply_settings(&settings_store.current);
                        dock.refresh_windows(&settings_store.current);
                    }
                }
                DockAction::ToggleAutoHide => {
                    settings_store.current.dock_auto_hide = !settings_store.current.dock_auto_hide;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                DockAction::ToggleHideTaskbar => {
                    settings_store.current.hide_windows_taskbar =
                        !settings_store.current.hide_windows_taskbar;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                DockAction::ToggleIsland => {
                    settings_store.current.island_enabled = !settings_store.current.island_enabled;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                DockAction::ReloadDock => {
                    dock.reload_icons(&settings_store.current);
                    dock.refresh_windows(&settings_store.current);
                }
                DockAction::Exit => running = false,
            }
        }

        // Dispatch Dynamic Island actions.
        for action in island_actions {
            match action {
                IslandAction::OpenStudio => studio.show_and_activate(),
                IslandAction::TogglePlayPause => media_monitor.toggle_play_pause(),
                IslandAction::NextTrack => media_monitor.next_track(),
                IslandAction::PrevTrack => media_monitor.prev_track(),
                IslandAction::ToggleShowWhenIdle => {
                    settings_store.current.island_show_when_idle =
                        !settings_store.current.island_show_when_idle;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                IslandAction::HideIsland => {
                    settings_store.current.island_enabled = false;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
            }
        }

        // Dispatch Studio actions.
        for action in studio_actions {
            match action {
                StudioAction::UpdateSettings(new_settings) => {
                    let pins_changed =
                        settings_store.current.pinned_apps != new_settings.pinned_apps;
                    settings_store.current = new_settings;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                    if pins_changed {
                        dock.refresh_windows(&settings_store.current);
                    }
                }
                StudioAction::PreviewMagicLamp => {
                    if !studio.is_visible() {
                        studio.show_and_activate();
                    }
                    magic_lamp.start_live_preview(
                        studio.hwnd().0 as isize,
                        dock.dock_center_screen_rect(),
                        settings_store.current.magic_lamp_duration_ms,
                        settings_store.current.magic_lamp_curve_tension,
                    );
                }
                StudioAction::ReloadDock => {
                    dock.reload_icons(&settings_store.current);
                    dock.refresh_windows(&settings_store.current);
                }
                StudioAction::PreviewVolume => {
                    island.preview_volume(&settings_store.current);
                }
                StudioAction::PreviewBattery => {
                    island.preview_battery(&settings_store.current);
                }
                StudioAction::OpenGitHub => {
                    let _ = win32_apps::open_shell_target("https://github.com/Salman89007/GlassDock");
                }
                StudioAction::OpenReleases => {
                    let _ = win32_apps::open_shell_target(
                        "https://github.com/Salman89007/GlassDock/releases",
                    );
                }
                StudioAction::OpenConfigFolder => {
                    let _ = win32_apps::open_shell_target(
                        &SettingsStore::config_dir().to_string_lossy(),
                    );
                }
                StudioAction::ResetDefaults => {
                    settings_store.reset_to_defaults();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                    dock.reload_icons(&settings_store.current);
                    dock.refresh_windows(&settings_store.current);
                }
            }
        }

        // Dispatch Tray actions.
        for action in tray_actions {
            match action {
                TrayAction::OpenStudio => studio.show_and_activate(),
                TrayAction::TestMagicLamp => {
                    if !studio.is_visible() {
                        studio.show_and_activate();
                    }
                    magic_lamp.start_live_preview(
                        studio.hwnd().0 as isize,
                        dock.dock_center_screen_rect(),
                        settings_store.current.magic_lamp_duration_ms,
                        settings_store.current.magic_lamp_curve_tension,
                    );
                }
                TrayAction::ReloadDock => {
                    dock.reload_icons(&settings_store.current);
                    dock.refresh_windows(&settings_store.current);
                }
                TrayAction::ToggleDock => {
                    settings_store.current.dock_enabled = !settings_store.current.dock_enabled;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                TrayAction::ToggleIsland => {
                    settings_store.current.island_enabled = !settings_store.current.island_enabled;
                    settings_store.save();
                    apply_settings_to_subsystems(
                        &settings_store.current,
                        &mut taskbar,
                        &mut dock,
                        &mut island,
                        tray.as_mut(),
                    );
                }
                TrayAction::Exit => running = false,
            }
        }

        if !running {
            break;
        }

        telemetry.record_frame(raw_dt);

        // Adaptive sleep: up to 120 FPS when animating, near-0% CPU when idle,
        // waking instantaneously on any Win32 input or IPC event.
        let animating = dock.is_animating() || island.is_animating() || lamp_active;
        let target_ms: u32 = if animating {
            8
        } else if studio.is_visible() {
            16
        } else {
            24
        };
        let elapsed_ms = now.elapsed().as_millis() as u32;
        let wait_ms = target_ms.saturating_sub(elapsed_ms);
        if wait_ms > 0 {
            let handles = [ipc_event_guard.0];
            unsafe {
                let _ = MsgWaitForMultipleObjects(Some(&handles), false, wait_ms, QS_ALLINPUT);
            }
        }
    }

    // Clean ordered teardown ensuring Windows taskbar is always restored.
    magic_lamp.destroy();
    dock.destroy();
    studio.force_close();
    drop(tray);
    taskbar.restore();
}

fn main() {
    run_app();
}
