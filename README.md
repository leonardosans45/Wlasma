# Wlasma

Reemplazo modular de shell para Windows 11 escrito en Rust (objetivo futuro: GPUI / wgpu / Win32).

En esta etapa (**Día 0**), el repositorio contiene únicamente la base funcional mínima para compilar y probar en una cuenta aislada (`WlasmaTest`), **sin archivos JSON de temas ni shaders**.

> **Seguridad:** Ningún comando o crate de este workspace modifica configuraciones globales de Windows ni la clave de registro `Winlogon\Shell`.

## Mapa de crates

| Crate | Propósito | `unsafe` |
| --- | --- | --- |
| `crates/wlasma-win32` | Único crate con código `unsafe`: wrappers de Win32 API (`SHAppBarMessage`, Named Pipe server, métricas de pantalla) y lanzamiento de procesos (`launch_app`). | Sí (encapsulado) |
| `crates/wlasma-ipc` | Mensajes tipados JSONL (`ShellCommand`, `ShellResponse`) y cliente de Named Pipe. | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-theme` | Parser de paquetes KDE Store (`metadata.json`, `.colors`, SVGs/iconos) y mapeo a `AeroPaletteTokens` (`LightAero` / `DarkAero`). | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-session` | Binario ejecutable principal (AppBar Win32 + servidor IPC Named Pipe). | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-ctl` | CLI ligero para enviar `ping`, `launch <target>`, `shutdown` y validar temas locales (`inspect-theme`). | Prohibido (`#![forbid(unsafe_code)]`) |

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
cargo build --workspace
.\target\debug\wlasma-session.exe
.\target\debug\wlasma-ctl.exe ping
.\target\debug\wlasma-ctl.exe launch notepad
.\target\debug\wlasma-ctl.exe shutdown
.\target\debug\wlasma-ctl.exe inspect-theme <ruta_carpeta_tema> --profile light
```

## Siguientes hitos

Ver [docs/ROADMAP.md](docs/ROADMAP.md) para el detalle completo.

- **Hito 1 (cerrado en `v0.1.0-hito1`):** Ventana AppBar Win32 sin bordes, reserva real de workarea con `SHAppBarMessage` y liberación reversible vía `Drop` + `Ctrl+C`.
- **Hito 2 (cerrado en `v0.2.0-hito2`):** IPC local real con Named Pipes (JSONL), servidor integrado en `wlasma-session` y CLI `wlasma-ctl`.
- **Hito 3 (implementado en `feat/hito3-kde-theme-parser`):** Parser de paquetes de la KDE Store (`.colors`, `metadata.json`, SVGs), `AeroPaletteTokens` (`LightAero` / `DarkAero`) y `wlasma-ctl inspect-theme`.
