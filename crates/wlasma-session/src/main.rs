//! Binario ejecutable principal de Wlasma (Hito 4B - AppBar con render Aero + IPC + Taskbar Guard).

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use wlasma_ipc::{default_pipe_name, ShellCommand, ShellResponse};
use wlasma_theme::{
    AeroPaletteTokens, AeroProfile, FrameBorders, KdeThemePackage, PanelEdge, RgbaColor,
    ThemeSurfaceMetrics,
};
use wlasma_win32::{
    enable_dpi_awareness, primary_screen_width, restore_native_taskbar_and_workarea,
    scale_for_system_dpi, serve_named_pipe, wake_named_pipe, AppBarEdge, AppBarShutdownHandle,
    AppBarThemeHandle, AppBarWindow, BarColor, BarThemeStyle, NativeTaskbarGuard, WorkAreaMode,
    BRAND_ITEM_WIDTH_PX, CLOCK_ITEM_WIDTH_PX,
};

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

fn tokens_to_bar_style(
    theme_name: &str,
    tokens: &AeroPaletteTokens,
    surface: &ThemeSurfaceMetrics,
    bar_height_px: i32,
    panel_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    brand_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
    clock_item_rgba_premul: Option<(u32, u32, Vec<u8>)>,
) -> BarThemeStyle {
    let outer_radius = surface.corner_radius.max(0.0);
    let capsule_radius = if outer_radius <= 0.0 {
        0.0
    } else {
        (outer_radius * 0.55).round()
    };

    BarThemeStyle {
        title: "Wlasma".to_string(),
        theme_label: format!("{theme_name} · {}", tokens.profile),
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

fn load_bar_style(
    theme_path: Option<&str>,
    profile_override: Option<AeroProfile>,
    screen_w: i32,
) -> Result<(BarThemeStyle, String, AeroPaletteTokens, ThemeSurfaceMetrics), String> {
    if let Some(path) = theme_path {
        let pkg = KdeThemePackage::load_from_dir(path, profile_override)
            .map_err(|err| format!("no se pudo cargar el tema '{path}': {err}"))?;
        let bar_height_px = scale_for_system_dpi(pkg.recommended_bar_height_dip());
        let pad_t = scale_for_system_dpi(pkg.surface.margin_top.round() as i32).clamp(3, 10);
        let pad_b = scale_for_system_dpi(pkg.surface.margin_bottom.round() as i32).clamp(3, 10);
        let item_h = (bar_height_px - pad_t - pad_b).max(16) as u32;

        // Barra acoplada superior: solo borde inferior activo (0 px de recorte en esquinas).
        let panel_rgba_premul = pkg
            .render_panel_rgba(
                PanelEdge::Top,
                FrameBorders::ONLY_BOTTOM,
                screen_w as u32,
                bar_height_px as u32,
            )
            .map(|buf| (screen_w as u32, bar_height_px as u32, buf));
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
        let style = tokens_to_bar_style(&name, &tokens, &surface, bar_height_px, None, None, None);
        Ok((style, name, tokens, surface))
    }
}

fn handle_ipc_line(
    line: &str,
    screen_w: i32,
    stop_flag: &Arc<AtomicBool>,
    shutdown_handle: &AppBarShutdownHandle,
    theme_handle: &AppBarThemeHandle,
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
            match load_bar_style(Some(&path), parsed_profile, screen_w) {
                Ok((style, name, tokens, surface)) => {
                    println!(
                        "[wlasma-session] IPC SwitchTheme: '{name}' ({}, height={}px, panel_svg={}, tasks_svg={}, opacity={:.2})",
                        tokens.profile,
                        style.bar_height_px,
                        style.panel_rgba_premul.is_some(),
                        style.brand_item_rgba_premul.is_some(),
                        surface.panel_opacity
                    );
                    theme_handle.update_theme(style);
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
        Ok(ShellCommand::Shutdown) => {
            println!("[wlasma-session] IPC Shutdown recibido. Cerrando sesión...");
            stop_flag.store(true, Ordering::SeqCst);
            shutdown_handle.request_shutdown();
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

    let (initial_style, theme_name, tokens, surface) =
        match load_bar_style(config.theme_path.as_deref(), config.profile_override, screen_w) {
            Ok(loaded) => loaded,
            Err(err) => {
                eprintln!("[wlasma-session] {err}");
                return ExitCode::FAILURE;
            }
        };

    let pipe_name = config.pipe_name;
    let bar_height_px = initial_style.bar_height_px;

    println!("[wlasma-session] Iniciando Wlasma (Hito 4B - Render SVG 9-slice + IPC + Taskbar Guard)");
    println!(
        "[wlasma-session] Tema activo: '{theme_name}' ({}, height={bar_height_px}px, panel_svg={}, tasks_svg={}, opacity={:.2})",
        tokens.profile,
        initial_style.panel_rgba_premul.is_some(),
        initial_style.brand_item_rgba_premul.is_some(),
        surface.panel_opacity
    );

    let mut taskbar_guard = if config.hide_taskbar {
        let guard = NativeTaskbarGuard::acquire();
        if let Some(orig) = guard.original_workarea() {
            println!("[wlasma-session] Workarea original respaldado: {orig}");
        }
        println!(
            "[wlasma-session] Barra de tareas nativa oculta ({}). Se restaurará automáticamente al salir.",
            guard.summary()
        );
        Some(guard)
    } else {
        None
    };

    let workarea_mode = if config.hide_taskbar {
        WorkAreaMode::ExclusiveEdge
    } else {
        WorkAreaMode::AppBar
    };

    println!(
        "[wlasma-session] Registrando AppBar en borde {DEFAULT_BAR_EDGE} ({bar_height_px}px, modo={workarea_mode:?})..."
    );

    let appbar = match AppBarWindow::new(
        DEFAULT_BAR_EDGE,
        bar_height_px,
        workarea_mode,
        initial_style,
    ) {
        Ok(window) => window,
        Err(err) => {
            eprintln!("[wlasma-session] Error al registrar AppBar: {err}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "[wlasma-session] Barra posicionada: edge={}, rect={}",
        appbar.edge(),
        appbar.rect()
    );
    if let Some(wa) = appbar.desktop_workarea() {
        println!("[wlasma-session] Workarea de escritorio aplicado (SPI_SETWORKAREA): {wa}");
    }
    println!("[wlasma-session] Named Pipe IPC escuchando en: {pipe_name}");
    println!("[wlasma-session] Usa `wlasma-ctl shutdown` o Ctrl+C para salir limpiamente.");

    let stop_flag = Arc::new(AtomicBool::new(false));
    let appbar_shutdown = appbar.shutdown_handle();
    let appbar_theme = appbar.theme_handle();

    {
        let ctrlc_stop = Arc::clone(&stop_flag);
        let ctrlc_shutdown = appbar_shutdown.clone();
        let ctrlc_pipe = pipe_name.clone();
        if let Err(err) = ctrlc::set_handler(move || {
            eprintln!("\n[wlasma-session] Señal de cierre recibida (Ctrl+C). Liberando AppBar...");
            ctrlc_stop.store(true, Ordering::SeqCst);
            ctrlc_shutdown.request_shutdown();
            wake_named_pipe(&ctrlc_pipe);
        }) {
            eprintln!("[wlasma-session] Error al instalar el manejador Ctrl+C: {err}");
            return ExitCode::FAILURE;
        }
    }

    let server_pipe = pipe_name.clone();
    let server_stop = Arc::clone(&stop_flag);
    let server_shutdown = appbar_shutdown.clone();
    let ipc_thread = match thread::Builder::new()
        .name("wlasma-ipc-server".to_string())
        .spawn(move || {
            let handler_stop = Arc::clone(&server_stop);
            if let Err(err) = serve_named_pipe(&server_pipe, server_stop, move |line| {
                handle_ipc_line(line, screen_w, &handler_stop, &server_shutdown, &appbar_theme)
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

    let loop_result = appbar.run_until_shutdown();

    stop_flag.store(true, Ordering::SeqCst);
    wake_named_pipe(&pipe_name);
    let _ = ipc_thread.join();

    drop(appbar);

    if let Some(mut guard) = taskbar_guard.take() {
        if let Some((restored_wa, summary)) = guard.restore_now() {
            if let Some(rect) = restored_wa {
                println!("[wlasma-session] Workarea original restaurado: {rect}");
            }
            println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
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
