//! Mensajes IPC tipados y serializables para la comunicación interna de Wlasma.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errores de serialización/deserialización de mensajes IPC.
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("error de serialización JSON en IPC: {0}")]
    Json(#[from] serde_json::Error),
}

/// Comandos que los módulos de Wlasma pueden enviar al proceso de sesión.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShellCommand {
    /// Comprobación de salud del proceso de sesión.
    Ping,
    /// Solicitud para lanzar una aplicación o ejecutable.
    LaunchApp { target: String },
    /// Solicitud de cierre limpio de la sesión de Wlasma.
    Shutdown,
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
}

#[cfg(test)]
mod tests {
    use super::ShellCommand;

    #[test]
    fn roundtrip_all_variants() {
        let cases = [
            ShellCommand::Ping,
            ShellCommand::LaunchApp {
                target: "notepad.exe".to_string(),
            },
            ShellCommand::Shutdown,
        ];

        for cmd in cases {
            let encoded = cmd.to_json().expect("serialización válida");
            let decoded = ShellCommand::from_json(&encoded).expect("deserialización válida");
            assert_eq!(decoded, cmd);
        }
    }
}
