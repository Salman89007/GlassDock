use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point, SpreadMode, Stroke, Transform,
};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    #[allow(dead_code)]
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn from_hex(hex: &str, a: u8) -> Self {
        let (r, g, b) = crate::settings::parse_hex_rgb(hex);
        Self { r, g, b, a }
    }

    pub fn to_tiny_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.r, self.g, self.b, self.a)
    }
}

#[derive(Hash, PartialEq, Eq)]
struct GlyphKey {
    bold: bool,
    size_tenths: u16,
    ch: char,
}

pub struct FontCache {
    regular: Option<Font>,
    bold: Option<Font>,
    glyphs: HashMap<GlyphKey, (Metrics, Vec<u8>)>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self::new()
    }
}

impl FontCache {
    pub fn new() -> Self {
        let regular = load_font_from_candidates(&[
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            r"C:\Windows\Fonts\tahoma.ttf",
        ]);
        let bold = load_font_from_candidates(&[
            r"C:\Windows\Fonts\segoeuib.ttf",
            r"C:\Windows\Fonts\arialbd.ttf",
            r"C:\Windows\Fonts\tahomabd.ttf",
        ]);

        Self {
            regular,
            bold,
            glyphs: HashMap::with_capacity(512),
        }
    }

    pub fn font(&self, bold: bool) -> Option<&Font> {
        if bold {
            self.bold.as_ref().or(self.regular.as_ref())
        } else {
            self.regular.as_ref().or(self.bold.as_ref())
        }
    }

    pub fn measure_text(&mut self, text: &str, size_px: f32, bold: bool) -> (f32, f32) {
        let size = size_px.max(4.0);
        let Some(font) = self.font(bold) else {
            return (text.chars().count() as f32 * size * 0.55, size * 1.25);
        };
        let line_height = font
            .horizontal_line_metrics(size)
            .map(|m| m.new_line_size)
            .unwrap_or(size * 1.25);

        let mut width = 0.0f32;
        for ch in text.chars() {
            let m = font.metrics(ch, size);
            width += m.advance_width;
        }
        (width, line_height)
    }

    fn rasterize_cached(&mut self, ch: char, size_px: f32, bold: bool) -> Option<(Metrics, &[u8])> {
        let size = size_px.max(4.0);
        let size_tenths = (size * 10.0).round().clamp(40.0, 4000.0) as u16;
        let key = GlyphKey {
            bold,
            size_tenths,
            ch,
        };

        if !self.glyphs.contains_key(&key) {
            // Keep glyph cache bounded so long-running sessions stay tiny in RAM
            if self.glyphs.len() > 2048 {
                self.glyphs.clear();
            }
            let font = if bold {
                self.bold.as_ref().or(self.regular.as_ref())?
            } else {
                self.regular.as_ref().or(self.bold.as_ref())?
            };
            let (metrics, bitmap) = font.rasterize(ch, size);
            self.glyphs.insert(
                GlyphKey {
                    bold,
                    size_tenths,
                    ch,
                },
                (metrics, bitmap),
            );
        }

        let key_lookup = GlyphKey {
            bold,
            size_tenths,
            ch,
        };
        self.glyphs
            .get(&key_lookup)
            .map(|(m, buf)| (*m, buf.as_slice()))
    }
}

fn load_font_from_candidates(paths: &[&str]) -> Option<Font> {
    for path in paths {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
                return Some(font);
            }
        }
    }
    None
}

pub struct Canvas {
    pub pixmap: Pixmap,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let pixmap = Pixmap::new(w, h).expect("valid positive pixmap dimensions");
        Self { pixmap }
    }

    pub fn resize_if_needed(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.pixmap.width() != w || self.pixmap.height() != h {
            if let Some(pm) = Pixmap::new(w, h) {
                self.pixmap = pm;
            }
        }
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    #[allow(dead_code)]
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Clears the entire canvas to 100% transparent (RGBA = 0,0,0,0).
    pub fn clear(&mut self) {
        self.pixmap.data_mut().fill(0);
    }

    pub fn fill_color(&mut self, color: Color) {
        self.pixmap.fill(color.to_tiny_skia());
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        if w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        self.pixmap
            .fill_rect(rect, &paint, Transform::identity(), None);
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Color,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a == 0 {
            return;
        }
        let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        stroke_width: f32,
        color: Color,
    ) {
        if w <= 0.0 || h <= 0.0 || stroke_width <= 0.0 || color.a == 0 {
            return;
        }
        let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        let stroke = Stroke {
            width: stroke_width,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect_gradient_v(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top: Color,
        bottom: Color,
    ) {
        self.fill_rounded_rect_gradient(
            x,
            y,
            w,
            h,
            radius,
            Point::from_xy(x, y),
            Point::from_xy(x, y + h),
            top,
            bottom,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect_gradient_h(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        left: Color,
        right: Color,
    ) {
        self.fill_rounded_rect_gradient(
            x,
            y,
            w,
            h,
            radius,
            Point::from_xy(x, y),
            Point::from_xy(x + w, y),
            left,
            right,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_rounded_rect_gradient_diag(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        start: Color,
        end: Color,
    ) {
        self.fill_rounded_rect_gradient(
            x,
            y,
            w,
            h,
            radius,
            Point::from_xy(x, y),
            Point::from_xy(x + w, y + h),
            start,
            end,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rounded_rect_gradient(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        p0: Point,
        p1: Point,
        c0: Color,
        c1: Color,
    ) {
        if w <= 0.0 || h <= 0.0 || (c0.a == 0 && c1.a == 0) {
            return;
        }
        let Some(path) = build_rounded_rect_path(x, y, w, h, radius) else {
            return;
        };
        let stops = vec![
            GradientStop::new(0.0, c0.to_tiny_skia()),
            GradientStop::new(1.0, c1.to_tiny_skia()),
        ];
        let Some(shader) = LinearGradient::new(p0, p1, stops, SpreadMode::Pad, Transform::identity())
        else {
            self.fill_rounded_rect(x, y, w, h, radius, c0);
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Color) {
        if radius <= 0.0 || color.a == 0 {
            return;
        }
        let Some(path) = PathBuilder::from_circle(cx, cy, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        self.pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    pub fn stroke_circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        stroke_width: f32,
        color: Color,
    ) {
        if radius <= 0.0 || stroke_width <= 0.0 || color.a == 0 {
            return;
        }
        let Some(path) = PathBuilder::from_circle(cx, cy, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        let stroke = Stroke {
            width: stroke_width,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn draw_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stroke_width: f32,
        color: Color,
    ) {
        if stroke_width <= 0.0 || color.a == 0 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        let Some(path) = pb.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color.to_tiny_skia());
        let stroke = Stroke {
            width: stroke_width,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    pub fn measure_text(
        &self,
        fonts: &mut FontCache,
        text: &str,
        size_px: f32,
        bold: bool,
    ) -> (f32, f32) {
        fonts.measure_text(text, size_px, bold)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: f32,
        y: f32,
        size_px: f32,
        color: Color,
        bold: bool,
    ) -> f32 {
        if text.is_empty() || color.a == 0 {
            return 0.0;
        }
        let size = size_px.max(4.0);
        let ascent = fonts
            .font(bold)
            .and_then(|f| f.horizontal_line_metrics(size))
            .map(|m| m.ascent)
            .unwrap_or(size * 0.82);

        let baseline_y = y + ascent;
        let canvas_w = self.pixmap.width() as i32;
        let canvas_h = self.pixmap.height() as i32;
        let pixels = self.pixmap.data_mut();

        let mut cursor_x = x;
        for ch in text.chars() {
            let Some((metrics, bitmap)) = fonts.rasterize_cached(ch, size, bold) else {
                cursor_x += size * 0.5;
                continue;
            };

            if metrics.width > 0 && metrics.height > 0 {
                let gx0 = (cursor_x + metrics.xmin as f32).round() as i32;
                let gy0 = (baseline_y - metrics.height as f32 - metrics.ymin as f32).round() as i32;

                for row in 0..metrics.height {
                    let dy = gy0 + row as i32;
                    if dy < 0 || dy >= canvas_h {
                        continue;
                    }
                    let src_row = row * metrics.width;
                    let dst_row = (dy as usize) * (canvas_w as usize);

                    for col in 0..metrics.width {
                        let dx = gx0 + col as i32;
                        if dx < 0 || dx >= canvas_w {
                            continue;
                        }
                        let cov = bitmap[src_row + col];
                        if cov == 0 {
                            continue;
                        }
                        let eff_a = ((u32::from(color.a) * u32::from(cov) + 127) / 255) as u8;
                        if eff_a == 0 {
                            continue;
                        }
                        let idx = (dst_row + dx as usize) * 4;
                        blend_premul_pixel(&mut pixels[idx..idx + 4], color.r, color.g, color.b, eff_a);
                    }
                }
            }

            cursor_x += metrics.advance_width;
        }

        cursor_x - x
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_ellipsis(
        &mut self,
        fonts: &mut FontCache,
        text: &str,
        x: f32,
        y: f32,
        max_width: f32,
        size_px: f32,
        color: Color,
        bold: bool,
    ) -> f32 {
        if text.is_empty() || max_width <= 0.0 || color.a == 0 {
            return 0.0;
        }
        let (full_w, _) = fonts.measure_text(text, size_px, bold);
        if full_w <= max_width {
            return self.draw_text(fonts, text, x, y, size_px, color, bold);
        }

        let ellipsis = "...";
        let (ell_w, _) = fonts.measure_text(ellipsis, size_px, bold);
        let budget = (max_width - ell_w).max(0.0);

        let mut truncated = String::new();
        let mut used = 0.0f32;
        for ch in text.chars() {
            let mut tmp = [0u8; 4];
            let s = ch.encode_utf8(&mut tmp);
            let (cw, _) = fonts.measure_text(s, size_px, bold);
            if used + cw > budget {
                break;
            }
            used += cw;
            truncated.push(ch);
        }
        truncated.push_str(ellipsis);
        self.draw_text(fonts, &truncated, x, y, size_px, color, bold)
    }

    pub fn draw_pixmap_scaled(
        &mut self,
        src: &Pixmap,
        dst_x: f32,
        dst_y: f32,
        dst_w: f32,
        dst_h: f32,
        alpha: f32,
    ) {
        if dst_w <= 0.5 || dst_h <= 0.5 || alpha <= 0.001 {
            return;
        }
        let sw = src.width() as f32;
        let sh = src.height() as f32;
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        let sx = dst_w / sw;
        let sy = dst_h / sh;
        let transform = Transform::from_scale(sx, sy).post_translate(dst_x, dst_y);
        let paint = PixmapPaint {
            opacity: alpha.clamp(0.0, 1.0),
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        self.pixmap
            .draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
    }

    /// Draws a horizontal strip of `src` (in source pixel coordinates `src_y..src_y+src_h`)
    /// mapped smoothly into `(dst_x, dst_y, dst_w, dst_h)` with bilinear filtering.
    /// Ideal for Magic Lamp Genie scanline warping.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_pixmap_slice(
        &mut self,
        src: &Pixmap,
        src_y: f32,
        src_h: f32,
        dst_x: f32,
        dst_y: f32,
        dst_w: f32,
        dst_h: f32,
        alpha: f32,
    ) {
        if dst_w <= 0.5 || dst_h <= 0.25 || src_h <= 0.25 || alpha <= 0.001 {
            return;
        }
        let sw = src.width() as f32;
        let sh = src.height() as f32;
        if sw <= 0.0 || sh <= 0.0 {
            return;
        }
        let clamped_sy = src_y.clamp(0.0, sh - 1.0);
        let clamped_sh = src_h.min(sh - clamped_sy).max(0.25);

        let scale_x = dst_w / sw;
        let scale_y = dst_h / clamped_sh;
        let transform = Transform::from_translate(0.0, -clamped_sy)
            .post_scale(scale_x, scale_y)
            .post_translate(dst_x, dst_y);

        let Some(clip_rect) = tiny_skia::Rect::from_xywh(dst_x, dst_y, dst_w, dst_h) else {
            return;
        };
        let mut paint = Paint {
            shader: tiny_skia::Pattern::new(
                src.as_ref(),
                SpreadMode::Pad,
                FilterQuality::Bilinear,
                alpha.clamp(0.0, 1.0),
                transform,
            ),
            anti_alias: false,
            ..Default::default()
        };
        paint.blend_mode = tiny_skia::BlendMode::SourceOver;
        self.pixmap
            .fill_rect(clip_rect, &paint, Transform::identity(), None);
    }
}

#[inline]
fn blend_premul_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: u8) {
    let sa32 = u32::from(sa);
    let sr_p = (u32::from(sr) * sa32 + 127) / 255;
    let sg_p = (u32::from(sg) * sa32 + 127) / 255;
    let sb_p = (u32::from(sb) * sa32 + 127) / 255;

    let inv_a = 255 - sa32;
    let out_r = sr_p + (u32::from(dst[0]) * inv_a + 127) / 255;
    let out_g = sg_p + (u32::from(dst[1]) * inv_a + 127) / 255;
    let out_b = sb_p + (u32::from(dst[2]) * inv_a + 127) / 255;
    let out_a = sa32 + (u32::from(dst[3]) * inv_a + 127) / 255;

    dst[0] = out_r.min(255) as u8;
    dst[1] = out_g.min(255) as u8;
    dst[2] = out_b.min(255) as u8;
    dst[3] = out_a.min(255) as u8;
}

fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let mut pb = PathBuilder::new();
    if r <= 0.01 {
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.close();
        return pb.finish();
    }

    // Cubic Bezier approximation for 90-degree circular arcs
    const KAPPA: f32 = 0.552_284_8;
    let k = r * KAPPA;
    let right = x + w;
    let bottom = y + h;

    pb.move_to(x + r, y);
    pb.line_to(right - r, y);
    pb.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    pb.line_to(right, bottom - r);
    pb.cubic_to(right, bottom - r + k, right - r + k, bottom, right - r, bottom);
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Owns a 32-bit top-down premultiplied BGRA DIB section + memory HDC for zero-leak,
/// zero-artifact presentation via `UpdateLayeredWindow` (`ULW_ALPHA` + `AC_SRC_ALPHA`)
/// or `BitBlt` for opaque Win32 windows.
pub struct LayeredSurface {
    hdc_mem: HDC,
    hbitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Default for LayeredSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl LayeredSurface {
    pub fn new() -> Self {
        Self {
            hdc_mem: HDC::default(),
            hbitmap: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
        }
    }

    pub fn resize_if_needed(&mut self, width: i32, height: i32) -> bool {
        let w = width.max(1);
        let h = height.max(1);
        if self.width == w && self.height == h && !self.bits.is_null() && !self.hdc_mem.is_invalid()
        {
            return true;
        }

        self.release_gdi();

        unsafe {
            let hdc_mem = CreateCompatibleDC(HDC::default());
            if hdc_mem.is_invalid() {
                return false;
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbitmap = match CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            ) {
                Ok(bmp) if !bmp.is_invalid() && !bits.is_null() => bmp,
                _ => {
                    let _ = DeleteDC(hdc_mem);
                    return false;
                }
            };

            let old_obj = SelectObject(hdc_mem, HGDIOBJ(hbitmap.0));
            self.hdc_mem = hdc_mem;
            self.hbitmap = hbitmap;
            self.old_obj = old_obj;
            self.bits = bits.cast::<u8>();
            self.width = w;
            self.height = h;
            true
        }
    }

    /// Converts premultiplied RGBA `pixmap` directly into top-down premultiplied BGRA DIB bits
    /// and presents atomically via `UpdateLayeredWindow` (`ULW_ALPHA` + `AC_SRC_ALPHA`).
    /// Alpha=0 pixels are 100% invisible and 100% OS click-through.
    pub fn present_to_layered_window(
        &mut self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        pixmap: &Pixmap,
    ) -> bool {
        let w = pixmap.width() as i32;
        let h = pixmap.height() as i32;
        if w <= 0 || h <= 0 || !self.resize_if_needed(w, h) {
            return false;
        }

        let src = pixmap.data();
        let byte_len = (w as usize) * (h as usize) * 4;
        if src.len() < byte_len {
            return false;
        }

        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, byte_len);
            rgba_to_bgra_inplace(src, dst);

            let pt_dst = POINT {
                x: screen_x,
                y: screen_y,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let size = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.hdc_mem,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok()
        }
    }

    /// Presents `pixmap` onto an opaque window's `WM_PAINT` HDC via flicker-free `BitBlt`.
    pub fn present_to_opaque_hdc(&mut self, hdc: HDC, pixmap: &Pixmap) -> bool {
        let w = pixmap.width() as i32;
        let h = pixmap.height() as i32;
        if w <= 0 || h <= 0 || !self.resize_if_needed(w, h) {
            return false;
        }

        let src = pixmap.data();
        let byte_len = (w as usize) * (h as usize) * 4;
        if src.len() < byte_len {
            return false;
        }

        unsafe {
            let dst = std::slice::from_raw_parts_mut(self.bits, byte_len);
            rgba_to_bgra_inplace(src, dst);
            BitBlt(hdc, 0, 0, w, h, self.hdc_mem, 0, 0, SRCCOPY).is_ok()
        }
    }

    fn release_gdi(&mut self) {
        unsafe {
            if !self.hdc_mem.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.hdc_mem, self.old_obj);
                    self.old_obj = HGDIOBJ::default();
                }
                if !self.hbitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.hbitmap.0));
                    self.hbitmap = HBITMAP::default();
                }
                let _ = DeleteDC(self.hdc_mem);
                self.hdc_mem = HDC::default();
            } else if !self.hbitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.hbitmap.0));
                self.hbitmap = HBITMAP::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        self.release_gdi();
    }
}

#[inline]
fn rgba_to_bgra_inplace(src: &[u8], dst: &mut [u8]) {
    let (src_px, _) = src.as_chunks::<4>();
    let (dst_px, _) = dst.as_chunks_mut::<4>();
    for (s, d) in src_px.iter().zip(dst_px.iter_mut()) {
        d[0] = s[2]; // B
        d[1] = s[1]; // G
        d[2] = s[0]; // R
        d[3] = s[3]; // A
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_clear_is_fully_transparent() {
        let mut c = Canvas::new(32, 32);
        c.fill_rounded_rect(4.0, 4.0, 24.0, 24.0, 6.0, Color::rgba(91, 140, 255, 255));
        assert!(c.pixmap.data().iter().any(|&b| b != 0));
        c.clear();
        assert!(c.pixmap.data().iter().all(|&b| b == 0));
    }

    #[test]
    fn rgba_to_bgra_swaps_r_and_b_preserving_alpha() {
        let src = [10u8, 20, 30, 128, 255, 0, 128, 255];
        let mut dst = [0u8; 8];
        rgba_to_bgra_inplace(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 128, 128, 0, 255, 255]);
    }
}
