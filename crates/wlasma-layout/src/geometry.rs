//! Motor puro de geometría para zonas `start` / `center` / `end` y hit-testing de widgets.

use crate::schema::{PanelConfig, PanelWidthMode, ZoneId};

/// Rectángulo en coordenadas locales o de pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl LayoutRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Medida solicitada por un widget antes de posicionar su zona.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetMeasure {
    pub widget_id: String,
    pub zone: ZoneId,
    pub desired_width: i32,
    pub min_width: i32,
    pub flexible: bool,
}

/// Posición final calculada para un widget dentro del panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetPlacement {
    pub widget_id: String,
    pub zone: ZoneId,
    pub rect: LayoutRect,
}

/// Calcula el ancho físico del panel según `PanelWidthMode`.
pub fn compute_panel_width(
    panel: &PanelConfig,
    content_width_px: i32,
    screen_w: i32,
    dpi_scale: f32,
) -> i32 {
    let min_w = (220.0 * dpi_scale).round() as i32;
    let max_float = (screen_w - 24).max(min_w);

    match panel.width_mode {
        PanelWidthMode::Full => screen_w,
        PanelWidthMode::FitContent => content_width_px.clamp(min_w, max_float),
        PanelWidthMode::FixedPx(px) => ((px as f32) * dpi_scale).round() as i32,
        PanelWidthMode::Percent(pct) => {
            let clamped = pct.clamp(20, 100) as f32 / 100.0;
            ((screen_w as f32) * clamped).round() as i32
        }
    }
    .clamp(200.min(screen_w.max(1)), screen_w.max(1))
}

fn sum_widths(items: &[&WidgetMeasure], gap: i32) -> i32 {
    if items.is_empty() {
        return 0;
    }
    let body: i32 = items.iter().map(|m| m.desired_width.max(m.min_width)).sum();
    body + gap * (items.len() as i32 - 1)
}

/// Distribuye los widgets en las zonas `start`, `center` y `end` sin solapamientos.
pub fn layout_panel_zones(
    panel_width: i32,
    panel_height: i32,
    padding_x: i32,
    padding_y: i32,
    item_gap: i32,
    measures: &[WidgetMeasure],
) -> Vec<WidgetPlacement> {
    let top = padding_y.max(0);
    let bottom = (panel_height - padding_y.max(0)).max(top + 1);
    let inner_left = padding_x.max(0);
    let inner_right = (panel_width - padding_x.max(0)).max(inner_left + 1);

    let start_items: Vec<&WidgetMeasure> =
        measures.iter().filter(|m| m.zone == ZoneId::Start).collect();
    let center_items: Vec<&WidgetMeasure> = measures
        .iter()
        .filter(|m| m.zone == ZoneId::Center)
        .collect();
    let end_items: Vec<&WidgetMeasure> =
        measures.iter().filter(|m| m.zone == ZoneId::End).collect();

    let mut out = Vec::with_capacity(measures.len());

    // 1. Start (izquierda -> derecha) con expansión/compresión flexible sin aplastar End/Center
    let end_total = sum_widths(&end_items, item_gap);
    let center_total = sum_widths(&center_items, item_gap);
    let max_start_right = if center_items.is_empty() && end_items.is_empty() {
        inner_right
    } else if center_items.is_empty() {
        (inner_right - end_total - item_gap).max(inner_left)
    } else {
        ((panel_width - center_total) / 2 - item_gap).max(inner_left)
    };
    let start_avail = (max_start_right - inner_left).max(0);
    let start_base = sum_widths(&start_items, item_gap);
    let start_flex_count = start_items.iter().filter(|m| m.flexible).count() as i32;

    let mut x = inner_left;
    let mut start_end = inner_left;
    for m in &start_items {
        let mut w = m.desired_width.max(m.min_width).max(0);
        if m.flexible && start_flex_count > 0 {
            if start_avail > start_base {
                w += (start_avail - start_base) / start_flex_count;
            } else if start_base > start_avail {
                let shrink = (start_base - start_avail + start_flex_count - 1) / start_flex_count;
                w = (w - shrink).max(m.min_width);
            }
        }
        let clamp_right = if end_items.is_empty() && center_items.is_empty() {
            inner_right
        } else {
            max_start_right.max(x)
        };
        let rect = LayoutRect {
            left: x,
            top,
            right: (x + w).min(clamp_right),
            bottom,
        };
        x = rect.right + item_gap;
        start_end = rect.right;
        out.push(WidgetPlacement {
            widget_id: m.widget_id.clone(),
            zone: ZoneId::Start,
            rect,
        });
    }

    // 2. End (derecha -> izquierda, conservando el orden declarado en JSON)
    let end_start = (inner_right - end_total).max(start_end + if end_items.is_empty() { 0 } else { item_gap });
    let mut ex = end_start;
    for m in &end_items {
        let w = m.desired_width.max(m.min_width).max(0);
        let rect = LayoutRect {
            left: ex,
            top,
            right: (ex + w).min(inner_right),
            bottom,
        };
        ex = rect.right + item_gap;
        out.push(WidgetPlacement {
            widget_id: m.widget_id.clone(),
            zone: ZoneId::End,
            rect,
        });
    }

    // 3. Center (centrado real respecto al panel, acotado entre Start y End)
    if !center_items.is_empty() {
        let min_cx = start_end + if start_items.is_empty() { 0 } else { item_gap };
        let max_cx = end_start - if end_items.is_empty() { 0 } else { item_gap };
        let avail = (max_cx - min_cx).max(0);

        let base_total = sum_widths(&center_items, item_gap);
        let extra = (avail - base_total).max(0);
        let flex_count = center_items.iter().filter(|m| m.flexible).count() as i32;
        let clamped_total = base_total.min(avail);
        let mut cx = ((panel_width - clamped_total) / 2).clamp(min_cx, (max_cx - clamped_total).max(min_cx));
        if flex_count > 0 && extra > 0 {
            cx = min_cx;
        }

        for m in &center_items {
            let mut w = m.desired_width.max(m.min_width).max(0);
            if m.flexible && flex_count > 0 && extra > 0 {
                w += extra / flex_count;
            }
            let right = (cx + w).min(max_cx.max(cx));
            let rect = LayoutRect {
                left: cx,
                top,
                right,
                bottom,
            };
            cx = rect.right + item_gap;
            out.push(WidgetPlacement {
                widget_id: m.widget_id.clone(),
                zone: ZoneId::Center,
                rect,
            });
        }
    }

    out
}

/// Devuelve el widget bajo el punto `(x, y)`, si existe.
pub fn hit_test_widget<'a>(
    placements: &'a [WidgetPlacement],
    x: i32,
    y: i32,
) -> Option<&'a WidgetPlacement> {
    placements.iter().find(|p| p.rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::{compute_panel_width, hit_test_widget, layout_panel_zones, WidgetMeasure};
    use crate::schema::{PanelConfig, PanelWidthMode, ZoneId};

    #[test]
    fn center_zone_is_centered_without_overlap() {
        let measures = vec![
            WidgetMeasure {
                widget_id: "start".into(),
                zone: ZoneId::Start,
                desired_width: 100,
                min_width: 60,
                flexible: false,
            },
            WidgetMeasure {
                widget_id: "clock".into(),
                zone: ZoneId::Center,
                desired_width: 160,
                min_width: 80,
                flexible: false,
            },
            WidgetMeasure {
                widget_id: "status".into(),
                zone: ZoneId::End,
                desired_width: 120,
                min_width: 60,
                flexible: false,
            },
        ];

        let placed = layout_panel_zones(1200, 40, 8, 4, 8, &measures);
        let clock = placed.iter().find(|p| p.widget_id == "clock").unwrap();
        let start = placed.iter().find(|p| p.widget_id == "start").unwrap();
        let status = placed.iter().find(|p| p.widget_id == "status").unwrap();

        assert_eq!(clock.rect.left, (1200 - 160) / 2);
        assert!(start.rect.right < clock.rect.left);
        assert!(clock.rect.right < status.rect.left);
        assert_eq!(
            hit_test_widget(&placed, clock.rect.left + 10, 20)
                .unwrap()
                .widget_id,
            "clock"
        );
    }

    #[test]
    fn computes_panel_width_modes() {
        let mut panel = PanelConfig::default();
        panel.width_mode = PanelWidthMode::Full;
        assert_eq!(compute_panel_width(&panel, 400, 1920, 1.0), 1920);

        panel.width_mode = PanelWidthMode::FitContent;
        assert_eq!(compute_panel_width(&panel, 520, 1920, 1.0), 520);

        panel.width_mode = PanelWidthMode::Percent(50);
        assert_eq!(compute_panel_width(&panel, 520, 1920, 1.0), 960);

        panel.width_mode = PanelWidthMode::FixedPx(700);
        assert_eq!(compute_panel_width(&panel, 520, 1920, 1.25), 875);
    }

    #[test]
    fn start_flexible_task_list_expands_without_overlapping_end() {
        let measures = vec![
            WidgetMeasure {
                widget_id: "start".into(),
                zone: ZoneId::Start,
                desired_width: 100,
                min_width: 80,
                flexible: false,
            },
            WidgetMeasure {
                widget_id: "tasks".into(),
                zone: ZoneId::Start,
                desired_width: 120,
                min_width: 48,
                flexible: true,
            },
            WidgetMeasure {
                widget_id: "clock".into(),
                zone: ZoneId::End,
                desired_width: 160,
                min_width: 60,
                flexible: false,
            },
        ];

        let placed = layout_panel_zones(1200, 40, 8, 4, 8, &measures);
        let tasks = placed.iter().find(|p| p.widget_id == "tasks").unwrap();
        let clock = placed.iter().find(|p| p.widget_id == "clock").unwrap();
        assert!(tasks.rect.width() > 500, "flexible TaskList should expand");
        assert!(tasks.rect.right < clock.rect.left, "TaskList must not overlap End");

        // Shrink case: huge desired width must NOT push Clock off-screen
        let overflow = vec![
            measures[0].clone(),
            WidgetMeasure {
                desired_width: 2400,
                ..measures[1].clone()
            },
            measures[2].clone(),
        ];
        let placed_ov = layout_panel_zones(1200, 40, 8, 4, 8, &overflow);
        let tasks_ov = placed_ov.iter().find(|p| p.widget_id == "tasks").unwrap();
        let clock_ov = placed_ov.iter().find(|p| p.widget_id == "clock").unwrap();
        assert!(tasks_ov.rect.right <= clock_ov.rect.left);
        assert_eq!(clock_ov.rect.right, 1192);
    }
}
