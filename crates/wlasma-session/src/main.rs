//! Binario ejecutable principal de Wlasma (Hito 4A - AppBar + Named Pipe IPC + Taskbar Guard).

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use wlasma_ipc::{default_pipe_name, ShellCommand, ShellResponse};
use wlasma_win32::{
    restore_native_taskbar, serve_named_pipe, wake_named_pipe, AppBarEdge, AppBarWindow,
    NativeTaskbarGuard,
};

const DEFAULT_BAR_EDGE: AppBarEdge = AppBarEdge::Top;
const DEFAULT_BAR_HEIGHT_PX: i32 = 40;

struct SessionConfig {
    pipe_name: String,
    hide_taskbar: bool,
    restore_only: bool,
}

fn parse_args() -> Result<SessionConfig, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut hide_taskbar = false;
    let mut restore_only = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe_name = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --pipe".to_string())?;
            }
            "--hide-taskbar" => {
                hide_taskbar = true;
            }
            "--restore" => {
                restore_only = true;
            }
            "-h" | "--help" => {
                println!("Uso: wlasma-session [--pipe <nombre_pipe>] [--hide-taskbar] [--restore]");
                std::process::exit(0);
            }
            other => {
                return Err(format!("argumento desconocido: {other}"));
            }
        }
    }

    Ok(SessionConfig {
        pipe_name,
        hide_taskbar,
        restore_only,
    })
}

fn handle_ipc_line(
    line: &str,
    stop_flag: &Arc<AtomicBool>,
    shutdown_handle: &wlasma_win32::AppBarShutdownHandle,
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

    response
        .to_jsonl()
        .unwrap_or_else(|_| "{\"type\":\"error\",\"message\":\"error de serialización\"}\n".to_string())
}

fn main() -> ExitCode {
    let config = match parse_args() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("[wlasma-session] {err}");
            return ExitCode::FAILURE;
        }
    };

    if config.restore_only {
        let summary = restore_native_taskbar();
        println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
        return ExitCode::SUCCESS;
    }

    let pipe_name = config.pipe_name;

    println!("[wlasma-session] Iniciando Wlasma (Hito 4A - AppBar + Named Pipe IPC + Taskbar Guard)");

    let mut taskbar_guard = if config.hide_taskbar {
        let guard = NativeTaskbarGuard::acquire();
        println!(
            "[wlasma-session] Barra de tareas nativa oculta ({}). Se restaurará automáticamente al salir.",
            guard.summary()
        );
        Some(guard)
    } else {
        None
    };

    println!(
        "[wlasma-session] Registrando AppBar en borde {DEFAULT_BAR_EDGE} ({DEFAULT_BAR_HEIGHT_PX}px)..."
    );

    let appbar = match AppBarWindow::new(DEFAULT_BAR_EDGE, DEFAULT_BAR_HEIGHT_PX) {
        Ok(window) => window,
        Err(err) => {
            eprintln!("[wlasma-session] Error al registrar AppBar: {err}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "[wlasma-session] Workarea reservado: edge={}, rect={}",
        appbar.edge(),
        appbar.rect()
    );
    println!("[wlasma-session] Named Pipe IPC escuchando en: {pipe_name}");
    println!("[wlasma-session] Usa `wlasma-ctl shutdown` o Ctrl+C para salir limpiamente.");

    let stop_flag = Arc::new(AtomicBool::new(false));
    let appbar_shutdown = appbar.shutdown_handle();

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
                handle_ipc_line(line, &handler_stop, &server_shutdown)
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
        if let Some(restored) = guard.restore_now() {
            println!("[wlasma-session] Barra de tareas nativa restaurada ({restored}).");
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
