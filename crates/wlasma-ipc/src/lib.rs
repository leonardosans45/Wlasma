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
    pub height_px: i32,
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
    /// Cierra y elimina un panel existente de la sesión.
    RemovePanel { panel_id: String },
    /// Lista todos los paneles registrados en la sesión.
    ListPanels,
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
    use super::{default_pipe_name, IpcError, PanelInfo, PanelMode, ShellCommand, ShellResponse};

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
    fn default_pipe_name_has_win32_prefix() {
        assert!(default_pipe_name().starts_with(r"\\.\pipe\wlasma-session-"));
    }
}
