//! CLI ligero para controlar `wlasma-session` vía Named Pipe y validar temas locales.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_ipc::{
    default_pipe_name, send_command, LayoutPanelEdge, LayoutPanelVisibility, LayoutPreset,
    PanelMode, PinnedApp, ShellCommand, ShellResponse, WidgetKind, ZoneId,
};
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
    println!("  wlasma-ctl [--pipe <nombre_pipe>] list-windows");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] activate-window <hwnd>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] create-panel <top|bottom> [--mode bar|dock] [--id <panel_id>]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] set-panel-mode <panel_id> <bar|dock>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] set-panel-visibility <panel_id> <always_visible|auto_hide>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] remove-panel <panel_id>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] apply-preset <winrust|pixelperch|muelle>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] dump-layout");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] set-panel-edge <panel_id> <top|bottom>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] add-widget <panel_id> <start|center|end> <kind> [--id <id>] [--label <txt>]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] move-widget <panel_id> <widget_id> <start|center|end> [--index <n>]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] remove-widget <panel_id> <widget_id>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] pin-app <panel_id> <app_id> <label> <target>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] unpin-app <panel_id> <app_id>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] reorder-pin <panel_id> <app_id> <index>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] hide-app <panel_id> <app_key>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] unhide-app <panel_id> <app_key>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] task-options <panel_id> [--show-labels true|false] [--show-icons true|false] [--show-pinned true|false] [--group-by-app true|false] [--show-active-indicator true|false]");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] shutdown");
    println!("  wlasma-ctl inspect-theme <ruta_carpeta> [--profile light|dark]");
}

fn parse_args() -> Result<Option<CliAction>, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut profile: Option<AeroProfile> = None;
    let mut panel_mode: Option<PanelMode> = None;
    let mut panel_id: Option<String> = None;
    let mut widget_id: Option<String> = None;
    let mut label: Option<String> = None;
    let mut target_index: Option<usize> = None;
    let mut show_pinned: Option<bool> = None;
    let mut show_labels: Option<bool> = None;
    let mut show_icons: Option<bool> = None;
    let mut show_active_indicator: Option<bool> = None;
    let mut group_by_app: Option<bool> = None;
    let mut positional = Vec::new();

    let parse_bool = |raw: String, flag: &str| -> Result<bool, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "si" | "sí" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            other => Err(format!("valor booleano inválido para {flag}: '{other}'")),
        }
    };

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
                let v = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --id".to_string())?;
                panel_id = Some(v.clone());
                widget_id = Some(v);
            }
            "--label" => {
                label = Some(
                    args.next()
                        .ok_or_else(|| "falta el valor después de --label".to_string())?,
                );
            }
            "--index" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --index".to_string())?;
                target_index = Some(
                    raw.parse::<usize>()
                        .map_err(|_| format!("índice inválido: '{raw}'"))?,
                );
            }
            "--show-pinned" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --show-pinned".to_string())?;
                show_pinned = Some(parse_bool(raw, "--show-pinned")?);
            }
            "--show-labels" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --show-labels".to_string())?;
                show_labels = Some(parse_bool(raw, "--show-labels")?);
            }
            "--show-icons" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --show-icons".to_string())?;
                show_icons = Some(parse_bool(raw, "--show-icons")?);
            }
            "--show-active-indicator" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --show-active-indicator".to_string())?;
                show_active_indicator = Some(parse_bool(raw, "--show-active-indicator")?);
            }
            "--group-by-app" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --group-by-app".to_string())?;
                group_by_app = Some(parse_bool(raw, "--group-by-app")?);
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
        "set-panel-visibility" if positional.len() == 3 => {
            let visibility = positional[2].parse::<LayoutPanelVisibility>()?;
            Ok(Some(CliAction::Ipc {
                pipe_name,
                command: ShellCommand::SetPanelVisibility {
                    panel_id: positional[1].clone(),
                    visibility,
                },
            }))
        }
        "remove-panel" if positional.len() == 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::RemovePanel {
                panel_id: positional[1].clone(),
            },
        })),
        "apply-preset" if positional.len() == 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::ApplyPreset {
                preset: positional[1].parse::<LayoutPreset>()?,
            },
        })),
        "dump-layout" if positional.len() == 1 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::GetLayout,
        })),
        "set-panel-edge" if positional.len() == 3 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::SetPanelEdge {
                panel_id: positional[1].clone(),
                edge: positional[2].parse::<LayoutPanelEdge>()?,
            },
        })),
        "add-widget" if positional.len() == 4 => {
            let kind = match positional[3].trim().to_ascii_lowercase().as_str() {
                "launcher" => WidgetKind::Launcher,
                "search" => WidgetKind::Search,
                "task_list" | "tasks" => WidgetKind::TaskList,
                "clock" => WidgetKind::Clock,
                "system_status" | "status" => WidgetKind::SystemStatus,
                "systray" | "tray" => WidgetKind::Systray,
                "separator" => WidgetKind::Separator,
                "spacer" => WidgetKind::Spacer,
                other => return Err(format!("tipo de widget desconocido: '{other}'")),
            };
            Ok(Some(CliAction::Ipc {
                pipe_name,
                command: ShellCommand::AddWidget {
                    panel_id: positional[1].clone(),
                    zone: positional[2].parse::<ZoneId>()?,
                    widget_id,
                    kind,
                    label,
                },
            }))
        }
        "move-widget" if positional.len() == 4 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::MoveWidget {
                panel_id: positional[1].clone(),
                widget_id: positional[2].clone(),
                target_zone: positional[3].parse::<ZoneId>()?,
                target_index,
            },
        })),
        "remove-widget" if positional.len() == 3 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::RemoveWidget {
                panel_id: positional[1].clone(),
                widget_id: positional[2].clone(),
            },
        })),
        "pin-app" if positional.len() >= 5 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::PinApp {
                panel_id: positional[1].clone(),
                widget_id: None,
                app: PinnedApp {
                    id: positional[2].clone(),
                    label: positional[3].clone(),
                    target: positional[4..].join(" "),
                    args: Vec::new(),
                    aumid: None,
                    icon: None,
                },
            },
        })),
        "unpin-app" if positional.len() == 3 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::UnpinApp {
                panel_id: positional[1].clone(),
                widget_id: None,
                app_id: positional[2].clone(),
            },
        })),
        "reorder-pin" if positional.len() == 4 => {
            let new_index = positional[3]
                .parse::<usize>()
                .map_err(|_| format!("índice inválido: '{}'", positional[3]))?;
            Ok(Some(CliAction::Ipc {
                pipe_name,
                command: ShellCommand::ReorderPinnedApp {
                    panel_id: positional[1].clone(),
                    widget_id: None,
                    app_id: positional[2].clone(),
                    new_index,
                },
            }))
        }
        "hide-app" if positional.len() == 3 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::HideTaskApp {
                panel_id: positional[1].clone(),
                widget_id: None,
                app_key: positional[2].clone(),
            },
        })),
        "unhide-app" if positional.len() == 3 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::UnhideTaskApp {
                panel_id: positional[1].clone(),
                widget_id: None,
                app_key: positional[2].clone(),
            },
        })),
        "task-options" if positional.len() == 2 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::UpdateTaskListOptions {
                panel_id: positional[1].clone(),
                widget_id: None,
                show_pinned,
                show_labels,
                show_icons,
                show_active_indicator,
                group_by_app,
            },
        })),
        "list-windows" if positional.len() == 1 => Ok(Some(CliAction::Ipc {
            pipe_name,
            command: ShellCommand::ListWindows,
        })),
        "activate-window" if positional.len() == 2 => {
            let hwnd = positional[1]
                .parse::<isize>()
                .map_err(|_| format!("hwnd inválido: '{}'", positional[1]))?;
            Ok(Some(CliAction::Ipc {
                pipe_name,
                command: ShellCommand::ActivateWindow { hwnd },
            }))
        }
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
            Ok(ShellResponse::Layout { config }) => {
                if let Ok(pretty) = serde_json::to_string_pretty(&config) {
                    println!("{pretty}");
                }
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::LayoutUpdated { message }) => {
                println!("LayoutUpdated: {message}");
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::Windows { windows }) => {
                println!("Ventanas abiertas ({}):", windows.len());
                for w in windows {
                    let state = if w.active {
                        "activa"
                    } else if w.minimized {
                        "minimizada"
                    } else {
                        "abierta"
                    };
                    println!("  [{}] ({state}) {} — {}", w.hwnd, w.title, w.exe);
                }
                ExitCode::SUCCESS
            }
            Ok(ShellResponse::WindowActivated { hwnd }) => {
                println!("WindowActivated: {hwnd}");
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
