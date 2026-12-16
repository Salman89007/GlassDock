use crate::canvas::{Canvas, Color, FontCache, LayeredSurface};
use crate::physics::cosine_s_curve;
use crate::win32_apps;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Once};
use tiny_skia::Pixmap;
use windows::core::{PCWSTR, w};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowPlacement, GetWindowRect,
    HWND_TOPMOST, IDC_ARROW, IsWindow, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    ShowWindow, WINDOWPLACEMENT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const MAGIC_LAMP_CLASS: PCWSTR = w!("GlassDockMagicLampOverlayV3");
static REGISTER_MAGIC_LAMP_CLASS: Once = Once::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LampMode {
    Minimize,
    Restore { target_hwnd: isize },
    LivePreviewMinimize { source_hwnd: isize },
    LivePreviewPause { source_hwnd: isize },
    LivePreviewRestore { source_hwnd: isize },
}

struct ActiveAnimation {
    mode: LampMode,
    snapshot: Arc<Pixmap>,
    win_rect: (i32, i32, i32, i32),
    icon_rect: (i32, i32, i32, i32),
    duration_secs: f64,
    elapsed_secs: f64,
    tension: f64,
}

type CachedSnapshot = (Arc<Pixmap>, (i32, i32, i32, i32));

/// Pure native Win32 click-through layered overlay rendering the authentic two-phase
/// macOS Genie (Magic Lamp) cosine S-curve warp at 60–120 FPS via `UpdateLayeredWindow`.
pub struct MagicLampOverlay {
    hwnd: HWND,
    canvas: Canvas,
    surface: LayeredSurface,
    fonts: FontCache,
    monitor_rect: (i32, i32, i32, i32),
    active: Option<ActiveAnimation>,
    hidden_preview_hwnd: Option<isize>,
    snapshot_cache: HashMap<isize, CachedSnapshot>,
    visible: bool,
}

impl MagicLampOverlay {
    pub fn new() -> Result<Self, String> {
        let hmodule = unsafe {
            GetModuleHandleW(PCWSTR::null()).map_err(|e| format!("GetModuleHandleW failed: {e}"))?
        };
        let hinst = HINSTANCE(hmodule.0);

        REGISTER_MAGIC_LAMP_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(magic_lamp_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
                lpszClassName: MAGIC_LAMP_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let mon = win32_apps::get_primary_monitor_rect();
        let mon_w = (mon.2 - mon.0).max(1);
        let mon_h = (mon.3 - mon.1).max(1);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                MAGIC_LAMP_CLASS,
                w!("GlassDock Magic Lamp"),
                WS_POPUP,
                mon.0,
                mon.1,
                mon_w,
                mon_h,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW failed for MagicLampOverlay: {e}"))?
        };

        Ok(Self {
            hwnd,
            canvas: Canvas::new(mon_w as u32, mon_h as u32),
            surface: LayeredSurface::new(),
            fonts: FontCache::new(),
            monitor_rect: mon,
            active: None,
            hidden_preview_hwnd: None,
            snapshot_cache: HashMap::new(),
            visible: false,
        })
    }

    #[allow(dead_code)]
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn start_minimize(
        &mut self,
        hwnd: isize,
        icon_rect: (i32, i32, i32, i32),
        duration_ms: i32,
        tension: f64,
    ) {
        if hwnd == 0 || !is_valid_hwnd(hwnd) {
            return;
        }

        self.cancel();

        let Some((pixmap, win_rect)) = win32_apps::capture_window_snapshot(hwnd) else {
            win32_apps::minimize_window_immediate(hwnd);
            return;
        };

        let snapshot = Arc::new(pixmap);
        self.cache_snapshot(hwnd, Arc::clone(&snapshot), win_rect);

        self.sync_monitor_bounds();
        self.active = Some(ActiveAnimation {
            mode: LampMode::Minimize,
            snapshot,
            win_rect,
            icon_rect,
            duration_secs: f64::from(duration_ms.clamp(160, 1200)) / 1000.0,
            elapsed_secs: 0.0,
            tension: tension.clamp(0.7, 1.5),
        });

        // Present frame 0 synchronously before minimizing the real window so there is zero flash.
        self.render_current_frame(0.0);
        self.show_overlay();
        win32_apps::minimize_window_immediate(hwnd);
    }

    pub fn start_restore(
        &mut self,
        hwnd: isize,
        icon_rect: (i32, i32, i32, i32),
        title: &str,
        icon: Option<Arc<Pixmap>>,
        duration_ms: i32,
        tension: f64,
    ) {
        if hwnd == 0 || !is_valid_hwnd(hwnd) {
            return;
        }

        self.cancel();
        self.sync_monitor_bounds();

        let (snapshot, win_rect) = if let Some(cached) = self.snapshot_cache.get(&hwnd) {
            (Arc::clone(&cached.0), cached.1)
        } else {
            let bounds = estimate_restored_bounds(hwnd, self.monitor_rect);
            let fallback = self.build_fallback_preview(title, icon.as_deref(), 640, 420);
            (Arc::new(fallback), bounds)
        };

        self.active = Some(ActiveAnimation {
            mode: LampMode::Restore { target_hwnd: hwnd },
            snapshot,
            win_rect,
            icon_rect,
            duration_secs: f64::from(duration_ms.clamp(160, 1200)) / 1000.0,
            elapsed_secs: 0.0,
            tension: tension.clamp(0.7, 1.5),
        });

        self.render_current_frame(1.0);
        self.show_overlay();
    }

    /// Live preview for the Studio "Test Magic Lamp" button: captures `source_hwnd`,
    /// hides it cleanly, genies it into `dock_rect`, pauses briefly, genies it back,
    /// and restores `source_hwnd`.
    pub fn start_live_preview(
        &mut self,
        source_hwnd: isize,
        dock_rect: (i32, i32, i32, i32),
        duration_ms: i32,
        tension: f64,
    ) {
        self.cancel();
        self.sync_monitor_bounds();

        let (snapshot, win_rect) = if source_hwnd != 0 && is_valid_hwnd(source_hwnd) {
            if let Some((pm, rect)) = win32_apps::capture_window_snapshot(source_hwnd) {
                (Arc::new(pm), rect)
            } else {
                let rect = get_window_rect_tuple(source_hwnd)
                    .unwrap_or_else(|| centered_fallback_rect(self.monitor_rect, 920, 620));
                let pm = self.build_fallback_preview("GlassDock Studio", None, 720, 480);
                (Arc::new(pm), rect)
            }
        } else {
            let rect = centered_fallback_rect(self.monitor_rect, 920, 620);
            let pm = self.build_fallback_preview("GlassDock Preview", None, 720, 480);
            (Arc::new(pm), rect)
        };

        let duration_secs = f64::from(duration_ms.clamp(160, 1200)) / 1000.0;
        let tension = tension.clamp(0.7, 1.5);

        self.active = Some(ActiveAnimation {
            mode: LampMode::LivePreviewMinimize { source_hwnd },
            snapshot,
            win_rect,
            icon_rect: dock_rect,
            duration_secs,
            elapsed_secs: 0.0,
            tension,
        });

        // Present frame 0 before hiding source_hwnd so transition is seamless
        self.render_current_frame(0.0);
        self.show_overlay();

        if source_hwnd != 0 && is_valid_hwnd(source_hwnd) {
            unsafe {
                let _ = ShowWindow(HWND(source_hwnd as *mut c_void), SW_HIDE);
            }
            self.hidden_preview_hwnd = Some(source_hwnd);
        }
    }

    /// Advances active Magic Lamp animation by `dt` seconds.
    /// Returns `true` while still animating, `false` once idle.
    pub fn tick(&mut self, dt: f64) -> bool {
        let clamped_dt = dt.clamp(0.0, 0.05);
        let Some(anim) = self.active.as_mut() else {
            return false;
        };

        anim.elapsed_secs += clamped_dt;

        match anim.mode {
            LampMode::Minimize => {
                let raw_t = (anim.elapsed_secs / anim.duration_secs).clamp(0.0, 1.0);
                if raw_t >= 1.0 {
                    self.active = None;
                    self.clear_and_hide();
                    return false;
                }
                self.render_current_frame(raw_t);
                true
            }
            LampMode::Restore { target_hwnd } => {
                let raw_t = (anim.elapsed_secs / anim.duration_secs).clamp(0.0, 1.0);
                if raw_t >= 1.0 {
                    self.active = None;
                    win32_apps::activate_window(target_hwnd);
                    self.clear_and_hide();
                    return false;
                }
                self.render_current_frame(1.0 - raw_t);
                true
            }
            LampMode::LivePreviewMinimize { source_hwnd } => {
                let raw_t = (anim.elapsed_secs / anim.duration_secs).clamp(0.0, 1.0);
                if raw_t >= 1.0 {
                    anim.mode = LampMode::LivePreviewPause { source_hwnd };
                    anim.elapsed_secs = 0.0;
                    self.clear_only();
                    return true;
                }
                self.render_current_frame(raw_t);
                true
            }
            LampMode::LivePreviewPause { source_hwnd } => {
                if anim.elapsed_secs >= 0.34 {
                    anim.mode = LampMode::LivePreviewRestore { source_hwnd };
                    anim.elapsed_secs = 0.0;
                    self.render_current_frame(1.0);
                }
                true
            }
            LampMode::LivePreviewRestore { source_hwnd } => {
                let raw_t = (anim.elapsed_secs / anim.duration_secs).clamp(0.0, 1.0);
                if raw_t >= 1.0 {
                    self.active = None;
                    self.restore_hidden_preview_window(source_hwnd);
                    self.clear_and_hide();
                    return false;
                }
                self.render_current_frame(1.0 - raw_t);
                true
            }
        }
    }

    pub fn cancel(&mut self) {
        if let Some(prev_hwnd) = self.hidden_preview_hwnd.take() {
            self.restore_hidden_preview_window(prev_hwnd);
        }
        if self.active.is_some() || self.visible {
            self.active = None;
            self.clear_and_hide();
        }
    }

    pub fn destroy(&mut self) {
        self.cancel();
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }

    fn restore_hidden_preview_window(&mut self, hwnd: isize) {
        if self.hidden_preview_hwnd == Some(hwnd) {
            self.hidden_preview_hwnd = None;
        }
        if hwnd != 0 && is_valid_hwnd(hwnd) {
            unsafe {
                let _ = ShowWindow(HWND(hwnd as *mut c_void), SW_SHOW);
            }
            win32_apps::activate_window(hwnd);
        }
    }

    fn cache_snapshot(
        &mut self,
        hwnd: isize,
        snapshot: Arc<Pixmap>,
        bounds: (i32, i32, i32, i32),
    ) {
        if self.snapshot_cache.len() >= 24 {
            self.snapshot_cache.retain(|&h, _| is_valid_hwnd(h));
            if self.snapshot_cache.len() >= 24 {
                if let Some(&first_key) = self.snapshot_cache.keys().next() {
                    self.snapshot_cache.remove(&first_key);
                }
            }
        }
        self.snapshot_cache.insert(hwnd, (snapshot, bounds));
    }

    fn sync_monitor_bounds(&mut self) {
        let mon = win32_apps::get_primary_monitor_rect();
        let mon_w = (mon.2 - mon.0).max(1);
        let mon_h = (mon.3 - mon.1).max(1);
        if mon != self.monitor_rect {
            self.monitor_rect = mon;
            self.canvas.resize_if_needed(mon_w as u32, mon_h as u32);
        }
    }

    fn show_overlay(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.visible = true;
    }

    fn clear_only(&mut self) {
        self.canvas.clear();
        if !self.hwnd.is_invalid() {
            let _ = self.surface.present_to_layered_window(
                self.hwnd,
                self.monitor_rect.0,
                self.monitor_rect.1,
                &self.canvas.pixmap,
            );
        }
    }

    fn clear_and_hide(&mut self) {
        self.clear_only();
        if !self.hwnd.is_invalid() && self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = false;
    }

    /// Authentic two-phase macOS Genie cosine S-curve horizontal scanline warp:
    /// - Phase 1 (0% -> 45%): Forms cosine S-curve funnel rails (`0.5 - 0.5 * cos(pi * t)`).
    /// - Phase 2 (12% -> 100%): Slides the captured window through those rails into the Dock icon.
    fn render_current_frame(&mut self, progress: f64) {
        let Some(anim) = &self.active else {
            return;
        };

        let p = progress.clamp(0.0, 1.0);
        let mon_l = f64::from(self.monitor_rect.0);
        let mon_t = f64::from(self.monitor_rect.1);

        let win_left = f64::from(anim.win_rect.0) - mon_l;
        let win_top = f64::from(anim.win_rect.1) - mon_t;
        let win_right = f64::from(anim.win_rect.2) - mon_l;
        let win_bottom = f64::from(anim.win_rect.3) - mon_t;

        let icon_l = f64::from(anim.icon_rect.0) - mon_l;
        let icon_t = f64::from(anim.icon_rect.1) - mon_t;
        let icon_r = f64::from(anim.icon_rect.2) - mon_l;
        let icon_b = f64::from(anim.icon_rect.3) - mon_t;

        let icon_cx = (icon_l + icon_r) * 0.5;
        let icon_half_w = ((icon_r - icon_l) * 0.38).max(10.0);
        let icon_left = icon_cx - icon_half_w;
        let icon_right = icon_cx + icon_half_w;
        let target_y = icon_t + (icon_b - icon_t) * 0.42;

        // Phase 1 (0% -> 45%): Funnel cosine S-curve formation
        let funnel_strength = cosine_s_curve((p / 0.45).clamp(0.0, 1.0));

        // Phase 2 (12% -> 100%): Vertical liquid slide through the curved funnel
        let bottom_slide = cosine_s_curve(((p - 0.12) / 0.60).clamp(0.0, 1.0));
        let top_slide = ease_in_out_cubic(((p - 0.35) / 0.65).clamp(0.0, 1.0));

        let current_top_y = lerp(win_top, target_y, top_slide);
        let current_bottom_y = lerp(win_bottom, target_y, bottom_slide);
        let total_span = (target_y - win_top).abs().max(32.0);
        let funnel_dir = if target_y >= win_top { 1.0 } else { -1.0 };

        let alpha = if p > 0.90 {
            (1.0 - (p - 0.90) / 0.10).clamp(0.0, 1.0)
        } else {
            1.0
        } as f32;

        self.canvas.clear();

        let visible_h = (current_bottom_y - current_top_y).abs();
        if alpha > 0.01 && visible_h > 1.0 {
            let num_slices = ((visible_h / 5.0).round() as usize).clamp(28, 96);
            let src_h = anim.snapshot.height() as f64;
            let collapse_blend = top_slide * top_slide * top_slide;

            for i in 0..num_slices {
                let v0 = (i as f64) / (num_slices as f64);
                let v1 = ((i + 1) as f64) / (num_slices as f64);
                let y0 = lerp(current_top_y, current_bottom_y, v0);
                let y1 = lerp(current_top_y, current_bottom_y, v1);
                let y_mid = 0.5 * (y0 + y1);

                let y_norm = (((y_mid - win_top) * funnel_dir) / total_span).clamp(0.0, 1.0);
                let cosine_s = cosine_s_curve(y_norm);
                let shaped = cosine_s.powf(anim.tension);
                let edge_t = lerp(shaped * funnel_strength, 1.0, collapse_blend);

                let left_x = lerp(win_left, icon_left, edge_t);
                let right_x = lerp(win_right, icon_right, edge_t);
                let dst_w = (right_x - left_x).max(1.0);
                let slice_top = y0.min(y1);
                let slice_h = (y1 - y0).abs().max(1.0) + 0.75;

                let src_y = (v0 * src_h) as f32;
                let src_slice_h = ((v1 - v0) * src_h).max(0.5) as f32;

                self.canvas.draw_pixmap_slice(
                    &anim.snapshot,
                    src_y,
                    src_slice_h,
                    left_x as f32,
                    slice_top as f32,
                    dst_w as f32,
                    slice_h as f32,
                    alpha,
                );
            }
        }

        if !self.hwnd.is_invalid() {
            let _ = self.surface.present_to_layered_window(
                self.hwnd,
                self.monitor_rect.0,
                self.monitor_rect.1,
                &self.canvas.pixmap,
            );
        }
    }

    fn build_fallback_preview(
        &mut self,
        title: &str,
        icon: Option<&Pixmap>,
        w: u32,
        h: u32,
    ) -> Pixmap {
        let mut c = Canvas::new(w, h);
        let wf = w as f32;
        let hf = h as f32;

        c.fill_rounded_rect_gradient_v(
            0.0,
            0.0,
            wf,
            hf,
            18.0,
            Color::rgba(26, 36, 60, 245),
            Color::rgba(11, 16, 29, 250),
        );
        c.stroke_rounded_rect(
            0.5,
            0.5,
            wf - 1.0,
            hf - 1.0,
            18.0,
            1.5,
            Color::rgba(255, 255, 255, 68),
        );

        // Subtle macOS-style titlebar traffic dots
        c.fill_circle(24.0, 22.0, 5.5, Color::rgba(255, 95, 86, 220));
        c.fill_circle(42.0, 22.0, 5.5, Color::rgba(255, 189, 46, 220));
        c.fill_circle(60.0, 22.0, 5.5, Color::rgba(39, 201, 63, 220));

        if let Some(icon_pm) = icon {
            let icon_size = 76.0f32;
            c.draw_pixmap_scaled(
                icon_pm,
                (wf - icon_size) * 0.5,
                hf * 0.5 - icon_size * 0.65,
                icon_size,
                icon_size,
                1.0,
            );
        }

        let label = if title.trim().is_empty() {
            "GlassDock Window"
        } else {
            title.trim()
        };
        let (tw, _) = c.measure_text(&mut self.fonts, label, 20.0, true);
        let tx = ((wf - tw.min(wf - 48.0)) * 0.5).max(24.0);
        let ty = if icon.is_some() {
            hf * 0.5 + 30.0
        } else {
            hf * 0.5 - 12.0
        };
        c.draw_text_ellipsis(
            &mut self.fonts,
            label,
            tx,
            ty,
            wf - 48.0,
            20.0,
            Color::rgba(241, 245, 249, 240),
            true,
        );

        c.pixmap
    }
}

impl Drop for MagicLampOverlay {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn magic_lamp_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn is_valid_hwnd(hwnd: isize) -> bool {
    let h = HWND(hwnd as *mut c_void);
    !h.is_invalid() && unsafe { IsWindow(h).as_bool() }
}

fn get_window_rect_tuple(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let h = HWND(hwnd as *mut c_void);
    if h.is_invalid() {
        return None;
    }
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(h, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
            return Some((r.left, r.top, r.right, r.bottom));
        }
    }
    None
}

fn estimate_restored_bounds(
    hwnd: isize,
    mon: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let h = HWND(hwnd as *mut c_void);
    if !h.is_invalid() {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(h, &mut wp).is_ok() } {
            let r = wp.rcNormalPosition;
            if r.right - r.left >= 120 && r.bottom - r.top >= 80 {
                return (r.left, r.top, r.right, r.bottom);
            }
        }
    }
    centered_fallback_rect(mon, 960, 640)
}

fn centered_fallback_rect(
    mon: (i32, i32, i32, i32),
    w: i32,
    h: i32,
) -> (i32, i32, i32, i32) {
    let mon_w = (mon.2 - mon.0).max(w);
    let mon_h = (mon.3 - mon.1).max(h);
    let left = mon.0 + (mon_w - w) / 2;
    let top = mon.1 + (mon_h - h) / 2;
    (left, top, left + w, top + h)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[inline]
fn ease_in_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_and_fallback_bounds_are_valid() {
        assert!((ease_in_out_cubic(0.0) - 0.0).abs() < 1e-9);
        assert!((ease_in_out_cubic(0.5) - 0.5).abs() < 1e-9);
        assert!((ease_in_out_cubic(1.0) - 1.0).abs() < 1e-9);
        assert!((lerp(10.0, 20.0, 0.25) - 12.5).abs() < 1e-9);

        let rect = centered_fallback_rect((0, 0, 1920, 1080), 960, 640);
        assert_eq!(rect, (480, 220, 1440, 860));
    }
}
