//! Presets integrados de disposición de paneles (`winrust`, `pixelperch`, `muelle`).

use crate::schema::{
    ClockFormat, ClockOptions, LayoutConfig, LayoutPreset, PanelConfig, PanelEdge, PanelMode,
    PanelVisibility, PanelWidthMode, PanelZones, PinnedApp, SystemStatusOptions, TaskListOptions,
    WidgetConfig, WidgetKind, CURRENT_LAYOUT_VERSION,
};

/// Aplicaciones ancladas iniciales compartidas.
pub fn default_pinned_apps() -> Vec<PinnedApp> {
    vec![
        PinnedApp {
            id: "files".to_string(),
            label: "Archivos".to_string(),
            target: "explorer.exe".to_string(),
            args: Vec::new(),
            aumid: None,
            icon: None,
        },
        PinnedApp {
            id: "terminal".to_string(),
            label: "Terminal".to_string(),
            target: "wt.exe".to_string(),
            args: Vec::new(),
            aumid: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string()),
            icon: None,
        },
    ]
}

fn launcher_widget(id: &str) -> WidgetConfig {
    let mut w = WidgetConfig::new(id, WidgetKind::Launcher);
    w.label = Some("Wlasma".to_string());
    w
}

fn clock_widget(id: &str, format: ClockFormat, show_seconds: bool) -> WidgetConfig {
    let mut w = WidgetConfig::new(id, WidgetKind::Clock);
    w.clock = Some(ClockOptions {
        format,
        show_seconds,
    });
    w
}

fn system_status_widget(id: &str) -> WidgetConfig {
    let mut w = WidgetConfig::new(id, WidgetKind::SystemStatus);
    w.system_status = Some(SystemStatusOptions::default());
    w
}

fn task_list_widget(id: &str, show_labels: bool, show_pinned: bool) -> WidgetConfig {
    let mut w = WidgetConfig::new(id, WidgetKind::TaskList);
    w.task_list = Some(TaskListOptions {
        show_pinned,
        show_labels,
        show_icons: true,
        show_active_indicator: true,
        group_by_app: true,
        use_shared_pins: true,
        pinned_apps: Vec::new(),
        hidden_apps: Vec::new(),
    });
    w
}

/// Construye un panel completo estilo **Barra nativa** (menú Wlasma + Tasks + Estado + Reloj),
/// listo para clonar al agregar nuevas barras y luego quitar/mover cualquier elemento en Modo Edición.
pub fn native_bar_panel(id: String, edge: PanelEdge, mode: PanelMode) -> PanelConfig {
    let width_mode = if mode == PanelMode::Dock {
        PanelWidthMode::FitContent
    } else {
        PanelWidthMode::Full
    };
    PanelConfig {
        id: id.clone(),
        edge,
        mode,
        visibility: PanelVisibility::AlwaysVisible,
        width_mode,
        height_dp: None,
        float_margin_dp: 8,
        item_gap_dp: 6,
        reserve_workarea: true,
        zones: PanelZones {
            start: vec![
                launcher_widget(&format!("{id}-start")),
                task_list_widget(&format!("{id}-tasks"), true, true),
            ],
            center: Vec::new(),
            end: vec![
                system_status_widget(&format!("{id}-status")),
                clock_widget(&format!("{id}-clock"), ClockFormat::TimeDate, true),
            ],
        },
    }
}

/// Configuración inicial por defecto: una sola **Barra nativa abajo**.
pub fn build_native_bar_layout() -> LayoutConfig {
    LayoutConfig {
        version: CURRENT_LAYOUT_VERSION,
        active_preset: None,
        pinned_apps: default_pinned_apps(),
        panels: vec![native_bar_panel(
            "panel-1".to_string(),
            PanelEdge::Bottom,
            PanelMode::Bar,
        )],
        ..Default::default()
    }
}

/// Construye un `LayoutConfig` completo a partir de uno de los presets integrados.
pub fn build_preset(preset: LayoutPreset) -> LayoutConfig {
    match preset {
        LayoutPreset::WinRust | LayoutPreset::Custom => LayoutConfig {
            version: CURRENT_LAYOUT_VERSION,
            active_preset: Some(preset),
            pinned_apps: default_pinned_apps(),
            panels: vec![PanelConfig {
                id: "panel-top".to_string(),
                edge: PanelEdge::Top,
                mode: PanelMode::Bar,
                visibility: PanelVisibility::AlwaysVisible,
                width_mode: PanelWidthMode::Full,
                height_dp: None,
                float_margin_dp: 8,
                item_gap_dp: 6,
                reserve_workarea: true,
                zones: PanelZones {
                    start: vec![
                        launcher_widget("w-start"),
                        task_list_widget("w-tasks", true, false),
                    ],
                    center: Vec::new(),
                    end: vec![
                        system_status_widget("w-status"),
                        clock_widget("w-clock", ClockFormat::TimeDate, true),
                    ],
                },
            }],
            ..Default::default()
        },
        LayoutPreset::PixelPerch => LayoutConfig {
            version: CURRENT_LAYOUT_VERSION,
            active_preset: Some(LayoutPreset::PixelPerch),
            pinned_apps: default_pinned_apps(),
            panels: vec![PanelConfig {
                id: "panel-dock".to_string(),
                edge: PanelEdge::Bottom,
                mode: PanelMode::Dock,
                visibility: PanelVisibility::AlwaysVisible,
                width_mode: PanelWidthMode::FitContent,
                height_dp: Some(48),
                float_margin_dp: 8,
                item_gap_dp: 8,
                reserve_workarea: true,
                zones: PanelZones {
                    start: vec![
                        launcher_widget("d-start"),
                        WidgetConfig::new("d-search", WidgetKind::Search),
                    ],
                    center: vec![task_list_widget("d-tasks", false, true)],
                    end: vec![
                        system_status_widget("d-status"),
                        clock_widget("d-clock", ClockFormat::TimeOnly, false),
                    ],
                },
            }],
            ..Default::default()
        },
        LayoutPreset::Muelle => LayoutConfig {
            version: CURRENT_LAYOUT_VERSION,
            active_preset: Some(LayoutPreset::Muelle),
            pinned_apps: default_pinned_apps(),
            panels: vec![
                PanelConfig {
                    id: "panel-top".to_string(),
                    edge: PanelEdge::Top,
                    mode: PanelMode::Bar,
                    visibility: PanelVisibility::AlwaysVisible,
                    width_mode: PanelWidthMode::Full,
                    height_dp: None,
                    float_margin_dp: 8,
                    item_gap_dp: 6,
                    reserve_workarea: true,
                    zones: PanelZones {
                        start: vec![launcher_widget("t-start")],
                        center: vec![clock_widget("t-clock", ClockFormat::TimeDate, true)],
                        end: vec![system_status_widget("t-status")],
                    },
                },
                PanelConfig {
                    id: "panel-dock".to_string(),
                    edge: PanelEdge::Bottom,
                    mode: PanelMode::Dock,
                    visibility: PanelVisibility::AlwaysVisible,
                    width_mode: PanelWidthMode::FitContent,
                    height_dp: Some(48),
                    float_margin_dp: 8,
                    item_gap_dp: 8,
                    reserve_workarea: true,
                    zones: PanelZones {
                        start: Vec::new(),
                        center: vec![task_list_widget("d-tasks", false, true)],
                        end: Vec::new(),
                    },
                },
            ],
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::build_preset;
    use crate::schema::{LayoutPreset, PanelMode, PanelWidthMode, CURRENT_LAYOUT_VERSION};

    #[test]
    fn native_bar_layout_starts_at_bottom_with_full_components() {
        use crate::schema::{PanelEdge, WidgetKind};
        let cfg = super::build_native_bar_layout();
        assert_eq!(cfg.version, CURRENT_LAYOUT_VERSION);
        assert_eq!(cfg.panels.len(), 1);
        let p = &cfg.panels[0];
        assert_eq!(p.edge, PanelEdge::Bottom);
        assert_eq!(p.mode, PanelMode::Bar);
        assert_eq!(p.width_mode, PanelWidthMode::Full);
        assert!(p.zones.start.iter().any(|w| w.kind == WidgetKind::Launcher));
        assert!(p.zones.start.iter().any(|w| w.kind == WidgetKind::TaskList));
        assert!(p.zones.end.iter().any(|w| w.kind == WidgetKind::SystemStatus));
        assert!(p.zones.end.iter().any(|w| w.kind == WidgetKind::Clock));
    }

    #[test]
    fn builds_all_three_presets_with_expected_structure() {
        let wr = build_preset(LayoutPreset::WinRust);
        assert_eq!(wr.version, CURRENT_LAYOUT_VERSION);
        assert_eq!(wr.panels.len(), 1);
        assert_eq!(wr.panels[0].mode, PanelMode::Bar);
        assert_eq!(wr.panels[0].width_mode, PanelWidthMode::Full);

        let pp = build_preset(LayoutPreset::PixelPerch);
        assert_eq!(pp.panels.len(), 1);
        assert_eq!(pp.panels[0].mode, PanelMode::Dock);
        assert_eq!(pp.panels[0].width_mode, PanelWidthMode::FitContent);

        let mu = build_preset(LayoutPreset::Muelle);
        assert_eq!(mu.panels.len(), 2);
        assert_eq!(mu.panels[0].id, "panel-top");
        assert_eq!(mu.panels[1].id, "panel-dock");
    }
}
