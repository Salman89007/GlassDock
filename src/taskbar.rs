use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, FindWindowExW, FindWindowW, GetClassNameW, GetWindowThreadProcessId,
    IsWindowVisible, OBJID_WINDOW, SPI_GETWORKAREA, SPI_SETWORKAREA, SPIF_SENDCHANGE, SW_HIDE,
    SW_SHOW, ShowWindow, SystemParametersInfoW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

const PRIMARY_TRAY_CLASS: PCWSTR = w!("Shell_TrayWnd");
const SECONDARY_TRAY_CLASS: PCWSTR = w!("Shell_SecondaryTrayWnd");
const RECOVERY_FILE_NAME: &str = "taskbar-state.json";

static HOOK_HIDE_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedTaskbarState {
    original_app_bar_state: u32,
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    has_work_area: bool,
    modified_by_glassdock: bool,
}

/// Completely hides the Windows 10/11 taskbar (including Windows 11's bottom auto-hide peek line),
/// expands the desktop work area to full monitor bounds, installs a low-overhead explorer.exe
/// `EVENT_OBJECT_SHOW` hook, and guarantees crash-safe restoration of the original state.
pub struct TaskbarService {
    recovery_path: PathBuf,
    show_event_hook: HWINEVENTHOOK,
    hooked_explorer_pid: u32,
    previous_app_bar_state: Option<u32>,
    previous_work_area: Option<RECT>,
    is_currently_hiding: bool,
}

impl TaskbarService {
    pub fn new(config_dir: PathBuf) -> Self {
        let recovery_path = config_dir.join(RECOVERY_FILE_NAME);
        let mut service = Self {
            recovery_path,
            show_event_hook: HWINEVENTHOOK::default(),
            hooked_explorer_pid: 0,
            previous_app_bar_state: None,
            previous_work_area: None,
            is_currently_hiding: false,
        };
        service.recover_unclean_shutdown_if_needed();
        service
    }

    #[allow(dead_code)]
    pub fn is_hidden(&self) -> bool {
        self.is_currently_hiding
    }

    pub fn set_hidden(&mut self, hide: bool) {
        if !hide {
            self.restore();
            return;
        }

        let Some(primary_tray) = find_primary_tray() else {
            self.is_currently_hiding = true;
            HOOK_HIDE_ACTIVE.store(true, Ordering::SeqCst);
            return;
        };

        self.capture_original_state_if_needed(primary_tray);

        HOOK_HIDE_ACTIVE.store(true, Ordering::SeqCst);
        apply_hidden_state(primary_tray);
        self.ensure_win_event_hook(primary_tray);
        self.is_currently_hiding = true;
    }

    /// Periodic watchdog: re-applies hidden state & hook if explorer.exe restarted or work area shrank.
    pub fn ensure_applied(&mut self) {
        if !self.is_currently_hiding {
            return;
        }

        let Some(primary_tray) = find_primary_tray() else {
            return;
        };

        self.capture_original_state_if_needed(primary_tray);
        self.ensure_win_event_hook(primary_tray);

        let primary_visible = unsafe { IsWindowVisible(primary_tray).as_bool() };
        let secondary_visible = is_any_secondary_tray_visible();
        let has_autohide = (get_app_bar_state(primary_tray) & ABS_AUTOHIDE) != 0;
        let work_area_needs_expand = is_work_area_smaller_than_monitor(primary_tray);

        if primary_visible || secondary_visible || !has_autohide || work_area_needs_expand {
            apply_hidden_state(primary_tray);
        }
    }

    fn capture_original_state_if_needed(&mut self, primary_tray: HWND) {
        if self.previous_app_bar_state.is_none() {
            let current_state = get_app_bar_state(primary_tray);
            self.previous_app_bar_state = Some(current_state);

            let current_work = get_work_area();
            self.previous_work_area = current_work;
            self.persist_recovery_state(current_state, current_work);
        }
    }

    pub fn restore(&mut self) {
        HOOK_HIDE_ACTIVE.store(false, Ordering::SeqCst);
        self.uninstall_win_event_hook();

        if !self.is_currently_hiding && self.previous_app_bar_state.is_none() {
            return;
        }

        restore_windows_taskbar(self.previous_app_bar_state, self.previous_work_area);

        self.previous_app_bar_state = None;
        self.previous_work_area = None;
        self.is_currently_hiding = false;
        self.delete_recovery_state();
    }

    /// Static panic/crash-safe restoration helper suitable for `std::panic::set_hook`.
    pub fn restore_from_panic() {
        HOOK_HIDE_ACTIVE.store(false, Ordering::SeqCst);
        let recovery_path = crate::settings::SettingsStore::config_dir().join(RECOVERY_FILE_NAME);
        let saved = load_recovery_state(&recovery_path);

        if let Some(state) = saved {
            if state.modified_by_glassdock {
                let work = if state.has_work_area
                    && state.work_right > state.work_left
                    && state.work_bottom > state.work_top
                {
                    Some(RECT {
                        left: state.work_left,
                        top: state.work_top,
                        right: state.work_right,
                        bottom: state.work_bottom,
                    })
                } else {
                    None
                };
                restore_windows_taskbar(Some(state.original_app_bar_state), work);
                let _ = fs::remove_file(&recovery_path);
                return;
            }
        }

        // Fallback: ensure Shell_TrayWnd is visible even if no recovery file was written yet
        if let Some(primary) = find_primary_tray() {
            unsafe {
                let _ = ShowWindow(primary, SW_SHOW);
            }
        }
        set_secondary_trays_visibility(true);
    }

    fn ensure_win_event_hook(&mut self, primary_tray: HWND) {
        let mut explorer_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(primary_tray, Some(&mut explorer_pid));
        }
        if explorer_pid == 0 {
            return;
        }
        if !self.show_event_hook.is_invalid() && self.hooked_explorer_pid == explorer_pid {
            return;
        }

        self.uninstall_win_event_hook();

        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_SHOW,
                HMODULE::default(),
                Some(taskbar_win_event_proc),
                explorer_pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if !hook.is_invalid() {
            self.show_event_hook = hook;
            self.hooked_explorer_pid = explorer_pid;
        }
    }

    fn uninstall_win_event_hook(&mut self) {
        if !self.show_event_hook.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.show_event_hook);
            }
            self.show_event_hook = HWINEVENTHOOK::default();
            self.hooked_explorer_pid = 0;
        }
    }

    fn recover_unclean_shutdown_if_needed(&mut self) {
        if let Some(saved) = load_recovery_state(&self.recovery_path) {
            if saved.modified_by_glassdock {
                self.previous_app_bar_state = Some(saved.original_app_bar_state);
                if saved.has_work_area
                    && saved.work_right > saved.work_left
                    && saved.work_bottom > saved.work_top
                {
                    self.previous_work_area = Some(RECT {
                        left: saved.work_left,
                        top: saved.work_top,
                        right: saved.work_right,
                        bottom: saved.work_bottom,
                    });
                }
            }
        }
    }

    fn persist_recovery_state(&self, original_state: u32, work_area: Option<RECT>) {
        if let Some(parent) = self.recovery_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let state = PersistedTaskbarState {
            original_app_bar_state: original_state,
            work_left: work_area.map_or(0, |r| r.left),
            work_top: work_area.map_or(0, |r| r.top),
            work_right: work_area.map_or(0, |r| r.right),
            work_bottom: work_area.map_or(0, |r| r.bottom),
            has_work_area: work_area.is_some(),
            modified_by_glassdock: true,
        };
        if let Ok(json) = serde_json::to_string_pretty(&state) {
            let _ = fs::write(&self.recovery_path, json);
        }
    }

    fn delete_recovery_state(&self) {
        let _ = fs::remove_file(&self.recovery_path);
    }
}

impl Drop for TaskbarService {
    fn drop(&mut self) {
        self.restore();
    }
}

unsafe extern "system" fn taskbar_win_event_proc(
    _h_win_event_hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _dw_event_thread: u32,
    _dwms_event_time: u32,
) {
    if id_object != OBJID_WINDOW.0
        || hwnd.is_invalid()
        || !HOOK_HIDE_ACTIVE.load(Ordering::Relaxed)
    {
        return;
    }

    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        return;
    }
    let cls = String::from_utf16_lossy(&buf[..len as usize]);
    if (cls.eq_ignore_ascii_case("Shell_TrayWnd")
        || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd"))
        && IsWindowVisible(hwnd).as_bool()
    {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn load_recovery_state(path: &Path) -> Option<PersistedTaskbarState> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

fn find_primary_tray() -> Option<HWND> {
    unsafe {
        FindWindowW(PRIMARY_TRAY_CLASS, PCWSTR::null())
            .ok()
            .filter(|h| !h.is_invalid())
    }
}

fn get_app_bar_state(tray_hwnd: HWND) -> u32 {
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: tray_hwnd,
            ..Default::default()
        };
        SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32
    }
}

fn set_app_bar_state(tray_hwnd: HWND, state: u32) {
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: tray_hwnd,
            lParam: LPARAM(state as isize),
            ..Default::default()
        };
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

fn get_work_area() -> Option<RECT> {
    unsafe {
        let mut rc = RECT::default();
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rc as *mut RECT).cast::<c_void>()),
            Default::default(),
        )
        .is_ok()
            && rc.right > rc.left
            && rc.bottom > rc.top
        {
            Some(rc)
        } else {
            None
        }
    }
}

fn get_primary_monitor_rect_for(reference_hwnd: HWND) -> Option<RECT> {
    unsafe {
        let hmon = if !reference_hwnd.is_invalid() {
            MonitorFromWindow(reference_hwnd, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        };
        if hmon.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool()
            && info.rcMonitor.right > info.rcMonitor.left
            && info.rcMonitor.bottom > info.rcMonitor.top
        {
            Some(info.rcMonitor)
        } else {
            None
        }
    }
}

fn is_work_area_smaller_than_monitor(primary_tray: HWND) -> bool {
    let Some(mon) = get_primary_monitor_rect_for(primary_tray) else {
        return false;
    };
    let Some(work) = get_work_area() else {
        return false;
    };
    work.left != mon.left || work.top != mon.top || work.right != mon.right || work.bottom != mon.bottom
}

fn apply_hidden_state(primary_tray: HWND) {
    let current = get_app_bar_state(primary_tray);
    let desired = current | ABS_AUTOHIDE;
    if current != desired {
        set_app_bar_state(primary_tray, desired);
    }

    unsafe {
        if IsWindowVisible(primary_tray).as_bool() {
            let _ = ShowWindow(primary_tray, SW_HIDE);
        }
    }

    set_secondary_trays_visibility(false);

    if let Some(mut mon) = get_primary_monitor_rect_for(primary_tray) {
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_SETWORKAREA,
                0,
                Some((&mut mon as *mut RECT).cast::<c_void>()),
                SPIF_SENDCHANGE,
            );
        }
    }
}

fn restore_windows_taskbar(prev_state: Option<u32>, prev_work: Option<RECT>) {
    if let Some(primary_tray) = find_primary_tray() {
        unsafe {
            let _ = ShowWindow(primary_tray, SW_SHOW);
        }
        set_secondary_trays_visibility(true);

        if let Some(state) = prev_state {
            set_app_bar_state(primary_tray, state);
        }

        if let Some(mut work) = prev_work {
            if work.right > work.left && work.bottom > work.top {
                unsafe {
                    let _ = SystemParametersInfoW(
                        SPI_SETWORKAREA,
                        0,
                        Some((&mut work as *mut RECT).cast::<c_void>()),
                        SPIF_SENDCHANGE,
                    );
                }
            }
        }
    } else {
        set_secondary_trays_visibility(true);
    }
}

fn set_secondary_trays_visibility(show: bool) {
    let cmd = if show { SW_SHOW } else { SW_HIDE };
    let mut prev = HWND::default();
    loop {
        let next = unsafe {
            FindWindowExW(
                HWND::default(),
                prev,
                SECONDARY_TRAY_CLASS,
                PCWSTR::null(),
            )
        };
        match next {
            Ok(hwnd) if !hwnd.is_invalid() => {
                unsafe {
                    let _ = ShowWindow(hwnd, cmd);
                }
                prev = hwnd;
            }
            _ => break,
        }
    }
}

fn is_any_secondary_tray_visible() -> bool {
    let mut prev = HWND::default();
    loop {
        let next = unsafe {
            FindWindowExW(
                HWND::default(),
                prev,
                SECONDARY_TRAY_CLASS,
                PCWSTR::null(),
            )
        };
        match next {
            Ok(hwnd) if !hwnd.is_invalid() => {
                if unsafe { IsWindowVisible(hwnd).as_bool() } {
                    return true;
                }
                prev = hwnd;
            }
            _ => return false,
        }
    }
}
