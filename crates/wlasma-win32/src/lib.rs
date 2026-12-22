//! Encapsulación de llamadas Win32 y código `unsafe` para Wlasma.
//!
//! Este es el **único** crate del workspace autorizado a usar `unsafe`.
//! En el Día 0 aún no existe una ventana nativa `HWND` (prevista para el Hito 1),
//! por lo que `register_workarea` y `unregister_workarea` operan en modo stub seguro
//! sin invocar `SHAppBarMessage` con un `HWND` nulo.

use std::mem::size_of;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use thiserror::Error;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// Errores devueltos por las operaciones Win32 de Wlasma.
#[derive(Debug, Error)]
pub enum Win32Error {
    #[error("altura de workarea inválida: {0}px (debe ser > 0)")]
    InvalidHeight(i32),

    #[error("no se pudieron obtener las métricas de pantalla válidas")]
    InvalidScreenMetrics,

    #[error("falló el registro del AppBar mediante SHAppBarMessage")]
    AppBarRegistrationFailed,

    #[error("no hay ningún AppBar registrado actualmente")]
    AppBarNotRegistered,

    #[error("el objetivo para lanzar la aplicación está vacío")]
    EmptyTarget,

    #[error("falló al lanzar la aplicación '{target}': {source}")]
    LaunchFailed {
        target: String,
        #[source]
        source: std::io::Error,
    },

    #[error("el estado interno de workarea quedó envenenado")]
    StatePoisoned,
}

/// Rectángulo en píxeles de pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkAreaRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Resultado de intentar reservar el área de trabajo de la barra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkAreaReservation {
    pub rect: WorkAreaRect,
    /// `true` cuando el registro real vía `SHAppBarMessage` está activo;
    /// `false` en modo stub seguro del Día 0 (sin `HWND`).
    pub appbar_registered: bool,
}

fn workarea_state() -> &'static Mutex<Option<WorkAreaRect>> {
    static STATE: OnceLock<Mutex<Option<WorkAreaRect>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(None))
}

fn query_primary_screen_size() -> Result<(i32, i32), Win32Error> {
    // SAFETY: `GetSystemMetrics` es segura para consultar dimensiones de pantalla.
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };

    if width <= 0 || height <= 0 {
        return Err(Win32Error::InvalidScreenMetrics);
    }

    Ok((width, height))
}

fn build_bottom_appbar_data(hwnd: HWND, width: i32, screen_height: i32, height_px: i32) -> APPBARDATA {
    let top = (screen_height - height_px).max(0);
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: ABE_BOTTOM,
        rc: RECT {
            left: 0,
            top,
            right: width,
            bottom: screen_height,
        },
        ..Default::default()
    }
}

/// Reserva un área de trabajo inferior de `height_px` píxeles.
///
/// **Nota (Día 0):** Todavía no existe una ventana nativa `HWND` (Hito 1), por lo que
/// esta función opera en modo **stub seguro**: consulta las métricas reales de pantalla
/// y prepara un `APPBARDATA`, pero no llama a `SHAppBarMessage` con un `HWND` nulo para
/// evitar alterar el escritorio actual.
pub fn register_workarea(height_px: i32) -> Result<WorkAreaReservation, Win32Error> {
    if height_px <= 0 {
        return Err(Win32Error::InvalidHeight(height_px));
    }

    let (width, screen_height) = query_primary_screen_size()?;
    let abd = build_bottom_appbar_data(HWND::default(), width, screen_height, height_px);
    let rect = WorkAreaRect {
        left: abd.rc.left,
        top: abd.rc.top,
        right: abd.rc.right,
        bottom: abd.rc.bottom,
    };

    let mut guard = workarea_state()
        .lock()
        .map_err(|_| Win32Error::StatePoisoned)?;
    *guard = Some(rect);

    Ok(WorkAreaReservation {
        rect,
        appbar_registered: false,
    })
}

/// Libera el área de trabajo previamente reservada.
///
/// **Nota (Día 0):** Limpia el estado del stub seguro en memoria. En el Hito 1 invocará
/// `SHAppBarMessage(ABM_REMOVE, ...)` sobre el `HWND` activo.
pub fn unregister_workarea() -> Result<(), Win32Error> {
    let mut guard = workarea_state()
        .lock()
        .map_err(|_| Win32Error::StatePoisoned)?;
    *guard = None;
    Ok(())
}

/// Registra un AppBar real asociado a un `HWND` existente (preparado para el Hito 1).
#[allow(dead_code)]
pub fn register_appbar_for_hwnd(hwnd: HWND, height_px: i32) -> Result<WorkAreaRect, Win32Error> {
    if height_px <= 0 {
        return Err(Win32Error::InvalidHeight(height_px));
    }

    let (width, screen_height) = query_primary_screen_size()?;
    let mut abd = build_bottom_appbar_data(hwnd, width, screen_height, height_px);

    // SAFETY: `abd` está correctamente inicializado con `cbSize` y un `HWND` proporcionado por el llamador.
    let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
    if registered == 0 {
        return Err(Win32Error::AppBarRegistrationFailed);
    }

    // SAFETY: `abd` contiene un rectángulo y borde válidos para negociar posición con el shell.
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        SHAppBarMessage(ABM_SETPOS, &mut abd);
    }

    Ok(WorkAreaRect {
        left: abd.rc.left,
        top: abd.rc.top,
        right: abd.rc.right,
        bottom: abd.rc.bottom,
    })
}

/// Da de baja un AppBar real asociado a un `HWND` existente (preparado para el Hito 1).
#[allow(dead_code)]
pub fn unregister_appbar_for_hwnd(hwnd: HWND) -> Result<(), Win32Error> {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    };

    // SAFETY: `abd` está correctamente inicializado con `cbSize` y `hWnd`.
    unsafe {
        SHAppBarMessage(ABM_REMOVE, &mut abd);
    }

    Ok(())
}

/// Lanza una aplicación externa usando `std::process::Command` y devuelve su PID.
pub fn launch_app(target: &str) -> Result<u32, Win32Error> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(Win32Error::EmptyTarget);
    }

    let child = Command::new(trimmed)
        .spawn()
        .map_err(|source| Win32Error::LaunchFailed {
            target: trimmed.to_string(),
            source,
        })?;

    Ok(child.id())
}
