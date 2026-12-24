# Roadmap de Wlasma

Hoja de ruta incremental para el reemplazo modular de shell en Windows 11 escrito en Rust.

## Hitos completados

- **Hito 0 (`v0.0.1-hito0`) — Base del workspace:** Cargo Workspace compilable (`wlasma-win32`, `wlasma-ipc`, `wlasma-theme`, `wlasma-session`) con frontera estricta de `unsafe` solo en `wlasma-win32`.
- **Hito 1 (`v0.1.0-hito1`) — AppBar Win32 real:** ventana sin bordes (`AppBarWindow` RAII), reserva real de workarea con `SHAppBarMessage` (`ABM_NEW` / `ABM_QUERYPOS` / `ABM_SETPOS` / `ABM_REMOVE`) y liberación limpia con `Ctrl+C`.
- **Hito 2 (`v0.2.0-hito2`) — IPC local por Named Pipes:** mensajes tipados JSONL (`ShellCommand` / `ShellResponse`), servidor en segundo plano dentro de `wlasma-session` y cliente CLI `wlasma-ctl` (`ping`, `launch`, `shutdown`).
- **Hito 3 (`v0.3.0-hito3`) — Parser de paquetes KDE Store:** lectura de `metadata.json`, esquemas `.colors` (INI), descubrimiento de SVGs/iconos (ej. `Nova 7`), mapeo inicial a `AeroPaletteTokens` (`LightAero` / `DarkAero`) y validación local mediante `wlasma-ctl inspect-theme`.

## Hito 4 — Barra y dock (completado)

- **Hito 4A (completado en `ecfe7a0`) — Taskbar nativa reversible:** ocultamiento y restauración segura de `Shell_TrayWnd` y `Shell_SecondaryTrayWnd` mediante `NativeTaskbarGuard` RAII, flag opcional `--hide-taskbar` y flag de rescate `--restore` (sin matar `explorer.exe` ni tocar `Winlogon\Shell`).
- **Hito 4B (`v0.4.0-hito4b`, endurecido y auditado) — Render visual con tokens KDE Aero + base multi-barra:** render 9-slice SVG/SVGZ con capa alfa premultiplicada (`UpdateLayeredWindow`, 0 fugas GDI confirmadas), compensación de transforms de ancestros en `resvg` (soporte completo de `Oxicolor-dark` / `Oxicolor-light`), reloj del sistema en vivo, cambio de tema en caliente vía `wlasma-ctl switch-theme`, respaldo no destructivo de workarea (`SPI_GETWORKAREA` / `SPI_SETWORKAREA`), restauración idempotente en `CTRL_CLOSE_EVENT`/pánico y diagnóstico `wlasma-ctl doctor`.
- **Hito 4C (`v0.4.1-hito4c`, completado) — Multi-barra real y Dock flotante:** `PanelHost` multi-ventana (`Top` / `Bottom`, creación/cierre desde menú contextual estilo Plasma o `wlasma-ctl create-panel` / `remove-panel`), conversión real en vivo `Bar <-> Dock` flotante centrado con `FrameBorders::ALL`, `SPI_SETWORKAREA` silencioso + notificación directa por ventana (evitando reversiones de hooks externos en `Shell_TrayWnd`) y ajuste exacto DWM (`DWMWA_EXTENDED_FRAME_BOUNDS`) para ventanas maximizadas sin huecos.

## Hito 5 — Motor unificado de paneles editables (implementado)

- **Corte 5A (`wlasma-layout`) — Esquema declarativo y reglas puras:** `wlasma-layout.json` versionado con presets (`winrust`, `pixelperch`, `muelle`), geometría por zonas (`start`/`center`/`end`), reconciliación de ventanas/apps ancladas y guardado atómico.
- **Corte 5B (`wlasma-ipc` / `wlasma-session` / `wlasma-ctl`) — Integración en vivo:** `--layout`, `--preset`, render por zonas con `fit_content` en Dock y subcomandos IPC/CLI para editar paneles y tasks por `panel_id`.
- **Corte 5C (`wlasma-win32::winwatch`) — Eventos Win32 e iconos:** `RegisterShellHookWindow` + `SetWinEventHook` (cero polling, debounce 30 ms), iconos `HICON -> RGBA` con caché acotada, soporte de 4 bordes (`Top`/`Bottom`/`Left`/`Right`), clic izquierdo para enfocar/minimizar/lanzar y submenús de clic derecho (`Mover barra a ▸`, `Cambiar preset ▸`).
- **Corte 5D — Arrastre libre entre bordes + Modo Edición Plasma:** drag-to-move con `SetCapture`/`ReleaseCapture` y snap en vivo a los 4 bordes, borde visual de Modo Edición, menú `Personalizar panel ▸`, expansión flexible de `TaskList` en `WinRust`, iconos nítidos sin doble premultiplicación y tiles cuadrados en `PixelPerch` / `Muelle`.

## Siguiente hito — Hito 6 (Centro de Configuración y wallpaper propio)

- Centro de Configuración del sistema + Personalización de temas KDE Store en caliente.
- Gestor de wallpaper propio (`wlasma-wallpaper`) normal/animado.
