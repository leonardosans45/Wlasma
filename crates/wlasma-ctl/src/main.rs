//! CLI ligero para controlar `wlasma-session` vía Named Pipe y validar temas locales.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_ipc::{default_pipe_name, send_command, ShellCommand, ShellResponse};
use wlasma_theme::{AeroProfile, KdeThemePackage};

enum CliAction {
    Ipc {
        pipe_name: String,
        command: ShellCommand,
    },
    InspectTheme {
        path: String,
        profile: Option<AeroProfile>,
    },
}

fn print_usage() {
    println!("Uso:");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] ping");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] launch <target>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] switch-theme <ruta_carpeta> [--profile light|dark]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] shutdown");
    println!("  wlasma-ctl inspect-theme <ruta_carpeta> [--profile light|dark]");
}

fn parse_args() -> Result<Option<CliAction>, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut profile: Option<AeroProfile> = None;
    let mut positional = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe_name = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --pipe".to_string())?;
            }
            "--profile" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --profile".to_string())?;
                profile = Some(raw.parse::<AeroProfile>()?);
            }
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            _ => positional.push(arg),
        }
    }

    let Some(subcommand) = positional.first().map(String::as_str) else {
        print_usage();
        return Err(
            "falta un subcomando (ping | launch | switch-theme | shutdown | inspect-theme)"
                .to_string(),
        );
    };

    match subcommand {
        "ping" if positional.len() == 1 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::Ping,
        })),
        "launch" if positional.len() >= 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::LaunchApp {
                target: positional[1..].join(" "),
            },
        })),
        "switch-theme" if positional.len() >= 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::SwitchTheme {
                path: positional[1..].join(" "),
                profile: profile.map(|p| p.to_string()),
            },
        })),
        "shutdown" if positional.len() == 1 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::Shutdown,
        })),
        "inspect-theme" | "validate-theme" if positional.len() >= 2 => {
            Ok(Some(CliAction::InspectTheme {
                path: positional[1..].join(" "),
                profile,
            }))
        }
        "launch" => Err("uso: wlasma-ctl launch <target>".to_string()),
        "switch-theme" => {
            Err("uso: wlasma-ctl switch-theme <ruta_carpeta> [--profile light|dark]".to_string())
        }
        "inspect-theme" | "validate-theme" => {
            Err("uso: wlasma-ctl inspect-theme <ruta_carpeta> [--profile light|dark]".to_string())
        }
        other => Err(format!("subcomando o argumentos inválidos: {other}")),
    }
}

fn run_inspect_theme(path: &str, profile: Option<AeroProfile>) -> ExitCode {
    let pkg = match KdeThemePackage::load_from_dir(path, profile) {
        Ok(pkg) => pkg,
        Err(err) => {
            eprintln!("[wlasma-ctl] Error al validar tema '{path}': {err}");
            return ExitCode::FAILURE;
        }
    };

    println!("Tema válido: {} (id: {})", pkg.metadata.name, pkg.metadata.id);
    if let Some(version) = &pkg.metadata.version {
        println!("Versión: {version}");
    }
    if !pkg.metadata.authors.is_empty() {
        let names: Vec<&str> = pkg.metadata.authors.iter().map(|a| a.name.as_str()).collect();
        println!("Autores: {}", names.join(", "));
    }
    match &pkg.assets.color_scheme_file {
        Some(file) => println!("Esquema .colors: {}", file.display()),
        None => println!("Esquema .colors: (ninguno, usando fallbacks Aero)"),
    }
    println!("Perfil Aero: {}", pkg.aero_tokens.profile);
    println!(
        "Tokens: window={}, view={}, button={}, selection={}, focus={}, text={}, glass_tint={}",
        pkg.aero_tokens.surface_window,
        pkg.aero_tokens.surface_view,
        pkg.aero_tokens.surface_button,
        pkg.aero_tokens.accent_selection,
        pkg.aero_tokens.accent_focus,
        pkg.aero_tokens.text_primary,
        pkg.aero_tokens.glass_tint
    );
    println!(
        "Superficie: opacity={:.2}, radius={}px, margins=({}, {}, {}, {}), blur_behind={}",
        pkg.surface.panel_opacity,
        pkg.surface.corner_radius,
        pkg.surface.margin_left,
        pkg.surface.margin_top,
        pkg.surface.margin_right,
        pkg.surface.margin_bottom,
        pkg.surface.blur_behind
    );
    println!("Carpetas de iconos: {}", pkg.assets.icon_dirs.len());
    for dir in &pkg.assets.icon_dirs {
        println!("  - {}", dir.display());
    }
    println!("Archivos SVG: {}", pkg.assets.svg_files.len());
    for svg in pkg.assets.svg_files.iter().take(10) {
        println!("  - {}", svg.display());
    }
    if pkg.assets.svg_files.len() > 10 {
        println!("  ... ({} más)", pkg.assets.svg_files.len() - 10);
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let action = match parse_args() {
        Ok(Some(parsed)) => parsed,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[wlasma-ctl] {err}");
            return ExitCode::FAILURE;
        }
    };

    match action {
        CliAction::InspectTheme { path, profile } => run_inspect_theme(&path, profile),
        CliAction::Ipc { pipe_name, command } => match send_command(&pipe_name, &command) {
            Ok(ShellResponse::Pong) => {
                println!("Pong");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::Launched { target }) => {
                println!("Launched: {target}");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::ThemeSwitched { name, profile }) => {
                println!("ThemeSwitched: {name} ({profile})");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::ShuttingDown) => {
                println!("ShuttingDown");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::Error { message }) => {
                eprintln!("Error: {message}");
                ExitCode::FAILURE
            }
            Err(err) => {
                eprintln!("[wlasma-ctl] No se pudo comunicar con '{pipe_name}': {err}");
                ExitCode::FAILURE
            }
        },
    }
}
