//! Descubrimiento de archivos de colores, carpetas de iconos (ej. `Nova 7`) y SVGs.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ThemeError;

const MAX_SCAN_DEPTH: usize = 8;

/// Recursos descubiertos dentro de la carpeta de un paquete KDE Store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeAssets {
    /// Ruta relativa al archivo `.colors` o `colors` principal del tema.
    pub color_scheme_file: Option<PathBuf>,
    /// Carpetas relativas candidatas a contener iconos (`icons/`, `Nova 7`, etc.).
    pub icon_dirs: Vec<PathBuf>,
    /// Rutas relativas a archivos `.svg` / `.svgz` encontrados en el paquete.
    pub svg_files: Vec<PathBuf>,
}

impl ThemeAssets {
    /// Resuelve la ruta absoluta de un SVG buscando por ruta relativa exacta o por nombre/stem.
    pub fn resolve_svg(&self, root_dir: &Path, query: &str) -> Option<PathBuf> {
        let normalized_query = query.replace('\\', "/").to_ascii_lowercase();

        if let Some(found) = self.svg_files.iter().find(|rel| {
            let rel_str = rel.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
            rel_str == normalized_query
        }) {
            return Some(root_dir.join(found));
        }

        self.svg_files
            .iter()
            .find(|rel| {
                let file_name = rel
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase);
                let stem = rel
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase);
                file_name.as_deref() == Some(normalized_query.as_str())
                    || stem.as_deref() == Some(normalized_query.as_str())
            })
            .map(|rel| root_dir.join(rel))
    }
}

/// Escanea recursivamente `root_dir` para descubrir `.colors`, carpetas de iconos y SVGs.
pub fn discover_assets(root_dir: &Path) -> Result<ThemeAssets, ThemeError> {
    let mut assets = ThemeAssets::default();
    walk_dir(root_dir, root_dir, 0, &mut assets)?;
    assets.icon_dirs.sort();
    assets.svg_files.sort();
    Ok(assets)
}

fn walk_dir(
    root_dir: &Path,
    current_dir: &Path,
    depth: usize,
    assets: &mut ThemeAssets,
) -> Result<(), ThemeError> {
    if depth > MAX_SCAN_DEPTH {
        return Ok(());
    }

    let entries = fs::read_dir(current_dir).map_err(|source| ThemeError::Io {
        path: current_dir.to_path_buf(),
        source,
    })?;

    for entry_result in entries {
        let entry = entry_result.map_err(|source| ThemeError::Io {
            path: current_dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| ThemeError::Io {
            path: path.clone(),
            source,
        })?;
        if file_type.is_symlink() {
            continue;
        }

        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') {
            continue;
        }

        let rel = path.strip_prefix(root_dir).unwrap_or(&path).to_path_buf();

        if file_type.is_dir() {
            let lower = name_str.to_ascii_lowercase();
            if lower.contains("icon") || lower.contains("nova") {
                assets.icon_dirs.push(rel.clone());
            }
            walk_dir(root_dir, &path, depth + 1, assets)?;
        } else if file_type.is_file() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            let lower_name = name_str.to_ascii_lowercase();

            if assets.color_scheme_file.is_none()
                && (ext.as_deref() == Some("colors") || lower_name == "colors")
            {
                assets.color_scheme_file = Some(rel);
            } else if matches!(ext.as_deref(), Some("svg") | Some("svgz")) {
                assets.svg_files.push(rel);
            }
        }
    }

    Ok(())
}
