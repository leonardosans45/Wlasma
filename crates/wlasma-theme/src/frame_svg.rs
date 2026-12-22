//! Rasterizador 9-slice (`FrameSvg`) de `widgets/panel-background.svg[z]` y `widgets/tasks.svg[z]`
//! usando `resvg`.
//!
//! Soporta `FrameBorders` para renderizar tanto barras acopladas de borde a borde
//! (`ONLY_BOTTOM` / `ONLY_TOP`, sin recortes de esquina ni huecos) como modo Dock flotante
//! y botones de tareas (`ALL`).

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Node, Options, Tree};

use crate::aero::AeroPaletteTokens;
use crate::color::RgbaColor;

/// Borde de pantalla para seleccionar el prefijo direccional de Plasma (`north-` / `south-`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelEdge {
    Top,
    Bottom,
}

/// Bordes activos de un `FrameSvg` 9-slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameBorders {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl FrameBorders {
    /// Las 9 piezas completas (modo Dock flotante y botones `tasks.svg[z]`).
    pub const ALL: Self = Self {
        top: true,
        bottom: true,
        left: true,
        right: true,
    };

    /// Solo borde inferior (panel acoplado en el borde superior de pantalla).
    pub const ONLY_BOTTOM: Self = Self {
        top: false,
        bottom: true,
        left: false,
        right: false,
    };

    /// Solo borde superior (panel acoplado en el borde inferior de pantalla).
    pub const ONLY_TOP: Self = Self {
        top: true,
        bottom: false,
        left: false,
        right: false,
    };
}

/// Inyecta o reemplaza `<style id="current-color-scheme">` con los colores reales del tema.
pub fn inject_color_scheme_css(
    svg_xml: &str,
    tokens: &AeroPaletteTokens,
    default_current_color: RgbaColor,
) -> String {
    let default_hex = default_current_color.to_hex();
    let css = format!(
        r#"<style type="text/css" id="current-color-scheme">
svg {{ color: {default_hex}; }}
.ColorScheme-Background {{ color: {bg}; stop-color: {bg}; }}
.ColorScheme-Text {{ color: {fg}; stop-color: {fg}; }}
.ColorScheme-Highlight {{ color: {sel}; stop-color: {sel}; }}
.ColorScheme-ButtonBackground {{ color: {btn}; stop-color: {btn}; }}
.ColorScheme-ButtonText {{ color: {fg}; stop-color: {fg}; }}
.ColorScheme-ButtonFocus {{ color: {focus}; stop-color: {focus}; }}
.ColorScheme-ButtonHover {{ color: {hover}; stop-color: {hover}; }}
.ColorScheme-ViewBackground {{ color: {view}; stop-color: {view}; }}
.ColorScheme-ViewText {{ color: {fg}; stop-color: {fg}; }}
</style>"#,
        bg = tokens.surface_window.to_hex(),
        fg = tokens.text_primary.to_hex(),
        sel = tokens.accent_selection.to_hex(),
        btn = tokens.surface_button.to_hex(),
        focus = tokens.accent_focus.to_hex(),
        hover = tokens.accent_hover.to_hex(),
        view = tokens.surface_view.to_hex(),
    );

    let result = if let Some(pos) = svg_xml.find("id=\"current-color-scheme\"") {
        if let Some(start) = svg_xml[..pos].rfind("<style") {
            let after_start = &svg_xml[start..];
            if let Some(close_rel) = after_start.find("</style>") {
                let end = start + close_rel + "</style>".len();
                format!("{}{}{}", &svg_xml[..start], css, &svg_xml[end..])
            } else if let Some(self_close_rel) = after_start.find("/>") {
                let end = start + self_close_rel + 2;
                format!("{}{}{}", &svg_xml[..start], css, &svg_xml[end..])
            } else {
                svg_xml.to_string()
            }
        } else {
            svg_xml.to_string()
        }
    } else if let Some(defs_pos) = svg_xml.find("<defs") {
        if let Some(gt_rel) = svg_xml[defs_pos..].find('>') {
            let insert_at = defs_pos + gt_rel + 1;
            format!("{}{}{}", &svg_xml[..insert_at], css, &svg_xml[insert_at..])
        } else {
            svg_xml.to_string()
        }
    } else if let Some(svg_pos) = svg_xml.find("<svg") {
        if let Some(gt_rel) = svg_xml[svg_pos..].find('>') {
            let insert_at = svg_pos + gt_rel + 1;
            format!(
                "{}<defs>{}</defs>{}",
                &svg_xml[..insert_at],
                css,
                &svg_xml[insert_at..]
            )
        } else {
            svg_xml.to_string()
        }
    } else {
        svg_xml.to_string()
    };

    // `usvg` puede omitir `currentColor` en ciertos SVG de Plasma; lo resolvemos al color real del tema.
    result
        .replace("fill=\"currentColor\"", &format!("fill=\"{default_hex}\""))
        .replace("fill:currentColor", &format!("fill:{default_hex}"))
        .replace(
            "stop-color=\"currentColor\"",
            &format!("stop-color=\"{default_hex}\""),
        )
        .replace(
            "stop-color:currentColor",
            &format!("stop-color:{default_hex}"),
        )
}

/// Renderizador genérico 9-slice a buffer RGBA premultiplicado.
pub fn render_9slice_rgba(
    svg_xml: &str,
    tokens: &AeroPaletteTokens,
    default_current_color: RgbaColor,
    prefixes: &[&str],
    borders: FrameBorders,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }

    let patched = inject_color_scheme_css(svg_xml, tokens, default_current_color);
    let tree = Tree::from_str(&patched, &Options::default()).ok()?;

    let prefix = prefixes
        .iter()
        .copied()
        .find(|p| tree.node_by_id(&format!("{p}center")).is_some())?;

    let tl = tree.node_by_id(&format!("{prefix}topleft"));
    let t = tree.node_by_id(&format!("{prefix}top"));
    let tr = tree.node_by_id(&format!("{prefix}topright"));
    let l = tree.node_by_id(&format!("{prefix}left"));
    let c = tree.node_by_id(&format!("{prefix}center"))?;
    let r = tree.node_by_id(&format!("{prefix}right"));
    let bl = tree.node_by_id(&format!("{prefix}bottomleft"));
    let b = tree.node_by_id(&format!("{prefix}bottom"));
    let br = tree.node_by_id(&format!("{prefix}bottomright"));

    let mut left_w = if borders.left {
        node_width(l)
            .or_else(|| node_width(tl))
            .or_else(|| node_width(bl))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let mut right_w = if borders.right {
        node_width(r)
            .or_else(|| node_width(tr))
            .or_else(|| node_width(br))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let mut top_h = if borders.top {
        node_height(t)
            .or_else(|| node_height(tl))
            .or_else(|| node_height(tr))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let mut bottom_h = if borders.bottom {
        node_height(b)
            .or_else(|| node_height(bl))
            .or_else(|| node_height(br))
            .unwrap_or(0.0)
    } else {
        0.0
    };

    let wf = width as f32;
    let hf = height as f32;

    if left_w + right_w > wf && (left_w + right_w) > 0.0 {
        let s = wf / (left_w + right_w);
        left_w *= s;
        right_w *= s;
    }
    if top_h + bottom_h > hf && (top_h + bottom_h) > 0.0 {
        let s = hf / (top_h + bottom_h);
        top_h *= s;
        bottom_h *= s;
    }

    let center_w = (wf - left_w - right_w).max(0.0);
    let center_h = (hf - top_h - bottom_h).max(0.0);

    let mut pixmap = Pixmap::new(width, height)?;

    draw_slice(&mut pixmap, Some(c), left_w, top_h, center_w, center_h);
    if borders.top {
        draw_slice(&mut pixmap, t, left_w, 0.0, center_w, top_h);
    }
    if borders.bottom {
        draw_slice(&mut pixmap, b, left_w, top_h + center_h, center_w, bottom_h);
    }
    if borders.left {
        draw_slice(&mut pixmap, l, 0.0, top_h, left_w, center_h);
    }
    if borders.right {
        draw_slice(&mut pixmap, r, left_w + center_w, top_h, right_w, center_h);
    }
    if borders.top && borders.left {
        draw_slice(&mut pixmap, tl, 0.0, 0.0, left_w, top_h);
    }
    if borders.top && borders.right {
        draw_slice(&mut pixmap, tr, left_w + center_w, 0.0, right_w, top_h);
    }
    if borders.bottom && borders.left {
        draw_slice(&mut pixmap, bl, 0.0, top_h + center_h, left_w, bottom_h);
    }
    if borders.bottom && borders.right {
        draw_slice(
            &mut pixmap,
            br,
            left_w + center_w,
            top_h + center_h,
            right_w,
            bottom_h,
        );
    }

    Some(pixmap.take())
}

/// Renderiza `widgets/panel-background.svg[z]` respetando los bordes activos (`FrameBorders`).
pub fn render_panel_9slice_rgba(
    svg_xml: &str,
    tokens: &AeroPaletteTokens,
    edge: PanelEdge,
    borders: FrameBorders,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    let prefixes: &[&str] = match edge {
        PanelEdge::Top => &["north-", ""],
        PanelEdge::Bottom => &["south-", ""],
    };
    render_9slice_rgba(
        svg_xml,
        tokens,
        tokens.surface_window,
        prefixes,
        borders,
        width,
        height,
    )
}

/// Renderiza un botón/ítem desde `widgets/tasks.svg[z]` con las 9 piezas (`FrameBorders::ALL`).
pub fn render_task_9slice_rgba(
    svg_xml: &str,
    tokens: &AeroPaletteTokens,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    render_9slice_rgba(
        svg_xml,
        tokens,
        tokens.surface_button,
        &["north-focus-", "focus-", "normal-"],
        FrameBorders::ALL,
        width,
        height,
    )
}

fn node_width(node: Option<&Node>) -> Option<f32> {
    let w = node?.abs_layer_bounding_box()?.width();
    (w > 0.0).then_some(w)
}

fn node_height(node: Option<&Node>) -> Option<f32> {
    let h = node?.abs_layer_bounding_box()?.height();
    (h > 0.0).then_some(h)
}

fn draw_slice(
    pixmap: &mut Pixmap,
    node: Option<&Node>,
    dst_x: f32,
    dst_y: f32,
    dst_w: f32,
    dst_h: f32,
) {
    let Some(node) = node else {
        return;
    };
    if dst_w <= 0.0 || dst_h <= 0.0 {
        return;
    }

    let Some(bbox) = node.abs_layer_bounding_box() else {
        return;
    };
    let src_w = bbox.width();
    let src_h = bbox.height();
    if src_w <= 0.0 || src_h <= 0.0 {
        return;
    }

    let sx = dst_w / src_w;
    let sy = dst_h / src_h;
    // `resvg::render_node` usa `abs_layer_bounding_box()` (incluye ancestros) para hacer
    // `pre_translate(-bbox.x(), -bbox.y())`, pero al renderizar `node` solo aplica su
    // `transform()` local. Compensamos aplicando el transform acumulado de los ancestros.
    let parent_tf = match node {
        Node::Group(g) => g
            .transform()
            .invert()
            .map(|inv| g.abs_transform().pre_concat(inv))
            .unwrap_or_else(Transform::identity),
        Node::Text(t) => t
            .flattened()
            .transform()
            .invert()
            .map(|inv| t.abs_transform().pre_concat(inv))
            .unwrap_or_else(Transform::identity),
        Node::Path(_) | Node::Image(_) => node.abs_transform(),
    };
    let transform = Transform::from_scale(sx, sy)
        .post_translate(dst_x, dst_y)
        .pre_translate(-bbox.x(), -bbox.y())
        .pre_concat(parent_tf)
        .pre_translate(bbox.x(), bbox.y());

    resvg::render_node(node, transform, &mut pixmap.as_mut());
}

#[cfg(test)]
mod tests {
    use super::{render_panel_9slice_rgba, render_task_9slice_rgba, FrameBorders, PanelEdge};
    use crate::aero::{AeroPaletteTokens, AeroProfile};

    #[test]
    fn renders_distinct_9slice_alpha_and_docked_borders() {
        let xen_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 30">
            <defs><style type="text/css" id="current-color-scheme"></style></defs>
            <rect id="top" x="10" y="0" width="10" height="10" class="ColorScheme-Background" fill="currentColor" opacity="0.76"/>
            <rect id="left" x="0" y="10" width="10" height="10" class="ColorScheme-Background" fill="currentColor" opacity="0.76"/>
            <rect id="center" x="10" y="10" width="10" height="10" class="ColorScheme-Background" fill="currentColor" opacity="0.76"/>
            <rect id="right" x="20" y="10" width="10" height="10" class="ColorScheme-Background" fill="currentColor" opacity="0.76"/>
            <rect id="bottom" x="10" y="20" width="10" height="10" class="ColorScheme-Background" fill="currentColor" opacity="0.76"/>
        </svg>"#;

        let oxicolor_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 30">
            <defs><style type="text/css" id="current-color-scheme"/></defs>
            <rect id="north-center" x="10" y="10" width="10" height="10" style="fill:currentColor;fill-opacity:0.50;"/>
        </svg>"#;

        let tokens = AeroPaletteTokens::defaults_for(AeroProfile::DarkAero);
        let docked = render_panel_9slice_rgba(
            xen_svg,
            &tokens,
            PanelEdge::Top,
            FrameBorders::ONLY_BOTTOM,
            120,
            40,
        )
        .expect("render docked Xen SVG");
        let floating = render_panel_9slice_rgba(
            xen_svg,
            &tokens,
            PanelEdge::Top,
            FrameBorders::ALL,
            120,
            40,
        )
        .expect("render floating Xen SVG");
        let oxi_buf = render_panel_9slice_rgba(
            oxicolor_svg,
            &tokens,
            PanelEdge::Top,
            FrameBorders::ONLY_BOTTOM,
            120,
            40,
        )
        .expect("render Oxicolor SVG");

        // En modo acoplado (ONLY_BOTTOM), la esquina (0,0) debe quedar rellena (sin recorte).
        assert!(docked[3] > 0);
        // En modo flotante (ALL), sin nodo topleft la esquina (0,0) queda transparente.
        assert_eq!(floating[3], 0);

        let center_idx = ((20 * 120) + 60) * 4 + 3;
        assert!(
            docked[center_idx] > oxi_buf[center_idx],
            "xen alpha={}, oxi alpha={}",
            docked[center_idx],
            oxi_buf[center_idx]
        );
    }

    #[test]
    fn renders_task_button_9slice() {
        let tasks_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 30">
            <rect id="focus-center" x="10" y="10" width="10" height="10" style="fill:currentColor;fill-opacity:0.85;"/>
        </svg>"#;
        let tokens = AeroPaletteTokens::defaults_for(AeroProfile::DarkAero);
        let buf = render_task_9slice_rgba(tasks_svg, &tokens, 80, 28).expect("render tasks SVG");
        assert_eq!(buf.len(), 80 * 28 * 4);
        assert!(buf[((14 * 80) + 40) * 4 + 3] > 180);
    }

    #[test]
    fn renders_slices_inside_transformed_parent_layer() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">
            <defs>
                <style type="text/css" id="current-color-scheme"></style>
                <linearGradient id="gloss" x1="0" y1="0" x2="0" y2="10">
                    <stop offset="0" stop-color="#ffffff" stop-opacity="0.8"/>
                    <stop offset="1" stop-color="#ffffff" stop-opacity="0.0"/>
                </linearGradient>
            </defs>
            <g id="layer1" transform="translate(60.5, 58.13782)">
                <g id="north-center" transform="matrix(-1 0 0 -1 6 6)">
                    <rect x="0" y="0" width="20" height="10" class="ColorScheme-Background" style="fill:currentColor;fill-opacity:0.50;"/>
                    <rect x="0" y="0" width="20" height="10" style="fill:url(#gloss);"/>
                </g>
                <g id="north-bottom" transform="matrix(-1 0 0 -1 0 -22)">
                    <rect x="0" y="0" width="20" height="4" class="ColorScheme-Background" style="fill:currentColor;fill-opacity:0.40;"/>
                </g>
            </g>
        </svg>"##;

        let tokens = AeroPaletteTokens::defaults_for(AeroProfile::DarkAero);
        let buf = render_panel_9slice_rgba(
            svg,
            &tokens,
            PanelEdge::Top,
            FrameBorders::ONLY_BOTTOM,
            120,
            40,
        )
        .expect("render Oxicolor-like SVG");

        let top_a = buf[((4 * 120) + 60) * 4 + 3];
        let mid_a = buf[((18 * 120) + 60) * 4 + 3];
        let bottom_a = buf[((38 * 120) + 60) * 4 + 3];
        assert!(mid_a > 0, "el centro no debe quedar transparente tras el transform de layer1");
        assert!(bottom_a > 0, "el borde inferior no debe quedar desplazado fuera del pixmap");
        assert_ne!(top_a, mid_a, "el gradiente vertical debe generar variación real de textura/alfa");
    }
}
