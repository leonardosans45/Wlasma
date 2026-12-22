//! Parser de paquetes de temas de la KDE Store para Wlasma (Hito 3).
//!
//! Soporta lectura de `metadata.json`, esquemas `.colors` (estilo INI),
//! descubrimiento de assets SVG/iconos (por ejemplo `Nova 7`) y mapeo inicial
//! hacia tokens `AeroPaletteTokens` (`LightAero` / `DarkAero`).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod aero;
pub mod assets;
pub mod color;
pub mod frame_svg;
pub mod metadata;
pub mod surface;

pub use aero::{AeroPaletteTokens, AeroProfile};
pub use assets::ThemeAssets;
pub use color::{KdeColorGroup, KdeColorScheme, RgbaColor};
pub use frame_svg::{FrameBorders, PanelEdge};
pub use metadata::{KdeAuthor, KdeThemeMetadata};
pub use surface::ThemeSurfaceMetrics;

/// Errores al cargar o parsear un paquete de tema KDE Store.
#[derive(Debug, Error)]
pub enum ThemeError {
    #[error("la ruta del paquete de tema no existe o no es un directorio: {0}")]
    InvalidPackageDir(PathBuf),

    #[error("la carpeta no contiene metadata.json, archivo .colors ni assets SVG/iconos: {0}")]
    EmptyThemePackage(PathBuf),

    #[error("error de E/S leyendo '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("error al parsear metadata.json: {source}")]
    MetadataJson {
        #[source]
        source: serde_json::Error,
    },

    #[error("metadatos inválidos: {0}")]
    InvalidMetadata(String),

    #[error("color inválido en [{section}] {key}='{value}'")]
    InvalidColor {
        section: String,
        key: String,
        value: String,
    },
}

/// Paquete de tema de la KDE Store cargado y normalizado para Wlasma.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KdeThemePackage {
    /// Directorio raíz donde residen `.colors`, `metadata.json` y SVGs.
    pub root_dir: Option<PathBuf>,
    /// Metadatos normalizados del tema.
    pub metadata: KdeThemeMetadata,
    /// Esquema `.colors` parseado, si existe en el paquete.
    pub color_scheme: Option<KdeColorScheme>,
    /// Assets SVG, carpetas de iconos y archivo `.colors` descubiertos.
    pub assets: ThemeAssets,
    /// Métricas de superficie (opacidad, radio de esquina, márgenes) leídas del tema.
    pub surface: ThemeSurfaceMetrics,
    /// Tokens Aero mapeados desde el esquema KDE (con fallback por perfil).
    pub aero_tokens: AeroPaletteTokens,
}

impl Default for KdeThemePackage {
    fn default() -> Self {
        Self {
            root_dir: None,
            metadata: KdeThemeMetadata::default(),
            color_scheme: None,
            assets: ThemeAssets::default(),
            surface: ThemeSurfaceMetrics::default(),
            aero_tokens: AeroPaletteTokens::light_aero_defaults(),
        }
    }
}

impl KdeThemePackage {
    /// Carga un paquete de tema KDE Store desde una carpeta local.
    pub fn load_from_dir(
        root_dir: impl AsRef<Path>,
        profile_override: Option<AeroProfile>,
    ) -> Result<Self, ThemeError> {
        let root = root_dir.as_ref();
        if !root.is_dir() {
            return Err(ThemeError::InvalidPackageDir(root.to_path_buf()));
        }

        let assets = assets::discover_assets(root)?;

        let metadata_path = root.join("metadata.json");
        let has_metadata = metadata_path.is_file();
        let metadata = if has_metadata {
            KdeThemeMetadata::from_file(&metadata_path)?
        } else {
            let fallback_name = root
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unnamed-theme")
                .to_string();
            KdeThemeMetadata {
                id: fallback_name.clone(),
                name: fallback_name,
                ..Default::default()
            }
        };

        let color_scheme = match &assets.color_scheme_file {
            Some(rel) => Some(KdeColorScheme::from_file(&root.join(rel))?),
            None => None,
        };

        if !has_metadata
            && color_scheme.is_none()
            && assets.icon_dirs.is_empty()
            && assets.svg_files.is_empty()
        {
            return Err(ThemeError::EmptyThemePackage(root.to_path_buf()));
        }

        let surface = surface::discover_surface_metrics(root, &assets);

        let aero_tokens = match &color_scheme {
            Some(scheme) => {
                AeroPaletteTokens::from_kde_scheme_with_surface(scheme, &surface, profile_override)
            }
            None => {
                let inferred = profile_override.unwrap_or_else(|| {
                    let id_lower = metadata.id.to_ascii_lowercase();
                    let name_lower = metadata.name.to_ascii_lowercase();
                    if id_lower.contains("dark")
                        || name_lower.contains("dark")
                        || name_lower.contains("oscuro")
                    {
                        AeroProfile::DarkAero
                    } else {
                        AeroProfile::LightAero
                    }
                });
                let mut tokens = AeroPaletteTokens::defaults_for(inferred);
                let panel_alpha = (surface.panel_opacity.clamp(0.15, 1.0) * 255.0).round() as u8;
                tokens.glass_tint = tokens.surface_window.with_alpha(panel_alpha);
                tokens
            }
        };

        Ok(Self {
            root_dir: Some(root.to_path_buf()),
            metadata,
            color_scheme,
            assets,
            surface,
            aero_tokens,
        })
    }

    /// Resuelve un SVG dentro del paquete por ruta relativa o nombre/stem.
    pub fn resolve_svg(&self, query: &str) -> Option<PathBuf> {
        self.root_dir
            .as_deref()
            .and_then(|root| self.assets.resolve_svg(root, query))
    }

    /// Altura recomendada de la barra en DIPs según los márgenes internos del propio tema.
    pub fn recommended_bar_height_dip(&self) -> i32 {
        self.surface.recommended_bar_height_dip()
    }

    /// Rasteriza `widgets/panel-background.svg[z]` en 9 partes a un buffer RGBA premultiplicado.
    pub fn render_panel_rgba(
        &self,
        edge: PanelEdge,
        borders: FrameBorders,
        width: u32,
        height: u32,
    ) -> Option<Vec<u8>> {
        let root = self.root_dir.as_deref()?;
        let rel = self.surface.source_svg.as_deref()?;
        let xml = surface::read_svg_text(&root.join(rel))?;
        frame_svg::render_panel_9slice_rgba(&xml, &self.aero_tokens, edge, borders, width, height)
    }

    /// Rasteriza un botón/ítem desde `widgets/tasks.svg[z]` a un buffer RGBA premultiplicado.
    pub fn render_task_item_rgba(&self, width: u32, height: u32) -> Option<Vec<u8>> {
        let root = self.root_dir.as_deref()?;
        let tasks_svg = self
            .assets
            .resolve_svg(root, "widgets/tasks.svg")
            .or_else(|| self.assets.resolve_svg(root, "widgets/tasks.svgz"))
            .or_else(|| self.assets.resolve_svg(root, "tasks.svg"))
            .or_else(|| self.assets.resolve_svg(root, "tasks.svgz"))?;
        let xml = surface::read_svg_text(&tasks_svg)?;
        frame_svg::render_task_9slice_rgba(&xml, &self.aero_tokens, width, height)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::{AeroProfile, KdeThemePackage, RgbaColor};

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn loads_full_kde_store_package_from_disk() {
        let root = std::env::temp_dir().join(format!("wlasma-theme-test-{}", std::process::id()));
        let _guard = TempDirGuard(root.clone());
        let _ = fs::remove_dir_all(&root);

        fs::create_dir_all(root.join("icons").join("Nova 7")).unwrap();
        fs::create_dir_all(root.join("widgets")).unwrap();

        fs::write(
            root.join("metadata.json"),
            r#"{
                "KPlugin": {
                    "Id": "org.wlasma.oxygen-labs",
                    "Name": "Oxygen Labs Aero",
                    "Version": "0.3.0",
                    "Authors": [{ "Name": "Wlasma Tests" }]
                }
            }"#,
        )
        .unwrap();

        fs::write(
            root.join("OxygenLabs.colors"),
            r#"
[General]
Name=Oxygen Labs Aero

[Colors:Window]
BackgroundNormal=238,242,247
ForegroundNormal=28,34,42
DecorationFocus=58,162,226

[Colors:Selection]
BackgroundNormal=58,162,226
ForegroundNormal=255,255,255
"#,
        )
        .unwrap();

        fs::write(
            root.join("icons").join("Nova 7").join("start.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        )
        .unwrap();
        fs::write(
            root.join("widgets").join("panel-background.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        )
        .unwrap();

        let pkg = KdeThemePackage::load_from_dir(&root, None).expect("paquete válido");
        assert_eq!(pkg.metadata.id, "org.wlasma.oxygen-labs");
        assert_eq!(pkg.metadata.name, "Oxygen Labs Aero");
        assert_eq!(pkg.aero_tokens.profile, AeroProfile::LightAero);
        assert_eq!(
            pkg.aero_tokens.surface_window,
            RgbaColor::rgb(238, 242, 247)
        );
        assert_eq!(
            pkg.aero_tokens.accent_focus,
            RgbaColor::rgb(58, 162, 226)
        );
        assert_eq!(pkg.assets.svg_files.len(), 2);
        assert!(pkg.assets.icon_dirs.iter().any(|p| p.ends_with("Nova 7")));
        assert!(pkg.resolve_svg("start").is_some());
    }
}
