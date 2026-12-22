//! Extracción de métricas reales de superficie (opacidad, radio de esquinas, márgenes y efectos)
//! directamente desde `widgets/panel-background.svg` y `plasmarc` del paquete KDE Store.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};

use crate::assets::ThemeAssets;

/// Métricas visuales leídas directamente del propio tema (sin valores fijos de estilo).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSurfaceMetrics {
    /// Opacidad del panel (`0.0..=1.0`) leída de `center`/`top` en `panel-background.svg`.
    pub panel_opacity: f32,
    /// Radio de esquina redondeada en px leído de `topleft`/`mask-topleft` en `panel-background.svg`.
    pub corner_radius: f32,
    /// Márgenes leídos de `hint-*-margin` en `panel-background.svg`.
    pub margin_left: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    /// Efecto `BlurBehindEffect` declarado en `plasmarc`.
    pub blur_behind: bool,
    /// Efecto `AdaptiveTransparency` declarado en `plasmarc`.
    pub adaptive_transparency: bool,
    /// Valor `contrast` declarado en `[ContrastEffect]` de `plasmarc`.
    pub contrast: Option<f32>,
    /// Ruta relativa al SVG de panel analizado, si existe.
    pub source_svg: Option<PathBuf>,
}

impl Default for ThemeSurfaceMetrics {
    fn default() -> Self {
        Self {
            panel_opacity: 0.88,
            corner_radius: 8.0,
            margin_left: 5.0,
            margin_top: 2.0,
            margin_right: 5.0,
            margin_bottom: 2.0,
            blur_behind: false,
            adaptive_transparency: false,
            contrast: None,
            source_svg: None,
        }
    }
}

impl ThemeSurfaceMetrics {
    /// Altura recomendada de la barra (en DIPs) derivada de los márgenes internos del tema.
    pub fn recommended_bar_height_dip(&self) -> i32 {
        (26.0 + self.margin_top + self.margin_bottom)
            .round()
            .clamp(30.0, 56.0) as i32
    }
}

pub(crate) fn read_svg_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let is_gzip = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("svgz"))
        .unwrap_or(false)
        || (bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b);

    if is_gzip {
        let mut decoder = GzDecoder::new(bytes.as_slice());
        let mut xml = String::new();
        decoder.read_to_string(&mut xml).ok()?;
        Some(xml)
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// Descubre `widgets/panel-background.svg[z]` y `plasmarc` dentro de `root_dir`.
pub fn discover_surface_metrics(root_dir: &Path, assets: &ThemeAssets) -> ThemeSurfaceMetrics {
    let mut metrics = ThemeSurfaceMetrics::default();

    let panel_svg = assets
        .resolve_svg(root_dir, "widgets/panel-background.svg")
        .or_else(|| assets.resolve_svg(root_dir, "widgets/panel-background.svgz"))
        .or_else(|| assets.resolve_svg(root_dir, "panel-background.svg"))
        .or_else(|| assets.resolve_svg(root_dir, "panel-background.svgz"));

    if let Some(svg_path) = panel_svg {
        if let Some(xml) = read_svg_text(&svg_path) {
            let parsed = parse_panel_svg_metrics(&xml);
            metrics.panel_opacity = parsed.panel_opacity;
            metrics.corner_radius = parsed.corner_radius;
            metrics.margin_left = parsed.margin_left;
            metrics.margin_top = parsed.margin_top;
            metrics.margin_right = parsed.margin_right;
            metrics.margin_bottom = parsed.margin_bottom;
            metrics.source_svg = svg_path.strip_prefix(root_dir).ok().map(PathBuf::from);
        }
    }

    let plasmarc_path = root_dir.join("plasmarc");
    if plasmarc_path.is_file() {
        if let Ok(ini) = fs::read_to_string(&plasmarc_path) {
            let (blur, adaptive, contrast) = parse_plasmarc(&ini);
            metrics.blur_behind = blur;
            metrics.adaptive_transparency = adaptive;
            metrics.contrast = contrast;
        }
    }

    metrics
}

/// Extrae opacidad, radio de esquina y márgenes desde el XML de `panel-background.svg`.
pub fn parse_panel_svg_metrics(svg_xml: &str) -> ThemeSurfaceMetrics {
    let mut metrics = ThemeSurfaceMetrics::default();

    // 1. Opacidad real del panel (`center`, `top`, `north-center`, `south-center`, `thick-center`).
    if let Some(opacity) = ["center", "top", "north-center", "south-center", "thick-center"]
        .into_iter()
        .find_map(|id| extract_opacity_for_id(svg_xml, id))
    {
        metrics.panel_opacity = opacity.clamp(0.15, 1.0);
    }

    // 2. Márgenes reales (`hint-*-margin` o `thick-hint-*-margin`).
    if let Some(h) = extract_rect_dim_for_id(svg_xml, "hint-top-margin", "height")
        .or_else(|| extract_rect_dim_for_id(svg_xml, "thick-hint-top-margin", "height"))
    {
        metrics.margin_top = h;
    }
    if let Some(h) = extract_rect_dim_for_id(svg_xml, "hint-bottom-margin", "height")
        .or_else(|| extract_rect_dim_for_id(svg_xml, "thick-hint-bottom-margin", "height"))
    {
        metrics.margin_bottom = h;
    }
    if let Some(h) = extract_rect_dim_for_id(svg_xml, "hint-left-margin", "height")
        .or_else(|| extract_rect_dim_for_id(svg_xml, "thick-hint-left-margin", "height"))
    {
        metrics.margin_left = h;
    }
    if let Some(h) = extract_rect_dim_for_id(svg_xml, "hint-right-margin", "height")
        .or_else(|| extract_rect_dim_for_id(svg_xml, "thick-hint-right-margin", "height"))
    {
        metrics.margin_right = h;
    }

    // 3. Radio de esquinas redondeadas desde `topleft` / `mask-topleft` / `north-topleft` / `south-topleft`.
    if let Some(radius) = ["topleft", "mask-topleft", "north-topleft", "south-topleft"]
        .into_iter()
        .find_map(|id| extract_corner_radius(svg_xml, id))
    {
        metrics.corner_radius = radius.max(0.0);
    }

    metrics
}

/// Parsea flags de composición desde `plasmarc`.
pub fn parse_plasmarc(ini: &str) -> (bool, bool, Option<f32>) {
    let mut section = String::new();
    let mut blur_behind = false;
    let mut adaptive_transparency = false;
    let mut contrast = None;

    for raw in ini.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim();

        match (section.as_str(), key.as_str()) {
            ("blurbehindeffect", "enabled") => {
                blur_behind = val.eq_ignore_ascii_case("true");
            }
            ("adaptivetransparency", "enabled") => {
                adaptive_transparency = val.eq_ignore_ascii_case("true");
            }
            ("contrasteffect", "contrast") => {
                contrast = val.parse::<f32>().ok();
            }
            _ => {}
        }
    }

    (blur_behind, adaptive_transparency, contrast)
}

fn find_element_tag<'a>(xml: &'a str, id: &str) -> Option<(&'a str, usize)> {
    let needle_dq = format!("id=\"{id}\"");
    let needle_sq = format!("id='{id}'");
    let pos = xml.find(&needle_dq).or_else(|| xml.find(&needle_sq))?;
    let start = xml[..pos].rfind('<')?;
    let end = pos + xml[pos..].find('>')? + 1;
    Some((&xml[start..end], end))
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        let mut search_from = 0;
        while let Some(rel) = tag[search_from..].find(&needle) {
            let idx = search_from + rel;
            let is_boundary = idx == 0
                || tag.as_bytes()[idx - 1].is_ascii_whitespace()
                || tag.as_bytes()[idx - 1] == b'<';
            if is_boundary {
                let rest = &tag[idx + needle.len()..];
                let end = rest.find(quote)?;
                return Some(&rest[..end]);
            }
            search_from = idx + needle.len();
        }
    }
    None
}

fn extract_style_prop(style: &str, prop: &str) -> Option<f32> {
    for decl in style.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            if k.trim().eq_ignore_ascii_case(prop) {
                return v.trim().parse::<f32>().ok();
            }
        }
    }
    None
}

fn extract_opacity_from_snippet(snippet: &str) -> Option<f32> {
    if let Some(op) = extract_attr(snippet, "opacity").and_then(|v| v.parse::<f32>().ok()) {
        return Some(op);
    }
    if let Some(op) = extract_attr(snippet, "fill-opacity").and_then(|v| v.parse::<f32>().ok()) {
        return Some(op);
    }
    if let Some(style) = extract_attr(snippet, "style") {
        if let Some(op) = extract_style_prop(style, "fill-opacity")
            .or_else(|| extract_style_prop(style, "opacity"))
        {
            return Some(op);
        }
    }
    None
}

fn extract_opacity_for_id(xml: &str, id: &str) -> Option<f32> {
    let (tag, after) = find_element_tag(xml, id)?;
    if let Some(op) = extract_opacity_from_snippet(tag) {
        return Some(op);
    }
    // Si es un `<g>`, inspeccionar los descendientes inmediatos (hasta el próximo cierre `</g>`).
    if tag.starts_with("<g") {
        let search_end = (after + 1200).min(xml.len());
        let inner = &xml[after..search_end];
        if let Some(op) = extract_opacity_from_snippet(inner) {
            return Some(op);
        }
    }
    None
}

fn extract_rect_dim_for_id(xml: &str, id: &str, attr: &str) -> Option<f32> {
    let (tag, _) = find_element_tag(xml, id)?;
    extract_attr(tag, attr).and_then(|v| v.parse::<f32>().ok())
}

fn extract_transform_scale_x(tag: &str) -> f32 {
    let Some(tf) = extract_attr(tag, "transform") else {
        return 1.0;
    };
    if let Some(rest) = tf.strip_prefix("matrix(") {
        let first = rest.split([',', ' ', ')']).next().unwrap_or("1");
        return first.parse::<f32>().ok().map(f32::abs).unwrap_or(1.0);
    }
    if let Some(rest) = tf.strip_prefix("scale(") {
        let first = rest.split([',', ' ', ')']).next().unwrap_or("1");
        return first.parse::<f32>().ok().map(f32::abs).unwrap_or(1.0);
    }
    1.0
}

fn extract_corner_radius(xml: &str, group_id: &str) -> Option<f32> {
    let (tag, after) = find_element_tag(xml, group_id)?;
    let scale = extract_transform_scale_x(tag);

    let snippet = if tag.starts_with("<g") {
        let close = xml[after..].find("</g>").unwrap_or(0);
        &xml[after..after + close]
    } else {
        tag
    };

    // Si es un rectángulo con `rx`, leer directamente.
    if let Some(rx) = extract_attr(snippet, "rx").and_then(|v| v.parse::<f32>().ok()) {
        return Some((rx * scale).round());
    }

    // Buscar el atributo `d="..."` de un `<path>` de esquina (`c dx1,dy1 dx2,dy2 dx,dy`).
    let Some(d) = extract_attr(snippet, "d") else {
        return Some(0.0);
    };

    if let Some(idx) = d.find(" c ") {
        let after_c = d[idx + 3..].trim();
        let nums: Vec<f32> = after_c
            .split(|ch: char| ch == ',' || ch.is_whitespace())
            .filter_map(|tok| tok.parse::<f32>().ok())
            .take(6)
            .collect();
        if nums.len() == 6 {
            let local_radius = nums[4].abs().max(nums[5].abs());
            return Some((local_radius * scale).round());
        }
    }

    // Sin curva cúbica ni `rx` => esquina recta.
    Some(0.0)
}

#[cfg(test)]
mod tests {
    use super::{parse_panel_svg_metrics, parse_plasmarc};

    #[test]
    fn parses_xen_style_panel_svg_metrics() {
        let svg = r#"
<svg>
  <rect id="center" opacity="0.76" width="20" height="20" />
  <rect id="hint-top-margin" height="5" width="4" />
  <rect id="hint-bottom-margin" height="5" width="4" />
  <rect id="hint-left-margin" height="5" width="4" />
  <rect id="hint-right-margin" height="5" width="4" />
  <g transform="matrix(1.7777778,0,0,1.7777778,-7,-1603)" id="topleft">
    <path id="path55" d="m 19,907.36 c -4.986,0 -9,4.014 -9,9 h 9 z" />
  </g>
</svg>
"#;
        let metrics = parse_panel_svg_metrics(svg);
        assert!((metrics.panel_opacity - 0.76).abs() < 0.01);
        assert_eq!(metrics.corner_radius, 16.0);
        assert_eq!(metrics.margin_top, 5.0);
        assert_eq!(metrics.margin_left, 5.0);
    }

    #[test]
    fn parses_square_panel_as_zero_radius() {
        let svg = r#"
<svg>
  <rect id="center" opacity="0.95" width="20" height="20" />
  <g id="topleft">
    <path d="M 0,0 H 10 V 10 H 0 Z" />
  </g>
</svg>
"#;
        let metrics = parse_panel_svg_metrics(svg);
        assert!((metrics.panel_opacity - 0.95).abs() < 0.01);
        assert_eq!(metrics.corner_radius, 0.0);
    }

    #[test]
    fn parses_oxicolor_directional_style_opacity_and_zero_radius() {
        let svg = r#"
<svg>
  <g id="north-center" transform="matrix(-1 0 0 -1 6 -6)">
    <g id="g3">
      <rect ry="0" rx="0" width="270" height="55" style="fill:currentColor;fill-opacity:0.501961;" />
    </g>
  </g>
  <g id="north-topleft">
    <rect rx="0" ry="0" width="10" height="10" />
  </g>
</svg>
"#;
        let metrics = parse_panel_svg_metrics(svg);
        assert!((metrics.panel_opacity - 0.501961).abs() < 0.01);
        assert_eq!(metrics.corner_radius, 0.0);
    }

    #[test]
    fn parses_plasmarc_flags() {
        let ini = r#"
[BlurBehindEffect]
enabled=true

[ContrastEffect]
enabled=true
contrast=0.15

[AdaptiveTransparency]
enabled=true
"#;
        let (blur, adaptive, contrast) = parse_plasmarc(ini);
        assert!(blur);
        assert!(adaptive);
        assert_eq!(contrast, Some(0.15));
    }
}
