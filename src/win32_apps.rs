use crate::settings::PinnedAppEntry;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tiny_skia::{Pixmap, PixmapPaint, Transform};
use windows::core::{Interface, PCWSTR, PWSTR, w};
use windows::Win32::Foundation::{BOOL, CloseHandle, HINSTANCE, HMODULE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetMonitorInfoW, GetObjectW, HGDIOBJ,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow, SelectObject,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHFILEINFOW,
    SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGFI_USEFILEATTRIBUTES, SHGSI_ICON,
    SHGSI_LARGEICON, SHGSI_SYSICONINDEX, SHIL_EXTRALARGE, SHIL_JUMBO, SHQUERYRBINFO,
    SHSTOCKICONID, SHSTOCKICONINFO, SHEmptyRecycleBinW, SHGetFileInfoW, SHGetImageList,
    SHGetStockIconInfo, SHQueryRecycleBinW, ShellExecuteW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, DestroyIcon, EnumChildWindows,
    EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW, GetCursorPos,
    GetDesktopWindow, GetForegroundWindow, GetIconInfo, GetLastActivePopup, GetShellWindow,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    HICON, ICONINFO, IMAGE_ICON, IsIconic, IsWindowVisible, IsZoomed, LR_DEFAULTCOLOR, LoadImageW,
    PostMessageW, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
    ShowWindowAsync, WM_CLOSE, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_THICKFRAME,
};

const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;

#[link(name = "user32")]
extern "system" {
    fn PrintWindow(hwnd: HWND, hdc_blt: windows::Win32::Graphics::Gdi::HDC, n_flags: u32) -> BOOL;
}

#[derive(Debug, Clone)]
pub struct RunningWindow {
    pub hwnd: isize,
    #[allow(dead_code)]
    pub pid: u32,
    pub title: String,
    pub exe_path: String,
    pub is_minimized: bool,
    pub is_foreground: bool,
}

static FILE_ICON_CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Pixmap>>>>> = OnceLock::new();
static STOCK_ICON_CACHE: OnceLock<Mutex<HashMap<i32, Option<Arc<Pixmap>>>>> = OnceLock::new();

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_slice_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied > 0 {
            String::from_utf16_lossy(&buf[..copied as usize])
        } else {
            String::new()
        }
    }
}

fn get_process_exe_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok && size > 0 {
            String::from_utf16_lossy(&buf[..size as usize])
        } else {
            String::new()
        }
    }
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

fn resolve_uwp_child_pid(frame_hwnd: HWND, host_pid: u32) -> u32 {
    struct SearchCtx {
        host_pid: u32,
        found_pid: u32,
    }

    unsafe extern "system" fn child_enum(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && pid != ctx.host_pid {
            let cls = get_window_class_name(hwnd);
            if cls == "Windows.UI.Core.CoreWindow" || !get_process_exe_path(pid).is_empty() {
                ctx.found_pid = pid;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        host_pid,
        found_pid: 0,
    };
    unsafe {
        let _ = EnumChildWindows(
            frame_hwnd,
            Some(child_enum),
            LPARAM((&mut ctx as *mut SearchCtx) as isize),
        );
    }
    if ctx.found_pid != 0 {
        ctx.found_pid
    } else {
        host_pid
    }
}

fn is_shell_or_desktop_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationManager_DesktopShellWindow"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
            | "Shell_InputSwitchTopLevelWindow"
    )
}

/// Enumerates visible top-level taskbar applications (filtering out cloaked, tool,
/// desktop/shell, and own GlassDock windows, and resolving UWP `ApplicationFrameHost` children).
pub fn enumerate_taskbar_windows() -> Vec<RunningWindow> {
    struct EnumCtx {
        own_pid: u32,
        foreground: HWND,
        shell: HWND,
        desktop: HWND,
        results: Vec<RunningWindow>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if hwnd == ctx.shell || hwnd == ctx.desktop || !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        if (ex_style & WS_EX_NOACTIVATE.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }

        // Standard Alt-Tab / taskbar owner check
        let root_owner = GetAncestor(hwnd, GA_ROOTOWNER);
        let mut last_popup = root_owner;
        while !last_popup.is_invalid() {
            let next = GetLastActivePopup(last_popup);
            if next == last_popup || next.is_invalid() {
                break;
            }
            if IsWindowVisible(next).as_bool() {
                last_popup = next;
                break;
            }
            last_popup = next;
        }
        if last_popup != hwnd && (ex_style & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }

        if is_window_cloaked(hwnd) {
            return BOOL(1);
        }

        let cls = get_window_class_name(hwnd);
        if is_shell_or_desktop_class(&cls) {
            return BOOL(1);
        }

        let title = get_window_title(hwnd);
        if title.trim().is_empty() {
            return BOOL(1);
        }

        let mut effective_pid = pid;
        let mut exe_path = get_process_exe_path(pid);
        if exe_path
            .to_ascii_lowercase()
            .ends_with("applicationframehost.exe")
        {
            let child_pid = resolve_uwp_child_pid(hwnd, pid);
            if child_pid != pid {
                let child_exe = get_process_exe_path(child_pid);
                if !child_exe.is_empty() {
                    effective_pid = child_pid;
                    exe_path = child_exe;
                }
            }
        }

        ctx.results.push(RunningWindow {
            hwnd: hwnd.0 as isize,
            pid: effective_pid,
            title,
            exe_path,
            is_minimized: IsIconic(hwnd).as_bool(),
            is_foreground: hwnd == ctx.foreground,
        });
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        own_pid: unsafe { GetCurrentProcessId() },
        foreground: unsafe { GetForegroundWindow() },
        shell: unsafe { GetShellWindow() },
        desktop: unsafe { GetDesktopWindow() },
        results: Vec::with_capacity(24),
    };

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut EnumCtx) as isize));
    }
    ctx.results
}

/// Extracts and caches a high-DPI 32-bit premultiplied RGBA `Pixmap` icon for a file/executable path.
pub fn extract_icon_for_file(path: &str) -> Option<Arc<Pixmap>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cache = FILE_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = trimmed.to_ascii_lowercase();
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&key) {
            return cached.clone();
        }
    }

    let extracted = extract_icon_for_file_uncached(trimmed).map(Arc::new);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, extracted.clone());
    }
    extracted
}

fn extract_icon_for_file_uncached(path: &str) -> Option<Pixmap> {
    let wide = to_wide(path);
    let exists = Path::new(path).exists();
    let base_flags = if exists {
        SHGFI_SYSICONINDEX
    } else {
        SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES
    };

    let mut sfi = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            base_flags,
        ) != 0
    };

    if ok {
        // Try SHIL_JUMBO (256x256) first; if the shell only placed a tiny 32x32/48x48 icon in
        // the top-left corner of the 256x256 sheet, crop or fall back cleanly to SHIL_EXTRALARGE.
        if let Some(jumbo) = extract_from_sys_image_list(sfi.iIcon, SHIL_JUMBO as i32) {
            if let Some(clean) = normalize_jumbo_pixmap(jumbo) {
                return Some(clean);
            }
        }
        if let Some(xl) = extract_from_sys_image_list(sfi.iIcon, SHIL_EXTRALARGE as i32) {
            return Some(xl);
        }
    }

    // Fallback: direct SHGetFileInfoW SHGFI_ICON | SHGFI_LARGEICON
    let mut sfi_icon = SHFILEINFOW::default();
    let flags = if exists {
        SHGFI_ICON | SHGFI_LARGEICON
    } else {
        SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES
    };
    let ok_icon = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut sfi_icon),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        ) != 0
    };
    if ok_icon && !sfi_icon.hIcon.is_invalid() {
        let pm = hicon_to_pixmap(sfi_icon.hIcon);
        unsafe {
            let _ = DestroyIcon(sfi_icon.hIcon);
        }
        return pm;
    }

    None
}

/// Extracts and caches a Windows stock icon (e.g. `SIID_RECYCLER = 31`, `SIID_RECYCLERFULL = 32`).
pub fn extract_stock_icon(siid: i32) -> Option<Arc<Pixmap>> {
    let cache = STOCK_ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&siid) {
            return cached.clone();
        }
    }

    let extracted = extract_stock_icon_uncached(siid).map(Arc::new);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(siid, extracted.clone());
    }
    extracted
}

fn extract_stock_icon_uncached(siid: i32) -> Option<Pixmap> {
    let mut info = SHSTOCKICONINFO {
        cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    let idx_ok = unsafe {
        SHGetStockIconInfo(
            SHSTOCKICONID(siid),
            SHGSI_SYSICONINDEX | SHGSI_LARGEICON,
            &mut info,
        )
        .is_ok()
    };
    if idx_ok {
        if let Some(jumbo) = extract_from_sys_image_list(info.iSysImageIndex, SHIL_JUMBO as i32) {
            if let Some(clean) = normalize_jumbo_pixmap(jumbo) {
                return Some(clean);
            }
        }
        if let Some(xl) = extract_from_sys_image_list(info.iSysImageIndex, SHIL_EXTRALARGE as i32) {
            return Some(xl);
        }
    }

    let mut info2 = SHSTOCKICONINFO {
        cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    if unsafe { SHGetStockIconInfo(SHSTOCKICONID(siid), SHGSI_ICON | SHGSI_LARGEICON, &mut info2) }
        .is_ok()
        && !info2.hIcon.is_invalid()
    {
        let pm = hicon_to_pixmap(info2.hIcon);
        unsafe {
            let _ = DestroyIcon(info2.hIcon);
        }
        return pm;
    }
    None
}

/// Extracts the embedded application icon (resource ID #1) from the running GlassDock executable.
pub fn extract_app_icon_from_exe() -> Option<Arc<Pixmap>> {
    unsafe {
        let hmod: HMODULE = GetModuleHandleW(PCWSTR::null()).ok()?;
        let hinst = HINSTANCE(hmod.0);
        let handle = LoadImageW(
            hinst,
            PCWSTR(std::ptr::without_provenance::<u16>(1)),
            IMAGE_ICON,
            128,
            128,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        if handle.is_invalid() {
            return None;
        }
        let hicon = HICON(handle.0);
        let pm = hicon_to_pixmap(hicon).map(Arc::new);
        let _ = DestroyIcon(hicon);
        pm
    }
}

fn extract_from_sys_image_list(icon_index: i32, shil: i32) -> Option<Pixmap> {
    unsafe {
        let list: IImageList = SHGetImageList(shil).ok()?;
        let hicon = list.GetIcon(icon_index, ILD_TRANSPARENT.0).ok()?;
        if hicon.is_invalid() {
            return None;
        }
        let pm = hicon_to_pixmap(hicon);
        let _ = DestroyIcon(hicon);
        pm
    }
}

/// Detects the Windows shell "tiny 32/48px icon stamped in the top-left of a 256x256 JUMBO cell"
/// artifact and crops cleanly to the non-transparent content bounding box.
fn normalize_jumbo_pixmap(pm: Pixmap) -> Option<Pixmap> {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let data = pm.data();

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any_visible = false;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let a = data[(row + x) * 4 + 3];
            if a > 4 {
                any_visible = true;
                if x < min_x {
                    min_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if x > max_x {
                    max_x = x;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }

    if !any_visible {
        return None;
    }

    let content_w = max_x - min_x + 1;
    let content_h = max_y - min_y + 1;

    // If the icon occupies less than ~45% of the jumbo tile and sits in the top-left corner,
    // crop it squarely around its visible content so it fills the dock slot crisply.
    if w >= 128 && content_w < w / 2 && content_h < h / 2 && max_x < (w * 55) / 100 && max_y < (h * 55) / 100
    {
        let side = content_w.max(content_h).max(16);
        let pad_x = (side - content_w) / 2;
        let pad_y = (side - content_h) / 2;
        let mut out = Pixmap::new(side as u32, side as u32)?;
        let out_data = out.data_mut();
        for y in 0..content_h {
            for x in 0..content_w {
                let src_idx = ((min_y + y) * w + (min_x + x)) * 4;
                let dst_idx = ((pad_y + y) * side + (pad_x + x)) * 4;
                out_data[dst_idx..dst_idx + 4].copy_from_slice(&data[src_idx..src_idx + 4]);
            }
        }
        return Some(out);
    }

    Some(pm)
}

/// Converts a Win32 `HICON` into a 32-bit premultiplied RGBA `tiny_skia::Pixmap`.
/// Properly handles both modern 32-bit alpha icons and legacy icons using the monochrome `hbmMask`.
/// Frees all temporary GDI bitmaps and DCs with zero leaks.
fn hicon_to_pixmap(hicon: HICON) -> Option<Pixmap> {
    if hicon.is_invalid() {
        return None;
    }
    unsafe {
        let mut icon_info = ICONINFO::default();
        if GetIconInfo(hicon, &mut icon_info).is_err() {
            return None;
        }

        let result = extract_iconinfo_to_pixmap(&icon_info);

        if !icon_info.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(icon_info.hbmColor.0));
        }
        if !icon_info.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(icon_info.hbmMask.0));
        }

        result
    }
}

unsafe fn extract_iconinfo_to_pixmap(icon_info: &ICONINFO) -> Option<Pixmap> {
    let hdc = CreateCompatibleDC(windows::Win32::Graphics::Gdi::HDC::default());
    if hdc.is_invalid() {
        return None;
    }

    let result = if !icon_info.hbmColor.is_invalid() {
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(icon_info.hbmColor.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast::<c_void>()),
        );
        if got <= 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            None
        } else {
            let w = bmp.bmWidth as u32;
            let h = bmp.bmHeight as u32;
            let mut color_bgra = vec![0u8; (w as usize) * (h as usize) * 4];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let lines = GetDIBits(
                hdc,
                icon_info.hbmColor,
                0,
                h,
                Some(color_bgra.as_mut_ptr().cast::<c_void>()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines <= 0 {
                None
            } else {
                let has_alpha = color_bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);

                // If legacy icon has all-zero alpha channel, derive alpha from hbmMask
                if !has_alpha && !icon_info.hbmMask.is_invalid() {
                    let mut mask_bgra = vec![0u8; (w as usize) * (h as usize) * 4];
                    let mut mask_bmi = bmi;
                    let mask_lines = GetDIBits(
                        hdc,
                        icon_info.hbmMask,
                        0,
                        h,
                        Some(mask_bgra.as_mut_ptr().cast::<c_void>()),
                        &mut mask_bmi,
                        DIB_RGB_COLORS,
                    );
                    if mask_lines > 0 {
                        let (color_px, _) = color_bgra.as_chunks_mut::<4>();
                        let (mask_px, _) = mask_bgra.as_chunks::<4>();
                        for (c_px, m_px) in color_px.iter_mut().zip(mask_px.iter()) {
                            // In AND mask, white (255) = transparent, black (0) = opaque
                            c_px[3] = if m_px[0] > 128 { 0 } else { 255 };
                        }
                    } else {
                        for c_px in color_bgra.as_chunks_mut::<4>().0 {
                            c_px[3] = 255;
                        }
                    }
                }

                // Convert straight BGRA to premultiplied RGBA for tiny-skia
                Pixmap::new(w, h).map(|mut pm| {
                    let (src_pixels, _) = color_bgra.as_chunks::<4>();
                    let (dst_pixels, _) = pm.data_mut().as_chunks_mut::<4>();
                    for (src_px, dst_px) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                        let b = u32::from(src_px[0]);
                        let g = u32::from(src_px[1]);
                        let r = u32::from(src_px[2]);
                        let a = u32::from(src_px[3]);
                        dst_px[0] = ((r * a + 127) / 255) as u8;
                        dst_px[1] = ((g * a + 127) / 255) as u8;
                        dst_px[2] = ((b * a + 127) / 255) as u8;
                        dst_px[3] = a as u8;
                    }
                    pm
                })
            }
        }
    } else {
        None
    };

    let _ = DeleteDC(hdc);
    result
}

pub fn get_recycle_bin_count() -> u64 {
    unsafe {
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        if SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() && info.i64NumItems > 0 {
            info.i64NumItems as u64
        } else {
            0
        }
    }
}

pub fn empty_recycle_bin() {
    unsafe {
        let _ = SHEmptyRecycleBinW(
            HWND::default(),
            PCWSTR::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        );
    }
}

pub fn activate_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if hwnd.is_invalid() {
        return;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        let _ = AllowSetForegroundWindow(ASFW_ANY);

        let fg = GetForegroundWindow();
        let fg_thread = if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let current_thread = GetCurrentThreadId();

        let attached_fg =
            fg_thread != 0 && fg_thread != current_thread && AttachThreadInput(current_thread, fg_thread, true).as_bool();
        let attached_target = target_thread != 0
            && target_thread != current_thread
            && target_thread != fg_thread
            && AttachThreadInput(current_thread, target_thread, true).as_bool();

        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached_target {
            let _ = AttachThreadInput(current_thread, target_thread, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(current_thread, fg_thread, false);
        }
    }
}

pub fn minimize_window_immediate(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
        }
    }
}

pub fn close_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn launch_app(exe: &str, args: &str, work_dir: &str) -> bool {
    let trimmed = exe.trim();
    if trimmed.is_empty() {
        return false;
    }
    let exe_w = to_wide(trimmed);
    let args_w = if args.trim().is_empty() {
        None
    } else {
        Some(to_wide(args))
    };
    let dir_w = if work_dir.trim().is_empty() {
        Path::new(trimmed)
            .parent()
            .and_then(|p| p.to_str())
            .map(to_wide)
    } else {
        Some(to_wide(work_dir))
    };

    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(exe_w.as_ptr()),
            args_w
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            dir_w
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            SW_SHOWNORMAL,
        );
        (res.0 as usize) > 32
    }
}

pub fn open_shell_target(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return false;
    }
    let target_w = to_wide(trimmed);
    unsafe {
        let res = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        (res.0 as usize) > 32
    }
}

/// Resolves a Windows `.lnk` shortcut file into a `PinnedAppEntry` via COM `IShellLinkW` + `IPersistFile`.
pub fn resolve_lnk(path: &str) -> Option<PinnedAppEntry> {
    let p = Path::new(path);
    if !p.exists() {
        return None;
    }

    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        let lnk_w = to_wide(path);
        persist.Load(PCWSTR(lnk_w.as_ptr()), STGM_READ).ok()?;

        let mut target_buf = [0u16; 1024];
        let mut find_data = WIN32_FIND_DATAW::default();
        let _ = link.GetPath(&mut target_buf, &mut find_data, 0);
        let executable_path = wide_slice_to_string(&target_buf);
        if executable_path.trim().is_empty() {
            return None;
        }

        let mut args_buf = [0u16; 1024];
        let _ = link.GetArguments(&mut args_buf);
        let arguments = wide_slice_to_string(&args_buf);

        let mut dir_buf = [0u16; 1024];
        let _ = link.GetWorkingDirectory(&mut dir_buf);
        let working_directory = wide_slice_to_string(&dir_buf);

        let mut icon_buf = [0u16; 1024];
        let mut icon_idx: i32 = 0;
        let _ = link.GetIconLocation(&mut icon_buf, &mut icon_idx);
        let icon_path = wide_slice_to_string(&icon_buf);

        let name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                Path::new(&executable_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("App")
                    .to_string()
            });

        Some(PinnedAppEntry {
            name,
            executable_path,
            arguments,
            working_directory,
            icon_path,
        })
    }
}

fn get_extended_window_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast::<c_void>(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_ok()
            && rect.right > rect.left
            && rect.bottom > rect.top
        {
            return Some(rect);
        }
        if GetWindowRect(hwnd, &mut rect).is_ok() && rect.right > rect.left && rect.bottom > rect.top
        {
            return Some(rect);
        }
        None
    }
}

/// Returns true if a non-desktop, non-GlassDock fullscreen application currently covers its monitor.
pub fn is_fullscreen_app_active() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == GetShellWindow() || fg == GetDesktopWindow() {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }

        let cls = get_window_class_name(fg);
        if is_shell_or_desktop_class(&cls) {
            return false;
        }

        let Some(win_rect) = get_extended_window_rect(fg) else {
            return false;
        };

        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
        if hmon.is_invalid() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return false;
        }

        let covers_monitor = win_rect.left <= mi.rcMonitor.left + 2
            && win_rect.top <= mi.rcMonitor.top + 2
            && win_rect.right >= mi.rcMonitor.right - 2
            && win_rect.bottom >= mi.rcMonitor.bottom - 2;
        if !covers_monitor {
            return false;
        }

        // Borderless/exclusive fullscreen lacks standard caption+thickframe, or explicitly spans full monitor
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        let has_standard_frame = (style & WS_CAPTION.0) != 0 && (style & WS_THICKFRAME.0) != 0;
        !has_standard_frame
            || (win_rect.left <= mi.rcMonitor.left
                && win_rect.top <= mi.rcMonitor.top
                && win_rect.right >= mi.rcMonitor.right
                && win_rect.bottom >= mi.rcMonitor.bottom)
    }
}

/// Smart-dodge check: returns true if the foreground app window (excluding desktop/shell/GlassDock)
/// is maximized or its bounds overlap `rect` `(left, top, right, bottom)`.
pub fn is_foreground_maximized_or_overlapping(rect: (i32, i32, i32, i32)) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || fg == GetShellWindow() || fg == GetDesktopWindow() {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }

        let cls = get_window_class_name(fg);
        if is_shell_or_desktop_class(&cls) {
            return false;
        }

        if IsZoomed(fg).as_bool() {
            return true;
        }

        let Some(wr) = get_extended_window_rect(fg) else {
            return false;
        };

        let (rl, rt, rr, rb) = rect;
        wr.left < rr && wr.right > rl && wr.top < rb && wr.bottom > rt
    }
}

/// Captures a window's visual contents into a premultiplied RGBA `Pixmap` using
/// `PrintWindow(..., PW_RENDERFULLCONTENT)`, cropped cleanly to `DWMWA_EXTENDED_FRAME_BOUNDS`.
/// Returns `(pixmap, (left, top, right, bottom))` in virtual screen coordinates.
pub fn capture_window_snapshot(hwnd_raw: isize) -> Option<(Pixmap, (i32, i32, i32, i32))> {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if hwnd.is_invalid() {
        return None;
    }

    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }

        let mut win_rect = RECT::default();
        if GetWindowRect(hwnd, &mut win_rect).is_err() {
            return None;
        }
        let full_w = win_rect.right - win_rect.left;
        let full_h = win_rect.bottom - win_rect.top;
        if full_w <= 4 || full_h <= 4 {
            return None;
        }

        let ext_rect = get_extended_window_rect(hwnd).unwrap_or(win_rect);

        let hdc_mem = CreateCompatibleDC(windows::Win32::Graphics::Gdi::HDC::default());
        if hdc_mem.is_invalid() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: full_w,
                biHeight: -full_h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(hbitmap) = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(hdc_mem);
            return None;
        };
        if hbitmap.is_invalid() || bits.is_null() {
            if !hbitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(hbitmap.0));
            }
            let _ = DeleteDC(hdc_mem);
            return None;
        }

        let old_obj = SelectObject(hdc_mem, HGDIOBJ(hbitmap.0));
        let printed = PrintWindow(hwnd, hdc_mem, PW_RENDERFULLCONTENT).as_bool()
            || PrintWindow(hwnd, hdc_mem, 0).as_bool();

        let result = if printed {
            let crop_x0 = (ext_rect.left - win_rect.left).clamp(0, full_w - 1) as usize;
            let crop_y0 = (ext_rect.top - win_rect.top).clamp(0, full_h - 1) as usize;
            let crop_x1 = (ext_rect.right - win_rect.left).clamp(crop_x0 as i32 + 1, full_w) as usize;
            let crop_y1 = (ext_rect.bottom - win_rect.top).clamp(crop_y0 as i32 + 1, full_h) as usize;

            let cw = (crop_x1 - crop_x0) as u32;
            let ch = (crop_y1 - crop_y0) as u32;
            let src = std::slice::from_raw_parts(
                bits.cast::<u8>(),
                (full_w as usize) * (full_h as usize) * 4,
            );

            if let Some(mut cropped) = Pixmap::new(cw, ch) {
                let dst = cropped.data_mut();
                for row in 0..(ch as usize) {
                    let src_row_off = (crop_y0 + row) * (full_w as usize);
                    let dst_row_off = row * (cw as usize);
                    for col in 0..(cw as usize) {
                        let si = (src_row_off + crop_x0 + col) * 4;
                        let di = (dst_row_off + col) * 4;
                        // PrintWindow produces opaque window pixels with undefined/0 alpha on many apps,
                        // so force alpha=255 for crisp opaque Genie warp.
                        dst[di] = src[si + 2]; // R
                        dst[di + 1] = src[si + 1]; // G
                        dst[di + 2] = src[si]; // B
                        dst[di + 3] = 255; // A
                    }
                }

                // Downscale very large 4K snapshots to max 960px wide for silky 120 FPS CPU warping
                let final_pm = if cw > 960 {
                    let scale = 960.0 / (cw as f32);
                    let nw = 960u32;
                    let nh = ((ch as f32) * scale).round().max(1.0) as u32;
                    if let Some(mut scaled) = Pixmap::new(nw, nh) {
                        let paint = PixmapPaint {
                            quality: tiny_skia::FilterQuality::Bilinear,
                            ..Default::default()
                        };
                        scaled.draw_pixmap(
                            0,
                            0,
                            cropped.as_ref(),
                            &paint,
                            Transform::from_scale(scale, scale),
                            None,
                        );
                        scaled
                    } else {
                        cropped
                    }
                } else {
                    cropped
                };

                Some((
                    final_pm,
                    (ext_rect.left, ext_rect.top, ext_rect.right, ext_rect.bottom),
                ))
            } else {
                None
            }
        } else {
            None
        };

        let _ = SelectObject(hdc_mem, old_obj);
        let _ = DeleteObject(HGDIOBJ(hbitmap.0));
        let _ = DeleteDC(hdc_mem);

        result
    }
}

/// Returns primary monitor bounds as `(left, top, right, bottom)`.
pub fn get_primary_monitor_rect() -> (i32, i32, i32, i32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut info).as_bool() {
            (
                info.rcMonitor.left,
                info.rcMonitor.top,
                info.rcMonitor.right,
                info.rcMonitor.bottom,
            )
        } else {
            (0, 0, 1920, 1080)
        }
    }
}

/// Returns primary monitor work area as `(left, top, right, bottom)`.
pub fn get_primary_work_area() -> (i32, i32, i32, i32) {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.is_invalid() && GetMonitorInfoW(hmon, &mut info).as_bool() {
            (
                info.rcWork.left,
                info.rcWork.top,
                info.rcWork.right,
                info.rcWork.bottom,
            )
        } else {
            (0, 0, 1920, 1040)
        }
    }
}

pub fn get_cursor_pos() -> Option<(i32, i32)> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn get_dpi_scale() -> f64 {
    let dpi = unsafe { GetDpiForSystem() };
    if dpi >= 96 {
        f64::from(dpi) / 96.0
    } else {
        1.0
    }
}

pub fn get_window_dpi_scale(hwnd_raw: isize) -> f64 {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if hwnd.is_invalid() {
        return get_dpi_scale();
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi >= 96 {
        f64::from(dpi) / 96.0
    } else {
        get_dpi_scale()
    }
}

pub fn get_downloads_folder() -> String {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let candidate = Path::new(&profile).join("Downloads");
        if candidate.is_dir() {
            return candidate.to_string_lossy().to_string();
        }
    }
    "shell:Downloads".to_string()
}
