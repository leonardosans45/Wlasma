//! Mapeo inicial de esquemas KDE `.colors` hacia tokens de paleta Aero (`LightAero` / `DarkAero`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::color::{KdeColorScheme, RgbaColor};
use crate::surface::ThemeSurfaceMetrics;

/// Perfil estético Aero de destino.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AeroProfile {
    /// Estilo claro inspirado en Oxygen Labs (Light Aero).
    LightAero,
    /// Estilo oscuro inspirado en Varecia / Dark Aero.
    DarkAero,
}

impl fmt::Display for AeroProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AeroProfile::LightAero => write!(f, "LightAero"),
            AeroProfile::DarkAero => write!(f, "DarkAero"),
        }
    }
}

impl FromStr for AeroProfile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "light" | "light_aero" | "light-aero" | "oxygen" => Ok(AeroProfile::LightAero),
            "dark" | "dark_aero" | "dark-aero" | "varecia" => Ok(AeroProfile::DarkAero),
            other => Err(format!(
                "perfil Aero inválido '{other}' (usa 'light' o 'dark')"
            )),
        }
    }
}

/// Tokens semánticos de color para futuros renderizadores (GPUI / wgpu).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AeroPaletteTokens {
    pub profile: AeroProfile,
    pub surface_window: RgbaColor,
    pub surface_view: RgbaColor,
    pub surface_button: RgbaColor,
    pub accent_selection: RgbaColor,
    pub accent_focus: RgbaColor,
    pub accent_hover: RgbaColor,
    pub text_primary: RgbaColor,
    pub text_secondary: RgbaColor,
    pub text_on_accent: RgbaColor,
    pub glass_border: RgbaColor,
    pub glass_tint: RgbaColor,
}

impl AeroPaletteTokens {
    /// Valores por defecto para `LightAero` (estética Oxygen Labs).
    pub fn light_aero_defaults() -> Self {
        Self {
            profile: AeroProfile::LightAero,
            surface_window: RgbaColor::rgb(239, 240, 241),
            surface_view: RgbaColor::rgb(252, 252, 252),
            surface_button: RgbaColor::rgb(245, 247, 250),
            accent_selection: RgbaColor::rgb(61, 174, 233),
            accent_focus: RgbaColor::rgb(61, 174, 233),
            accent_hover: RgbaColor::rgb(147, 206, 233),
            text_primary: RgbaColor::rgb(35, 38, 41),
            text_secondary: RgbaColor::rgb(112, 125, 138),
            text_on_accent: RgbaColor::rgb(255, 255, 255),
            glass_border: RgbaColor::rgba(255, 255, 255, 170),
            glass_tint: RgbaColor::rgba(232, 241, 248, 200),
        }
    }

    /// Valores por defecto para `DarkAero` (estética Varecia / Dark Aero).
    pub fn dark_aero_defaults() -> Self {
        Self {
            profile: AeroProfile::DarkAero,
            surface_window: RgbaColor::rgb(32, 36, 44),
            surface_view: RgbaColor::rgb(24, 27, 34),
            surface_button: RgbaColor::rgb(46, 52, 64),
            accent_selection: RgbaColor::rgb(61, 174, 233),
            accent_focus: RgbaColor::rgb(61, 174, 233),
            accent_hover: RgbaColor::rgb(45, 120, 168),
            text_primary: RgbaColor::rgb(236, 239, 244),
            text_secondary: RgbaColor::rgb(160, 170, 184),
            text_on_accent: RgbaColor::rgb(255, 255, 255),
            glass_border: RgbaColor::rgba(255, 255, 255, 48),
            glass_tint: RgbaColor::rgba(22, 26, 34, 195),
        }
    }

    /// Devuelve los valores por defecto del perfil indicado.
    pub fn defaults_for(profile: AeroProfile) -> Self {
        match profile {
            AeroProfile::LightAero => Self::light_aero_defaults(),
            AeroProfile::DarkAero => Self::dark_aero_defaults(),
        }
    }

    /// Construye tokens Aero desde un `KdeColorScheme`, usando fallbacks del perfil detectado o forzado.
    pub fn from_kde_scheme(scheme: &KdeColorScheme, profile_override: Option<AeroProfile>) -> Self {
        Self::from_kde_scheme_with_surface(scheme, &ThemeSurfaceMetrics::default(), profile_override)
    }

    /// Construye tokens Aero tomando tanto los colores como la opacidad/bordes del propio tema.
    pub fn from_kde_scheme_with_surface(
        scheme: &KdeColorScheme,
        surface: &ThemeSurfaceMetrics,
        profile_override: Option<AeroProfile>,
    ) -> Self {
        let profile = profile_override.unwrap_or_else(|| detect_profile(scheme));
        let defaults = Self::defaults_for(profile);

        let surface_window = scheme
            .window
            .background_normal
            .unwrap_or(defaults.surface_window);
        let panel_alpha = (surface.panel_opacity.clamp(0.15, 1.0) * 255.0).round() as u8;
        let glass_tint = match scheme.window.background_normal {
            Some(bg) if bg.a == 255 => bg.with_alpha(panel_alpha),
            Some(bg) => bg,
            None => defaults.glass_tint,
        };
        let glass_border = scheme
            .window
            .decoration_hover
            .or(scheme.window.decoration_focus)
            .map(|c| c.with_alpha(96))
            .unwrap_or(defaults.glass_border);

        Self {
            profile,
            surface_window,
            surface_view: scheme
                .view
                .background_normal
                .unwrap_or(defaults.surface_view),
            surface_button: scheme
                .button
                .background_normal
                .unwrap_or(defaults.surface_button),
            accent_selection: scheme
                .selection
                .background_normal
                .unwrap_or(defaults.accent_selection),
            accent_focus: scheme
                .window
                .decoration_focus
                .or(scheme.selection.decoration_focus)
                .or(scheme.selection.background_normal)
                .unwrap_or(defaults.accent_focus),
            accent_hover: scheme
                .window
                .decoration_hover
                .or(scheme.button.decoration_hover)
                .unwrap_or(defaults.accent_hover),
            text_primary: scheme
                .window
                .foreground_normal
                .or(scheme.view.foreground_normal)
                .unwrap_or(defaults.text_primary),
            text_secondary: scheme
                .window
                .foreground_inactive
                .or(scheme.view.foreground_inactive)
                .unwrap_or(defaults.text_secondary),
            text_on_accent: scheme
                .selection
                .foreground_normal
                .unwrap_or(defaults.text_on_accent),
            glass_border,
            glass_tint,
        }
    }
}

fn detect_profile(scheme: &KdeColorScheme) -> AeroProfile {
    let base = scheme
        .window
        .background_normal
        .or(scheme.view.background_normal);
    match base {
        Some(color) if color.relative_luminance() < 0.5 => AeroProfile::DarkAero,
        _ => AeroProfile::LightAero,
    }
}

#[cfg(test)]
mod tests {
    use super::{AeroPaletteTokens, AeroProfile};
    use crate::color::{KdeColorScheme, RgbaColor};

    #[test]
    fn autodetects_dark_aero_from_window_luminance() {
        let ini = r#"
[Colors:Window]
BackgroundNormal=28,31,38
ForegroundNormal=235,238,242
"#;
        let scheme = KdeColorScheme::parse_ini(ini).unwrap();
        let tokens = AeroPaletteTokens::from_kde_scheme(&scheme, None);
        assert_eq!(tokens.profile, AeroProfile::DarkAero);
        assert_eq!(tokens.surface_window, RgbaColor::rgb(28, 31, 38));
        assert_eq!(tokens.glass_tint.a, 224);
    }

    #[test]
    fn falls_back_to_light_aero_defaults_when_keys_are_missing() {
        let scheme = KdeColorScheme::default();
        let tokens = AeroPaletteTokens::from_kde_scheme(&scheme, None);
        assert_eq!(tokens, AeroPaletteTokens::light_aero_defaults());
    }

    #[test]
    fn respects_explicit_profile_override() {
        let scheme = KdeColorScheme::default();
        let tokens = AeroPaletteTokens::from_kde_scheme(&scheme, Some(AeroProfile::DarkAero));
        assert_eq!(tokens.profile, AeroProfile::DarkAero);
    }
}
