# Roadmap de Wlasma

Hoja de ruta incremental para el reemplazo modular de shell en Windows 11 escrito en Rust.

## Hitos completados

- **Hito 0 (`v0.0.1-hito0`) — Base del workspace:** Cargo Workspace compilable (`wlasma-win32`, `wlasma-ipc`, `wlasma-theme`, `wlasma-session`) con frontera estricta de `unsafe` solo en `wlasma-win32`.
- **Hito 1 (`v0.1.0-hito1`) — AppBar Win32 real:** ventana sin bordes (`AppBarWindow` RAII), reserva real de workarea con `SHAppBarMessage` (`ABM_NEW` / `ABM_QUERYPOS` / `ABM_SETPOS` / `ABM_REMOVE`) y liberación limpia con `Ctrl+C`.
- **Hito 2 (`v0.2.0-hito2`) — IPC local por Named Pipes:** mensajes tipados JSONL (`ShellCommand` / `ShellResponse`), servidor en segundo plano dentro de `wlasma-session` y cliente CLI `wlasma-ctl` (`ping`, `launch`, `shutdown`).
- **Hito 3 (`v0.3.0-hito3`) — Parser de paquetes KDE Store:** lectura de `metadata.json`, esquemas `.colors` (INI), descubrimiento de SVGs/iconos (ej. `Nova 7`), mapeo inicial a `AeroPaletteTokens` (`LightAero` / `DarkAero`) y validación local mediante `wlasma-ctl inspect-theme`.

## Hito 4 — Barra y dock (en desglose incremental)

- **Hito 4A (completado en `ecfe7a0`) — Taskbar nativa reversible:** ocultamiento y restauración segura de `Shell_TrayWnd` y `Shell_SecondaryTrayWnd` mediante `NativeTaskbarGuard` RAII, flag opcional `--hide-taskbar` y flag de rescate `--restore` (sin matar `explorer.exe` ni tocar `Winlogon\Shell`).
- **Hito 4B (endurecido y auditado en `feat/hito4-bar-and-dock`) — Render visual con tokens KDE Aero + base multi-barra:** render 9-slice SVG/SVGZ con capa alfa premultiplicada (`UpdateLayeredWindow`, 0 fugas GDI confirmadas), reloj del sistema en vivo, cambio de tema en caliente vía `wlasma-ctl switch-theme`, respaldo no destructivo de workarea (`SPI_GETWORKAREA` / `SPI_SETWORKAREA`), restauración idempotente en `CTRL_CLOSE_EVENT`/pánico, diagnóstico `wlasma-ctl doctor`, base multi-barra en `wlasma-ipc` (`CreatePanel`, `SetPanelMode`, `ListPanels`, `PanelMode::Bar | Dock`) y menú contextual estilo Plasma (`WM_RBUTTONUP` / `TrackPopupMenu`).
- **Hito 4C (en progreso en `feat/hito4-bar-and-dock`) — Multi-barra y Dock flotante real:** `PanelHost` multi-ventana (`Top` / `Bottom`, creación/cierre desde menú contextual o `wlasma-ctl create-panel` / `remove-panel`), conversión real en vivo `Bar <-> Dock` flotante centrado con `FrameBorders::ALL`, ajuste exacto DWM (`DWMWA_EXTENDED_FRAME_BOUNDS`) para ventanas maximizadas sin huecos. Pendiente: widgets/módulos y lanzador (Open-Shell / Flow Launcher).
