//! Encapsulación de llamadas Win32 y código `unsafe` para Wlasma.
//!
//! Este es el **único** crate del workspace autorizado a usar `unsafe`.
//! En el Hito 1 implementa `AppBarWindow`, una ventana mínima sin bordes registrada
//! mediante `SHAppBarMessage` con liberación reversible garantizada por `Drop`.

use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;

mod pipe;
pub use pipe::{serve_named_pipe, wake_named_pipe};

mod taskbar;
pub use taskbar::{
    hide_native_taskbar, restore_native_taskbar, NativeTaskbarGuard, TaskbarSummary,
};

use thiserror::Error;
use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, LoadCursorW, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW,
    MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    WM_CLOSE, WM_DESTROY, WM_QUIT, WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_APPBAR_CALLBACK: u32 = WM_USER + 1;
const WM_APPBAR_SHUTDOWN: u32 = WM_USER + 2;
/// Color sólido temporal `#2B4C7E` en formato BGR (`COLORREF`) para distinguir la barra en `WlasmaTest`.
const BAR_BG_COLOR_BGR: u32 = 0x007E_4C2B;

/// Errores devueltos por las operaciones Win32 de Wlasma.
#[derive(Debug, Error)]
pub enum Win32Error {
    #[error("altura de workarea inválida: {0}px (debe ser > 0)")]
    InvalidHeight(i32),

    #[error("no se pudieron obtener métricas de pantalla válidas")]
    InvalidScreenMetrics,

    #[error("falló al obtener el HMODULE del proceso: {0}")]
    ModuleHandleFailed(windows::core::Error),

    #[error("falló el registro de la clase de ventana Win32")]
    WindowClassRegistrationFailed,

    #[error("falló la creación de la ventana AppBar: {0}")]
    WindowCreationFailed(windows::core::Error),

    #[error("falló el registro del AppBar mediante SHAppBarMessage")]
    AppBarRegistrationFailed,

    #[error("falló al posicionar la ventana AppBar: {0}")]
    WindowPositionFailed(windows::core::Error),

    #[error("error en el bucle de mensajes Win32")]
    MessageLoopFailed,

    #[error("falló al crear el Named Pipe: {0}")]
    PipeCreationFailed(windows::core::Error),

    #[error("falló al aceptar conexión en el Named Pipe: {0}")]
    PipeConnectFailed(windows::core::Error),

    #[error("falló una operación de E/S en el Named Pipe: {0}")]
    PipeIoFailed(windows::core::Error),

    #[error("el objetivo para lanzar la aplicación está vacío")]
    EmptyTarget,

    #[error("falló al lanzar la aplicación '{target}': {source}")]
    LaunchFailed {
        target: String,
        #[source]
        source: std::io::Error,
    },
}

/// Rectángulo en píxeles de pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkAreaRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WorkAreaRect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

impl fmt::Display for WorkAreaRect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({}, {})-({}, {}) [{}x{}]",
            self.left,
            self.top,
            self.right,
            self.bottom,
            self.width(),
            self.height()
        )
    }
}

/// Borde de la pantalla donde se ancla la AppBar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppBarEdge {
    Top,
    Bottom,
}

impl AppBarEdge {
    fn to_u32(self) -> u32 {
        match self {
            AppBarEdge::Top => ABE_TOP,
            AppBarEdge::Bottom => ABE_BOTTOM,
        }
    }
}

impl fmt::Display for AppBarEdge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppBarEdge::Top => write!(f, "Top"),
            AppBarEdge::Bottom => write!(f, "Bottom"),
        }
    }
}

/// Manejador seguro entre hilos (`Send + Sync`) para solicitar el cierre de `AppBarWindow`.
#[derive(Clone)]
pub struct AppBarShutdownHandle {
    hwnd_raw: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
}

impl AppBarShutdownHandle {
    /// Marca la solicitud de cierre y despierta el bucle de mensajes Win32.
    pub fn request_shutdown(&self) {
        self.shutdown_requested.store(true, Ordering::SeqCst);
        let raw = self.hwnd_raw.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `hwnd` es el identificador de ventana almacenado por `AppBarWindow`.
            // Si la ventana ya fue destruida, `PostMessageW` falla de forma inocua e ignoramos el resultado.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APPBAR_SHUTDOWN, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Ventana AppBar top-level sin bordes con gestión RAII.
///
/// Al destruirse (`Drop`), llama primero a `SHAppBarMessage(ABM_REMOVE, ...)` y después
/// a `DestroyWindow`, asegurando que el área de trabajo de Windows vuelva a su estado anterior.
pub struct AppBarWindow {
    hwnd: HWND,
    hwnd_raw: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
    edge: AppBarEdge,
    rect: WorkAreaRect,
    appbar_registered: bool,
}

impl AppBarWindow {
    /// Crea la ventana sin bordes, la registra como AppBar y reserva `height_px` píxeles en `edge`.
    pub fn new(edge: AppBarEdge, height_px: i32) -> Result<Self, Win32Error> {
        if height_px <= 0 {
            return Err(Win32Error::InvalidHeight(height_px));
        }

        let (screen_w, screen_h) = query_primary_screen_size()?;

        // SAFETY: `GetModuleHandleW(None)` devuelve el módulo del ejecutable actual.
        let hmodule = unsafe { GetModuleHandleW(None) }.map_err(Win32Error::ModuleHandleFailed)?;
        let hinstance = HINSTANCE(hmodule.0);

        ensure_window_class_registered(hinstance)?;

        // SAFETY: La clase `WlasmaAppBarWindow` ya fue registrada con `appbar_wnd_proc`.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("WlasmaAppBarWindow"),
                w!("Wlasma AppBar"),
                WS_POPUP,
                0,
                0,
                screen_w,
                height_px,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(Win32Error::WindowCreationFailed)?;

        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: WM_APPBAR_CALLBACK,
            ..Default::default()
        };

        // SAFETY: `abd` tiene `cbSize`, `hWnd` válido y `uCallbackMessage` inicializados.
        let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
        if registered == 0 {
            // SAFETY: Limpieza de la ventana recién creada si falla `ABM_NEW`.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Win32Error::AppBarRegistrationFailed);
        }

        abd.uEdge = edge.to_u32();
        abd.rc = match edge {
            AppBarEdge::Top => RECT {
                left: 0,
                top: 0,
                right: screen_w,
                bottom: height_px,
            },
            AppBarEdge::Bottom => RECT {
                left: 0,
                top: (screen_h - height_px).max(0),
                right: screen_w,
                bottom: screen_h,
            },
        };

        // SAFETY: `abd` está registrado y contiene el rectángulo y borde deseados.
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut abd);
        }
        match edge {
            AppBarEdge::Top => abd.rc.bottom = abd.rc.top + height_px,
            AppBarEdge::Bottom => abd.rc.top = abd.rc.bottom - height_px,
        }
        // SAFETY: Se fija la posición final tras ajustar la altura según el protocolo de AppBar.
        unsafe {
            SHAppBarMessage(ABM_SETPOS, &mut abd);
        }

        let rect = WorkAreaRect {
            left: abd.rc.left,
            top: abd.rc.top,
            right: abd.rc.right,
            bottom: abd.rc.bottom,
        };

        // SAFETY: `hwnd` es válido y el rectángulo proviene de `ABM_SETPOS`.
        let pos_result = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                rect.width().max(1),
                rect.height().max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        if let Err(err) = pos_result {
            // SAFETY: Rollback determinista si falla el posicionamiento.
            unsafe {
                let mut remove_data = APPBARDATA {
                    cbSize: size_of::<APPBARDATA>() as u32,
                    hWnd: hwnd,
                    ..Default::default()
                };
                SHAppBarMessage(ABM_REMOVE, &mut remove_data);
                let _ = DestroyWindow(hwnd);
            }
            return Err(Win32Error::WindowPositionFailed(err));
        }

        // SAFETY: Muestra y actualiza la ventana sin robar el foco.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(hwnd);
        }

        Ok(Self {
            hwnd,
            hwnd_raw: Arc::new(AtomicIsize::new(hwnd.0 as isize)),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            edge,
            rect,
            appbar_registered: true,
        })
    }

    /// Rectángulo final asignado por Windows a la AppBar.
    pub fn rect(&self) -> WorkAreaRect {
        self.rect
    }

    /// Borde de pantalla en el que está anclada la AppBar.
    pub fn edge(&self) -> AppBarEdge {
        self.edge
    }

    /// Devuelve un manejador `Send + Sync` para pedir el cierre desde otro hilo (ej. `ctrlc`).
    pub fn shutdown_handle(&self) -> AppBarShutdownHandle {
        AppBarShutdownHandle {
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            shutdown_requested: Arc::clone(&self.shutdown_requested),
        }
    }

    /// Procesa los mensajes pendientes de forma no bloqueante.
    ///
    /// Devuelve `false` cuando se ha solicitado el cierre o se recibió `WM_QUIT`.
    pub fn pump_messages(&self) -> bool {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return false;
        }

        let mut msg = MSG::default();
        // SAFETY: `PeekMessageW` con `PM_REMOVE` procesa mensajes del hilo actual.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT || msg.message == WM_APPBAR_SHUTDOWN {
                return false;
            }
            // SAFETY: Despacho estándar de mensajes Win32.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        !self.shutdown_requested.load(Ordering::SeqCst)
    }

    /// Ejecuta el bucle de mensajes Win32 hasta recibir una solicitud de cierre o `WM_QUIT`.
    pub fn run_until_shutdown(&self) -> Result<(), Win32Error> {
        let mut msg = MSG::default();

        while !self.shutdown_requested.load(Ordering::SeqCst) {
            // SAFETY: `GetMessageW` espera mensajes del hilo actual hasta `WM_QUIT` o error.
            let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            match status.0 {
                -1 => return Err(Win32Error::MessageLoopFailed),
                0 => break,
                _ => {
                    if msg.message == WM_APPBAR_SHUTDOWN {
                        break;
                    }
                    // SAFETY: Despacho estándar de mensajes Win32.
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }

        Ok(())
    }
}

impl Drop for AppBarWindow {
    fn drop(&mut self) {
        self.hwnd_raw.store(0, Ordering::SeqCst);

        if self.appbar_registered {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                ..Default::default()
            };
            // SAFETY: Se elimina el registro AppBar antes de destruir el `HWND`.
            unsafe {
                SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            self.appbar_registered = false;
        }

        if !self.hwnd.is_invalid() {
            // SAFETY: `self.hwnd` pertenece exclusivamente a este `AppBarWindow`.
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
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

fn ensure_window_class_registered(hinstance: HINSTANCE) -> Result<(), Win32Error> {
    // SAFETY: Se registran los campos mínimos válidos de `WNDCLASSW` con un pincel sólido de fondo.
    let atom = unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let brush = CreateSolidBrush(COLORREF(BAR_BG_COLOR_BGR));
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(appbar_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            hbrBackground: brush,
            lpszClassName: w!("WlasmaAppBarWindow"),
            ..Default::default()
        };
        RegisterClassW(&wc)
    };

    if atom == 0 {
        // SAFETY: Consulta inmediata del último error Win32 del hilo actual.
        let last_error = unsafe { GetLastError() };
        if last_error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WindowClassRegistrationFailed);
        }
    }

    Ok(())
}

unsafe extern "system" fn appbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE | WM_DESTROY => {
            // No destruir aquí en WM_CLOSE para que `Drop` ejecute ABM_REMOVE antes de DestroyWindow.
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_APPBAR_CALLBACK => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Lanza una aplicación externa usando `std::process::Command` y devuelve su PID.
pub fn launch_app(target: &str) -> Result<u32, Win32Error> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(Win32Error::EmptyTarget);
    }

    let child = Command::new(trimmed)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| Win32Error::LaunchFailed {
            target: trimmed.to_string(),
            source,
        })?;

    Ok(child.id())
}

#[cfg(test)]
mod tests {
    use super::{AppBarEdge, AppBarWindow, Win32Error};

    #[test]
    fn reject_non_positive_height() {
        let result = AppBarWindow::new(AppBarEdge::Top, 0);
        assert!(matches!(result, Err(Win32Error::InvalidHeight(0))));
    }
}
