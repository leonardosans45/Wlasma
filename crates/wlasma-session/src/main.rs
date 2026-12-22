//! Binario ejecutable principal de Wlasma (Hito 4C - Multi-barra + Dock flotante + SVG 9-slice + IPC).

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use wlasma_ipc::{default_pipe_name, PanelInfo, PanelMode, ShellCommand, ShellResponse};
use wlasma_theme::{
    AeroPaletteTokens, AeroProfile, FrameBorders, KdeThemePackage, PanelEdge, RgbaColor,
    ThemeSurfaceMetrics,
};
use wlasma_win32::{
    dock_width_for_screen, enable_dpi_awareness, get_system_workarea, primary_screen_width,
    restore_native_taskbar_and_workarea, scale_for_system_dpi, serve_named_pipe, wake_named_pipe,
    AppBarEdge, BarColor, BarThemeStyle, ContextMenuAction, NativeTaskbarGuard, PanelHost,
    PanelHostHandle, WorkAreaMode, BRAND_ITEM_WIDTH_PX, CLOCK_ITEM_WIDTH_PX,
};

type PanelRegistry = Arc<Mutex<Vec<PanelInfo>>>;

#[derive(Clone)]
struct ActiveThemeState {
    theme_path: Option<String>,
    profile_override: Option<AeroProfile>,
}

const PRIMARY_PANEL_ID: &str = "panel-1";
const DEFAULT_BAR_EDGE: AppBarEdge = AppBarEdge::Top;
const DEFAULT_BAR_HEIGHT_PX: i32 = 40;

struct SessionConfig {
    pipe_name: String,
    theme_path: Option<String>,
    profile_override: Option<AeroProfile>,
    hide_taskbar: bool,
    restore_only: bool,
}

fn parse_args() -> Result<SessionConfig, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut theme_path = None;
    let mut profile_override = None;
    let mut hide_taskbar = false;
    let mut restore_only = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe_name = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --pipe".to_string())?;
            }
            "--theme" => {
                theme_path = Some(
                    args.next()
                        .ok_or_else(|| "falta la ruta después de --theme".to_string())?,
                );
            }
            "--profile" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --profile".to_string())?;
                profile_override = Some(raw.parse::<AeroProfile>()?);
            }
            "--hide-taskbar" => {
                hide_taskbar = true;
            }
            "--restore" => {
                restore_only = true;
            }
            "-h" | "--help" => {
                println!(
                    "Uso: wlasma-session [--pipe <nombre_pipe>] [--theme <ruta_carpeta>] [--profile light|dark] [--hide-taskbar] [--restore]"
                );
                std::process::exit(0);
            }
            other => {
                return Err(format!("argumento desconocido: {other}"));
            }
        }
    }

    Ok(SessionConfig {
        pipe_name,
        theme_path,
        profile_override,
        hide_taskbar,
        restore_only,
    })
}

fn to_bar_color(color: RgbaColor) -> BarColor {
    BarColor::rgba(color.r, color.g, color.b, color.a)
}

fn edge_from_str(edge: &str) -> Result<AppBarEdge, String> {
    match edge.trim().to_ascii_lowercase().as_str() {
        "top" => Ok(AppBarEdge::Top),
        "bottom" => Ok(AppBarEdge::Bottom),
        other => Err(format!(
            "borde de panel inválido '{other}' (usa 'top' o 'bottom')"
        )),
    }
}

fn edge_to_str(edge: AppBarEdge) -> &'static str {
    match edge {
        AppBarEdge::Top => "top",
        AppBarEdge::Bottom => "bottom",
    }
}

#[allow(clippy::too_many_arguments)]
fn tokens_to_bar_style(
    theme_name: &str,
    tokens: &AeroPaletteTokens,
    surface: &ThemeSurfaceMetrics,
    bar_height_px: i32,
    is_dock: bool,
    panel_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    brand_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    clock_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
) -> BarThemeStyle {
    let outer_radius = if is_dock {
        surface.corner_radius.max(12.0)
    } else {
        surface.corner_radius.max(0.0)
    };
    let capsule_radius = if outer_radius <= 0.0 {
        0.0
    } else {
        (outer_radius * 0.55).round()
    };

    let theme_label = if is_dock {
        format!("{theme_name} · Dock")
    } else {
        format!("{theme_name} · {}", tokens.profile)
    };

    BarThemeStyle {
        title: "Wlasma".to_string(),
        theme_label,
        surface_window: to_bar_color(tokens.surface_window),
        surface_button: to_bar_color(tokens.surface_button),
        accent_selection: to_bar_color(tokens.accent_selection),
        accent_focus: to_bar_color(tokens.accent_focus),
        text_primary: to_bar_color(tokens.text_primary),
        text_secondary: to_bar_color(tokens.text_secondary),
        glass_border: to_bar_color(tokens.glass_border),
        glass_tint: to_bar_color(tokens.glass_tint),
        panel_opacity: surface.panel_opacity,
        outer_radius,
        capsule_radius,
        bar_height_px,
        padding_left: scale_for_system_dpi(surface.margin_left.round() as i32),
        padding_top: scale_for_system_dpi(surface.margin_top.round() as i32),
        padding_right: scale_for_system_dpi(surface.margin_right.round() as i32),
        padding_bottom: scale_for_system_dpi(surface.margin_bottom.round() as i32),
        panel_rgba_premul,
        brand_item_rgba_premul,
        clock_item_rgba_premul,
    }
}

fn build_panel_style(
    theme_path: Option<&str>,
    profile_override: Option<AeroProfile>,
    edge: AppBarEdge,
    is_dock: bool,
    screen_w: i32,
) -> Result<(BarThemeStyle, String, AeroPaletteTokens, ThemeSurfaceMetrics), String> {
    let target_w = if is_dock {
        dock_width_for_screen(screen_w)
    } else {
        screen_w
    };
    let panel_edge = match edge {
        AppBarEdge::Top => PanelEdge::Top,
        AppBarEdge::Bottom => PanelEdge::Bottom,
    };
    let borders = if is_dock {
        FrameBorders::ALL
    } else {
        match edge {
            AppBarEdge::Top => FrameBorders::ONLY_BOTTOM,
            AppBarEdge::Bottom => FrameBorders::ONLY_TOP,
        }
    };

    if let Some(path) = theme_path {
        let pkg = KdeThemePackage::load_from_dir(path, profile_override)
            .map_err(|err| format!("no se pudo cargar el tema '{path}': {err}"))?;
        let bar_height_px = scale_for_system_dpi(pkg.recommended_bar_height_dip());
        let pad_t = scale_for_system_dpi(pkg.surface.margin_top.round() as i32).clamp(3, 10);
        let pad_b = scale_for_system_dpi(pkg.surface.margin_bottom.round() as i32).clamp(3, 10);
        let item_h = (bar_height_px - pad_t - pad_b).max(16) as u32;

        let panel_rgba_premul = pkg
            .render_panel_rgba(panel_edge, borders, target_w as u32, bar_height_px as u32)
            .map(|buf| (target_w as u32, bar_height_px as u32, buf));
        let brand_item_rgba_premul = pkg
            .render_task_item_rgba(BRAND_ITEM_WIDTH_PX as u32, item_h)
            .map(|buf| (BRAND_ITEM_WIDTH_PX as u32, item_h, buf));
        let clock_item_rgba_premul = pkg
            .render_task_item_rgba(CLOCK_ITEM_WIDTH_PX as u32, item_h)
            .map(|buf| (CLOCK_ITEM_WIDTH_PX as u32, item_h, buf));

        let style = tokens_to_bar_style(
            &pkg.metadata.name,
            &pkg.aero_tokens,
            &pkg.surface,
            bar_height_px,
            is_dock,
            panel_rgba_premul,
            brand_item_rgba_premul,
            clock_item_rgba_premul,
        );
        Ok((style, pkg.metadata.name, pkg.aero_tokens, pkg.surface))
    } else {
        let profile = profile_override.unwrap_or(AeroProfile::DarkAero);
        let tokens = AeroPaletteTokens::defaults_for(profile);
        let surface = ThemeSurfaceMetrics::default();
        let bar_height_px = scale_for_system_dpi(DEFAULT_BAR_HEIGHT_PX);
        let name = format!("Default {profile}");
        let style = tokens_to_bar_style(
            &name,
            &tokens,
            &surface,
            bar_height_px,
            is_dock,
            None,
            None,
            None,
        );
        Ok((style, name, tokens, surface))
    }
}

fn register_panel(
    registry: &PanelRegistry,
    panel_id: Option<String>,
    edge: &str,
    mode: PanelMode,
    height_px: i32,
) -> Result<(PanelInfo, AppBarEdge), String> {
    let parsed_edge = edge_from_str(edge)?;
    let normalized_edge = edge_to_str(parsed_edge).to_string();

    let mut panels = registry
        .lock()
        .map_err(|_| "no se pudo bloquear el registro de paneles".to_string())?;

    let id = match panel_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("el panel_id no puede estar vacío".to_string());
            }
            if panels.iter().any(|p| p.panel_id == trimmed) {
                return Err(format!("ya existe un panel con id '{trimmed}'"));
            }
            trimmed.to_string()
        }
        None => {
            let mut idx = panels.len() + 1;
            loop {
                let candidate = format!("panel-{idx}");
                if !panels.iter().any(|p| p.panel_id == candidate) {
                    break candidate;
                }
                idx += 1;
            }
        }
    };

    let panel = PanelInfo {
        panel_id: id,
        edge: normalized_edge,
        mode,
        height_px,
    };
    panels.push(panel.clone());
    Ok((panel, parsed_edge))
}

fn toggle_or_set_panel_mode(
    registry: &PanelRegistry,
    panel_id: &str,
    requested: Option<PanelMode>,
) -> Result<(AppBarEdge, PanelMode), String> {
    let mut panels = registry
        .lock()
        .map_err(|_| "no se pudo bloquear el registro de paneles".to_string())?;
    let Some(panel) = panels.iter_mut().find(|p| p.panel_id == panel_id) else {
        return Err(format!("no existe un panel con id '{panel_id}'"));
    };
    let next = requested.unwrap_or(match panel.mode {
        PanelMode::Bar => PanelMode::Dock,
        PanelMode::Dock => PanelMode::Bar,
    });
    panel.mode = next;
    let edge = edge_from_str(&panel.edge).unwrap_or(AppBarEdge::Top);
    Ok((edge, next))
}

fn unregister_panel(registry: &PanelRegistry, panel_id: &str) -> Result<(), String> {
    let mut panels = registry
        .lock()
        .map_err(|_| "no se pudo bloquear el registro de paneles".to_string())?;
    if panels.len() <= 1 {
        return Err("no se puede cerrar la única barra activa".to_string());
    }
    let Some(idx) = panels.iter().position(|p| p.panel_id == panel_id) else {
        return Err(format!("no existe un panel con id '{panel_id}'"));
    };
    panels.remove(idx);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_ipc_line(
    line: &str,
    screen_w: i32,
    stop_flag: &Arc<AtomicBool>,
    host_handle: &PanelHostHandle,
    theme_state: &Arc<Mutex<ActiveThemeState>>,
    panel_registry: &PanelRegistry,
) -> String {
    let response = match ShellCommand::from_jsonl(line) {
        Ok(ShellCommand::Ping) => ShellResponse::Pong,
        Ok(ShellCommand::LaunchApp { target }) => match wlasma_win32::launch_app(&target) {
            Ok(pid) => {
                println!("[wlasma-session] IPC LaunchApp: '{target}' lanzado (PID {pid})");
                ShellResponse::Launched { target }
            }
            Err(err) => {
                eprintln!("[wlasma-session] IPC LaunchApp falló para '{target}': {err}");
                ShellResponse::Error {
                    message: err.to_string(),
                }
            }
        },
        Ok(ShellCommand::SwitchTheme { path, profile }) => {
            let parsed_profile = match profile {
                Some(raw) => match raw.parse::<AeroProfile>() {
                    Ok(p) => Some(p),
                    Err(err) => {
                        return ShellResponse::Error { message: err }
                            .to_jsonl()
                            .unwrap_or_default();
                    }
                },
                None => None,
            };

            let snapshots: Vec<PanelInfo> = panel_registry
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let first = build_panel_style(
                Some(&path),
                parsed_profile,
                AppBarEdge::Top,
                false,
                screen_w,
            );
            match first {
                Ok((first_style, name, tokens, surface)) => {
                    if let Ok(mut st) = theme_state.lock() {
                        st.theme_path = Some(path.clone());
                        st.profile_override = parsed_profile;
                    }
                    println!(
                        "[wlasma-session] IPC SwitchTheme: '{name}' ({}, height={}px, opacity={:.2}, paneles={})",
                        tokens.profile,
                        first_style.bar_height_px,
                        surface.panel_opacity,
                        snapshots.len()
                    );
                    for p in snapshots {
                        let edge = edge_from_str(&p.edge).unwrap_or(AppBarEdge::Top);
                        let is_dock = p.mode == PanelMode::Dock;
                        if let Ok((style, _, _, _)) =
                            build_panel_style(Some(&path), parsed_profile, edge, is_dock, screen_w)
                        {
                            if let Ok(mut guard) = panel_registry.lock() {
                                if let Some(entry) =
                                    guard.iter_mut().find(|e| e.panel_id == p.panel_id)
                                {
                                    entry.height_px = style.bar_height_px;
                                }
                            }
                            host_handle.update_panel(p.panel_id, is_dock, style);
                        }
                    }
                    ShellResponse::ThemeSwitched {
                        name,
                        profile: tokens.profile.to_string(),
                    }
                }
                Err(err) => {
                    eprintln!("[wlasma-session] IPC SwitchTheme falló: {err}");
                    ShellResponse::Error { message: err }
                }
            }
        }
        Ok(ShellCommand::CreatePanel {
            panel_id,
            edge,
            mode,
        }) => {
            let active = theme_state.lock().ok().map(|s| s.clone()).unwrap_or(
                ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                },
            );
            let parsed_edge = match edge_from_str(&edge) {
                Ok(e) => e,
                Err(message) => {
                    return ShellResponse::Error { message }
                        .to_jsonl()
                        .unwrap_or_default();
                }
            };
            let is_dock = mode == PanelMode::Dock;
            match build_panel_style(
                active.theme_path.as_deref(),
                active.profile_override,
                parsed_edge,
                is_dock,
                screen_w,
            ) {
                Ok((style, _, _, _)) => {
                    match register_panel(
                        panel_registry,
                        panel_id,
                        edge_to_str(parsed_edge),
                        mode,
                        style.bar_height_px,
                    ) {
                        Ok((panel, _)) => {
                            println!(
                                "[wlasma-session] IPC CreatePanel: id={}, edge={}, mode={}, height={}px",
                                panel.panel_id, panel.edge, panel.mode, panel.height_px
                            );
                            host_handle.add_panel(
                                panel.panel_id.clone(),
                                parsed_edge,
                                is_dock,
                                style,
                            );
                            ShellResponse::PanelCreated { panel }
                        }
                        Err(message) => ShellResponse::Error { message },
                    }
                }
                Err(message) => ShellResponse::Error { message },
            }
        }
        Ok(ShellCommand::SetPanelMode { panel_id, mode }) => {
            match toggle_or_set_panel_mode(panel_registry, &panel_id, Some(mode)) {
                Ok((edge, updated)) => {
                    let active = theme_state.lock().ok().map(|s| s.clone()).unwrap_or(
                        ActiveThemeState {
                            theme_path: None,
                            profile_override: None,
                        },
                    );
                    let is_dock = updated == PanelMode::Dock;
                    if let Ok((style, _, _, _)) = build_panel_style(
                        active.theme_path.as_deref(),
                        active.profile_override,
                        edge,
                        is_dock,
                        screen_w,
                    ) {
                        host_handle.update_panel(panel_id.clone(), is_dock, style);
                    }
                    println!("[wlasma-session] IPC SetPanelMode: {panel_id} -> mode={updated}");
                    ShellResponse::PanelModeUpdated {
                        panel_id,
                        mode: updated,
                    }
                }
                Err(message) => ShellResponse::Error { message },
            }
        }
        Ok(ShellCommand::RemovePanel { panel_id }) => {
            match unregister_panel(panel_registry, &panel_id) {
                Ok(()) => {
                    println!("[wlasma-session] IPC RemovePanel: {panel_id} cerrado");
                    host_handle.remove_panel(panel_id.clone());
                    ShellResponse::PanelRemoved { panel_id }
                }
                Err(message) => ShellResponse::Error { message },
            }
        }
        Ok(ShellCommand::ListPanels) => {
            let panels = panel_registry
                .lock()
                .map(|guard| guard.clone())
                .unwrap_or_default();
            ShellResponse::Panels { panels }
        }
        Ok(ShellCommand::Shutdown) => {
            println!("[wlasma-session] IPC Shutdown recibido. Cerrando sesión...");
            stop_flag.store(true, Ordering::SeqCst);
            host_handle.request_shutdown();
            ShellResponse::ShuttingDown
        }
        Err(err) => {
            eprintln!("[wlasma-session] IPC mensaje inválido: {err}");
            ShellResponse::Error {
                message: err.to_string(),
            }
        }
    };

    response.to_jsonl().unwrap_or_else(|_| {
        "{\"type\":\"error\",\"message\":\"error de serialización\"}\n".to_string()
    })
}

fn main() -> ExitCode {
    enable_dpi_awareness();

    let config = match parse_args() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("[wlasma-session] {err}");
            return ExitCode::FAILURE;
        }
    };

    if config.restore_only {
        let (restored_wa, summary) = restore_native_taskbar_and_workarea();
        if let Some(rect) = restored_wa {
            println!("[wlasma-session] Workarea original restaurado: {rect}");
        }
        println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
        return ExitCode::SUCCESS;
    }

    let screen_w = match primary_screen_width() {
        Ok(w) => w,
        Err(err) => {
            eprintln!("[wlasma-session] Error al consultar pantalla principal: {err}");
            return ExitCode::FAILURE;
        }
    };

    let theme_state = Arc::new(Mutex::new(ActiveThemeState {
        theme_path: config.theme_path.clone(),
        profile_override: config.profile_override,
    }));

    let (initial_style, theme_name, tokens, surface) = match build_panel_style(
        config.theme_path.as_deref(),
        config.profile_override,
        DEFAULT_BAR_EDGE,
        false,
        screen_w,
    ) {
        Ok(loaded) => loaded,
        Err(err) => {
            eprintln!("[wlasma-session] {err}");
            return ExitCode::FAILURE;
        }
    };

    let pipe_name = config.pipe_name;
    let bar_height_px = initial_style.bar_height_px;

    println!("[wlasma-session] Iniciando Wlasma (Hito 4C - Multi-barra + Dock flotante + SVG 9-slice + IPC)");
    println!(
        "[wlasma-session] Tema activo: '{theme_name}' ({}, height={bar_height_px}px, panel_svg={}, tasks_svg={}, opacity={:.2})",
        tokens.profile,
        initial_style.panel_rgba_premul.is_some(),
        initial_style.brand_item_rgba_premul.is_some(),
        surface.panel_opacity
    );

    let shared_guard: Arc<Mutex<Option<NativeTaskbarGuard>>> = if config.hide_taskbar {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = restore_native_taskbar_and_workarea();
            prev_hook(info);
        }));

        let guard = NativeTaskbarGuard::acquire();
        if let Some(orig) = guard.original_workarea() {
            println!("[wlasma-session] Workarea original respaldado: {orig}");
        }
        println!(
            "[wlasma-session] Barra de tareas nativa oculta ({}). Se restaurará automáticamente al salir.",
            guard.summary()
        );
        Arc::new(Mutex::new(Some(guard)))
    } else {
        Arc::new(Mutex::new(None))
    };

    let workarea_mode = if config.hide_taskbar {
        WorkAreaMode::ExclusiveEdge
    } else {
        WorkAreaMode::AppBar
    };

    let mut host = match PanelHost::new(workarea_mode) {
        Ok(h) => h,
        Err(err) => {
            eprintln!("[wlasma-session] Error al iniciar PanelHost: {err}");
            return ExitCode::FAILURE;
        }
    };

    let panel_registry: PanelRegistry = Arc::new(Mutex::new(vec![PanelInfo {
        panel_id: PRIMARY_PANEL_ID.to_string(),
        edge: "top".to_string(),
        mode: PanelMode::Bar,
        height_px: bar_height_px,
    }]));

    let stop_flag = Arc::new(AtomicBool::new(false));
    let host_handle = host.handle();

    {
        let menu_stop = Arc::clone(&stop_flag);
        let menu_host = host_handle.clone();
        let menu_pipe = pipe_name.clone();
        let menu_registry = Arc::clone(&panel_registry);
        let menu_theme = Arc::clone(&theme_state);
        host.set_context_menu_handler(move |panel_id, action| match action {
            ContextMenuAction::ToggleDockMode => {
                match toggle_or_set_panel_mode(&menu_registry, &panel_id, None) {
                    Ok((edge, next_mode)) => {
                        let active = menu_theme.lock().ok().map(|s| s.clone()).unwrap_or(
                            ActiveThemeState {
                                theme_path: None,
                                profile_override: None,
                            },
                        );
                        let is_dock = next_mode == PanelMode::Dock;
                        if let Ok((style, _, _, _)) = build_panel_style(
                            active.theme_path.as_deref(),
                            active.profile_override,
                            edge,
                            is_dock,
                            screen_w,
                        ) {
                            println!(
                                "[wlasma-session] Menú contextual: {panel_id} -> mode={next_mode}"
                            );
                            menu_host.update_panel(panel_id, is_dock, style);
                        }
                    }
                    Err(err) => eprintln!("[wlasma-session] Menú contextual falló: {err}"),
                }
            }
            ContextMenuAction::CreateTopBar | ContextMenuAction::CreateBottomBar => {
                let edge = if action == ContextMenuAction::CreateTopBar {
                    AppBarEdge::Top
                } else {
                    AppBarEdge::Bottom
                };
                let active = menu_theme.lock().ok().map(|s| s.clone()).unwrap_or(
                    ActiveThemeState {
                        theme_path: None,
                        profile_override: None,
                    },
                );
                if let Ok((style, _, _, _)) = build_panel_style(
                    active.theme_path.as_deref(),
                    active.profile_override,
                    edge,
                    false,
                    screen_w,
                ) {
                    match register_panel(
                        &menu_registry,
                        None,
                        edge_to_str(edge),
                        PanelMode::Bar,
                        style.bar_height_px,
                    ) {
                        Ok((panel, _)) => {
                            println!(
                                "[wlasma-session] Menú contextual: nueva barra creada id={}, edge={}",
                                panel.panel_id, panel.edge
                            );
                            menu_host.add_panel(panel.panel_id, edge, false, style);
                        }
                        Err(err) => eprintln!("[wlasma-session] Menú contextual falló: {err}"),
                    }
                }
            }
            ContextMenuAction::CloseThisPanel => match unregister_panel(&menu_registry, &panel_id) {
                Ok(()) => {
                    println!("[wlasma-session] Menú contextual: panel {panel_id} cerrado");
                    menu_host.remove_panel(panel_id);
                }
                Err(err) => eprintln!("[wlasma-session] Menú contextual falló: {err}"),
            },
            ContextMenuAction::RestoreTaskbarAndExit => {
                println!(
                    "[wlasma-session] Menú contextual: Restaurar taskbar y salir solicitado."
                );
                menu_stop.store(true, Ordering::SeqCst);
                menu_host.request_shutdown();
                wake_named_pipe(&menu_pipe);
            }
        });
    }

    if let Err(err) = host.add_panel_sync(
        PRIMARY_PANEL_ID.to_string(),
        DEFAULT_BAR_EDGE,
        false,
        initial_style,
    ) {
        eprintln!("[wlasma-session] Error al crear el panel principal: {err}");
        return ExitCode::FAILURE;
    }

    if let Ok(wa) = get_system_workarea() {
        println!("[wlasma-session] Workarea real confirmado por Windows: {wa}");
    }

    println!("[wlasma-session] Named Pipe IPC escuchando en: {pipe_name}");
    println!("[wlasma-session] Usa `wlasma-ctl shutdown`, clic derecho o Ctrl+C para salir limpiamente.");

    {
        let ctrlc_stop = Arc::clone(&stop_flag);
        let ctrlc_host = host_handle.clone();
        let ctrlc_pipe = pipe_name.clone();
        let ctrlc_guard = Arc::clone(&shared_guard);
        if let Err(err) = ctrlc::set_handler(move || {
            eprintln!("\n[wlasma-session] Señal de cierre recibida (Ctrl+C / cierre de consola). Restaurando...");
            ctrlc_stop.store(true, Ordering::SeqCst);
            ctrlc_host.request_shutdown();
            wake_named_pipe(&ctrlc_pipe);
            if let Ok(mut slot) = ctrlc_guard.lock() {
                if let Some(mut guard) = slot.take() {
                    if let Some((restored_wa, summary)) = guard.restore_now() {
                        if let Some(rect) = restored_wa {
                            eprintln!("[wlasma-session] Workarea original restaurado: {rect}");
                        }
                        eprintln!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
                    }
                }
            }
        }) {
            eprintln!("[wlasma-session] Error al instalar el manejador Ctrl+C: {err}");
            return ExitCode::FAILURE;
        }
    }

    let server_pipe = pipe_name.clone();
    let server_stop = Arc::clone(&stop_flag);
    let server_host = host_handle.clone();
    let server_registry = Arc::clone(&panel_registry);
    let server_theme = Arc::clone(&theme_state);
    let ipc_thread = match thread::Builder::new()
        .name("wlasma-ipc-server".to_string())
        .spawn(move || {
            let handler_stop = Arc::clone(&server_stop);
            if let Err(err) = serve_named_pipe(&server_pipe, server_stop, move |line| {
                handle_ipc_line(
                    line,
                    screen_w,
                    &handler_stop,
                    &server_host,
                    &server_theme,
                    &server_registry,
                )
            }) {
                eprintln!("[wlasma-session] Error en servidor Named Pipe: {err}");
            }
        }) {
        Ok(handle) => handle,
        Err(err) => {
            eprintln!("[wlasma-session] No se pudo iniciar el hilo IPC: {err}");
            return ExitCode::FAILURE;
        }
    };

    let loop_result = host.run_until_shutdown();

    stop_flag.store(true, Ordering::SeqCst);
    wake_named_pipe(&pipe_name);
    let _ = ipc_thread.join();

    drop(host);

    if let Ok(mut slot) = shared_guard.lock() {
        if let Some(mut guard) = slot.take() {
            if let Some((restored_wa, summary)) = guard.restore_now() {
                if let Some(rect) = restored_wa {
                    println!("[wlasma-session] Workarea original restaurado: {rect}");
                }
                println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
            }
        }
    }

    match loop_result {
        Ok(()) => {
            println!("[wlasma-session] Workarea liberado y servidor IPC detenido. Salida limpia.");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("[wlasma-session] Workarea liberado tras error en bucle de mensajes: {err}");
            ExitCode::FAILURE
        }
    }
}
