//! Parseo de colores RGBA y esquemas `.colors` (formato INI de KDE Plasma).

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ThemeError;

/// Color RGBA de 8 bits por canal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl RgbaColor {
    /// Crea un color opaco (`a = 255`).
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Crea un color con canal alfa explícito.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Devuelve una copia del color con un nuevo valor de alfa.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Parsea un color en formato `R,G,B`, `R,G,B,A`, `#RRGGBB` o `#RRGGBBAA`.
    pub fn parse(raw: &str) -> Result<Self, ()> {
        let trimmed = raw.trim();
        if let Some(hex) = trimmed.strip_prefix('#') {
            return parse_hex_color(hex);
        }

        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        match parts.as_slice() {
            [r, g, b] => Ok(Self::rgb(
                r.parse::<u8>().map_err(|_| ())?,
                g.parse::<u8>().map_err(|_| ())?,
                b.parse::<u8>().map_err(|_| ())?,
            )),
            [r, g, b, a] => Ok(Self::rgba(
                r.parse::<u8>().map_err(|_| ())?,
                g.parse::<u8>().map_err(|_| ())?,
                b.parse::<u8>().map_err(|_| ())?,
                a.parse::<u8>().map_err(|_| ())?,
            )),
            _ => Err(()),
        }
    }

    /// Formatea el color en hexadecimal (`#RRGGBB` si `a == 255`, si no `#RRGGBBAA`).
    pub fn to_hex(&self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// Luminancia relativa aproximada en rango `0.0..=1.0`.
    pub fn relative_luminance(&self) -> f32 {
        (0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32) / 255.0
    }
}

impl fmt::Display for RgbaColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

fn parse_hex_color(hex: &str) -> Result<RgbaColor, ()> {
    match hex.len() {
        6 => Ok(RgbaColor::rgb(
            u8::from_str_radix(&hex[0..2], 16).map_err(|_| ())?,
            u8::from_str_radix(&hex[2..4], 16).map_err(|_| ())?,
            u8::from_str_radix(&hex[4..6], 16).map_err(|_| ())?,
        )),
        8 => Ok(RgbaColor::rgba(
            u8::from_str_radix(&hex[0..2], 16).map_err(|_| ())?,
            u8::from_str_radix(&hex[2..4], 16).map_err(|_| ())?,
            u8::from_str_radix(&hex[4..6], 16).map_err(|_| ())?,
            u8::from_str_radix(&hex[6..8], 16).map_err(|_| ())?,
        )),
        _ => Err(()),
    }
}

/// Grupo de colores KDE (`[Colors:Window]`, `[Colors:View]`, etc.).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeColorGroup {
    pub background_normal: Option<RgbaColor>,
    pub background_alternate: Option<RgbaColor>,
    pub foreground_normal: Option<RgbaColor>,
    pub foreground_inactive: Option<RgbaColor>,
    pub foreground_active: Option<RgbaColor>,
    pub foreground_link: Option<RgbaColor>,
    pub foreground_positive: Option<RgbaColor>,
    pub foreground_neutral: Option<RgbaColor>,
    pub foreground_negative: Option<RgbaColor>,
    pub decoration_focus: Option<RgbaColor>,
    pub decoration_hover: Option<RgbaColor>,
    /// Claves de color adicionales no mapeadas explícitamente.
    pub extra: BTreeMap<String, RgbaColor>,
}

impl KdeColorGroup {
    fn set_key(&mut self, section: &str, key: &str, value: &str) -> Result<(), ThemeError> {
        let color = RgbaColor::parse(value).map_err(|_| ThemeError::InvalidColor {
            section: section.to_string(),
            key: key.to_string(),
            value: value.to_string(),
        })?;

        match key {
            "BackgroundNormal" => self.background_normal = Some(color),
            "BackgroundAlternate" => self.background_alternate = Some(color),
            "ForegroundNormal" => self.foreground_normal = Some(color),
            "ForegroundInactive" => self.foreground_inactive = Some(color),
            "ForegroundActive" => self.foreground_active = Some(color),
            "ForegroundLink" => self.foreground_link = Some(color),
            "ForegroundPositive" => self.foreground_positive = Some(color),
            "ForegroundNeutral" => self.foreground_neutral = Some(color),
            "ForegroundNegative" => self.foreground_negative = Some(color),
            "DecorationFocus" => self.decoration_focus = Some(color),
            "DecorationHover" => self.decoration_hover = Some(color),
            other => {
                self.extra.insert(other.to_string(), color);
            }
        }

        Ok(())
    }
}

/// Esquema `.colors` parseado desde formato INI de KDE.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdeColorScheme {
    pub name: Option<String>,
    pub window: KdeColorGroup,
    pub view: KdeColorGroup,
    pub button: KdeColorGroup,
    pub selection: KdeColorGroup,
    pub header: KdeColorGroup,
    pub tooltip: KdeColorGroup,
    /// Todas las secciones INI crudas conservadas para inspección futura.
    pub raw_sections: BTreeMap<String, BTreeMap<String, String>>,
}

impl KdeColorScheme {
    /// Carga y parsea un archivo `.colors` desde disco.
    pub fn from_file(path: &Path) -> Result<Self, ThemeError> {
        let content = fs::read_to_string(path).map_err(|source| ThemeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::parse_ini(&content)
    }

    /// Parsea un esquema `.colors` estilo INI desde una cadena en memoria.
    pub fn parse_ini(content: &str) -> Result<Self, ThemeError> {
        let mut scheme = Self::default();
        let mut current_section: Option<String> = None;
        let text = content.strip_prefix('\u{feff}').unwrap_or(content);

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }

            if let Some(section_name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let section = section_name.trim().to_string();
                scheme.raw_sections.entry(section.clone()).or_default();
                current_section = Some(section);
                continue;
            }

            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            let value = value.trim();
            let Some(section) = current_section.as_deref() else {
                continue;
            };

            scheme
                .raw_sections
                .entry(section.to_string())
                .or_default()
                .insert(key.to_string(), value.to_string());

            match section {
                "General" => {
                    if key == "Name" || (key == "ColorScheme" && scheme.name.is_none()) {
                        scheme.name = Some(value.to_string());
                    }
                }
                "Colors:Window" => scheme.window.set_key(section, key, value)?,
                "Colors:View" => scheme.view.set_key(section, key, value)?,
                "Colors:Button" => scheme.button.set_key(section, key, value)?,
                "Colors:Selection" => scheme.selection.set_key(section, key, value)?,
                "Colors:Header" => scheme.header.set_key(section, key, value)?,
                "Colors:Tooltip" => scheme.tooltip.set_key(section, key, value)?,
                _ => {}
            }
        }

        Ok(scheme)
    }
}

#[cfg(test)]
mod tests {
    use super::{KdeColorScheme, RgbaColor};
    use crate::ThemeError;

    const SAMPLE_OXYGEN_LIGHT: &str = r#"
[General]
Name=Oxygen Labs Light
ColorScheme=OxygenLabsLight

[Colors:Window]
BackgroundNormal=239,240,241
ForegroundNormal=35,38,41
DecorationFocus=61,174,233

[Colors:View]
BackgroundNormal=255,255,255
ForegroundNormal=35,38,41

[Colors:Button]
BackgroundNormal=245,247,250,230
ForegroundNormal=#232629

[Colors:Selection]
BackgroundNormal=61,174,233
ForegroundNormal=255,255,255
"#;

    #[test]
    fn parse_rgb_rgba_and_hex() {
        assert_eq!(
            RgbaColor::parse("239, 240, 241"),
            Ok(RgbaColor::rgb(239, 240, 241))
        );
        assert_eq!(
            RgbaColor::parse("245,247,250,230"),
            Ok(RgbaColor::rgba(245, 247, 250, 230))
        );
        assert_eq!(
            RgbaColor::parse("#232629"),
            Ok(RgbaColor::rgb(0x23, 0x26, 0x29))
        );
        assert_eq!(
            RgbaColor::parse("#23262980"),
            Ok(RgbaColor::rgba(0x23, 0x26, 0x29, 0x80))
        );
    }

    #[test]
    fn parse_kde_color_scheme_ini() {
        let scheme = KdeColorScheme::parse_ini(SAMPLE_OXYGEN_LIGHT).expect("INI válido");
        assert_eq!(scheme.name.as_deref(), Some("Oxygen Labs Light"));
        assert_eq!(
            scheme.window.background_normal,
            Some(RgbaColor::rgb(239, 240, 241))
        );
        assert_eq!(
            scheme.window.decoration_focus,
            Some(RgbaColor::rgb(61, 174, 233))
        );
        assert_eq!(
            scheme.button.background_normal,
            Some(RgbaColor::rgba(245, 247, 250, 230))
        );
        assert_eq!(
            scheme.button.foreground_normal,
            Some(RgbaColor::rgb(0x23, 0x26, 0x29))
        );
        assert_eq!(
            scheme.selection.foreground_normal,
            Some(RgbaColor::rgb(255, 255, 255))
        );
    }

    #[test]
    fn reject_invalid_color_value() {
        let broken = "[Colors:Window]\nBackgroundNormal=not-a-color\n";
        let err = KdeColorScheme::parse_ini(broken).unwrap_err();
        assert!(matches!(err, ThemeError::InvalidColor { .. }));
    }
}
