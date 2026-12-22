# Roadmap de Wlasma

Hoja de ruta incremental para el reemplazo modular de shell en Windows 11 escrito en Rust.

## Hitos completados

- **Hito 0 (`v0.0.1-hito0`) — Base del workspace:** Cargo Workspace compilable (`wlasma-win32`, `wlasma-ipc`, `wlasma-theme`, `wlasma-session`) con frontera estricta de `unsafe` solo en `wlasma-win32`.
- **Hito 1 (`v0.1.0-hito1`) — AppBar Win32 real:** ventana sin bordes (`AppBarWindow` RAII), reserva real de workarea con `SHAppBarMessage` (`ABM_NEW` / `ABM_QUERYPOS` / `ABM_SETPOS` / `ABM_REMOVE`) y liberación limpia con `Ctrl+C`.
- **Hito 2 (`v0.2.0-hito2`) — IPC local por Named Pipes:** mensajes tipados JSONL (`ShellCommand` / `ShellResponse`), servidor en segundo plano dentro de `wlasma-session` y cliente CLI `wlasma-ctl` (`ping`, `launch`, `shutdown`).
- **Hito 3 (`v0.3.0-hito3`) — Parser de paquetes KDE Store:** lectura de `metadata.json`, esquemas `.colors` (INI), descubrimiento de SVGs/iconos (ej. `Nova 7`), mapeo inicial a `AeroPaletteTokens` (`LightAero` / `DarkAero`) y validación local mediante `wlasma-ctl inspect-theme`.

## Hito 4 — Barra y dock (en desglose incremental)

- **Hito 4A (completado en `ecfe7a0`) — Taskbar nativa reversible:** ocultamiento y restauración segura de `Shell_TrayWnd` y `Shell_SecondaryTrayWnd` mediante `NativeTaskbarGuard` RAII, flag opcional `--hide-taskbar` y flag de rescate `--restore` (sin matar `explorer.exe` ni tocar `Winlogon\Shell`).
- **Hito 4B (implementado en `feat/hito4-bar-and-dock`) — Render visual con tokens KDE Aero:** render GDI doble-búfer (`WS_EX_LAYERED`) consumiendo `AeroPaletteTokens` (`window`, `button`, `focus`, `text`, `glass_tint`), marca `"Wlasma"`, reloj del sistema en vivo, flags `--theme`/`--profile` y cambio de tema en caliente vía `wlasma-ctl switch-theme`.
- **Hito 4C (pendiente) — Módulos y widgets base:** modo barra/dock modular (inspirado en Zebar, GlazeBar, YASB y Muelle), menú/lanzador (Open-Shell / Flow Launcher) y renderizado avanzado con SVGs/GPUI/wgpu.
