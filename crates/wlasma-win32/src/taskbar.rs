//! Ocultamiento y restauración reversible de la barra de tareas nativa de Windows
//! (`Shell_TrayWnd` y `Shell_SecondaryTrayWnd`) y respaldo del workarea (`SPI_GETWORKAREA` /
//! `SPI_SETWORKAREA`) sin terminar `explorer.exe`.

use std::ffi::c_void;
use std::fmt;
use std::fs;
use std::path::PathBuf;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, SendMessageTimeoutW,
    SetWindowPos, ShowWindow, SystemParametersInfoW, GWL_EXSTYLE, HWND_BROADCAST,
    SHOW_WINDOW_CMD, SMTO_ABORTIFHUNG, SMTO_NORMAL, SPIF_SENDCHANGE, SPI_GETWORKAREA,
    SPI_SETWORKAREA, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_SHOW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_SETTINGCHANGE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::{Win32Error, WorkAreaRect};

const WORKAREA_BACKUP_FILENAME: &str = "wlasma-workarea-backup.txt";

/// Resumen de ventanas de barra de tareas encontradas en la operación.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TaskbarSummary {
    pub primary_found: bool,
    pub secondary_count: usize,
}

/// Diagnóstico actual de las barras de tareas nativas y del workarea del sistema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskbarDiagnostics {
    pub primary_found: bool,
    pub primary_visible: bool,
    pub native_taskbar_autohide: Option<bool>,
    pub secondary_count: usize,
    pub secondary_visible_count: usize,
    pub current_workarea: Option<WorkAreaRect>,
    pub backup_workarea: Option<WorkAreaRect>,
    pub backup_path: PathBuf,
}

/// Inspecciona el estado actual de `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, `SPI_GETWORKAREA`
/// y el archivo temporal de respaldo del workarea (operación de solo lectura).
pub fn inspect_taskbar_diagnostics() -> TaskbarDiagnostics {
    let (primary, secondaries) = find_native_taskbars();
    let (primary_found, primary_visible) = match primary {
        // SAFETY: `hwnd` es el handle recién obtenido de `Shell_TrayWnd`.
        Some(hwnd) => (true, unsafe { IsWindowVisible(hwnd).as_bool() }),
        None => (false, false),
    };
    let native_taskbar_autohide =
        get_native_taskbar_state().map(|s| (s & ABS_AUTOHIDE as usize) != 0);
    let secondary_visible_count = secondaries
        .iter()
        // SAFETY: cada `hwnd` es un handle recién obtenido de `Shell_SecondaryTrayWnd`.
        .filter(|hwnd| unsafe { IsWindowVisible(**hwnd).as_bool() })
        .count();

    TaskbarDiagnostics {
        primary_found,
        primary_visible,
        native_taskbar_autohide,
        secondary_count: secondaries.len(),
        secondary_visible_count,
        current_workarea: get_system_workarea().ok(),
        backup_workarea: read_workarea_backup(),
        backup_path: workarea_backup_path(),
    }
}

fn get_native_taskbar_state() -> Option<usize> {
    let tray = find_native_taskbars().0?;
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: tray,
        ..Default::default()
    };
    // SAFETY: `abd` tiene `cbSize` y `hWnd` válido de `Shell_TrayWnd`.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    Some(state)
}

fn set_native_taskbar_state(state: usize) -> bool {
    let Some(tray) = find_native_taskbars().0 else {
        return false;
    };
    let mut abd = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: tray,
        lParam: LPARAM(state as isize),
        ..Default::default()
    };
    // SAFETY: `abd` tiene `cbSize`, `hWnd` válido y `lParam` con los flags `ABS_*`.
    unsafe {
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
    true
}

#[cfg(test)]
fn resolve_backup_workarea(
    existing_backup: Option<WorkAreaRect>,
    current_workarea: Option<WorkAreaRect>,
) -> (Option<WorkAreaRect>, bool) {
    if existing_backup.is_some() {
        (existing_backup, false)
    } else {
        (current_workarea, current_workarea.is_some())
    }
}

impl TaskbarSummary {
    /// Total de barras de tareas afectadas (principal + secundarias multimonitor).
    pub fn total(&self) -> usize {
        usize::from(self.primary_found) + self.secondary_count
    }
}

impl fmt::Display for TaskbarSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "principal={}, secundarias={}, total={}",
            if self.primary_found { "sí" } else { "no" },
            self.secondary_count,
            self.total()
        )
    }
}

/// Consulta el rectángulo actual del workarea del escritorio principal (`SPI_GETWORKAREA`).
pub fn get_system_workarea() -> Result<WorkAreaRect, Win32Error> {
    let mut rc = RECT::default();
    // SAFETY: `rc` es una estructura `RECT` válida y mutable en el stack.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .map_err(Win32Error::WorkAreaUpdateFailed)?;

    Ok(WorkAreaRect {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    })
}

/// Aplica un nuevo rectángulo de workarea (`SPI_SETWORKAREA`) y notifica a las ventanas.
pub fn set_system_workarea(rect: WorkAreaRect) -> Result<(), Win32Error> {
    let mut rc = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    // SAFETY: `rc` es un `RECT` válido durante toda la llamada a `SystemParametersInfoW`.
    unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SPIF_SENDCHANGE,
        )
    }
    .map_err(Win32Error::WorkAreaUpdateFailed)?;

    Ok(())
}

/// Aplica un nuevo rectángulo de workarea (`SPI_SETWORKAREA`) sin `SPIF_SENDCHANGE`,
/// evitando despertar hooks externos enganchados a `Shell_TrayWnd` durante `ExclusiveEdge`.
pub fn set_system_workarea_silent(rect: WorkAreaRect) -> Result<(), Win32Error> {
    let mut rc = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    // SAFETY: `rc` es un `RECT` válido durante toda la llamada a `SystemParametersInfoW`.
    unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .map_err(Win32Error::WorkAreaUpdateFailed)?;

    Ok(())
}

/// Oculta la barra de tareas nativa principal y todas las barras secundarias (multimonitor).
pub fn hide_native_taskbar() -> TaskbarSummary {
    apply_taskbar_visibility(SW_HIDE)
}

/// Restaura la barra de tareas nativa principal y todas las barras secundarias (multimonitor).
pub fn restore_native_taskbar() -> TaskbarSummary {
    apply_taskbar_visibility(SW_SHOW)
}

/// Restaura el estado original de `Shell_TrayWnd` (`ABM_SETSTATE`), muestra la barra nativa,
/// restaura el workarea respaldado y notifica a las ventanas maximizadas (`--restore`).
pub fn restore_native_taskbar_and_workarea() -> (Option<WorkAreaRect>, TaskbarSummary) {
    let backup = read_workarea_backup_entry();
    let orig_state = backup.and_then(|b| b.taskbar_state).unwrap_or(0);
    let _ = set_native_taskbar_state(orig_state);
    let summary = restore_native_taskbar();
    let restored_workarea = backup.and_then(|b| {
        if set_system_workarea(b.rect).is_ok() {
            clear_workarea_backup();
            Some(b.rect)
        } else {
            None
        }
    });
    let _ = notify_workarea_change(true);
    (restored_workarea, summary)
}

/// Notifica `WM_SETTINGCHANGE` (`SPI_SETWORKAREA`) directamente a las ventanas de aplicación
/// visibles (omitiendo `Shell_TrayWnd` / `Progman` / `WorkerW`) y, si `refit_maximized` es `true`,
/// reajusta las ventanas maximizadas al `workarea` indicado.
pub fn notify_workarea_change_for(workarea: WorkAreaRect, refit_maximized: bool) -> usize {
    // SAFETY: Consulta el monitor principal en el origen `(0, 0)`.
    let primary_monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };

    let mut ctx = RefitContext {
        workarea,
        primary_monitor,
        self_pid: std::process::id(),
        refit_maximized,
        refitted: 0,
    };

    // SAFETY: `ctx` permanece vivo en el stack durante toda la llamada síncrona a `EnumWindows`.
    unsafe {
        let _ = EnumWindows(
            Some(enum_refit_maximized_proc),
            LPARAM(&mut ctx as *mut RefitContext as isize),
        );
    }

    ctx.refitted
}

/// Difunde `WM_SETTINGCHANGE` (`SPI_SETWORKAREA`) y, si `refit_maximized` es `true`,
/// reajusta las ventanas top-level visibles maximizadas al `workarea` actual.
pub fn notify_workarea_change(refit_maximized: bool) -> usize {
    let mut _result = 0usize;
    // SAFETY: Notificación broadcast estándar con timeout corto para evitar bloqueos por apps colgadas.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(SPI_SETWORKAREA.0 as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            250,
            Some(&mut _result),
        );
    }

    get_system_workarea()
        .map(|wa| notify_workarea_change_for(wa, refit_maximized))
        .unwrap_or(0)
}

struct RefitContext {
    workarea: WorkAreaRect,
    primary_monitor: HMONITOR,
    self_pid: u32,
    refit_maximized: bool,
    refitted: usize,
}

fn compute_refit_rect_with_pads(
    workarea: WorkAreaRect,
    pad_l: i32,
    pad_t: i32,
    pad_r: i32,
    pad_b: i32,
) -> WorkAreaRect {
    WorkAreaRect {
        left: workarea.left - pad_l,
        top: workarea.top - pad_t,
        right: workarea.right + pad_r,
        bottom: workarea.bottom + pad_b,
    }
}

#[allow(dead_code)]
fn compute_refit_rect(
    workarea: WorkAreaRect,
    current: WorkAreaRect,
    has_thick_frame: bool,
) -> WorkAreaRect {
    let overhang = if has_thick_frame && current.left < workarea.left {
        (workarea.left - current.left).clamp(0, 16)
    } else {
        0
    };

    compute_refit_rect_with_pads(workarea, overhang, overhang, overhang, overhang)
}

unsafe extern "system" fn enum_refit_maximized_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut RefitContext);

    if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.self_pid {
        return BOOL(1);
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOPMOST.0) != 0 || (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return BOOL(1);
    }

    let mut class_buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class_buf);
    if len > 0 {
        let class_name = String::from_utf16_lossy(&class_buf[..len as usize]);
        if matches!(
            class_name.as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
        ) {
            return BOOL(1);
        }
    }

    // Notificar directamente a cada ventana de aplicación sin despertar `Shell_TrayWnd`.
    let mut _notify_res = 0usize;
    let _ = SendMessageTimeoutW(
        hwnd,
        WM_SETTINGCHANGE,
        WPARAM(SPI_SETWORKAREA.0 as usize),
        LPARAM(0),
        SMTO_ABORTIFHUNG | SMTO_NORMAL,
        100,
        Some(&mut _notify_res),
    );

    if !ctx.refit_maximized || IsIconic(hwnd).as_bool() || !IsZoomed(hwnd).as_bool() {
        return BOOL(1);
    }

    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if monitor != ctx.primary_monitor {
        return BOOL(1);
    }

    let mut win_rect = RECT::default();
    if GetWindowRect(hwnd, &mut win_rect).is_err() {
        return BOOL(1);
    }

    let mut ext_rect = RECT::default();
    let dwm_ok = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut ext_rect as *mut RECT as *mut c_void,
        std::mem::size_of::<RECT>() as u32,
    )
    .is_ok();

    let (pad_l, pad_t, pad_r, pad_b) = if dwm_ok {
        let pl = (ext_rect.left - win_rect.left).clamp(0, 16);
        let pt = (ext_rect.top - win_rect.top).clamp(0, 16).max(pl);
        let pr = (win_rect.right - ext_rect.right).clamp(0, 16);
        let pb = (win_rect.bottom - ext_rect.bottom).clamp(0, 16);
        (pl, pt, pr, pb)
    } else {
        let pad = (ctx.workarea.left - win_rect.left).clamp(0, 16);
        (pad, pad, pad, pad)
    };

    let target = compute_refit_rect_with_pads(ctx.workarea, pad_l, pad_t, pad_r, pad_b);
    if SetWindowPos(
        hwnd,
        None,
        target.left,
        target.top,
        target.width().max(1),
        target.height().max(1),
        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
    )
    .is_ok()
    {
        ctx.refitted += 1;
    }

    BOOL(1)
}

/// Guard RAII que respalda el workarea y estado original de `Shell_TrayWnd`, activa
/// `ABS_AUTOHIDE` temporalmente para que `explorer.exe` libere su reserva de workarea,
/// oculta la taskbar nativa y restaura todo en `Drop`.
pub struct NativeTaskbarGuard {
    active: bool,
    original_workarea: Option<WorkAreaRect>,
    original_taskbar_state: Option<usize>,
    hidden_summary: TaskbarSummary,
}

impl NativeTaskbarGuard {
    /// Respalda el workarea actual (sin sobrescribir un respaldo válido previo),
    /// pone `Shell_TrayWnd` en `ABS_AUTOHIDE`, oculta la taskbar y garantiza restauración en `Drop`.
    pub fn acquire() -> Self {
        let existing = read_workarea_backup_entry();
        let (original_workarea, original_taskbar_state) = if let Some(entry) = existing {
            (Some(entry.rect), entry.taskbar_state)
        } else {
            let wa = get_system_workarea().ok();
            let state = get_native_taskbar_state();
            if let Some(rect) = wa {
                write_workarea_backup_entry(WorkAreaBackup {
                    rect,
                    taskbar_state: state,
                });
            }
            (wa, state)
        };

        let target_state = original_taskbar_state.unwrap_or(0) | (ABS_AUTOHIDE as usize);
        let _ = set_native_taskbar_state(target_state);
        let hidden_summary = hide_native_taskbar();
        if let Some(orig) = original_workarea {
            // Esperar brevemente a que `explorer.exe` suelte la franja nativa tras `ABS_AUTOHIDE`.
            for _ in 0..4 {
                if let Ok(wa) = get_system_workarea() {
                    if (orig.top > 0 && wa.top == 0) || wa != orig {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        Self {
            active: true,
            original_workarea,
            original_taskbar_state,
            hidden_summary,
        }
    }

    /// Rectángulo original del workarea guardado antes de ocultar la taskbar.
    pub fn original_workarea(&self) -> Option<WorkAreaRect> {
        self.original_workarea
    }

    /// Resumen de barras ocultadas al adquirir el guard.
    pub fn summary(&self) -> TaskbarSummary {
        self.hidden_summary
    }

    /// Restaura el estado `ABM_SETSTATE` original, muestra las barras nativas y restaura el workarea (idempotente).
    pub fn restore_now(&mut self) -> Option<(Option<WorkAreaRect>, TaskbarSummary)> {
        if !self.active {
            return None;
        }
        self.active = false;

        let backup = read_workarea_backup_entry();
        let target_state = self
            .original_taskbar_state
            .or_else(|| backup.and_then(|b| b.taskbar_state))
            .unwrap_or(0);
        let _ = set_native_taskbar_state(target_state);
        let summary = restore_native_taskbar();

        let target_workarea = self.original_workarea.or_else(|| backup.map(|b| b.rect));
        let restored_workarea = target_workarea.and_then(|orig| {
            if set_system_workarea(orig).is_ok() {
                clear_workarea_backup();
                Some(orig)
            } else {
                None
            }
        });
        let _ = notify_workarea_change(true);
        Some((restored_workarea, summary))
    }
}

impl Drop for NativeTaskbarGuard {
    fn drop(&mut self) {
        let _ = self.restore_now();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorkAreaBackup {
    rect: WorkAreaRect,
    taskbar_state: Option<usize>,
}

fn workarea_backup_path() -> PathBuf {
    std::env::temp_dir().join(WORKAREA_BACKUP_FILENAME)
}

#[cfg(test)]
fn format_workarea_backup(rect: WorkAreaRect) -> String {
    format_workarea_backup_entry(WorkAreaBackup {
        rect,
        taskbar_state: None,
    })
}

#[cfg(test)]
fn parse_workarea_backup(raw: &str) -> Option<WorkAreaRect> {
    parse_workarea_backup_entry(raw).map(|b| b.rect)
}

fn format_workarea_backup_entry(backup: WorkAreaBackup) -> String {
    match backup.taskbar_state {
        Some(state) => format!(
            "{},{},{},{},{}",
            backup.rect.left, backup.rect.top, backup.rect.right, backup.rect.bottom, state
        ),
        None => format!(
            "{},{},{},{}",
            backup.rect.left, backup.rect.top, backup.rect.right, backup.rect.bottom
        ),
    }
}

fn parse_workarea_backup_entry(raw: &str) -> Option<WorkAreaBackup> {
    let parts: Vec<&str> = raw.trim().split(',').collect();
    if parts.len() != 4 && parts.len() != 5 {
        return None;
    }
    let rect = WorkAreaRect {
        left: parts[0].parse().ok()?,
        top: parts[1].parse().ok()?,
        right: parts[2].parse().ok()?,
        bottom: parts[3].parse().ok()?,
    };
    let taskbar_state = if parts.len() == 5 {
        Some(parts[4].parse().ok()?)
    } else {
        None
    };
    Some(WorkAreaBackup {
        rect,
        taskbar_state,
    })
}

fn write_workarea_backup_entry(backup: WorkAreaBackup) {
    let _ = fs::write(workarea_backup_path(), format_workarea_backup_entry(backup));
}

fn read_workarea_backup_entry() -> Option<WorkAreaBackup> {
    let raw = fs::read_to_string(workarea_backup_path()).ok()?;
    parse_workarea_backup_entry(&raw)
}

fn read_workarea_backup() -> Option<WorkAreaRect> {
    read_workarea_backup_entry().map(|b| b.rect)
}

fn clear_workarea_backup() {
    let _ = fs::remove_file(workarea_backup_path());
}

fn find_native_taskbars() -> (Option<HWND>, Vec<HWND>) {
    // SAFETY: `FindWindowW` solo consulta el handle de la ventana `Shell_TrayWnd` si existe.
    let primary = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        .ok()
        .filter(|h| !h.is_invalid());

    let mut secondaries = Vec::new();
    let mut after: Option<HWND> = None;

    loop {
        // SAFETY: `FindWindowExW` recorre las ventanas top-level de clase `Shell_SecondaryTrayWnd`.
        let next = unsafe {
            FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
        };
        match next {
            Ok(hwnd) if !hwnd.is_invalid() => {
                secondaries.push(hwnd);
                after = Some(hwnd);
            }
            _ => break,
        }
    }

    (primary, secondaries)
}

fn apply_taskbar_visibility(cmd: SHOW_WINDOW_CMD) -> TaskbarSummary {
    let (primary, secondaries) = find_native_taskbars();

    if let Some(hwnd) = primary {
        // SAFETY: `hwnd` es el handle recién obtenido de `Shell_TrayWnd`.
        unsafe {
            let _ = ShowWindow(hwnd, cmd);
        }
    }

    for hwnd in &secondaries {
        // SAFETY: `hwnd` es un handle recién obtenido de `Shell_SecondaryTrayWnd`.
        unsafe {
            let _ = ShowWindow(*hwnd, cmd);
        }
    }

    TaskbarSummary {
        primary_found: primary.is_some(),
        secondary_count: secondaries.len(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{
        compute_refit_rect, compute_refit_rect_with_pads, format_workarea_backup,
        format_workarea_backup_entry, parse_workarea_backup, parse_workarea_backup_entry,
        resolve_backup_workarea, TaskbarSummary, WorkAreaBackup,
    };
    use crate::WorkAreaRect;

    struct RestoreGuard<'a, F: FnMut()> {
        active: bool,
        on_restore: &'a mut F,
    }

    impl<'a, F: FnMut()> RestoreGuard<'a, F> {
        fn new(on_restore: &'a mut F) -> Self {
            Self {
                active: true,
                on_restore,
            }
        }

        fn restore_now(&mut self) -> bool {
            if self.active {
                self.active = false;
                (self.on_restore)();
                true
            } else {
                false
            }
        }
    }

    impl<F: FnMut()> Drop for RestoreGuard<'_, F> {
        fn drop(&mut self) {
            if self.active {
                self.active = false;
                (self.on_restore)();
            }
        }
    }

    #[test]
    fn taskbar_summary_total_and_display() {
        let summary = TaskbarSummary {
            primary_found: true,
            secondary_count: 2,
        };
        assert_eq!(summary.total(), 3);
        assert_eq!(summary.to_string(), "principal=sí, secundarias=2, total=3");
    }

    #[test]
    fn roundtrip_workarea_backup_format() {
        let rect = WorkAreaRect {
            left: 0,
            top: 60,
            right: 1536,
            bottom: 864,
        };
        let encoded = format_workarea_backup(rect);
        assert_eq!(encoded, "0,60,1536,864");
        assert_eq!(parse_workarea_backup(&encoded), Some(rect));
        assert_eq!(parse_workarea_backup("invalid"), None);

        let entry = WorkAreaBackup {
            rect,
            taskbar_state: Some(2),
        };
        let encoded_entry = format_workarea_backup_entry(entry);
        assert_eq!(encoded_entry, "0,60,1536,864,2");
        assert_eq!(parse_workarea_backup_entry(&encoded_entry), Some(entry));
        assert_eq!(
            parse_workarea_backup_entry("0,60,1536,864"),
            Some(WorkAreaBackup {
                rect,
                taskbar_state: None,
            })
        );
    }

    #[test]
    fn computes_refit_rect_with_and_without_frame() {
        let wa = WorkAreaRect {
            left: 0,
            top: 40,
            right: 1536,
            bottom: 864,
        };
        let framed_cur = WorkAreaRect {
            left: -8,
            top: 52,
            right: 1544,
            bottom: 872,
        };
        assert_eq!(
            compute_refit_rect(wa, framed_cur, true),
            WorkAreaRect {
                left: -8,
                top: 32,
                right: 1544,
                bottom: 872
            }
        );
        assert_eq!(compute_refit_rect(wa, wa, false), wa);
        assert_eq!(
            compute_refit_rect_with_pads(wa, 8, 7, 8, 8),
            WorkAreaRect {
                left: -8,
                top: 33,
                right: 1544,
                bottom: 872,
            }
        );
    }

    #[test]
    fn guard_restores_once_on_drop_or_manual_restore() {
        let calls = Cell::new(0);
        let mut cb = || calls.set(calls.get() + 1);
        {
            let _guard = RestoreGuard::new(&mut cb);
        }
        assert_eq!(calls.get(), 1);

        let calls2 = Cell::new(0);
        let mut cb2 = || calls2.set(calls2.get() + 1);
        {
            let mut guard = RestoreGuard::new(&mut cb2);
            assert!(guard.restore_now());
            assert!(!guard.restore_now());
        }
        assert_eq!(calls2.get(), 1);
    }

    #[test]
    fn existing_workarea_backup_is_preserved_without_overwrite() {
        let original = WorkAreaRect {
            left: 0,
            top: 60,
            right: 1920,
            bottom: 1080,
        };
        let modified = WorkAreaRect {
            left: 0,
            top: 50,
            right: 1920,
            bottom: 1080,
        };

        assert_eq!(
            resolve_backup_workarea(Some(original), Some(modified)),
            (Some(original), false)
        );
        assert_eq!(
            resolve_backup_workarea(None, Some(modified)),
            (Some(modified), true)
        );
        assert_eq!(resolve_backup_workarea(None, None), (None, false));
    }
}
