# Wlasma

Reemplazo modular de shell para Windows 11 escrito en Rust (objetivo futuro: GPUI / wgpu / Win32).

En su estado actual (**Hito 4C — `v0.4.1-hito4c`**), el proyecto ya cuenta con soporte **multi-barra real (`Top` / `Bottom`)**, conversión en vivo a **Dock flotante centrado**, renderizado real **SVG/SVGZ 9-slice** de temas de la KDE Store (`Oxicolor`, `Xen`, etc.), ajuste exacto de ventanas maximizadas sin huecos (`SPI_SETWORKAREA` silencioso + `DWMWA_EXTENDED_FRAME_BOUNDS`) y ocultamiento/restauración reversible de la taskbar nativa.

> **Seguridad:** Ningún comando o crate de este workspace modifica configuraciones globales de Windows ni la clave de registro `Winlogon\Shell`.

## Mapa de crates

| Crate | Propósito | `unsafe` |
| --- | --- | --- |
| `crates/wlasma-win32` | Único crate con código `unsafe`: wrappers de Win32 API (`PanelHost` multi-barra/Dock, `AppBarWindow`, `NativeTaskbarGuard` con `ABM_SETSTATE`, `SPI_SETWORKAREA` silencioso, `DWMWA_EXTENDED_FRAME_BOUNDS`, menú contextual, Named Pipe server) y `launch_app`. | Sí (encapsulado) |
| `crates/wlasma-ipc` | Mensajes tipados JSONL (`Ping`, `LaunchApp`, `SwitchTheme`, `CreatePanel`, `SetPanelMode`, `RemovePanel`, `ListPanels`, `Shutdown`) y cliente de Named Pipe. | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-theme` | Parser de paquetes KDE Store (`metadata.json`, `.colors`, SVGs/SVGZs, `plasmarc`), rasterizador 9-slice con `resvg` (`FrameBorders::ALL / ONLY_TOP / ONLY_BOTTOM`) y mapeo a `AeroPaletteTokens` (`LightAero` / `DarkAero`). | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-session` | Binario ejecutable principal (host multi-barra/Dock + servidor IPC Named Pipe + respaldo/restauración automática en `Ctrl+C`, cierre de consola y pánicos). | Prohibido (`#![forbid(unsafe_code)]`) |
| `crates/wlasma-ctl` | CLI de control y diagnóstico (`doctor`, `ping`, `launch`, `switch-theme`, `list-panels`, `create-panel`, `set-panel-mode`, `remove-panel`, `shutdown`, `inspect-theme`). | Prohibido (`#![forbid(unsafe_code)]`) |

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
cargo test --workspace
cargo build --workspace

# Arrancar sesión ocultando la taskbar nativa y cargando un tema KDE Store
.\target\debug\wlasma-session.exe --hide-taskbar --theme "C:\proyectos\wlasma-themes-test\Oxicolor-dark"

# Diagnóstico y control desde otra terminal
.\target\debug\wlasma-ctl.exe doctor
.\target\debug\wlasma-ctl.exe ping
.\target\debug\wlasma-ctl.exe switch-theme "C:\proyectos\wlasma-themes-test\XenDark-PlasmaStyle"
.\target\debug\wlasma-ctl.exe list-panels
.\target\debug\wlasma-ctl.exe create-panel bottom --mode dock
.\target\debug\wlasma-ctl.exe set-panel-mode panel-2 bar
.\target\debug\wlasma-ctl.exe remove-panel panel-2
.\target\debug\wlasma-ctl.exe launch notepad
.\target\debug\wlasma-ctl.exe shutdown

# Rescate manual de la barra de tareas y workarea si hiciera falta
.\target\debug\wlasma-session.exe --restore

# Inspección y prueba de render 9-slice de un tema local
.\target\debug\wlasma-ctl.exe inspect-theme <ruta_carpeta_tema> --profile light
```

## Siguientes hitos

Ver [docs/ROADMAP.md](docs/ROADMAP.md) para el detalle completo.

- **Hito 1 (`v0.1.0-hito1`) — AppBar Win32 real:** ventana sin bordes, reserva de workarea con `SHAppBarMessage` y liberación reversible vía `Drop` + `Ctrl+C`.
- **Hito 2 (`v0.2.0-hito2`) — IPC local:** Named Pipes JSONL (`wlasma-ipc`), servidor integrado en `wlasma-session` y CLI `wlasma-ctl`.
- **Hito 3 (`v0.3.0-hito3`) — Parser KDE Store:** lectura de `.colors`, `metadata.json`, SVGs, `AeroPaletteTokens` y `wlasma-ctl inspect-theme`.
- **Hito 4A/4B/4C (`v0.4.1-hito4c`) — Multi-barra real, Dock flotante y render 9-slice:** taskbar nativa reversible (`NativeTaskbarGuard` + `ABM_SETSTATE`), render SVG/SVGZ 9-slice con `resvg`, menú contextual estilo Plasma (`Convertir en Dock` / `Nueva barra` / `Cerrar esta barra` / `Restaurar taskbar y salir`), ajuste exacto DWM sin huecos y `wlasma-ctl doctor`.
- **Siguiente — Hito 5:** módulos y widgets de escritorio (lista de ventanas activas, menú/lanzador estilo Open-Shell / Flow Launcher, bandeja del sistema e iconos Nova 7).
