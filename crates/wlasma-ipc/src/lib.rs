//! Mensajes IPC tipados y serializables (JSONL) para la comunicación local de Wlasma.

#![forbid(unsafe_code)]

use std::fmt;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::str::FromStr;
use std::thread;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use thiserror::Error;
pub use wlasma_layout::{
    LayoutConfig, LayoutPreset, PanelEdge as LayoutPanelEdge, PanelVisibility as LayoutPanelVisibility,
    PinnedApp, WidgetKind, ZoneId,
};

/// Nombre base del Named Pipe de Wlasma cuando no se dispone de usuario de sesión.
pub const DEFAULT_PIPE_NAME: &str = r"\\.\pipe\wlasma-session-ipc";

const ERROR_PIPE_BUSY: i32 = 231;
const CLIENT_CONNECT_RETRIES: usize = 10;
const CLIENT_RETRY_DELAY_MS: u64 = 30;

/// Devuelve el nombre de Named Pipe por defecto asociado a la sesión del usuario actual.
pub fn default_pipe_name() -> String {
    match std::env::var("USERNAME") {
        Ok(user) => {
            let sanitized: String = user
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if sanitized.is_empty() {
                DEFAULT_PIPE_NAME.to_string()
            } else {
                format!(r"\\.\pipe\wlasma-session-{sanitized}")
            }
        }
        Err(_) => DEFAULT_PIPE_NAME.to_string(),
    }
}

/// Errores de serialización/deserialización y transporte IPC.
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("error de serialización JSON en IPC: {0}")]
    Json(#[from] serde_json::Error),

    #[error("mensaje IPC vacío")]
    EmptyMessage,

    #[error("error de E/S en Named Pipe: {0}")]
    Io(#[from] std::io::Error),
}

/// Modo de comportamiento de un panel/barra de Wlasma.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelMode {
    /// Barra acoplada al borde de pantalla que reserva workarea.
    #[default]
    Bar,
    /// Modo dock (base arquitectónica para Hito 4C).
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
            other => Err(format!("modo de panel inválido '{other}' (usa 'bar' o 'dock')")),
        }
    }
}

/// Información serializable de un panel registrado en `wlasma-session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelInfo {
    pub panel_id: String,
    pub edge: String,
    pub mode: PanelMode,
    #[serde(default)]
    pub visibility: LayoutPanelVisibility,
    pub height_px: i32,
}

/// Información serializable de una ventana de usuario abierta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    #[serde(default)]
    pub aumid: Option<String>,
    pub exe: String,
    pub minimized: bool,
    pub active: bool,
}

/// Comandos que los módulos o `wlasma-ctl` pueden enviar al proceso de sesión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellCommand {
    /// Comprobación de salud del proceso de sesión.
    Ping,
    /// Solicitud para lanzar una aplicación o ejecutable.
    LaunchApp { target: String },
    /// Solicitud de cambio de tema en caliente desde una carpeta KDE Store.
    SwitchTheme {
        path: String,
        #[serde(default)]
        profile: Option<String>,
    },
    /// Registro base de un nuevo panel (preparación multi-barra).
    CreatePanel {
        #[serde(default)]
        panel_id: Option<String>,
        edge: String,
        #[serde(default)]
        mode: PanelMode,
    },
    /// Cambio de modo (`bar` / `dock`) para un panel existente.
    SetPanelMode { panel_id: String, mode: PanelMode },
    /// Cambio de visibilidad (`always_visible` / `auto_hide`) para un panel existente.
    SetPanelVisibility {
        panel_id: String,
        visibility: LayoutPanelVisibility,
    },
    /// Cierra y elimina un panel existente de la sesión.
    RemovePanel { panel_id: String },
    /// Lista todos los paneles registrados en la sesión.
    ListPanels,
    /// Devuelve el `wlasma-layout.json` activo en la sesión (solo lectura).
    GetLayout,
    /// Aplica un preset integrado (`winrust`, `pixelperch`, `muelle`) y lo guarda.
    ApplyPreset { preset: LayoutPreset },
    /// Cambia el borde (`top` / `bottom`) de un panel específico.
    SetPanelEdge {
        panel_id: String,
        edge: LayoutPanelEdge,
    },
    /// Añade un widget a una zona (`start`/`center`/`end`) de `panel_id`.
    AddWidget {
        panel_id: String,
        zone: ZoneId,
        #[serde(default)]
        widget_id: Option<String>,
        kind: WidgetKind,
        #[serde(default)]
        label: Option<String>,
    },
    /// Mueve o reordena un widget dentro de `panel_id`.
    MoveWidget {
        panel_id: String,
        widget_id: String,
        target_zone: ZoneId,
        #[serde(default)]
        target_index: Option<usize>,
    },
    /// Elimina un widget de `panel_id`.
    RemoveWidget { panel_id: String, widget_id: String },
    /// Muestra u oculta un widget individual de `panel_id`.
    SetWidgetVisible {
        panel_id: String,
        widget_id: String,
        visible: bool,
    },
    /// Ancla una app en el `TaskList` de `panel_id`.
    PinApp {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        app: PinnedApp,
    },
    /// Desancla una app en el `TaskList` de `panel_id`.
    UnpinApp {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        app_id: String,
    },
    /// Reordena una app anclada dentro del `TaskList` de `panel_id`.
    ReorderPinnedApp {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        app_id: String,
        new_index: usize,
    },
    /// Oculta una app dentro del `TaskList` de `panel_id`.
    HideTaskApp {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        app_key: String,
    },
    /// Vuelve a mostrar una app oculta dentro del `TaskList` de `panel_id`.
    UnhideTaskApp {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        app_key: String,
    },
    /// Actualiza opciones de visualización/agrupación del `TaskList` de `panel_id`.
    UpdateTaskListOptions {
        panel_id: String,
        #[serde(default)]
        widget_id: Option<String>,
        #[serde(default)]
        show_pinned: Option<bool>,
        #[serde(default)]
        show_labels: Option<bool>,
        #[serde(default)]
        show_icons: Option<bool>,
        #[serde(default)]
        show_active_indicator: Option<bool>,
        #[serde(default)]
        group_by_app: Option<bool>,
    },
    /// Devuelve el snapshot en memoria de ventanas abiertas (solo lectura).
    ListWindows,
    /// Activa, restaura o minimiza una ventana por su `hwnd`.
    ActivateWindow { hwnd: isize },
    /// Solicitud de cierre limpio de la sesión de Wlasma.
    Shutdown,
}

/// Respuestas devueltas por `wlasma-session` tras procesar un `ShellCommand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellResponse {
    /// Respuesta a `ShellCommand::Ping`.
    Pong,
    /// Confirmación de lanzamiento de una aplicación.
    Launched { target: String },
    /// Confirmación de cambio de tema en caliente.
    ThemeSwitched { name: String, profile: String },
    /// Confirmación de registro de un nuevo panel.
    PanelCreated { panel: PanelInfo },
    /// Confirmación de cambio de modo de un panel.
    PanelModeUpdated { panel_id: String, mode: PanelMode },
    /// Confirmación de cierre y eliminación de un panel.
    PanelRemoved { panel_id: String },
    /// Lista de paneles registrados en la sesión.
    Panels { panels: Vec<PanelInfo> },
    /// Layout completo activo en la sesión.
    Layout { config: LayoutConfig },
    /// Confirmación de actualización persistida en `wlasma-layout.json`.
    LayoutUpdated { message: String },
    /// Snapshot de ventanas abiertas de usuario.
    Windows { windows: Vec<WindowInfo> },
    /// Confirmación de activación o minimización de ventana.
    WindowActivated { hwnd: isize },
    /// Confirmación de inicio de cierre limpio de la sesión.
    ShuttingDown,
    /// Error al procesar o ejecutar un comando.
    Error { message: String },
}

/// Codifica cualquier mensaje serializable como una línea JSONL terminada en `\n`.
pub fn encode_jsonl<T: Serialize>(value: &T) -> Result<String, IpcError> {
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    Ok(line)
}

/// Decodifica una línea JSONL recortando saltos de línea finales (`\r\n` / `\n`).
pub fn decode_jsonl<T: DeserializeOwned>(line: &str) -> Result<T, IpcError> {
    let trimmed = line.trim_end_matches(&['\r', '\n'][..]).trim();
    if trimmed.is_empty() {
        return Err(IpcError::EmptyMessage);
    }
    Ok(serde_json::from_str(trimmed)?)
}

impl ShellCommand {
    /// Serializa el comando a JSON.
    pub fn to_json(&self) -> Result<String, IpcError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Deserializa un comando desde una cadena JSON.
    pub fn from_json(raw: &str) -> Result<Self, IpcError> {
        Ok(serde_json::from_str(raw)?)
    }

    /// Serializa el comando como una línea JSONL terminada en `\n`.
    pub fn to_jsonl(&self) -> Result<String, IpcError> {
        encode_jsonl(self)
    }

    /// Deserializa un comando desde una línea JSONL.
    pub fn from_jsonl(line: &str) -> Result<Self, IpcError> {
        decode_jsonl(line)
    }
}

impl ShellResponse {
    /// Serializa la respuesta a JSON.
    pub fn to_json(&self) -> Result<String, IpcError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Deserializa una respuesta desde una cadena JSON.
    pub fn from_json(raw: &str) -> Result<Self, IpcError> {
        Ok(serde_json::from_str(raw)?)
    }

    /// Serializa la respuesta como una línea JSONL terminada en `\n`.
    pub fn to_jsonl(&self) -> Result<String, IpcError> {
        encode_jsonl(self)
    }

    /// Deserializa una respuesta desde una línea JSONL.
    pub fn from_jsonl(line: &str) -> Result<Self, IpcError> {
        decode_jsonl(line)
    }
}

/// Envía un `ShellCommand` al Named Pipe de `wlasma-session` y devuelve su `ShellResponse`.
pub fn send_command(pipe_name: &str, command: &ShellCommand) -> Result<ShellResponse, IpcError> {
    let mut file = open_pipe_with_retry(pipe_name)?;
    let payload = command.to_jsonl()?;
    file.write_all(payload.as_bytes())?;
    file.flush()?;

    let mut reader = BufReader::new(file);
    let mut response_line = String::new();
    let bytes_read = reader.read_line(&mut response_line)?;
    if bytes_read == 0 {
        return Err(IpcError::EmptyMessage);
    }

    ShellResponse::from_jsonl(&response_line)
}

fn open_pipe_with_retry(pipe_name: &str) -> Result<std::fs::File, IpcError> {
    let mut last_err = None;

    for attempt in 0..CLIENT_CONNECT_RETRIES {
        match OpenOptions::new().read(true).write(true).open(pipe_name) {
            Ok(file) => return Ok(file),
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                last_err = Some(err);
                if attempt + 1 < CLIENT_CONNECT_RETRIES {
                    thread::sleep(Duration::from_millis(CLIENT_RETRY_DELAY_MS));
                }
            }
            Err(err) => return Err(IpcError::Io(err)),
        }
    }

    Err(IpcError::Io(last_err.expect("al menos un reintento ejecutado")))
}

#[cfg(test)]
mod tests {
    use super::{
        default_pipe_name, IpcError, LayoutPanelEdge, LayoutPreset, PanelInfo, PanelMode,
        ShellCommand, ShellResponse, ZoneId,
    };

    #[test]
    fn roundtrip_commands_jsonl() {
        let cases = [
            ShellCommand::Ping,
            ShellCommand::LaunchApp {
                target: "notepad.exe".to_string(),
            },
            ShellCommand::SwitchTheme {
                path: r"C:\themes\XenDark".to_string(),
                profile: Some("dark".to_string()),
            },
            ShellCommand::CreatePanel {
                panel_id: Some("panel-2".to_string()),
                edge: "bottom".to_string(),
                mode: PanelMode::Dock,
            },
            ShellCommand::SetPanelMode {
                panel_id: "panel-1".to_string(),
                mode: PanelMode::Dock,
            },
            ShellCommand::RemovePanel {
                panel_id: "panel-2".to_string(),
            },
            ShellCommand::ListPanels,
            ShellCommand::Shutdown,
        ];

        for cmd in cases {
            let encoded = cmd.to_jsonl().expect("serialización JSONL válida");
            assert!(encoded.ends_with('\n'));
            let decoded = ShellCommand::from_jsonl(&encoded).expect("deserialización JSONL válida");
            assert_eq!(decoded, cmd);
        }
    }

    #[test]
    fn create_panel_defaults_id_and_mode() {
        let decoded = ShellCommand::from_jsonl(r#"{"type":"create_panel","edge":"bottom"}"#)
            .expect("deserialización con defaults válida");
        assert_eq!(
            decoded,
            ShellCommand::CreatePanel {
                panel_id: None,
                edge: "bottom".to_string(),
                mode: PanelMode::Bar,
            }
        );
    }

    #[test]
    fn roundtrip_responses_jsonl_with_crlf() {
        let sample_panel = PanelInfo {
            panel_id: "panel-1".to_string(),
            edge: "top".to_string(),
            mode: PanelMode::Bar,
            visibility: crate::LayoutPanelVisibility::AlwaysVisible,
            height_px: 40,
        };
        let cases = [
            ShellResponse::Pong,
            ShellResponse::Launched {
                target: "calc.exe".to_string(),
            },
            ShellResponse::ThemeSwitched {
                name: "Xen Dark".to_string(),
                profile: "DarkAero".to_string(),
            },
            ShellResponse::PanelCreated {
                panel: sample_panel.clone(),
            },
            ShellResponse::PanelModeUpdated {
                panel_id: "panel-1".to_string(),
                mode: PanelMode::Dock,
            },
            ShellResponse::PanelRemoved {
                panel_id: "panel-2".to_string(),
            },
            ShellResponse::Panels {
                panels: vec![sample_panel],
            },
            ShellResponse::ShuttingDown,
            ShellResponse::Error {
                message: "fallo de prueba".to_string(),
            },
        ];

        for resp in cases {
            let encoded = format!("{}\r\n", resp.to_json().expect("serialización válida"));
            let decoded = ShellResponse::from_jsonl(&encoded).expect("deserialización válida");
            assert_eq!(decoded, resp);
        }
    }

    #[test]
    fn reject_empty_jsonl_message() {
        assert!(matches!(
            ShellCommand::from_jsonl("  \r\n"),
            Err(IpcError::EmptyMessage)
        ));
    }

    #[test]
    fn roundtrip_layout_and_task_commands() {
        let cases = [
            ShellCommand::GetLayout,
            ShellCommand::ApplyPreset {
                preset: LayoutPreset::Muelle,
            },
            ShellCommand::SetPanelEdge {
                panel_id: "panel-top".to_string(),
                edge: LayoutPanelEdge::Bottom,
            },
            ShellCommand::MoveWidget {
                panel_id: "panel-top".to_string(),
                widget_id: "w-clock".to_string(),
                target_zone: ZoneId::Center,
                target_index: Some(0),
            },
            ShellCommand::UpdateTaskListOptions {
                panel_id: "panel-dock".to_string(),
                widget_id: None,
                show_pinned: Some(true),
                show_labels: Some(false),
                show_icons: Some(true),
                show_active_indicator: Some(true),
                group_by_app: Some(false),
            },
        ];

        for cmd in cases {
            let line = cmd.to_jsonl().expect("serializar comando layout");
            let parsed = ShellCommand::from_jsonl(&line).expect("deserializar comando layout");
            assert_eq!(parsed, cmd);
        }

        let resp = ShellResponse::LayoutUpdated {
            message: "ok".to_string(),
        };
        let rline = resp.to_jsonl().expect("serializar respuesta layout");
        assert_eq!(ShellResponse::from_jsonl(&rline).unwrap(), resp);
    }

    #[test]
    fn windows_commands_and_responses_roundtrip() {
        let cmd_list = ShellCommand::ListWindows;
        let line = cmd_list.to_jsonl().unwrap();
        assert_eq!(ShellCommand::from_jsonl(&line).unwrap(), cmd_list);

        let cmd_act = ShellCommand::ActivateWindow { hwnd: 4242 };
        let line = cmd_act.to_jsonl().unwrap();
        assert_eq!(ShellCommand::from_jsonl(&line).unwrap(), cmd_act);

        let resp_list = ShellResponse::Windows {
            windows: vec![crate::WindowInfo {
                hwnd: 4242,
                title: "Bloc de notas".to_string(),
                aumid: None,
                exe: r"C:\Windows\notepad.exe".to_string(),
                minimized: false,
                active: true,
            }],
        };
        let rline = resp_list.to_jsonl().unwrap();
        assert_eq!(ShellResponse::from_jsonl(&rline).unwrap(), resp_list);

        let resp_act = ShellResponse::WindowActivated { hwnd: 4242 };
        let rline = resp_act.to_jsonl().unwrap();
        assert_eq!(ShellResponse::from_jsonl(&rline).unwrap(), resp_act);
    }

    #[test]
    fn default_pipe_name_has_win32_prefix() {
        assert!(default_pipe_name().starts_with(r"\\.\pipe\wlasma-session-"));
    }
}
