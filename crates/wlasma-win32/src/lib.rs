//! Encapsulación de llamadas Win32 y código `unsafe` para Wlasma.
//!
//! Este es el **único** crate del workspace autorizado a usar `unsafe`.
//! En el Hito 4B renderiza la AppBar con doble búfer GDI usando `BarThemeStyle`
//! (derivado de `AeroPaletteTokens`), reloj local en vivo y cambio de tema en caliente.

use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

mod host;
pub use host::{
    compute_multi_panel_layout, compute_multi_panel_layout_detailed, dock_float_margin_px,
    dock_width_for_screen, PanelHost, PanelHostHandle,
};

mod pipe;
pub use pipe::{serve_named_pipe, wake_named_pipe};

mod render;
pub use render::{
    BarColor, BarThemeStyle, PanelMenuState, RenderSlot, RenderSlotKind, BRAND_ITEM_WIDTH_PX,
    CLOCK_ITEM_WIDTH_PX,
};

mod taskbar;
pub use taskbar::{
    get_system_workarea, hide_native_taskbar, inspect_taskbar_diagnostics, notify_workarea_change,
    notify_workarea_change_for, restore_native_taskbar, restore_native_taskbar_and_workarea,
    set_system_workarea, set_system_workarea_silent, NativeTaskbarGuard, TaskbarDiagnostics,
    TaskbarSummary,
};

mod winwatch;
pub use winwatch::{
    activate_or_toggle_window, enumerate_task_windows, extract_app_icon_rgba, IconBitmapRgba,
    NativeWindowInfo,
};

use thiserror::Error;
use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
    ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, KillTimer,
    LoadCursorW, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MF_SEPARATOR, MF_STRING, MSG,
    PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
    TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_NULL, WM_PAINT, WM_QUIT, WM_RBUTTONUP,
    WM_TIMER, WM_USER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_APPBAR_CALLBACK: u32 = WM_USER + 1;
const WM_APPBAR_SHUTDOWN: u32 = WM_USER + 2;
const WM_APPBAR_THEME_UPDATED: u32 = WM_USER + 3;
const CLOCK_TIMER_ID: usize = 1;
const CLOCK_INTERVAL_MS: u32 = 1000;

const MENU_ID_TOGGLE_DOCK: usize = 1001;
const MENU_ID_CREATE_TOP_BAR: usize = 1002;
const MENU_ID_CREATE_BOTTOM_BAR: usize = 1003;
const MENU_ID_RESTORE_AND_EXIT: usize = 1004;
const MENU_ID_CLOSE_PANEL: usize = 1005;
const MENU_ID_MOVE_TOP: usize = 1010;
const MENU_ID_MOVE_BOTTOM: usize = 1011;
const MENU_ID_MOVE_LEFT: usize = 1012;
const MENU_ID_MOVE_RIGHT: usize = 1013;
const MENU_ID_TOGGLE_EDIT_MODE: usize = 1030;
const MENU_ID_TOGGLE_CLOCK_CENTER: usize = 1031;
const MENU_ID_TOGGLE_TASK_LABELS: usize = 1032;
const MENU_ID_TOGGLE_TASK_ICONS: usize = 1033;
const MENU_ID_TOGGLE_TASK_GROUP: usize = 1034;
const MENU_ID_TOGGLE_TASK_PINNED: usize = 1035;
const MENU_ID_TOGGLE_AUTO_HIDE: usize = 1036;
const MENU_ID_TOGGLE_W_LAUNCHER: usize = 1040;
const MENU_ID_TOGGLE_W_TASKS: usize = 1041;
const MENU_ID_TOGGLE_W_SEARCH: usize = 1042;
const MENU_ID_TOGGLE_W_STATUS: usize = 1043;
const MENU_ID_TOGGLE_W_CLOCK: usize = 1044;
const MENU_ID_TOGGLE_W_SYSTRAY: usize = 1045;
const MENU_ID_SLOT_MOVE_START: usize = 1050;
const MENU_ID_SLOT_MOVE_CENTER: usize = 1051;
const MENU_ID_SLOT_MOVE_END: usize = 1052;
const MENU_ID_SLOT_REMOVE: usize = 1053;
const MENU_ID_RESET_NATIVE_BAR: usize = 1060;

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

    #[error("falló al consultar o actualizar el workarea del sistema: {0}")]
    WorkAreaUpdateFailed(windows::core::Error),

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
    Left,
    Right,
}

impl AppBarEdge {
    pub(crate) fn to_u32(self) -> u32 {
        match self {
            AppBarEdge::Top => ABE_TOP,
            AppBarEdge::Bottom => ABE_BOTTOM,
            AppBarEdge::Left => ABE_LEFT,
            AppBarEdge::Right => ABE_RIGHT,
        }
    }
}

impl fmt::Display for AppBarEdge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppBarEdge::Top => write!(f, "Top"),
            AppBarEdge::Bottom => write!(f, "Bottom"),
            AppBarEdge::Left => write!(f, "Left"),
            AppBarEdge::Right => write!(f, "Right"),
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
            // SAFETY: `hwnd` es el identificador almacenado por `AppBarWindow`.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APPBAR_SHUTDOWN, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Manejador seguro entre hilos (`Send + Sync`) para actualizar el tema de `AppBarWindow` en caliente.
#[derive(Clone)]
pub struct AppBarThemeHandle {
    hwnd_raw: Arc<AtomicIsize>,
    style: Arc<Mutex<BarThemeStyle>>,
}

impl AppBarThemeHandle {
    /// Actualiza el estilo visual y solicita repintado inmediato en el hilo UI.
    pub fn update_theme(&self, new_style: BarThemeStyle) {
        if let Ok(mut guard) = self.style.lock() {
            *guard = new_style;
        }
        let raw = self.hwnd_raw.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `hwnd` es válido mientras `AppBarWindow` siga vivo; si no, `PostMessageW` falla de forma inocua.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APPBAR_THEME_UPDATED, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Calcula el borde de pantalla más cercano al cursor para drag-to-move libre.
pub fn snap_edge_from_cursor(x: i32, y: i32, screen_w: i32, screen_h: i32) -> AppBarEdge {
    let sw = screen_w.max(1) as f32;
    let sh = screen_h.max(1) as f32;
    let d_top = (y as f32 / sh).max(0.0);
    let d_bottom = ((sh - y as f32) / sh).max(0.0);
    let d_left = (x as f32 / sw).max(0.0);
    let d_right = ((sw - x as f32) / sw).max(0.0);

    let mut best = (AppBarEdge::Top, d_top);
    for cand in [
        (AppBarEdge::Bottom, d_bottom),
        (AppBarEdge::Left, d_left),
        (AppBarEdge::Right, d_right),
    ] {
        if cand.1 < best.1 {
            best = cand;
        }
    }
    best.0
}

/// Acciones disponibles en el menú contextual estilo KDE Plasma de la barra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuAction {
    ToggleEditMode,
    ToggleDockMode,
    ToggleAutoHide,
    MoveToEdge(AppBarEdge),
    ToggleWidgetKind(String),
    ToggleClockCentered,
    ToggleTaskLabels,
    ToggleTaskIcons,
    ToggleTaskGroupByApp,
    ToggleTaskShowPinned,
    MoveClickedSlot { slot_id: String, zone: String },
    RemoveClickedSlot { slot_id: String },
    CreateTopBar,
    CreateBottomBar,
    CloseThisPanel,
    ResetToNativeBar,
    RestoreTaskbarAndExit,
}

pub(crate) fn menu_id_to_action(id: usize) -> Option<ContextMenuAction> {
    menu_id_to_action_with_slot(id, None)
}

pub(crate) fn menu_id_to_action_with_slot(
    id: usize,
    clicked_slot: Option<String>,
) -> Option<ContextMenuAction> {
    match id {
        MENU_ID_TOGGLE_EDIT_MODE => Some(ContextMenuAction::ToggleEditMode),
        MENU_ID_TOGGLE_DOCK => Some(ContextMenuAction::ToggleDockMode),
        MENU_ID_TOGGLE_AUTO_HIDE => Some(ContextMenuAction::ToggleAutoHide),
        MENU_ID_MOVE_TOP => Some(ContextMenuAction::MoveToEdge(AppBarEdge::Top)),
        MENU_ID_MOVE_BOTTOM => Some(ContextMenuAction::MoveToEdge(AppBarEdge::Bottom)),
        MENU_ID_MOVE_LEFT => Some(ContextMenuAction::MoveToEdge(AppBarEdge::Left)),
        MENU_ID_MOVE_RIGHT => Some(ContextMenuAction::MoveToEdge(AppBarEdge::Right)),
        MENU_ID_TOGGLE_W_LAUNCHER => Some(ContextMenuAction::ToggleWidgetKind("launcher".into())),
        MENU_ID_TOGGLE_W_TASKS => Some(ContextMenuAction::ToggleWidgetKind("task_list".into())),
        MENU_ID_TOGGLE_W_SEARCH => Some(ContextMenuAction::ToggleWidgetKind("search".into())),
        MENU_ID_TOGGLE_W_STATUS => Some(ContextMenuAction::ToggleWidgetKind("system_status".into())),
        MENU_ID_TOGGLE_W_CLOCK => Some(ContextMenuAction::ToggleWidgetKind("clock".into())),
        MENU_ID_TOGGLE_W_SYSTRAY => Some(ContextMenuAction::ToggleWidgetKind("systray".into())),
        MENU_ID_TOGGLE_CLOCK_CENTER => Some(ContextMenuAction::ToggleClockCentered),
        MENU_ID_TOGGLE_TASK_LABELS => Some(ContextMenuAction::ToggleTaskLabels),
        MENU_ID_TOGGLE_TASK_ICONS => Some(ContextMenuAction::ToggleTaskIcons),
        MENU_ID_TOGGLE_TASK_GROUP => Some(ContextMenuAction::ToggleTaskGroupByApp),
        MENU_ID_TOGGLE_TASK_PINNED => Some(ContextMenuAction::ToggleTaskShowPinned),
        MENU_ID_SLOT_MOVE_START => clicked_slot.map(|slot_id| ContextMenuAction::MoveClickedSlot {
            slot_id,
            zone: "start".into(),
        }),
        MENU_ID_SLOT_MOVE_CENTER => clicked_slot.map(|slot_id| ContextMenuAction::MoveClickedSlot {
            slot_id,
            zone: "center".into(),
        }),
        MENU_ID_SLOT_MOVE_END => clicked_slot.map(|slot_id| ContextMenuAction::MoveClickedSlot {
            slot_id,
            zone: "end".into(),
        }),
        MENU_ID_SLOT_REMOVE => clicked_slot.map(|slot_id| ContextMenuAction::RemoveClickedSlot { slot_id }),
        MENU_ID_CREATE_TOP_BAR => Some(ContextMenuAction::CreateTopBar),
        MENU_ID_CREATE_BOTTOM_BAR => Some(ContextMenuAction::CreateBottomBar),
        MENU_ID_CLOSE_PANEL => Some(ContextMenuAction::CloseThisPanel),
        MENU_ID_RESET_NATIVE_BAR => Some(ContextMenuAction::ResetToNativeBar),
        MENU_ID_RESTORE_AND_EXIT => Some(ContextMenuAction::RestoreTaskbarAndExit),
        _ => None,
    }
}

/// Manejador seguro entre hilos (`Send + Sync`) para sincronizar el modo bar/dock del menú contextual.
#[derive(Clone)]
pub struct AppBarPanelHandle {
    is_dock_mode: Arc<AtomicBool>,
}

impl AppBarPanelHandle {
    pub fn set_dock_mode(&self, is_dock: bool) {
        self.is_dock_mode.store(is_dock, Ordering::SeqCst);
    }

    pub fn is_dock_mode(&self) -> bool {
        self.is_dock_mode.load(Ordering::SeqCst)
    }
}

type ContextMenuHandler = Arc<dyn Fn(ContextMenuAction) + Send + Sync>;

struct WindowSharedState {
    style: Arc<Mutex<BarThemeStyle>>,
    edge: AppBarEdge,
    mode: WorkAreaMode,
    is_dock_mode: Arc<AtomicBool>,
    menu_open: AtomicBool,
    context_menu_handler: Arc<Mutex<Option<ContextMenuHandler>>>,
}

/// Modo de reserva de área de trabajo de `AppBarWindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkAreaMode {
    /// Protocolo estándar `SHAppBarMessage` (convive con barras nativas visibles).
    AppBar,
    /// Ancla en el borde real (`y = 0` en `Top`) y aplica `SPI_SETWORKAREA` directamente
    /// (para cuando `--hide-taskbar` oculta `Shell_TrayWnd`).
    ExclusiveEdge,
}

fn compute_exclusive_rects(
    edge: AppBarEdge,
    screen_w: i32,
    screen_h: i32,
    height_px: i32,
) -> (WorkAreaRect, WorkAreaRect) {
    match edge {
        AppBarEdge::Top => (
            WorkAreaRect {
                left: 0,
                top: 0,
                right: screen_w,
                bottom: height_px,
            },
            WorkAreaRect {
                left: 0,
                top: height_px,
                right: screen_w,
                bottom: screen_h,
            },
        ),
        AppBarEdge::Bottom => {
            let top = (screen_h - height_px).max(0);
            (
                WorkAreaRect {
                    left: 0,
                    top,
                    right: screen_w,
                    bottom: screen_h,
                },
                WorkAreaRect {
                    left: 0,
                    top: 0,
                    right: screen_w,
                    bottom: top,
                },
            )
        }
        AppBarEdge::Left => (
            WorkAreaRect {
                left: 0,
                top: 0,
                right: height_px,
                bottom: screen_h,
            },
            WorkAreaRect {
                left: height_px,
                top: 0,
                right: screen_w,
                bottom: screen_h,
            },
        ),
        AppBarEdge::Right => {
            let left = (screen_w - height_px).max(0);
            (
                WorkAreaRect {
                    left,
                    top: 0,
                    right: screen_w,
                    bottom: screen_h,
                },
                WorkAreaRect {
                    left: 0,
                    top: 0,
                    right: left,
                    bottom: screen_h,
                },
            )
        }
    }
}

/// Ventana AppBar top-level sin bordes con renderizado GDI doble-búfer y gestión RAII.
pub struct AppBarWindow {
    hwnd: HWND,
    hwnd_raw: Arc<AtomicIsize>,
    shutdown_requested: Arc<AtomicBool>,
    style: Arc<Mutex<BarThemeStyle>>,
    is_dock_mode: Arc<AtomicBool>,
    context_menu_handler: Arc<Mutex<Option<ContextMenuHandler>>>,
    state_ptr: *mut WindowSharedState,
    edge: AppBarEdge,
    rect: WorkAreaRect,
    desktop_workarea: Option<WorkAreaRect>,
    appbar_registered: bool,
}

impl AppBarWindow {
    /// Crea la ventana sin bordes, aplica `initial_style` y reserva `height_px` según `mode`.
    pub fn new(
        edge: AppBarEdge,
        height_px: i32,
        mode: WorkAreaMode,
        initial_style: BarThemeStyle,
    ) -> Result<Self, Win32Error> {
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
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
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

        let style_snapshot = initial_style.clone();
        let style = Arc::new(Mutex::new(initial_style));
        let is_dock_mode = Arc::new(AtomicBool::new(false));
        let context_menu_handler = Arc::new(Mutex::new(None));
        let state_ptr = Box::into_raw(Box::new(WindowSharedState {
            style: Arc::clone(&style),
            edge,
            mode,
            is_dock_mode: Arc::clone(&is_dock_mode),
            menu_open: AtomicBool::new(false),
            context_menu_handler: Arc::clone(&context_menu_handler),
        }));

        // SAFETY: Se adjunta `state_ptr` al `HWND` (UpdateLayeredWindow maneja alfa por píxel).
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        let (rect, desktop_workarea, appbar_registered, prev_workarea) = match mode {
            WorkAreaMode::AppBar => {
                let mut abd = APPBARDATA {
                    cbSize: size_of::<APPBARDATA>() as u32,
                    hWnd: hwnd,
                    uCallbackMessage: WM_APPBAR_CALLBACK,
                    ..Default::default()
                };

                // SAFETY: `abd` tiene `cbSize`, `hWnd` válido y `uCallbackMessage` inicializados.
                let registered = unsafe { SHAppBarMessage(ABM_NEW, &mut abd) };
                if registered == 0 {
                    // SAFETY: Limpieza completa si falla `ABM_NEW`.
                    unsafe {
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                        let _ = DestroyWindow(hwnd);
                        drop(Box::from_raw(state_ptr));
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
                    AppBarEdge::Left => RECT {
                        left: 0,
                        top: 0,
                        right: height_px,
                        bottom: screen_h,
                    },
                    AppBarEdge::Right => RECT {
                        left: (screen_w - height_px).max(0),
                        top: 0,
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
                    AppBarEdge::Left => abd.rc.right = abd.rc.left + height_px,
                    AppBarEdge::Right => abd.rc.left = abd.rc.right - height_px,
                }
                // SAFETY: Se fija la posición final tras ajustar la altura según el protocolo de AppBar.
                unsafe {
                    SHAppBarMessage(ABM_SETPOS, &mut abd);
                }

                let bar_rect = WorkAreaRect {
                    left: abd.rc.left,
                    top: abd.rc.top,
                    right: abd.rc.right,
                    bottom: abd.rc.bottom,
                };
                (bar_rect, None, true, None)
            }
            WorkAreaMode::ExclusiveEdge => {
                let prev_wa = get_system_workarea().ok();
                let (bar_rect, desktop_wa) =
                    compute_exclusive_rects(edge, screen_w, screen_h, height_px);
                if let Err(err) = set_system_workarea(desktop_wa) {
                    // SAFETY: Limpieza completa si falla `SPI_SETWORKAREA`.
                    unsafe {
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                        let _ = DestroyWindow(hwnd);
                        drop(Box::from_raw(state_ptr));
                    }
                    return Err(err);
                }
                (bar_rect, Some(desktop_wa), false, prev_wa)
            }
        };

        // SAFETY: `hwnd` es válido y el rectángulo está listo para posicionarse en pantalla.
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
            if let Some(prev_wa) = prev_workarea {
                let _ = set_system_workarea(prev_wa);
                let _ = notify_workarea_change(true);
            }
            // SAFETY: Rollback determinista si falla el posicionamiento.
            unsafe {
                if appbar_registered {
                    let mut remove_data = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        hWnd: hwnd,
                        ..Default::default()
                    };
                    SHAppBarMessage(ABM_REMOVE, &mut remove_data);
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(state_ptr));
            }
            return Err(Win32Error::WindowPositionFailed(err));
        }

        // SAFETY: Muestra, renderiza la capa redondeada BGRA y programa el reloj cada 1 segundo.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            render::update_bar_layer(hwnd, &style_snapshot);
            let _ = SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_INTERVAL_MS, None);
        }

        if mode == WorkAreaMode::ExclusiveEdge {
            let refitted = notify_workarea_change(true);
            let _ = refitted;
        }

        Ok(Self {
            hwnd,
            hwnd_raw: Arc::new(AtomicIsize::new(hwnd.0 as isize)),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            style,
            is_dock_mode,
            context_menu_handler,
            state_ptr,
            edge,
            rect,
            desktop_workarea,
            appbar_registered,
        })
    }

    /// Rectángulo final asignado a la barra.
    pub fn rect(&self) -> WorkAreaRect {
        self.rect
    }

    /// Rectángulo de workarea aplicado al escritorio cuando se usa `WorkAreaMode::ExclusiveEdge`.
    pub fn desktop_workarea(&self) -> Option<WorkAreaRect> {
        self.desktop_workarea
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

    /// Devuelve un manejador `Send + Sync` para actualizar el tema en caliente desde IPC.
    pub fn theme_handle(&self) -> AppBarThemeHandle {
        AppBarThemeHandle {
            hwnd_raw: Arc::clone(&self.hwnd_raw),
            style: Arc::clone(&self.style),
        }
    }

    /// Devuelve un manejador `Send + Sync` para reflejar el estado bar/dock en el menú contextual.
    pub fn panel_handle(&self) -> AppBarPanelHandle {
        AppBarPanelHandle {
            is_dock_mode: Arc::clone(&self.is_dock_mode),
        }
    }

    /// Registra el callback invocado cuando el usuario elige una opción del menú contextual.
    pub fn set_context_menu_handler<F>(&self, handler: F)
    where
        F: Fn(ContextMenuAction) + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.context_menu_handler.lock() {
            *slot = Some(Arc::new(handler));
        }
    }

    /// Procesa los mensajes pendientes de forma no bloqueante.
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

        if !self.hwnd.is_invalid() {
            // SAFETY: Detener el temporizador del reloj antes de desmontar la ventana.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), CLOCK_TIMER_ID);
            }
        }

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
            // SAFETY: Se limpia `GWLP_USERDATA` antes de `DestroyWindow` para evitar punteros colgantes.
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }

        if !self.state_ptr.is_null() {
            // SAFETY: `self.state_ptr` ya no es accesible desde el `wnd_proc`.
            unsafe {
                drop(Box::from_raw(self.state_ptr));
            }
            self.state_ptr = std::ptr::null_mut();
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
    // SAFETY: Se registran los campos mínimos válidos de `WNDCLASSW` sin pincel de fondo
    // porque `WM_PAINT` dibuja con doble búfer y `WM_ERASEBKGND` evita el parpadeo.
    let atom = unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(appbar_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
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

unsafe fn current_style_for_hwnd(hwnd: HWND) -> BarThemeStyle {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if raw == 0 {
        return BarThemeStyle::default();
    }
    let state = &*(raw as *const WindowSharedState);
    state
        .style
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

unsafe fn is_menu_open_for_hwnd(hwnd: HWND) -> bool {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if raw == 0 {
        return false;
    }
    let state = &*(raw as *const WindowSharedState);
    state.menu_open.load(Ordering::SeqCst)
}

unsafe fn show_context_menu(hwnd: HWND, pt: POINT) {
    let (is_dock, handler) = {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if raw == 0 {
            return;
        }
        let state = &*(raw as *const WindowSharedState);
        if state
            .menu_open
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let is_dock = state.is_dock_mode.load(Ordering::SeqCst);
        let handler = state
            .context_menu_handler
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        (is_dock, handler)
    };

    let mut selected_id = 0usize;
    if let Ok(hmenu) = CreatePopupMenu() {
        let toggle_label = if is_dock {
            w!("Convertir en Barra")
        } else {
            w!("Convertir en Dock")
        };
        let _ = AppendMenuW(hmenu, MF_STRING, MENU_ID_TOGGLE_DOCK, toggle_label);
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_ID_CREATE_TOP_BAR,
            w!("Nueva barra (Top)"),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_ID_CREATE_BOTTOM_BAR,
            w!("Nueva barra (Bottom)"),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            MENU_ID_RESTORE_AND_EXIT,
            w!("Restaurar taskbar y salir"),
        );

        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            hmenu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_TOPALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        selected_id = selected.0 as usize;
        let _ = DestroyMenu(hmenu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }

    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if raw != 0 {
        let state = &*(raw as *const WindowSharedState);
        state.menu_open.store(false, Ordering::SeqCst);
    }

    if let (Some(action), Some(cb)) = (menu_id_to_action(selected_id), handler) {
        cb(action);
    }
}

unsafe extern "system" fn appbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            let style = current_style_for_hwnd(hwnd);
            render::update_bar_layer(hwnd, &style);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == CLOCK_TIMER_ID && !is_menu_open_for_hwnd(hwnd) {
                let style = current_style_for_hwnd(hwnd);
                render::update_bar_layer(hwnd, &style);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            show_context_menu(hwnd, pt);
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            let mut pt = POINT::default();
            if lparam.0 == -1 {
                let mut rc = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc);
                pt.x = rc.left + 24;
                pt.y = rc.bottom;
            } else {
                let _ = GetCursorPos(&mut pt);
            }
            show_context_menu(hwnd, pt);
            LRESULT(0)
        }
        WM_APPBAR_THEME_UPDATED => {
            let (style, edge, mode) = {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if raw == 0 {
                    (BarThemeStyle::default(), AppBarEdge::Top, WorkAreaMode::AppBar)
                } else {
                    let state = &*(raw as *const WindowSharedState);
                    let style = state
                        .style
                        .lock()
                        .map(|guard| guard.clone())
                        .unwrap_or_default();
                    (style, state.edge, state.mode)
                }
            };

            if style.bar_height_px > 0 {
                let mut cur_rect = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut cur_rect);
                let cur_h = cur_rect.bottom - cur_rect.top;
                if cur_h != style.bar_height_px {
                    if let Ok((screen_w, screen_h)) = query_primary_screen_size() {
                        match mode {
                            WorkAreaMode::ExclusiveEdge => {
                                let (bar_rect, desktop_wa) = compute_exclusive_rects(
                                    edge,
                                    screen_w,
                                    screen_h,
                                    style.bar_height_px,
                                );
                                let _ = set_system_workarea(desktop_wa);
                                let _ = SetWindowPos(
                                    hwnd,
                                    Some(HWND_TOPMOST),
                                    bar_rect.left,
                                    bar_rect.top,
                                    bar_rect.width().max(1),
                                    bar_rect.height().max(1),
                                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                                let _ = notify_workarea_change(true);
                            }
                            WorkAreaMode::AppBar => {
                                let mut abd = APPBARDATA {
                                    cbSize: size_of::<APPBARDATA>() as u32,
                                    hWnd: hwnd,
                                    uEdge: edge.to_u32(),
                                    rc: match edge {
                                        AppBarEdge::Top => RECT {
                                            left: 0,
                                            top: 0,
                                            right: screen_w,
                                            bottom: style.bar_height_px,
                                        },
                                        AppBarEdge::Bottom => RECT {
                                            left: 0,
                                            top: (screen_h - style.bar_height_px).max(0),
                                            right: screen_w,
                                            bottom: screen_h,
                                        },
                                        AppBarEdge::Left => RECT {
                                            left: 0,
                                            top: 0,
                                            right: style.bar_height_px,
                                            bottom: screen_h,
                                        },
                                        AppBarEdge::Right => RECT {
                                            left: (screen_w - style.bar_height_px).max(0),
                                            top: 0,
                                            right: screen_w,
                                            bottom: screen_h,
                                        },
                                    },
                                    ..Default::default()
                                };
                                SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                                match edge {
                                    AppBarEdge::Top => abd.rc.bottom = abd.rc.top + style.bar_height_px,
                                    AppBarEdge::Bottom => {
                                        abd.rc.top = abd.rc.bottom - style.bar_height_px
                                    }
                                    AppBarEdge::Left => abd.rc.right = abd.rc.left + style.bar_height_px,
                                    AppBarEdge::Right => {
                                        abd.rc.left = abd.rc.right - style.bar_height_px
                                    }
                                }
                                SHAppBarMessage(ABM_SETPOS, &mut abd);
                                let _ = SetWindowPos(
                                    hwnd,
                                    Some(HWND_TOPMOST),
                                    abd.rc.left,
                                    abd.rc.top,
                                    (abd.rc.right - abd.rc.left).max(1),
                                    (abd.rc.bottom - abd.rc.top).max(1),
                                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                            }
                        }
                    }
                }
            }

            render::update_bar_layer(hwnd, &style);
            LRESULT(0)
        }
        WM_CLOSE | WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_APPBAR_CALLBACK => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Devuelve el ancho del monitor principal en píxeles físicos.
pub fn primary_screen_width() -> Result<i32, Win32Error> {
    query_primary_screen_size().map(|(w, _)| w)
}

/// Habilita DPI Awareness Per-Monitor V2 para operar en píxeles físicos 1:1 con Windows 11.
pub fn enable_dpi_awareness() {
    // SAFETY: Configuración estándar al inicio del proceso antes de crear ventanas.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Escala una medida lógica (en DIPs a 96 DPI) al DPI actual del sistema.
pub fn scale_for_system_dpi(logical_px: i32) -> i32 {
    // SAFETY: `GetDpiForSystem` no tiene precondiciones inseguras.
    let dpi = unsafe { GetDpiForSystem() } as i32;
    if dpi <= 96 {
        logical_px
    } else {
        (logical_px * dpi + 48) / 96
    }
}

/// Altura en píxeles físicos del monitor principal.
pub fn primary_screen_height() -> i32 {
    query_primary_screen_size().map(|(_, h)| h).unwrap_or(1080)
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
    use super::{
        compute_exclusive_rects, AppBarEdge, AppBarWindow, BarThemeStyle, Win32Error, WorkAreaMode,
        WorkAreaRect,
    };

    #[test]
    fn reject_non_positive_height() {
        let result = AppBarWindow::new(
            AppBarEdge::Top,
            0,
            WorkAreaMode::ExclusiveEdge,
            BarThemeStyle::default(),
        );
        assert!(matches!(result, Err(Win32Error::InvalidHeight(0))));
    }

    #[test]
    fn computes_exclusive_top_and_bottom_rects() {
        let (bar_top, wa_top) = compute_exclusive_rects(AppBarEdge::Top, 1536, 864, 40);
        assert_eq!(
            bar_top,
            WorkAreaRect {
                left: 0,
                top: 0,
                right: 1536,
                bottom: 40
            }
        );
        assert_eq!(
            wa_top,
            WorkAreaRect {
                left: 0,
                top: 40,
                right: 1536,
                bottom: 864
            }
        );

        let (bar_bot, wa_bot) = compute_exclusive_rects(AppBarEdge::Bottom, 1536, 864, 40);
        assert_eq!(
            bar_bot,
            WorkAreaRect {
                left: 0,
                top: 824,
                right: 1536,
                bottom: 864
            }
        );
        assert_eq!(
            wa_bot,
            WorkAreaRect {
                left: 0,
                top: 0,
                right: 1536,
                bottom: 824
            }
        );
    }
}
