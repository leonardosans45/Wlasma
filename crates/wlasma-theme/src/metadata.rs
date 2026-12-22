//! Parseo de `metadata.json` para paquetes de temas de la KDE Store.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ThemeError;

/// Autor declarado en `metadata.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeAuthor {
    pub name: String,
    pub email: Option<String>,
}

/// Metadatos normalizados de un paquete de tema KDE Store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeThemeMetadata {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub authors: Vec<KdeAuthor>,
    pub description: Option<String>,
    pub license: Option<String>,
    pub category: Option<String>,
    pub package_structure: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawAuthor {
    #[serde(rename = "Name", alias = "name")]
    name: Option<String>,
    #[serde(rename = "Email", alias = "email")]
    email: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawKPlugin {
    #[serde(rename = "Id", alias = "id")]
    id: Option<String>,
    #[serde(rename = "Name", alias = "name")]
    name: Option<String>,
    #[serde(rename = "Version", alias = "version")]
    version: Option<String>,
    #[serde(rename = "Authors", alias = "authors", default)]
    authors: Vec<RawAuthor>,
    #[serde(rename = "Description", alias = "description")]
    description: Option<String>,
    #[serde(rename = "License", alias = "license")]
    license: Option<String>,
    #[serde(rename = "Category", alias = "category")]
    category: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawMetadataFile {
    #[serde(rename = "KPlugin")]
    kplugin: Option<RawKPlugin>,
    #[serde(rename = "KPackageStructure")]
    package_structure: Option<String>,
    // Campos alternativos planos (por si un paquete omite `KPlugin`).
    id: Option<String>,
    name: Option<String>,
    version: Option<String>,
    author: Option<String>,
    #[serde(default)]
    authors: Vec<RawAuthor>,
    description: Option<String>,
    license: Option<String>,
    category: Option<String>,
}

impl KdeThemeMetadata {
    /// Carga y parsea `metadata.json` desde disco.
    pub fn from_file(path: &Path) -> Result<Self, ThemeError> {
        let raw = fs::read_to_string(path).map_err(|source| ThemeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_json_str(&raw)
    }

    /// Parsea un `metadata.json` (formato KDE `KPlugin` o plano).
    pub fn from_json_str(raw: &str) -> Result<Self, ThemeError> {
        let parsed: RawMetadataFile =
            serde_json::from_str(raw).map_err(|source| ThemeError::MetadataJson { source })?;

        let (id, name, version, authors, description, license, category) =
            if let Some(plugin) = parsed.kplugin {
                let authors = plugin
                    .authors
                    .into_iter()
                    .filter_map(|a| {
                        a.name.map(|name| KdeAuthor {
                            name,
                            email: a.email,
                        })
                    })
                    .collect();
                (
                    plugin.id,
                    plugin.name,
                    plugin.version,
                    authors,
                    plugin.description,
                    plugin.license,
                    plugin.category,
                )
            } else {
                let mut authors: Vec<KdeAuthor> = parsed
                    .authors
                    .into_iter()
                    .filter_map(|a| {
                        a.name.map(|name| KdeAuthor {
                            name,
                            email: a.email,
                        })
                    })
                    .collect();
                if let Some(single_author) = parsed.author {
                    if !single_author.trim().is_empty() {
                        authors.push(KdeAuthor {
                            name: single_author,
                            email: None,
                        });
                    }
                }
                (
                    parsed.id,
                    parsed.name,
                    parsed.version,
                    authors,
                    parsed.description,
                    parsed.license,
                    parsed.category,
                )
            };

        let (resolved_id, resolved_name) = match (id, name) {
            (Some(i), Some(n)) => (i, n),
            (Some(i), None) => (i.clone(), i),
            (None, Some(n)) => (n.clone(), n),
            (None, None) => {
                return Err(ThemeError::InvalidMetadata(
                    "falta tanto 'id' como 'name' en metadata.json".to_string(),
                ));
            }
        };

        Ok(Self {
            id: resolved_id,
            name: resolved_name,
            version,
            authors,
            description,
            license,
            category,
            package_structure: parsed.package_structure,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::KdeThemeMetadata;

    #[test]
    fn parse_kplugin_metadata() {
        let json = r#"{
            "KPlugin": {
                "Id": "org.kde.oxygen-labs",
                "Name": "Oxygen Labs Light Aero",
                "Version": "1.2.0",
                "Description": "Estilo cristalino inspirado en Oxygen",
                "License": "GPL-2.0+",
                "Category": "Plasma Theme",
                "Authors": [
                    { "Name": "Oxygen Team", "Email": "team@example.org" }
                ]
            },
            "KPackageStructure": "Plasma/Theme"
        }"#;

        let meta = KdeThemeMetadata::from_json_str(json).expect("metadata KPlugin válida");
        assert_eq!(meta.id, "org.kde.oxygen-labs");
        assert_eq!(meta.name, "Oxygen Labs Light Aero");
        assert_eq!(meta.version.as_deref(), Some("1.2.0"));
        assert_eq!(meta.package_structure.as_deref(), Some("Plasma/Theme"));
        assert_eq!(meta.authors.len(), 1);
        assert_eq!(meta.authors[0].name, "Oxygen Team");
    }

    #[test]
    fn parse_flat_metadata() {
        let json = r#"{
            "id": "varecia-dark",
            "name": "Varecia Dark Aero",
            "version": "0.9.0",
            "author": "Wlasma"
        }"#;

        let meta = KdeThemeMetadata::from_json_str(json).expect("metadata plana válida");
        assert_eq!(meta.id, "varecia-dark");
        assert_eq!(meta.name, "Varecia Dark Aero");
        assert_eq!(meta.authors.len(), 1);
        assert_eq!(meta.authors[0].name, "Wlasma");
    }
}
