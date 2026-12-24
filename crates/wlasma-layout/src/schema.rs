//! Esquema declarativo de `wlasma-layout.json` y mutaciones puras por `panel_id`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::LayoutError;

/// Versión actual del esquema `wlasma-layout.json` para compatibilidad hacia adelante.
pub const CURRENT_LAYOUT_VERSION: u32 = 1;

fn default_layout_version() -> u32 {
    CURRENT_LAYOUT_VERSION
}

fn default_true() -> bool {
    true
}

fn is_true(v: &bool) -> bool {
    *v
}

fn default_float_margin_dp() -> i32 {
    8
}

fn default_item_gap_dp() -> i32 {
    6
}

/// Presets integrados de disposición de paneles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPreset {
    WinRust,
    PixelPerch,
    Muelle,
    #[serde(other)]
    Custom,
}

impl fmt::Display for LayoutPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LayoutPreset::WinRust => write!(f, "winrust"),
            LayoutPreset::PixelPerch => write!(f, "pixelperch"),
            LayoutPreset::Muelle => write!(f, "muelle"),
            LayoutPreset::Custom => write!(f, "custom"),
        }
    }
}

impl FromStr for LayoutPreset {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "winrust" => Ok(LayoutPreset::WinRust),
            "pixelperch" => Ok(LayoutPreset::PixelPerch),
            "muelle" => Ok(LayoutPreset::Muelle),
            "custom" => Ok(LayoutPreset::Custom),
            other => Err(format!(
                "preset desconocido '{other}' (usa winrust, pixelperch o muelle)"
            )),
        }
    }
}

/// Borde de la pantalla en el que se ubica un panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelEdge {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl fmt::Display for PanelEdge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PanelEdge::Top => write!(f, "top"),
            PanelEdge::Bottom => write!(f, "bottom"),
            PanelEdge::Left => write!(f, "left"),
            PanelEdge::Right => write!(f, "right"),
        }
    }
}

impl FromStr for PanelEdge {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "top" => Ok(PanelEdge::Top),
            "bottom" => Ok(PanelEdge::Bottom),
            "left" => Ok(PanelEdge::Left),
            "right" => Ok(PanelEdge::Right),
            other => Err(format!(
                "borde inválido '{other}' (usa top, bottom, left o right)"
            )),
        }
    }
}

/// Modo visual y de acoplamiento del panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelMode {
    #[default]
    Bar,
    Dock,
}

impl fmt::Display for PanelMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PanelMode::Bar => write!(f, "bar"),
            PanelMode::Dock => write!(f, "dock"),
        }
    }
}

impl FromStr for PanelMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "bar" => Ok(PanelMode::Bar),
            "dock" => Ok(PanelMode::Dock),
            other => Err(format!("modo inválido '{other}' (usa bar o dock)")),
        }
    }
}

/// Estrategia de ancho de un panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelWidthMode {
    #[default]
    Full,
    FitContent,
    FixedPx(i32),
    Percent(u8),
}

/// Zonas horizontales (o longitudinales) de un panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneId {
    Start,
    Center,
    End,
}

impl fmt::Display for ZoneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZoneId::Start => write!(f, "start"),
            ZoneId::Center => write!(f, "center"),
            ZoneId::End => write!(f, "end"),
        }
    }
}

impl FromStr for ZoneId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "start" | "left" => Ok(ZoneId::Start),
            "center" | "middle" => Ok(ZoneId::Center),
            "end" | "right" => Ok(ZoneId::End),
            other => Err(format!("zona inválida '{other}' (usa start, center o end)")),
        }
    }
}

/// Tipo de widget soportado por `PanelConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    Launcher,
    Search,
    TaskList,
    Clock,
    SystemStatus,
    Systray,
    Separator,
    Spacer,
    /// Variante reservada para compatibilidad hacia adelante con versiones futuras del JSON.
    #[serde(other)]
    Unknown,
}

/// Formato del widget de reloj.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockFormat {
    #[default]
    TimeDate,
    TimeOnly,
    DayTime,
}

/// Aplicación anclada en `wlasma-layout.json` (compartida o específica de un `TaskList`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedApp {
    pub id: String,
    pub label: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Opciones editables por panel para el widget `TaskList`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskListOptions {
    pub show_pinned: bool,
    pub show_labels: bool,
    pub show_icons: bool,
    pub show_active_indicator: bool,
    pub group_by_app: bool,
    pub use_shared_pins: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_apps: Vec<PinnedApp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_apps: Vec<String>,
}

impl Default for TaskListOptions {
    fn default() -> Self {
        Self {
            show_pinned: true,
            show_labels: true,
            show_icons: true,
            show_active_indicator: true,
            group_by_app: true,
            use_shared_pins: true,
            pinned_apps: Vec::new(),
            hidden_apps: Vec::new(),
        }
    }
}

/// Opciones editables del widget de reloj.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockOptions {
    pub format: ClockFormat,
    pub show_seconds: bool,
}

impl Default for ClockOptions {
    fn default() -> Self {
        Self {
            format: ClockFormat::TimeDate,
            show_seconds: true,
        }
    }
}

/// Opciones editables del widget de estado del sistema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemStatusOptions {
    pub show_volume: bool,
    pub show_battery: bool,
    pub show_network: bool,
}

impl Default for SystemStatusOptions {
    fn default() -> Self {
        Self {
            show_volume: true,
            show_battery: true,
            show_network: true,
        }
    }
}

/// Configuración individual de un widget dentro de una zona de un panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetConfig {
    pub id: String,
    pub kind: WidgetKind,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_list: Option<TaskListOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<ClockOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_status: Option<SystemStatusOptions>,
}

impl WidgetConfig {
    /// Crea un widget minimalista con valores por defecto según su tipo.
    pub fn new(id: impl Into<String>, kind: WidgetKind) -> Self {
        Self {
            id: id.into(),
            kind,
            visible: true,
            label: None,
            task_list: matches!(kind, WidgetKind::TaskList).then(TaskListOptions::default),
            clock: matches!(kind, WidgetKind::Clock).then(ClockOptions::default),
            system_status: matches!(kind, WidgetKind::SystemStatus)
                .then(SystemStatusOptions::default),
        }
    }
}

/// Zonas `start`, `center` y `end` de un panel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelZones {
    pub start: Vec<WidgetConfig>,
    pub center: Vec<WidgetConfig>,
    pub end: Vec<WidgetConfig>,
}

impl PanelZones {
    pub fn zone(&self, zone: ZoneId) -> &[WidgetConfig] {
        match zone {
            ZoneId::Start => &self.start,
            ZoneId::Center => &self.center,
            ZoneId::End => &self.end,
        }
    }

    pub fn zone_mut(&mut self, zone: ZoneId) -> &mut Vec<WidgetConfig> {
        match zone {
            ZoneId::Start => &mut self.start,
            ZoneId::Center => &mut self.center,
            ZoneId::End => &mut self.end,
        }
    }
}

/// Visibilidad independiente de un panel (barra o dock).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelVisibility {
    #[default]
    AlwaysVisible,
    AutoHide,
}

impl fmt::Display for PanelVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PanelVisibility::AlwaysVisible => write!(f, "always_visible"),
            PanelVisibility::AutoHide => write!(f, "auto_hide"),
        }
    }
}

impl FromStr for PanelVisibility {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "always_visible" | "visible" | "always" => Ok(PanelVisibility::AlwaysVisible),
            "auto_hide" | "autohide" | "hide" => Ok(PanelVisibility::AutoHide),
            other => Err(format!(
                "visibilidad de panel inválida '{other}' (usa 'always_visible' o 'auto_hide')"
            )),
        }
    }
}

/// Definición unificada de una barra o dock flotante.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelConfig {
    pub id: String,
    pub edge: PanelEdge,
    pub mode: PanelMode,
    #[serde(default)]
    pub visibility: PanelVisibility,
    pub width_mode: PanelWidthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_dp: Option<i32>,
    #[serde(default = "default_float_margin_dp")]
    pub float_margin_dp: i32,
    #[serde(default = "default_item_gap_dp")]
    pub item_gap_dp: i32,
    #[serde(default = "default_true")]
    pub reserve_workarea: bool,
    pub zones: PanelZones,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            id: "panel-1".to_string(),
            edge: PanelEdge::Top,
            mode: PanelMode::Bar,
            visibility: PanelVisibility::AlwaysVisible,
            width_mode: PanelWidthMode::Full,
            height_dp: None,
            float_margin_dp: default_float_margin_dp(),
            item_gap_dp: default_item_gap_dp(),
            reserve_workarea: true,
            zones: PanelZones::default(),
        }
    }
}

/// Referencia opcional al tema activo (preparado para Hito 6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_override: Option<String>,
}

/// Referencia opcional al wallpaper propio (placeholder para `wlasma-wallpaper`, Hito 6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub animated: bool,
}

impl WallpaperRef {
    pub fn is_empty(&self) -> bool {
        self.path.is_none() && !self.animated
    }
}

/// Configuración completa de `wlasma-layout.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    #[serde(default = "default_layout_version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_preset: Option<LayoutPreset>,
    #[serde(default)]
    pub theme: ThemeRef,
    #[serde(default, skip_serializing_if = "WallpaperRef::is_empty")]
    pub wallpaper: WallpaperRef,
    #[serde(default)]
    pub pinned_apps: Vec<PinnedApp>,
    #[serde(default)]
    pub panels: Vec<PanelConfig>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            version: CURRENT_LAYOUT_VERSION,
            active_preset: None,
            theme: ThemeRef::default(),
            wallpaper: WallpaperRef::default(),
            pinned_apps: Vec::new(),
            panels: Vec::new(),
        }
    }
}

impl LayoutConfig {
    pub fn panel(&self, panel_id: &str) -> Option<&PanelConfig> {
        self.panels.iter().find(|p| p.id == panel_id)
    }

    pub fn panel_mut(&mut self, panel_id: &str) -> Option<&mut PanelConfig> {
        self.panels.iter_mut().find(|p| p.id == panel_id)
    }

    pub fn add_panel(&mut self, panel: PanelConfig) -> Result<(), LayoutError> {
        if self.panels.iter().any(|p| p.id == panel.id) {
            return Err(LayoutError::DuplicatePanel(panel.id));
        }
        self.panels.push(panel);
        Ok(())
    }

    pub fn remove_panel(&mut self, panel_id: &str) -> Result<PanelConfig, LayoutError> {
        if self.panels.len() <= 1 {
            return Err(LayoutError::CannotRemoveLastPanel);
        }
        let idx = self
            .panels
            .iter()
            .position(|p| p.id == panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        Ok(self.panels.remove(idx))
    }

    pub fn set_panel_edge(
        &mut self,
        panel_id: &str,
        edge: PanelEdge,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        panel.edge = edge;
        Ok(())
    }

    pub fn set_panel_visibility(
        &mut self,
        panel_id: &str,
        visibility: PanelVisibility,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        panel.visibility = visibility;
        Ok(())
    }

    pub fn set_panel_mode(
        &mut self,
        panel_id: &str,
        mode: PanelMode,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        panel.mode = mode;
        match mode {
            PanelMode::Dock if panel.width_mode == PanelWidthMode::Full => {
                panel.width_mode = PanelWidthMode::FitContent;
            }
            PanelMode::Bar if panel.width_mode == PanelWidthMode::FitContent => {
                panel.width_mode = PanelWidthMode::Full;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn add_widget(
        &mut self,
        panel_id: &str,
        zone: ZoneId,
        widget: WidgetConfig,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        if find_widget_location(&panel.zones, &widget.id).is_some() {
            return Err(LayoutError::DuplicateWidget {
                panel_id: panel_id.to_string(),
                widget_id: widget.id,
            });
        }
        panel.zones.zone_mut(zone).push(widget);
        Ok(())
    }

    pub fn remove_widget(
        &mut self,
        panel_id: &str,
        widget_id: &str,
    ) -> Result<WidgetConfig, LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let (zone, idx) = find_widget_location(&panel.zones, widget_id).ok_or_else(|| {
            LayoutError::WidgetNotFound {
                panel_id: panel_id.to_string(),
                widget_id: widget_id.to_string(),
            }
        })?;
        Ok(panel.zones.zone_mut(zone).remove(idx))
    }

    pub fn set_widget_visible(
        &mut self,
        panel_id: &str,
        widget_id: &str,
        visible: bool,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let (zone, idx) = find_widget_location(&panel.zones, widget_id).ok_or_else(|| {
            LayoutError::WidgetNotFound {
                panel_id: panel_id.to_string(),
                widget_id: widget_id.to_string(),
            }
        })?;
        panel.zones.zone_mut(zone)[idx].visible = visible;
        Ok(())
    }

    pub fn move_widget(
        &mut self,
        panel_id: &str,
        widget_id: &str,
        target_zone: ZoneId,
        target_index: Option<usize>,
    ) -> Result<(), LayoutError> {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let (src_zone, src_idx) =
            find_widget_location(&panel.zones, widget_id).ok_or_else(|| {
                LayoutError::WidgetNotFound {
                    panel_id: panel_id.to_string(),
                    widget_id: widget_id.to_string(),
                }
            })?;
        let widget = panel.zones.zone_mut(src_zone).remove(src_idx);
        let dest = panel.zones.zone_mut(target_zone);
        let insert_at = target_index.unwrap_or(dest.len()).min(dest.len());
        dest.insert(insert_at, widget);
        Ok(())
    }

    /// Devuelve las apps ancladas efectivas para un `TaskList` dentro de `panel_id`.
    pub fn effective_pinned_apps<'a>(
        &'a self,
        panel_id: &str,
        widget_id: Option<&str>,
    ) -> Option<&'a [PinnedApp]> {
        let panel = self.panel(panel_id)?;
        let widget = find_task_list_widget(&panel.zones, widget_id)?;
        let opts = widget.task_list.as_ref();
        match opts {
            Some(o) if !o.use_shared_pins => Some(&o.pinned_apps),
            Some(o) if !o.pinned_apps.is_empty() => Some(&o.pinned_apps),
            _ => Some(&self.pinned_apps),
        }
    }

    /// Actualiza opciones del `TaskList` indicado (o el primero del panel) sin tocar otros paneles.
    pub fn update_task_list_options<F>(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        f: F,
    ) -> Result<(), LayoutError>
    where
        F: FnOnce(&mut TaskListOptions),
    {
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let widget = find_task_list_widget_mut(&mut panel.zones, widget_id)
            .ok_or_else(|| LayoutError::TaskListNotFound(panel_id.to_string()))?;
        let opts = widget.task_list.get_or_insert_with(TaskListOptions::default);
        f(opts);
        Ok(())
    }

    /// Ancla una app únicamente en el `TaskList` de `panel_id` (materializa copia local si heredaba compartidas).
    pub fn pin_app_in_panel(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        app: PinnedApp,
    ) -> Result<(), LayoutError> {
        let shared_snapshot = self.pinned_apps.clone();
        self.update_task_list_options(panel_id, widget_id, |opts| {
            materialize_local_pins(opts, &shared_snapshot);
            if !opts.pinned_apps.iter().any(|p| p.id == app.id) {
                opts.pinned_apps.push(app);
            }
        })
    }

    /// Desancla una app únicamente en el `TaskList` de `panel_id`.
    pub fn unpin_app_in_panel(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        app_id: &str,
    ) -> Result<PinnedApp, LayoutError> {
        let shared_snapshot = self.pinned_apps.clone();
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let widget = find_task_list_widget_mut(&mut panel.zones, widget_id)
            .ok_or_else(|| LayoutError::TaskListNotFound(panel_id.to_string()))?;
        let opts = widget.task_list.get_or_insert_with(TaskListOptions::default);
        materialize_local_pins(opts, &shared_snapshot);
        let idx = opts
            .pinned_apps
            .iter()
            .position(|p| p.id == app_id)
            .ok_or_else(|| LayoutError::PinnedAppNotFound {
                panel_id: panel_id.to_string(),
                app_id: app_id.to_string(),
            })?;
        Ok(opts.pinned_apps.remove(idx))
    }

    /// Reordena una app anclada dentro del `TaskList` de `panel_id`.
    pub fn reorder_pinned_app_in_panel(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        app_id: &str,
        new_index: usize,
    ) -> Result<(), LayoutError> {
        let shared_snapshot = self.pinned_apps.clone();
        let panel = self
            .panel_mut(panel_id)
            .ok_or_else(|| LayoutError::PanelNotFound(panel_id.to_string()))?;
        let widget = find_task_list_widget_mut(&mut panel.zones, widget_id)
            .ok_or_else(|| LayoutError::TaskListNotFound(panel_id.to_string()))?;
        let opts = widget.task_list.get_or_insert_with(TaskListOptions::default);
        materialize_local_pins(opts, &shared_snapshot);
        let idx = opts
            .pinned_apps
            .iter()
            .position(|p| p.id == app_id)
            .ok_or_else(|| LayoutError::PinnedAppNotFound {
                panel_id: panel_id.to_string(),
                app_id: app_id.to_string(),
            })?;
        let app = opts.pinned_apps.remove(idx);
        let target = new_index.min(opts.pinned_apps.len());
        opts.pinned_apps.insert(target, app);
        Ok(())
    }

    /// Oculta una app (por `key`, `aumid` o `exe`) en el `TaskList` de `panel_id`.
    pub fn hide_app_in_panel(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        app_key: String,
    ) -> Result<(), LayoutError> {
        self.update_task_list_options(panel_id, widget_id, |opts| {
            let lower = app_key.to_ascii_lowercase();
            if !opts
                .hidden_apps
                .iter()
                .any(|k| k.to_ascii_lowercase() == lower)
            {
                opts.hidden_apps.push(app_key);
            }
        })
    }

    /// Vuelve a mostrar una app oculta en el `TaskList` de `panel_id`.
    pub fn unhide_app_in_panel(
        &mut self,
        panel_id: &str,
        widget_id: Option<&str>,
        app_key: &str,
    ) -> Result<(), LayoutError> {
        self.update_task_list_options(panel_id, widget_id, |opts| {
            let lower = app_key.to_ascii_lowercase();
            opts.hidden_apps
                .retain(|k| k.to_ascii_lowercase() != lower);
        })
    }
}

fn materialize_local_pins(opts: &mut TaskListOptions, shared: &[PinnedApp]) {
    if opts.use_shared_pins {
        if opts.pinned_apps.is_empty() {
            opts.pinned_apps = shared.to_vec();
        }
        opts.use_shared_pins = false;
    }
}

fn find_widget_location(zones: &PanelZones, widget_id: &str) -> Option<(ZoneId, usize)> {
    for zone in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
        if let Some(idx) = zones.zone(zone).iter().position(|w| w.id == widget_id) {
            return Some((zone, idx));
        }
    }
    None
}

fn find_task_list_widget<'a>(
    zones: &'a PanelZones,
    widget_id: Option<&str>,
) -> Option<&'a WidgetConfig> {
    for zone in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
        for widget in zones.zone(zone) {
            if widget.kind == WidgetKind::TaskList
                && widget_id.map_or(true, |id| widget.id == id)
            {
                return Some(widget);
            }
        }
    }
    None
}

fn find_task_list_widget_mut<'a>(
    zones: &'a mut PanelZones,
    widget_id: Option<&str>,
) -> Option<&'a mut WidgetConfig> {
    let mut found = None;
    for zone in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
        if let Some(idx) = zones.zone(zone).iter().position(|widget| {
            widget.kind == WidgetKind::TaskList && widget_id.map_or(true, |id| widget.id == id)
        }) {
            found = Some((zone, idx));
            break;
        }
    }
    let (zone, idx) = found?;
    zones.zone_mut(zone).get_mut(idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::build_preset;

    #[test]
    fn panel_visibility_defaults_and_updates_independently_by_panel_id() {
        let raw = r#"{
            "panels": [
                { "id": "panel-top", "edge": "top", "mode": "bar" },
                { "id": "panel-dock", "edge": "bottom", "mode": "dock" }
            ]
        }"#;
        let mut cfg: LayoutConfig = serde_json::from_str(raw).unwrap();
        assert_eq!(cfg.panel("panel-top").unwrap().visibility, PanelVisibility::AlwaysVisible);
        assert_eq!(cfg.panel("panel-dock").unwrap().visibility, PanelVisibility::AlwaysVisible);

        cfg.set_panel_visibility("panel-dock", PanelVisibility::AutoHide).unwrap();
        assert_eq!(cfg.panel("panel-top").unwrap().visibility, PanelVisibility::AlwaysVisible);
        assert_eq!(cfg.panel("panel-dock").unwrap().visibility, PanelVisibility::AutoHide);
    }

    #[test]
    fn minimal_hand_edited_json_uses_defaults_and_unknown_kind() {
        let raw = r#"{
            "panels": [
                {
                    "id": "p1",
                    "zones": {
                        "start": [{ "id": "w1", "kind": "future_widget" }],
                        "end": [{ "id": "clk", "kind": "clock" }]
                    }
                }
            ]
        }"#;
        let cfg: LayoutConfig = serde_json::from_str(raw).expect("JSON mínimo válido");
        assert_eq!(cfg.version, CURRENT_LAYOUT_VERSION);
        let p = cfg.panel("p1").expect("panel p1");
        assert_eq!(p.edge, PanelEdge::Top);
        assert_eq!(p.mode, PanelMode::Bar);
        assert_eq!(p.width_mode, PanelWidthMode::Full);
        assert_eq!(p.float_margin_dp, 8);
        assert_eq!(p.zones.start[0].kind, WidgetKind::Unknown);
        assert!(p.zones.start[0].visible);
    }

    #[test]
    fn move_clock_to_center_and_roundtrip_json() {
        let mut cfg = build_preset(LayoutPreset::WinRust);
        cfg.move_widget("panel-top", "w-clock", ZoneId::Center, None)
            .expect("mover reloj al centro");
        assert!(cfg
            .panel("panel-top")
            .unwrap()
            .zones
            .center
            .iter()
            .any(|w| w.id == "w-clock"));

        let json = serde_json::to_string_pretty(&cfg).expect("serializar layout");
        let parsed: LayoutConfig = serde_json::from_str(&json).expect("deserializar layout");
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn task_list_edits_are_isolated_by_panel_id() {
        let mut cfg = build_preset(LayoutPreset::Muelle);
        let shared_before = cfg.pinned_apps.len();

        cfg.pin_app_in_panel(
            "panel-dock",
            None,
            PinnedApp {
                id: "browser".to_string(),
                label: "Vivaldi".to_string(),
                target: "vivaldi.exe".to_string(),
                args: Vec::new(),
                aumid: None,
                icon: None,
            },
        )
        .expect("anclar en panel-dock");

        cfg.reorder_pinned_app_in_panel("panel-dock", None, "browser", 0)
            .expect("reordenar en panel-dock");
        cfg.update_task_list_options("panel-dock", None, |opts| {
            opts.show_labels = true;
            opts.group_by_app = false;
        })
        .expect("editar opciones en panel-dock");
        cfg.hide_app_in_panel("panel-dock", None, "notepad.exe".to_string())
            .expect("ocultar app en panel-dock");

        // Las apps compartidas raíz no deben verse alteradas.
        assert_eq!(cfg.pinned_apps.len(), shared_before);
        let dock_pins = cfg
            .effective_pinned_apps("panel-dock", None)
            .expect("pins de panel-dock");
        assert_eq!(dock_pins[0].id, "browser");
    }
}
