use std::sync::Once;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW, HICON, IDI_APPLICATION,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, PostMessageW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenuEx,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 10;

const TRAY_CLASS_NAME: PCWSTR = w!("GlassDockTrayHostV3");
const TRAY_ICON_UID: u32 = 1001;

const CMD_OPEN_STUDIO: usize = 1;
const CMD_TEST_MAGIC_LAMP: usize = 2;
const CMD_RELOAD_DOCK: usize = 3;
const CMD_TOGGLE_DOCK: usize = 4;
const CMD_TOGGLE_ISLAND: usize = 5;
const CMD_EXIT: usize = 6;

static REGISTER_TRAY_CLASS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenStudio,
    TestMagicLamp,
    ReloadDock,
    ToggleDock,
    ToggleIsland,
    Exit,
}

struct TrayState {
    dock_enabled: bool,
    island_enabled: bool,
    pending_actions: Vec<TrayAction>,
}

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    owns_icon: bool,
    state_ptr: *mut TrayState,
    added: bool,
}

impl TrayIcon {
    pub fn new() -> Result<Self, String> {
        let hmodule = unsafe {
            GetModuleHandleW(PCWSTR::null()).map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        };
        let hinst = HINSTANCE(hmodule.0);

        REGISTER_TRAY_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst,
                lpszClassName: TRAY_CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let state = Box::new(TrayState {
            dock_enabled: true,
            island_enabled: true,
            pending_actions: Vec::new(),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                TRAY_CLASS_NAME,
                w!("GlassDock Tray"),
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
            .map_err(|e| {
                drop(Box::from_raw(state_ptr));
                format!("CreateWindowExW failed for tray host: {e}")
            })?
        };

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        // Load embedded resource #1 icon (set by build.rs winres), fallback to IDI_APPLICATION
        let (hicon, owns_icon) = unsafe {
            let res_icon_id = PCWSTR(std::ptr::without_provenance::<u16>(1));
            match LoadImageW(
                hinst,
                res_icon_id,
                IMAGE_ICON,
                32,
                32,
                LR_DEFAULTCOLOR,
            ) {
                Ok(handle) if !handle.is_invalid() => (HICON(handle.0), true),
                _ => match LoadIconW(hinst, res_icon_id) {
                    Ok(icon) if !icon.is_invalid() => (icon, false),
                    _ => (
                        LoadIconW(HINSTANCE::default(), IDI_APPLICATION).unwrap_or_default(),
                        false,
                    ),
                },
            }
        };

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: hicon,
            ..Default::default()
        };

        let tip = "GlassDock v3.0.0 — Pure Rust";
        for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };

        Ok(Self {
            hwnd,
            hicon,
            owns_icon,
            state_ptr,
            added,
        })
    }

    pub fn set_toggles(&mut self, dock_enabled: bool, island_enabled: bool) {
        if !self.state_ptr.is_null() {
            unsafe {
                (*self.state_ptr).dock_enabled = dock_enabled;
                (*self.state_ptr).island_enabled = island_enabled;
            }
        }
    }

    pub fn poll_actions(&mut self) -> Vec<TrayAction> {
        if self.state_ptr.is_null() {
            return Vec::new();
        }
        unsafe { std::mem::take(&mut (*self.state_ptr).pending_actions) }
    }

    #[allow(dead_code)]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            if self.added && !self.hwnd.is_invalid() {
                let nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: self.hwnd,
                    uID: TRAY_ICON_UID,
                    ..Default::default()
                };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                self.added = false;
            }

            if !self.hwnd.is_invalid() {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
                self.hwnd = HWND::default();
            }

            if self.owns_icon && !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
                self.hicon = HICON::default();
            }

            if !self.state_ptr.is_null() {
                drop(Box::from_raw(self.state_ptr));
                self.state_ptr = std::ptr::null_mut();
            }
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_ICON {
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayState;
        if !state_ptr.is_null() {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    (*state_ptr).pending_actions.push(TrayAction::OpenStudio);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_tray_context_menu(hwnd, &mut *state_ptr);
                }
                _ => {}
            }
        }
        return LRESULT(0);
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_tray_context_menu(hwnd: HWND, state: &mut TrayState) {
    let Ok(hmenu) = CreatePopupMenu() else {
        return;
    };

    let dock_flag = if state.dock_enabled {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    let island_flag = if state.island_enabled {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };

    let _ = AppendMenuW(hmenu, MF_STRING, CMD_OPEN_STUDIO, w!("Open GlassDock Studio"));
    let _ = AppendMenuW(hmenu, MF_STRING, CMD_TEST_MAGIC_LAMP, w!("Preview Magic Lamp"));
    let _ = AppendMenuW(hmenu, MF_STRING, CMD_RELOAD_DOCK, w!("Reload Dock"));
    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(
        hmenu,
        MF_STRING | dock_flag,
        CMD_TOGGLE_DOCK,
        w!("Floating Dock"),
    );
    let _ = AppendMenuW(
        hmenu,
        MF_STRING | island_flag,
        CMD_TOGGLE_ISLAND,
        w!("Dynamic Island"),
    );
    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, w!("Exit GlassDock"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);

    let selected = TrackPopupMenuEx(
        hmenu,
        (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY).0,
        pt.x,
        pt.y,
        hwnd,
        None,
    );

    let _ = DestroyMenu(hmenu);
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));

    let action = match selected.0 as usize {
        CMD_OPEN_STUDIO => Some(TrayAction::OpenStudio),
        CMD_TEST_MAGIC_LAMP => Some(TrayAction::TestMagicLamp),
        CMD_RELOAD_DOCK => Some(TrayAction::ReloadDock),
        CMD_TOGGLE_DOCK => Some(TrayAction::ToggleDock),
        CMD_TOGGLE_ISLAND => Some(TrayAction::ToggleIsland),
        CMD_EXIT => Some(TrayAction::Exit),
        _ => None,
    };

    if let Some(act) = action {
        state.pending_actions.push(act);
    }
}
