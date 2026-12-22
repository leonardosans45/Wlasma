//! CLI ligero para controlar `wlasma-session` vía Named Pipe y validar temas locales.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_ipc::{default_pipe_name, send_command, PanelMode, ShellCommand, ShellResponse};
use wlasma_theme::{AeroProfile, FrameBorders, KdeThemePackage, PanelEdge};
use wlasma_win32::{enable_dpi_awareness, inspect_taskbar_diagnostics};

enum CliAction {
    Ipc {
        pipe_name: String,
        command: ShellCommand,
    },
    InspectTheme {
        path: String,
        profile: Option<AeroProfile>,
    },
    Doctor {
        pipe_name: String,
    },
}

fn print_usage() {
    println!("Uso:");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] doctor|status");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] ping");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] launch <target>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] switch-theme <ruta_carpeta> [--profile light|dark]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] list-panels");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] create-panel <top|bottom> [--mode bar|dock] [--id <panel_id>]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] set-panel-mode <panel_id> <bar|dock>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] remove-panel <panel_id>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] shutdown");
    println!("  wlasma-ctl inspect-theme <ruta_carpeta> [--profile light|dark]");
}

fn parse_args() -> Result<Option<CliAction>, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut profile: Option<AeroProfile> = None;
    let mut panel_mode: Option<PanelMode> = None;
    let mut panel_id: Option<String> = None;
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
            "--mode" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --mode".to_string())?;
                panel_mode = Some(raw.parse::<PanelMode>()?);
            }
            "--id" => {
                panel_id = Some(
                    args.next()
                        .ok_or_else(|| "falta el valor después de --id".to_string())?,
                );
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
            "falta un subcomando (doctor | ping | launch | switch-theme | list-panels | create-panel | set-panel-mode | shutdown | inspect-theme)"
                .to_string(),
        );
    };

    match subcommand {
        "doctor" | "status" if positional.len() == 1 => Ok(Some(CliAction::Doctor { pipe_name })),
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
        "list-panels" if positional.len() == 1 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::ListPanels,
        })),
        "create-panel" if positional.len() == 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::CreatePanel {
                panel_id,
                edge: positional[1].clone(),
                mode: panel_mode.unwrap_or(PanelMode::Bar),
            },
        })),
        "set-panel-mode" if positional.len() == 3 => {
            let mode = positional[2].parse::<PanelMode>()?;
            Ok(Some(CliAction::Ipc {
                pipe_name,
                command: ShellCommand::SetPanelMode {
                    panel_id: positional[1].clone(),
                    mode,
                },
            }))
        }
        "remove-panel" if positional.len() == 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::RemovePanel {
                panel_id: positional[1].clone(),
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
        "create-panel" => Err(
            "uso: wlasma-ctl create-panel <top|bottom> [--mode bar|dock] [--id <panel_id>]"
                .to_string(),
        ),
        "set-panel-mode" => Err("uso: wlasma-ctl set-panel-mode <panel_id> <bar|dock>".to_string()),
        "remove-panel" => Err("uso: wlasma-ctl remove-panel <panel_id>".to_string()),
        "inspect-theme" | "validate-theme" => {
            Err("uso: wlasma-ctl inspect-theme <ruta_carpeta> [--profile light|dark]".to_string())
        }
        other => Err(format!("subcomando o argumentos inválidos: {other}")),
    }
}

fn run_doctor(pipe_name: &str) -> ExitCode {
    enable_dpi_awareness();
    let diag = inspect_taskbar_diagnostics();

    println!("[wlasma-ctl doctor]");
    let autohide_str = match diag.native_taskbar_autohide {
        Some(true) => "sí",
        Some(false) => "no",
        None => "desconocido",
    };
    println!(
        "Shell_TrayWnd: encontrada={}, visible={}, autohide={autohide_str}",
        if diag.primary_found { "sí" } else { "no" },
        if diag.primary_visible { "sí" } else { "no" }
    );
    println!(
        "Shell_SecondaryTrayWnd: total={}, visibles={}",
        diag.secondary_count, diag.secondary_visible_count
    );
    match diag.current_workarea {
        Some(rect) => println!("Workarea actual (SPI_GETWORKAREA): {rect}"),
        None => println!("Workarea actual (SPI_GETWORKAREA): (no disponible)"),
    }
    match diag.backup_workarea {
        Some(rect) => println!(
            "Respaldo de workarea: presente ({rect}) en {}",
            diag.backup_path.display()
        ),
        None => println!(
            "Respaldo de workarea: ninguno ({})",
            diag.backup_path.display()
        ),
    }

    match send_command(pipe_name, &ShellCommand::Ping) {
        Ok(ShellResponse::Pong) => {
            println!("Named Pipe ({pipe_name}): Activo (Pong)");
            if let Ok(ShellResponse::Panels { panels }) =
                send_command(pipe_name, &ShellCommand::ListPanels)
            {
                println!("Paneles registrados: {}", panels.len());
                for p in panels {
                    println!(
                        "  - {} (edge={}, mode={}, height={}px)",
                        p.panel_id, p.edge, p.mode, p.height_px
                    );
                }
            }
        }
        Ok(other) => {
            println!("Named Pipe ({pipe_name}): respuesta inesperada ({other:?})");
        }
        Err(err) => {
            println!("Named Pipe ({pipe_name}): Inactivo ({err})");
        }
    }

    ExitCode::SUCCESS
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
    match pkg.render_panel_rgba(PanelEdge::Top, FrameBorders::ONLY_BOTTOM, 200, 40) {
        Some(buf) => {
            let center_idx = ((20 * 200) + 100) * 4;
            let bottom_idx = ((38 * 200) + 100) * 4;
            println!(
                "Render 9-slice: ok (alpha_centro={}, alpha_borde_inf={}, rgb_centro=#{:02X}{:02X}{:02X})",
                buf[center_idx + 3],
                buf[bottom_idx + 3],
                buf[center_idx],
                buf[center_idx + 1],
                buf[center_idx + 2]
            );
        }
        None => println!("Render 9-slice: (no disponible)"),
    }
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
        CliAction::Doctor { pipe_name } => run_doctor(&pipe_name),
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
            Ok(ShellResponse::PanelCreated { panel }) => {
                println!(
                    "PanelCreated: {} (edge={}, mode={}, height={}px)",
                    panel.panel_id, panel.edge, panel.mode, panel.height_px
                );
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::PanelModeUpdated { panel_id, mode }) => {
                println!("PanelModeUpdated: {panel_id} -> {mode}");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::PanelRemoved { panel_id }) => {
                println!("PanelRemoved: {panel_id}");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::Panels { panels }) => {
                for p in panels {
                    println!(
                        "{} (edge={}, mode={}, height={}px)",
                        p.panel_id, p.edge, p.mode, p.height_px
                    );
                }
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
