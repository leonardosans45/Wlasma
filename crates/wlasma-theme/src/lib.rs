//! Stub de temas para Wlasma (Día 0).
//!
//! En el Hito 3 este crate leerá paquetes de la KDE Store
//! (`.colors`, `metadata.json` y recursos SVG). Por ahora no incluye
//! archivos JSON de temas ni shaders.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Placeholder para representar un paquete de tema de la KDE Store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeThemePackage {
    /// Nombre lógico del paquete de tema.
    pub name: String,
    /// Directorio raíz donde residen `.colors`, `metadata.json` y SVGs.
    pub root_dir: Option<PathBuf>,
}
