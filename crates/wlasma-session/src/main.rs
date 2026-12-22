//! Binario ejecutable principal de Wlasma (shell mínimo del Día 0).

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_ipc::ShellCommand;
use wlasma_theme::KdeThemePackage;

const TEST_BAR_HEIGHT_PX: i32 = 48;

fn main() -> ExitCode {
    println!("[wlasma-session] Iniciando Wlasma (Día 0 - base funcional sin temas ni shaders)");
    println!("[wlasma-session] Entorno objetivo: cuenta aislada WlasmaTest");

    match ShellCommand::Ping.to_json() {
        Ok(payload) => println!("[wlasma-session] IPC listo (ejemplo Ping): {payload}"),
        Err(err) => {
            eprintln!("[wlasma-session] Error al serializar comando IPC: {err}");
            return ExitCode::FAILURE;
        }
    }

    let theme_stub = KdeThemePackage::default();
    println!(
        "[wlasma-session] Tema placeholder inicializado: {:?}",
        theme_stub
    );

    println!(
        "[wlasma-session] Intentando reservar workarea de prueba ({TEST_BAR_HEIGHT_PX}px)..."
    );
    match wlasma_win32::register_workarea(TEST_BAR_HEIGHT_PX) {
        Ok(reservation) => {
            println!(
                "[wlasma-session] Workarea reservado: rect={:?}, appbar_registered={}",
                reservation.rect, reservation.appbar_registered
            );
        }
        Err(err) => {
            eprintln!("[wlasma-session] Error al reservar workarea: {err}");
            return ExitCode::FAILURE;
        }
    }

    println!("[wlasma-session] Liberando workarea de prueba...");
    if let Err(err) = wlasma_win32::unregister_workarea() {
        eprintln!("[wlasma-session] Error al liberar workarea: {err}");
        return ExitCode::FAILURE;
    }

    println!("[wlasma-session] Salida limpia.");
    ExitCode::SUCCESS
}
