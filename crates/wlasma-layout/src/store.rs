//! Carga y guardado atómico de `wlasma-layout.json`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::presets::build_preset;
use crate::schema::{LayoutConfig, LayoutPreset};
use crate::LayoutError;

/// Ruta estándar de `wlasma-layout.json` (`%APPDATA%\Wlasma\wlasma-layout.json`).
pub fn default_layout_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("Wlasma").join("wlasma-layout.json")
    } else {
        std::env::temp_dir().join("wlasma-layout.json")
    }
}

/// Carga un archivo `wlasma-layout.json` existente.
pub fn load_layout(path: &Path) -> Result<LayoutConfig, LayoutError> {
    let raw = fs::read_to_string(path).map_err(|source| LayoutError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let cfg: LayoutConfig = serde_json::from_str(&raw)?;
    Ok(cfg)
}

/// Carga el layout desde disco o devuelve el preset `fallback` si el archivo aún no existe.
pub fn load_or_default(path: &Path, fallback: LayoutPreset) -> Result<LayoutConfig, LayoutError> {
    if !path.exists() {
        return Ok(build_preset(fallback));
    }
    load_layout(path)
}

/// Guarda `config` en `path` de forma atómica escribiendo primero a `<path>.tmp`.
pub fn save_layout_atomic(path: &Path, config: &LayoutConfig) -> Result<(), LayoutError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|source| LayoutError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }

    let json = serde_json::to_string_pretty(config)?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, json).map_err(|source| LayoutError::Io {
        path: tmp_path.clone(),
        source,
    })?;

    if path.exists() {
        fs::remove_file(path).map_err(|source| LayoutError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    fs::rename(&tmp_path, path).map_err(|source| LayoutError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{load_or_default, save_layout_atomic};
    use crate::presets::build_preset;
    use crate::schema::{LayoutPreset, ZoneId};

    #[test]
    fn load_or_default_and_atomic_save_roundtrip() {
        let dir = std::env::temp_dir().join(format!("wlasma-layout-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("wlasma-layout.json");

        let default_cfg = load_or_default(&path, LayoutPreset::Muelle).expect("preset fallback");
        assert_eq!(default_cfg.panels.len(), 2);

        let mut modified = default_cfg.clone();
        modified
            .move_widget("panel-top", "t-clock", ZoneId::End, Some(0))
            .expect("mover reloj");
        save_layout_atomic(&path, &modified).expect("guardado atómico");

        let reloaded = load_or_default(&path, LayoutPreset::WinRust).expect("recarga");
        assert_eq!(reloaded, modified);

        // Sobrescritura atómica en segunda pasada.
        let pp = build_preset(LayoutPreset::PixelPerch);
        save_layout_atomic(&path, &pp).expect("sobrescritura atómica");
        let reloaded2 = load_or_default(&path, LayoutPreset::WinRust).expect("segunda recarga");
        assert_eq!(reloaded2, pp);

        let _ = fs::remove_dir_all(&dir);
    }
}
