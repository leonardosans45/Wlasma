//! Motor declarativo de paneles, presets, geometría de zonas y reconciliación de tareas
//! para Wlasma (`wlasma-layout.json`).

#![forbid(unsafe_code)]

use std::path::PathBuf;

use thiserror::Error;

pub mod geometry;
pub mod presets;
pub mod schema;
pub mod store;
pub mod tasks;

pub use geometry::{
    compute_panel_width, hit_test_widget, layout_panel_zones, LayoutRect, WidgetMeasure,
    WidgetPlacement,
};
pub use presets::{build_native_bar_layout, build_preset, default_pinned_apps, native_bar_panel};
pub use schema::{
    ClockFormat, ClockOptions, LayoutConfig, LayoutPreset, PanelConfig, PanelEdge, PanelMode,
    PanelVisibility, PanelWidthMode, PanelZones, PinnedApp, SystemStatusOptions, TaskListOptions,
    ThemeRef,
    WallpaperRef, WidgetConfig, WidgetKind, ZoneId, CURRENT_LAYOUT_VERSION,
};
pub use store::{default_layout_path, load_layout, load_or_default, save_layout_atomic};
pub use tasks::{
    counts_as_task, matches_pin, reconcile_task_list, window_group_key, TaskEntry, WinFacts,
    WindowSnapshot, IGNORED_WINDOW_CLASSES,
};

/// Errores de validación, lectura o guardado de `wlasma-layout.json`.
#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("panel no encontrado: '{0}'")]
    PanelNotFound(String),

    #[error("ya existe un panel con id '{0}'")]
    DuplicatePanel(String),

    #[error("no se puede eliminar el único panel activo")]
    CannotRemoveLastPanel,

    #[error("widget '{widget_id}' no encontrado en el panel '{panel_id}'")]
    WidgetNotFound { panel_id: String, widget_id: String },

    #[error("ya existe un widget con id '{widget_id}' en el panel '{panel_id}'")]
    DuplicateWidget { panel_id: String, widget_id: String },

    #[error("el panel '{0}' no contiene un widget TaskList")]
    TaskListNotFound(String),

    #[error("app anclada '{app_id}' no encontrada en el panel '{panel_id}'")]
    PinnedAppNotFound { panel_id: String, app_id: String },

    #[error("error de serialización JSON en wlasma-layout.json: {0}")]
    Json(#[from] serde_json::Error),

    #[error("error de E/S en '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}
