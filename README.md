# Wlasma

Reemplazo modular de shell para Windows 11 escrito en Rust (objetivo futuro: GPUI / wgpu / Win32).

En esta etapa (**Día 0**), el repositorio contiene únicamente la base funcional mínima para compilar y probar en una cuenta aislada (`WlasmaTest`), **sin archivos JSON de temas ni shaders**.

> **Seguridad:** Ningún comando o crate de este workspace modifica configuraciones globales de Windows ni la clave de registro `Winlogon\Shell`.

## Mapa de crates

| Crate | Propósito | `unsafe` |
| --- | --- | --- |
| `crates/wlasma-win32` | Único crate con código `unsafe`: wrappers de Win32 API (`SHAppBarMessage`, métricas de pantalla) y lanzamiento de procesos (`launch_app`). | Sí (encapsulado) |
| `crates/wlasma-ipc` | Mensajes tipados serializables (`ShellCommand`: `Ping`, `LaunchApp { target }`, `Shutdown`). | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-theme` | Stub vacío con el struct placeholder `KdeThemePackage` para futura lectura de paquetes de la KDE Store. | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-session` | Binario ejecutable principal (shell mínimo del Día 0 que registra/libera el workarea en modo stub seguro y sale limpiamente). | Prohibido (`#![forbid(unsafe_code)]`) |

## Contexto y referencias (para hitos posteriores)

- **Arquitectura modular:** inspirada en KDE Plasma y WinRust.
- **Barra y modo dock:** Zebar, GlazeBar, YASB y Muelle.
- **Menú y lanzador:** Open-Shell y Flow Launcher.
- **Explorador de archivos:** Arke, Atlas y RustyFiles.
- **Monitor de procesos:** Argus.
- **Fondos animados:** Gesso y Muivly.
- **Temas futuros:** compatibilidad con paquetes de la KDE Store (`.colors`, `metadata.json`, SVGs), iconos Nova 7, estética Oxygen Labs (Light Aero) y Varecia / Dark Aero.

## Comandos de verificación

```powershell
cargo check --workspace
cargo run -p wlasma-session
```

## Siguientes hitos

- **Hito 1 (implementado en `feat/hito1-win32-workarea`):** Ventana AppBar Win32 sin bordes, reserva real de workarea con `SHAppBarMessage` y liberación reversible vía `Drop` + `Ctrl+C`.
- **Hito 2:** IPC real (Named Pipes) sobre `wlasma-ipc`.
- **Hito 3:** Parser de paquetes de la KDE Store (`.colors`, `metadata.json`, SVGs) en `wlasma-theme`.
