# Roadmap de Wlasma

Hoja de ruta incremental para el reemplazo modular de shell en Windows 11 escrito en Rust.

## Hitos completados / actuales

- **Hito 0 (`v0.0.1-hito0`) — Base del workspace:** Cargo Workspace compilable (`wlasma-win32`, `wlasma-ipc`, `wlasma-theme`, `wlasma-session`) con frontera estricta de `unsafe` solo en `wlasma-win32`.
- **Hito 1 (`v0.1.0-hito1`) — AppBar Win32 real:** ventana sin bordes (`AppBarWindow` RAII), reserva real de workarea con `SHAppBarMessage` (`ABM_NEW` / `ABM_QUERYPOS` / `ABM_SETPOS` / `ABM_REMOVE`) y liberación limpia con `Ctrl+C`.
- **Hito 2 (`v0.2.0-hito2`) — IPC local por Named Pipes:** mensajes tipados JSONL (`ShellCommand` / `ShellResponse`), servidor en segundo plano dentro de `wlasma-session` y cliente CLI `wlasma-ctl` (`ping`, `launch`, `shutdown`).
- **Hito 3 (`feat/hito3-kde-theme-parser`) — Parser de paquetes KDE Store:** lectura de `metadata.json`, esquemas `.colors` (INI), descubrimiento de SVGs/iconos (ej. `Nova 7`), mapeo inicial a `AeroPaletteTokens` (`LightAero` / `DarkAero`) y validación local mediante `wlasma-ctl inspect-theme`.

## Próximos hitos

- **Hito 4 — Renderizado inicial en la AppBar:** primera capa visual con GPUI / wgpu consumiendo `AeroPaletteTokens` y SVGs del paquete KDE Store.
- **Hito 5 — Módulos y widgets base:** barra/dock modular (inspirada en Zebar, GlazeBar, YASB y Muelle), menú/lanzador (Open-Shell / Flow Launcher) y accesos a utilidades.
