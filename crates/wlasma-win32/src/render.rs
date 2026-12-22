//! Renderizado 32-bit BGRA premultiplicado con SDF anti-aliased y `UpdateLayeredWindow`
//! para bordes redondeados suaves sin dientes de sierra en `LightAero` y `DarkAero`.

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, UpdateLayeredWindow, ULW_ALPHA};

/// Color RGBA independiente de `wlasma-theme` para evitar dependencias circulares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl BarColor {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Convierte el color RGB a `COLORREF` de Win32 (orden BGR).
    pub const fn to_colorref(self) -> COLORREF {
        COLORREF(((self.b as u32) << 16) | ((self.g as u32) << 8) | (self.r as u32))
    }
}

/// Estilo visual activo de la barra AppBar, derivado directamente del paquete de tema KDE Store.
#[derive(Debug, Clone, PartialEq)]
pub struct BarThemeStyle {
    pub title: String,
    pub theme_label: String,
    pub surface_window: BarColor,
    pub surface_button: BarColor,
    pub accent_selection: BarColor,
    pub accent_focus: BarColor,
    pub text_primary: BarColor,
    pub text_secondary: BarColor,
    pub glass_border: BarColor,
    pub glass_tint: BarColor,
    /// Opacidad real del panel (`0.0..=1.0`) leída de `panel-background.svg`.
    pub panel_opacity: f32,
    /// Radio de esquinas de la barra exterior leído del tema (`0.0` para temas rectos).
    pub outer_radius: f32,
    /// Radio de esquinas de las cápsulas internas derivado del radio del tema.
    pub capsule_radius: f32,
    /// Altura física de la barra calculada desde las métricas del tema.
    pub bar_height_px: i32,
    /// Padding interno (desde `hint-*-margin` del tema — nunca hueco externo).
    pub padding_left: i32,
    pub padding_top: i32,
    pub padding_right: i32,
    pub padding_bottom: i32,
    /// Superficie 9-slice RGBA premultiplicada rasterizada por `resvg` desde `panel-background.svg[z]`.
    pub panel_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    /// Sprite 9-slice RGBA premultiplicado desde `widgets/tasks.svg[z]` para el botón "Wlasma".
    pub brand_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    /// Sprite 9-slice RGBA premultiplicado desde `widgets/tasks.svg[z]` para el reloj.
    pub clock_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
}

impl Default for BarThemeStyle {
    fn default() -> Self {
        Self {
            title: "Wlasma".to_string(),
            theme_label: "Default · DarkAero".to_string(),
            surface_window: BarColor::rgb(32, 36, 44),
            surface_button: BarColor::rgb(46, 52, 64),
            accent_selection: BarColor::rgb(61, 174, 233),
            accent_focus: BarColor::rgb(61, 174, 233),
            text_primary: BarColor::rgb(236, 239, 244),
            text_secondary: BarColor::rgb(160, 170, 184),
            glass_border: BarColor::rgba(255, 255, 255, 48),
            glass_tint: BarColor::rgba(22, 26, 34, 224),
            panel_opacity: 0.88,
            outer_radius: 8.0,
            capsule_radius: 6.0,
            bar_height_px: 40,
            padding_left: 8,
            padding_top: 4,
            padding_right: 8,
            padding_bottom: 4,
            panel_rgba_premul: None,
            brand_item_rgba_premul: None,
            clock_item_rgba_premul: None,
        }
    }
}

impl BarThemeStyle {
    /// Alfa principal de la barra tomado directamente de la opacidad del tema.
    pub fn window_alpha(&self) -> u8 {
        (self.panel_opacity.clamp(0.15, 1.0) * 255.0).round() as u8
    }
}

/// Formatea la hora y fecha local del sistema (`HH:MM:SS  DD/MM/YYYY`).
pub(crate) fn format_local_clock() -> String {
    // SAFETY: `GetLocalTime` no tiene precondiciones inseguras y solo rellena `SYSTEMTIME`.
    let st = unsafe { GetLocalTime() };
    format!(
        "{:02}:{:02}:{:02}  {:02}/{:02}/{:04}",
        st.wHour, st.wMinute, st.wSecond, st.wDay, st.wMonth, st.wYear
    )
}

/// Distancia con signo (SDF) de un punto a un rectángulo redondeado.
/// Negativo dentro, 0 en el borde, positivo fuera.
pub(crate) fn rounded_rect_sdf(
    px: f32,
    py: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
) -> f32 {
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let half_w = ((right - left) * 0.5 - radius).max(0.0);
    let half_h = ((bottom - top) * 0.5 - radius).max(0.0);

    let dx = (px - cx).abs() - half_w;
    let dy = (py - cy).abs() - half_h;
    let outside = (dx.max(0.0) * dx.max(0.0) + dy.max(0.0) * dy.max(0.0)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - radius
}

/// Composición Porter-Duff `source-over` sobre un píxel BGRA premultiplicado.
pub(crate) fn blend_over_premul(dst_bgra: u32, r: u8, g: u8, b: u8, alpha: f32) -> u32 {
    let src_a = alpha.clamp(0.0, 1.0);
    if src_a <= 0.0 {
        return dst_bgra;
    }

    let inv_a = 1.0 - src_a;
    let dst_a = ((dst_bgra >> 24) & 0xFF) as f32 / 255.0;
    let dst_r = ((dst_bgra >> 16) & 0xFF) as f32;
    let dst_g = ((dst_bgra >> 8) & 0xFF) as f32;
    let dst_b = (dst_bgra & 0xFF) as f32;

    let out_a = (src_a + dst_a * inv_a).clamp(0.0, 1.0);
    let out_r = (r as f32 * src_a + dst_r * inv_a).round().clamp(0.0, 255.0) as u32;
    let out_g = (g as f32 * src_a + dst_g * inv_a).round().clamp(0.0, 255.0) as u32;
    let out_b = (b as f32 * src_a + dst_b * inv_a).round().clamp(0.0, 255.0) as u32;
    let out_a_u8 = (out_a * 255.0).round().clamp(0.0, 255.0) as u32;

    (out_a_u8 << 24) | (out_r << 16) | (out_g << 8) | out_b
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    fill: BarColor,
    fill_alpha: f32,
    border: Option<(BarColor, f32, f32)>,
) {
    let min_x = (left - 2.0).floor().max(0.0) as i32;
    let max_x = (right + 2.0).ceil().min(width as f32) as i32;
    let min_y = (top - 2.0).floor().max(0.0) as i32;
    let max_y = (bottom + 2.0).ceil().min(height as f32) as i32;

    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        let row_offset = (y * width) as usize;
        for x in min_x..max_x {
            let px = x as f32 + 0.5;
            let sdf = rounded_rect_sdf(px, py, left, top, right, bottom, radius);
            let outer_cov = (0.5 - sdf).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                continue;
            }

            let idx = row_offset + x as usize;
            let mut dst = pixels[idx];

            if fill_alpha > 0.0 {
                dst = blend_over_premul(dst, fill.r, fill.g, fill.b, fill_alpha * outer_cov);
            }

            if let Some((bcol, bwidth, balpha)) = border {
                let inner_cov = (0.5 - (sdf + bwidth)).clamp(0.0, 1.0);
                let ring_cov = (outer_cov - inner_cov).clamp(0.0, 1.0);
                if ring_cov > 0.0 {
                    dst = blend_over_premul(dst, bcol.r, bcol.g, bcol.b, balpha * ring_cov);
                }
            }

            pixels[idx] = dst;
        }
    }
}

fn fill_circle(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    cx: f32,
    cy: f32,
    radius: f32,
    color: BarColor,
    alpha: f32,
) {
    let min_x = (cx - radius - 2.0).floor().max(0.0) as i32;
    let max_x = (cx + radius + 2.0).ceil().min(width as f32) as i32;
    let min_y = (cy - radius - 2.0).floor().max(0.0) as i32;
    let max_y = (cy + radius + 2.0).ceil().min(height as f32) as i32;

    for y in min_y..max_y {
        let dy = (y as f32 + 0.5) - cy;
        let row_offset = (y * width) as usize;
        for x in min_x..max_x {
            let dx = (x as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt() - radius;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                let idx = row_offset + x as usize;
                pixels[idx] =
                    blend_over_premul(pixels[idx], color.r, color.g, color.b, alpha * cov);
            }
        }
    }
}

struct BarLayout {
    brand_left: i32,
    brand_right: i32,
    theme_left: i32,
    theme_right: i32,
    clock_left: i32,
    clock_right: i32,
    pill_top: i32,
    pill_bottom: i32,
}

/// Compone un sprite RGBA premultiplicado sobre el buffer BGRA premultiplicado destino.
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_rgba_premul_over_bgra(
    dst_pixels: &mut [u32],
    dst_w: i32,
    dst_h: i32,
    dst_x: i32,
    dst_y: i32,
    src_w: u32,
    src_h: u32,
    src_rgba: &[u8],
) {
    if src_rgba.len() != (src_w * src_h) as usize * 4 {
        return;
    }

    for sy in 0..src_h as i32 {
        let ty = dst_y + sy;
        if ty < 0 || ty >= dst_h {
            continue;
        }
        for sx in 0..src_w as i32 {
            let tx = dst_x + sx;
            if tx < 0 || tx >= dst_w {
                continue;
            }
            let sidx = ((sy as u32 * src_w + sx as u32) * 4) as usize;
            let sr = src_rgba[sidx] as f32;
            let sg = src_rgba[sidx + 1] as f32;
            let sb = src_rgba[sidx + 2] as f32;
            let sa = src_rgba[sidx + 3] as f32 / 255.0;
            if sa <= 0.0 {
                continue;
            }
            let inv_a = 1.0 - sa;
            let didx = (ty * dst_w + tx) as usize;
            let dst = dst_pixels[didx];
            let da = ((dst >> 24) & 0xFF) as f32 / 255.0;
            let dr = ((dst >> 16) & 0xFF) as f32;
            let dg = ((dst >> 8) & 0xFF) as f32;
            let db = (dst & 0xFF) as f32;

            let out_a = ((sa + da * inv_a).clamp(0.0, 1.0) * 255.0).round() as u32;
            let out_r = (sr + dr * inv_a).round().clamp(0.0, 255.0) as u32;
            let out_g = (sg + dg * inv_a).round().clamp(0.0, 255.0) as u32;
            let out_b = (sb + db * inv_a).round().clamp(0.0, 255.0) as u32;
            dst_pixels[didx] = (out_a << 24) | (out_r << 16) | (out_g << 8) | out_b;
        }
    }
}

/// Anchos deterministas de los botones para rasterizar sprites `tasks.svg[z]` exactos.
pub const BRAND_ITEM_WIDTH_PX: i32 = 104;
pub const CLOCK_ITEM_WIDTH_PX: i32 = 172;

fn compute_layout(width: i32, height: i32, style: &BarThemeStyle) -> BarLayout {
    let pad_l = style.padding_left.clamp(4, 20);
    let pad_r = style.padding_right.clamp(4, 20);
    let pad_t = style.padding_top.clamp(3, 10);
    let pad_b = style.padding_bottom.clamp(3, 10);

    let pill_top = pad_t;
    let pill_bottom = (height - pad_b).max(pill_top + 14);
    let brand_left = pad_l;
    let brand_right = brand_left + BRAND_ITEM_WIDTH_PX;
    let clock_right = (width - pad_r).max(brand_right + 40);
    let clock_left = (clock_right - CLOCK_ITEM_WIDTH_PX).max(brand_right + 16);
    let theme_left = brand_right + 12;
    let theme_right = (clock_left - 12).min(theme_left + 260).max(theme_left + 1);

    BarLayout {
        brand_left,
        brand_right,
        theme_left,
        theme_right,
        clock_left,
        clock_right,
        pill_top,
        pill_bottom,
    }
}

/// Dibuja el fondo 9-slice real del tema (borde a borde, 0 px de hueco) y los controles internos.
pub(crate) fn render_bar_backdrop(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    style: &BarThemeStyle,
) {
    pixels.fill(0);
    if width <= 0 || height <= 0 {
        return;
    }

    let layout = compute_layout(width, height, style);
    let win_alpha = style.panel_opacity.clamp(0.15, 1.0);
    let bar_h = height as f32;
    let outer_r = style.outer_radius.clamp(0.0, bar_h * 0.5);
    let pill_h = (layout.pill_bottom - layout.pill_top) as f32;
    let cap_r = style.capsule_radius.clamp(0.0, pill_h * 0.5);

    // 1. Fondo real del tema (SVG 9-slice de `resvg`) de borde a borde: 0 px de hueco externo.
    let drew_svg = if let Some((svg_w, svg_h, ref rgba)) = style.panel_rgba_premul {
        if svg_w == width as u32
            && svg_h == height as u32
            && rgba.len() == (width * height) as usize * 4
            && rgba.chunks_exact(4).any(|px| px[3] > 0)
        {
            for (dst, src) in pixels.iter_mut().zip(rgba.chunks_exact(4)) {
                let r = src[0] as u32;
                let g = src[1] as u32;
                let b = src[2] as u32;
                let a = src[3] as u32;
                *dst = (a << 24) | (r << 16) | (g << 8) | b;
            }
            true
        } else {
            false
        }
    } else {
        false
    };

    if !drew_svg {
        fill_rounded_rect(
            pixels,
            width,
            height,
            0.0,
            0.0,
            width as f32,
            height as f32,
            outer_r,
            style.surface_window,
            win_alpha,
            Some((style.accent_focus, 1.0, 0.35)),
        );
    }

    // 2. Botón izquierdo: marca "Wlasma" usando `widgets/tasks.svg[z]` real del tema.
    if let Some((sw, sh, ref rgba)) = style.brand_item_rgba_premul {
        blit_rgba_premul_over_bgra(
            pixels,
            width,
            height,
            layout.brand_left,
            layout.pill_top,
            sw,
            sh,
            rgba,
        );
    } else {
        fill_rounded_rect(
            pixels,
            width,
            height,
            layout.brand_left as f32,
            layout.pill_top as f32,
            layout.brand_right as f32,
            layout.pill_bottom as f32,
            cap_r,
            style.surface_button,
            0.55,
            Some((style.accent_focus, 1.0, 0.45)),
        );
    }

    // Indicador circular suave con `accent_selection`.
    let dot_cy = (layout.pill_top + layout.pill_bottom) as f32 * 0.5;
    fill_circle(
        pixels,
        width,
        height,
        (layout.brand_left + 15) as f32,
        dot_cy,
        4.0,
        style.accent_selection,
        1.0,
    );

    // 3. Reloj derecho usando `widgets/tasks.svg[z]` real del tema.
    if let Some((sw, sh, ref rgba)) = style.clock_item_rgba_premul {
        blit_rgba_premul_over_bgra(
            pixels,
            width,
            height,
            layout.clock_left,
            layout.pill_top,
            sw,
            sh,
            rgba,
        );
    } else {
        fill_rounded_rect(
            pixels,
            width,
            height,
            layout.clock_left as f32,
            layout.pill_top as f32,
            layout.clock_right as f32,
            layout.pill_bottom as f32,
            cap_r,
            style.surface_button,
            0.55,
            Some((style.accent_focus, 1.0, 0.40)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn composite_text_aa(
    dst_pixels: &mut [u32],
    mask_pixels: &mut [u32],
    mask_dc: windows::Win32::Graphics::Gdi::HDC,
    width: i32,
    height: i32,
    font: HFONT,
    text: &str,
    mut rect: RECT,
    format: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
    color: BarColor,
) {
    mask_pixels.fill(0);
    let prev_font = SelectObject(mask_dc, font.into());
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(mask_dc, &mut utf16, &mut rect, format);
    let _ = SelectObject(mask_dc, prev_font);

    let min_x = rect.left.clamp(0, width);
    let max_x = rect.right.clamp(0, width);
    let min_y = rect.top.clamp(0, height);
    let max_y = rect.bottom.clamp(0, height);

    for y in min_y..max_y {
        let row = (y * width) as usize;
        for x in min_x..max_x {
            let idx = row + x as usize;
            let cov = ((mask_pixels[idx] >> 8) & 0xFF) as f32 / 255.0;
            if cov > 0.0 {
                dst_pixels[idx] =
                    blend_over_premul(dst_pixels[idx], color.r, color.g, color.b, cov);
            }
        }
    }
}

/// Renderiza la barra en una superficie 32-bit BGRA premultiplicada y la presenta con `UpdateLayeredWindow`.
pub(crate) fn update_bar_layer(hwnd: HWND, style: &BarThemeStyle) {
    let mut win_rect = RECT::default();
    // SAFETY: `hwnd` es la ventana activa de `AppBarWindow`.
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return;
    }

    let width = (win_rect.right - win_rect.left).max(1);
    let height = (win_rect.bottom - win_rect.top).max(1);
    let pixel_count = (width * height) as usize;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    // SAFETY: Creación de dos DIBSections top-down de 32 bits (superficie + máscara de texto AA).
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        let mask_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() || mask_dc.is_invalid() {
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            if !mask_dc.is_invalid() {
                let _ = DeleteDC(mask_dc);
            }
            return;
        }

        let mut dst_bits: *mut c_void = std::ptr::null_mut();
        let mut mask_bits: *mut c_void = std::ptr::null_mut();
        let Ok(dst_bmp) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut dst_bits, None, 0)
        else {
            let _ = DeleteDC(mask_dc);
            let _ = DeleteDC(mem_dc);
            return;
        };
        let Ok(mask_bmp) =
            CreateDIBSection(Some(mask_dc), &bmi, DIB_RGB_COLORS, &mut mask_bits, None, 0)
        else {
            let _ = DeleteObject(dst_bmp.into());
            let _ = DeleteDC(mask_dc);
            let _ = DeleteDC(mem_dc);
            return;
        };

        let prev_dst = SelectObject(mem_dc, dst_bmp.into());
        let prev_mask = SelectObject(mask_dc, mask_bmp.into());

        if !dst_bits.is_null() && !mask_bits.is_null() {
            let dst_pixels = std::slice::from_raw_parts_mut(dst_bits as *mut u32, pixel_count);
            let mask_pixels = std::slice::from_raw_parts_mut(mask_bits as *mut u32, pixel_count);

            render_bar_backdrop(dst_pixels, width, height, style);

            let _ = SetBkMode(mask_dc, TRANSPARENT);
            let _ = SetTextColor(mask_dc, COLORREF(0x00FF_FFFF));

            let font_bold = CreateFontW(
                -13,
                0,
                0,
                0,
                FW_SEMIBOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                w!("Segoe UI"),
            );
            let font_regular = CreateFontW(
                -12,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                w!("Segoe UI"),
            );

            let layout = compute_layout(width, height, style);

            composite_text_aa(
                dst_pixels,
                mask_pixels,
                mask_dc,
                width,
                height,
                font_bold,
                &style.title,
                RECT {
                    left: layout.brand_left + 26,
                    top: layout.pill_top,
                    right: layout.brand_right - 6,
                    bottom: layout.pill_bottom,
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                style.text_primary,
            );

            if layout.theme_right > layout.theme_left + 24 {
                composite_text_aa(
                    dst_pixels,
                    mask_pixels,
                    mask_dc,
                    width,
                    height,
                    font_regular,
                    &style.theme_label,
                    RECT {
                        left: layout.theme_left + 10,
                        top: layout.pill_top,
                        right: layout.theme_right - 10,
                        bottom: layout.pill_bottom,
                    },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    style.text_secondary,
                );
            }

            let clock_text = format_local_clock();
            composite_text_aa(
                dst_pixels,
                mask_pixels,
                mask_dc,
                width,
                height,
                font_bold,
                &clock_text,
                RECT {
                    left: layout.clock_left,
                    top: layout.pill_top,
                    right: layout.clock_right,
                    bottom: layout.pill_bottom,
                },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                style.text_primary,
            );

            let _ = DeleteObject(font_bold.into());
            let _ = DeleteObject(font_regular.into());

            let pt_dst = POINT {
                x: win_rect.left,
                y: win_rect.top,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let size = SIZE {
                cx: width,
                cy: height,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }

        let _ = SelectObject(mask_dc, prev_mask);
        let _ = SelectObject(mem_dc, prev_dst);
        let _ = DeleteObject(mask_bmp.into());
        let _ = DeleteObject(dst_bmp.into());
        let _ = DeleteDC(mask_dc);
        let _ = DeleteDC(mem_dc);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        blit_rgba_premul_over_bgra, format_local_clock, render_bar_backdrop, rounded_rect_sdf,
        BarColor, BarThemeStyle,
    };

    #[test]
    fn blits_rgba_premul_over_bgra() {
        let mut dst = vec![0xFF00_0000u32; 4 * 4];
        let src = vec![128, 0, 0, 128]; // rojo 50% premultiplicado
        blit_rgba_premul_over_bgra(&mut dst, 4, 4, 1, 1, 1, 1, &src);
        let px = dst[5];
        assert_eq!((px >> 24) & 0xFF, 255);
        assert!(((px >> 16) & 0xFF) > 120);
    }

    #[test]
    fn converts_rgb_to_bgr_colorref() {
        let color = BarColor::rgb(0x12, 0x34, 0x56);
        assert_eq!(color.to_colorref().0, 0x0056_3412);
    }

    #[test]
    fn uses_theme_panel_opacity_directly() {
        let mut style = BarThemeStyle::default();
        style.panel_opacity = 0.76;
        assert_eq!(style.window_alpha(), 194);
        style.panel_opacity = 1.0;
        assert_eq!(style.window_alpha(), 255);
    }

    #[test]
    fn formats_non_empty_local_clock() {
        let clock = format_local_clock();
        assert!(clock.contains(':'));
        assert!(clock.contains('/'));
    }

    #[test]
    fn sdf_rounded_corners_are_transparent_and_antialiased() {
        assert!(rounded_rect_sdf(100.0, 20.0, 6.0, 2.0, 400.0, 38.0, 10.0) < 0.0);
        assert!(rounded_rect_sdf(0.0, 0.0, 6.0, 2.0, 400.0, 38.0, 10.0) > 0.0);

        let w = 420;
        let h = 40;
        let mut pixels = vec![0u32; (w * h) as usize];
        render_bar_backdrop(&mut pixels, w, h, &BarThemeStyle::default());

        assert_eq!(pixels[0] >> 24, 0, "esquina superior izquierda debe ser transparente");
        let center_alpha = pixels[(h as usize / 2) * w as usize + (w as usize / 2)] >> 24;
        assert!(center_alpha > 0, "centro de la barra debe ser visible");
        assert!(
            pixels.iter().any(|p| {
                let a = p >> 24;
                a > 0 && a < 200
            }),
            "debe haber píxeles anti-aliased intermedios en los bordes redondeados"
        );
    }
}
