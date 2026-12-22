//! Binario ejecutable principal de Wlasma (Hito 1 - AppBar Win32 real).

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_win32::{AppBarEdge, AppBarWindow};

const DEFAULT_BAR_EDGE: AppBarEdge = AppBarEdge::Top;
const DEFAULT_BAR_HEIGHT_PX: i32 = 40;

fn main() -> ExitCode {
    println!("[wlasma-session] Iniciando Wlasma (Hito 1 - AppBar Win32 real)");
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
    println!("[wlasma-session] Presiona Ctrl+C para liberar el workarea y salir limpiamente.");

    let shutdown = appbar.shutdown_handle();
    if let Err(err) = ctrlc::set_handler(move || {
        eprintln!("\n[wlasma-session] Señal de cierre recibida (Ctrl+C). Liberando AppBar...");
        shutdown.request_shutdown();
    }) {
        eprintln!("[wlasma-session] Error al instalar el manejador Ctrl+C: {err}");
        return ExitCode::FAILURE;
    }

    let loop_result = appbar.run_until_shutdown();
    drop(appbar);

    match loop_result {
        Ok(()) => {
            println!("[wlasma-session] Workarea liberado y ventana AppBar destruida. Salida limpia.");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("[wlasma-session] Workarea liberado tras error en bucle de mensajes: {err}");
            ExitCode::FAILURE
        }
    }
}
