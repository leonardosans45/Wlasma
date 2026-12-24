//! Host multi-barra real en el hilo UI de Win32 (`PanelHost`) con soporte de modo Dock flotante
//! centrado, barras apiladas (`Top` / `Bottom`) y menú contextual por panel.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_CAPTURECHANGED, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NULL, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::{
    ensure_window_class_registered, notify_workarea_change_for, query_primary_screen_size, render,
    scale_for_system_dpi, set_system_workarea_silent, snap_edge_from_cursor, winwatch, AppBarEdge,
    BarThemeStyle, ContextMenuAction, PanelMenuState, Win32Error, WorkAreaMode, WorkAreaRect,
    CLOCK_INTERVAL_MS, CLOCK_TIMER_ID, MENU_ID_CLOSE_PANEL, MENU_ID_CREATE_BOTTOM_BAR,
    MENU_ID_CREATE_TOP_BAR, MENU_ID_MOVE_BOTTOM, MENU_ID_MOVE_LEFT, MENU_ID_MOVE_RIGHT,
    MENU_ID_MOVE_TOP, MENU_ID_RESET_NATIVE_BAR, MENU_ID_RESTORE_AND_EXIT, MENU_ID_SLOT_MOVE_CENTER,
    MENU_ID_SLOT_MOVE_END, MENU_ID_SLOT_MOVE_START, MENU_ID_SLOT_REMOVE,
    MENU_ID_TOGGLE_CLOCK_CENTER, MENU_ID_TOGGLE_DOCK, MENU_ID_TOGGLE_EDIT_MODE,
    MENU_ID_TOGGLE_AUTO_HIDE,
    MENU_ID_TOGGLE_TASK_GROUP, MENU_ID_TOGGLE_TASK_ICONS, MENU_ID_TOGGLE_TASK_LABELS,
    MENU_ID_TOGGLE_TASK_PINNED, MENU_ID_TOGGLE_W_CLOCK, MENU_ID_TOGGLE_W_LAUNCHER,
    MENU_ID_TOGGLE_W_SEARCH, MENU_ID_TOGGLE_W_STATUS, MENU_ID_TOGGLE_W_SYSTRAY,
    MENU_ID_TOGGLE_W_TASKS, WM_APPBAR_CALLBACK,
};

const WM_HOST_COMMAND: u32 = WM_USER + 20;
const AUTOHIDE_TIMER_ID: usize = 102;
const AUTOHIDE_POLL_MS: u32 = 100;

pub(crate) fn cursor_triggers_reveal(
    edge: AppBarEdge,
    rect: WorkAreaRect,
    pt_x: i32,
    pt_y: i32,
    screen_w: i32,
    screen_h: i32,
) -> bool {
    match edge {
        AppBarEdge::Top => pt_y <= 3 && pt_x >= rect.left && pt_x <= rect.right,
        AppBarEdge::Bottom => pt_y >= screen_h - 4 && pt_x >= rect.left && pt_x <= rect.right,
        AppBarEdge::Left => pt_x <= 3 && pt_y >= rect.top && pt_y <= rect.bottom,
        AppBarEdge::Right => pt_x >= screen_w - 4 && pt_y >= rect.top && pt_y <= rect.bottom,
    }
}

pub(crate) fn cursor_within_keep_open(rect: WorkAreaRect, pt_x: i32, pt_y: i32) -> bool {
    pt_x >= rect.left - 12
        && pt_x <= rect.right + 12
        && pt_y >= rect.top - 12
        && pt_y <= rect.bottom + 12
}

/// Ancho recomendado para un panel en modo Dock flotante, proporcional al monitor.
pub fn dock_width_for_screen(screen_w: i32) -> i32 {
    ((screen_w as f32 * 0.52).round() as i32)
        .clamp(480, 960)
        .min((screen_w - 32).max(200))
}

/// Margen flotante (en píxeles físicos) entre un Dock y el borde de la pantalla.
pub fn dock_float_margin_px() -> i32 {
    scale_for_system_dpi(8)
}

/// Calcula los rectángulos de todos los paneles (`Top` / `Bottom`, `Bar` / `Dock`)
/// con soporte para ancho explícito (`FitContent`, `FixedPx`, `Percent`) y margen flotante propio.
pub fn compute_multi_panel_layout_detailed(
    panels: &[(AppBarEdge, bool, Option<i32>, i32, i32)],
    screen_w: i32,
    screen_h: i32,
) -> (Vec<WorkAreaRect>, WorkAreaRect) {
    let with_vis: Vec<(AppBarEdge, bool, bool, Option<i32>, i32, i32)> = panels
        .iter()
        .map(|&(edge, is_dock, explicit_w, height_px, dock_margin)| {
            (edge, is_dock, false, explicit_w, height_px, dock_margin)
        })
        .collect();
    compute_multi_panel_layout_with_visibility(&with_vis, screen_w, screen_h)
}

/// Calcula rectángulos de todos los paneles (`Top` / `Bottom` / `Left` / `Right`, `Bar` / `Dock`),
/// excluyendo del `workarea` del escritorio los paneles con `auto_hide == true`.
pub fn compute_multi_panel_layout_with_visibility(
    panels: &[(AppBarEdge, bool, bool, Option<i32>, i32, i32)],
    screen_w: i32,
    screen_h: i32,
) -> (Vec<WorkAreaRect>, WorkAreaRect) {
    let mut top_cursor = 0i32;
    let mut bottom_cursor = screen_h;
    let mut left_cursor = 0i32;
    let mut right_cursor = screen_w;
    let mut rects = Vec::with_capacity(panels.len());

    for &(edge, is_dock, auto_hide, explicit_w, height_px, dock_margin) in panels {
        let h = height_px.max(1);
        match edge {
            AppBarEdge::Top => {
                if is_dock {
                    let w = explicit_w
                        .unwrap_or_else(|| dock_width_for_screen(screen_w))
                        .clamp(120.min(screen_w), screen_w);
                    let left = left_cursor + ((right_cursor - left_cursor - w).max(0)) / 2;
                    let top = top_cursor + dock_margin;
                    let bottom = top + h;
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right: left + w,
                        bottom,
                    });
                    if !auto_hide {
                        top_cursor = bottom + dock_margin;
                    }
                } else {
                    let bottom = top_cursor + h;
                    rects.push(WorkAreaRect {
                        left: left_cursor,
                        top: top_cursor,
                        right: right_cursor,
                        bottom,
                    });
                    if !auto_hide {
                        top_cursor = bottom;
                    }
                }
            }
            AppBarEdge::Bottom => {
                if is_dock {
                    let w = explicit_w
                        .unwrap_or_else(|| dock_width_for_screen(screen_w))
                        .clamp(120.min(screen_w), screen_w);
                    let left = left_cursor + ((right_cursor - left_cursor - w).max(0)) / 2;
                    let bottom = (bottom_cursor - dock_margin).max(h);
                    let top = (bottom - h).max(0);
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right: left + w,
                        bottom,
                    });
                    if !auto_hide {
                        bottom_cursor = (top - dock_margin).max(0);
                    }
                } else {
                    let top = (bottom_cursor - h).max(0);
                    rects.push(WorkAreaRect {
                        left: left_cursor,
                        top,
                        right: right_cursor,
                        bottom: bottom_cursor,
                    });
                    if !auto_hide {
                        bottom_cursor = top;
                    }
                }
            }
            AppBarEdge::Left => {
                let thickness = h;
                if is_dock {
                    let avail_h = (bottom_cursor - top_cursor).max(1);
                    let dock_h = explicit_w
                        .unwrap_or_else(|| ((avail_h as f32 * 0.60).round() as i32).clamp(240.min(avail_h), avail_h))
                        .clamp(120.min(avail_h), avail_h);
                    let top = top_cursor + (avail_h - dock_h) / 2;
                    let left = left_cursor + dock_margin;
                    let right = left + thickness;
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right,
                        bottom: top + dock_h,
                    });
                    if !auto_hide {
                        left_cursor = right + dock_margin;
                    }
                } else {
                    let right = left_cursor + thickness;
                    rects.push(WorkAreaRect {
                        left: left_cursor,
                        top: top_cursor,
                        right,
                        bottom: bottom_cursor,
                    });
                    if !auto_hide {
                        left_cursor = right;
                    }
                }
            }
            AppBarEdge::Right => {
                let thickness = h;
                if is_dock {
                    let avail_h = (bottom_cursor - top_cursor).max(1);
                    let dock_h = explicit_w
                        .unwrap_or_else(|| ((avail_h as f32 * 0.60).round() as i32).clamp(240.min(avail_h), avail_h))
                        .clamp(120.min(avail_h), avail_h);
                    let top = top_cursor + (avail_h - dock_h) / 2;
                    let right = (right_cursor - dock_margin).max(thickness);
                    let left = (right - thickness).max(0);
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right,
                        bottom: top + dock_h,
                    });
                    if !auto_hide {
                        right_cursor = (left - dock_margin).max(0);
                    }
                } else {
                    let left = (right_cursor - thickness).max(0);
                    rects.push(WorkAreaRect {
                        left,
                        top: top_cursor,
                        right: right_cursor,
                        bottom: bottom_cursor,
                    });
                    if !auto_hide {
                        right_cursor = left;
                    }
                }
            }
        }
    }

    let desktop_workarea = WorkAreaRect {
        left: left_cursor,
        top: top_cursor,
        right: right_cursor.max(left_cursor + 100).min(screen_w),
        bottom: bottom_cursor.max(top_cursor + 100).min(screen_h),
    };

    (rects, desktop_workarea)
}

/// Calcula los rectángulos de todos los paneles (`Top` / `Bottom`, `Bar` / `Dock`)
/// y el `workarea` libre resultante del escritorio.
pub fn compute_multi_panel_layout(
    panels: &[(AppBarEdge, bool, i32)],
    screen_w: i32,
    screen_h: i32,
    dock_margin: i32,
) -> (Vec<WorkAreaRect>, WorkAreaRect) {
    let detailed: Vec<(AppBarEdge, bool, Option<i32>, i32, i32)> = panels
        .iter()
        .map(|&(edge, is_dock, h)| (edge, is_dock, None, h, dock_margin))
        .collect();
    compute_multi_panel_layout_detailed(&detailed, screen_w, screen_h)
}

enum HostCommand {
    AddPanel {
        panel_id: String,
        edge: AppBarEdge,
        is_dock: bool,
        style: BarThemeStyle,
    },
    UpdatePanel {
        panel_id: String,
        is_dock: bool,
        style: BarThemeStyle,
    },
    RemovePanel {
        panel_id: String,
    },
    SyncPanels(Vec<(String, AppBarEdge, bool, BarThemeStyle)>),
    Shutdown,
}

type HostMenuHandler = Arc<dyn Fn(String, ContextMenuAction) + Send + Sync>;
type HostClickHandler = Arc<dyn Fn(String, String) + Send + Sync>;
type HostEdgeDragHandler = Arc<dyn Fn(String, AppBarEdge, bool) + Send + Sync>;
type WindowsChangedHandler = Arc<dyn Fn() + Send + Sync>;

fn edge_to_u8(edge: AppBarEdge) -> u8 {
    match edge {
        AppBarEdge::Top => 0,
        AppBarEdge::Bottom => 1,
        AppBarEdge::Left => 2,
        AppBarEdge::Right => 3,
    }
}

struct HostCtrlState {
    windows_changed_handler: Arc<Mutex<Option<WindowsChangedHandler>>>,
    shellhook_msg: u32,
}

/// Manejador `Clone + Send + Sync` para controlar `PanelHost` desde IPC o callbacks.
#[derive(Clone)]
pub struct PanelHostHandle {
    ctrl_hwnd_raw: Arc<AtomicIsize>,
    queue: Arc<Mutex<VecDeque<HostCommand>>>,
    shutdown_requested: Arc<AtomicBool>,
}

impl PanelHostHandle {
    fn push(&self, cmd: HostCommand) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(cmd);
        }
        let raw = self.ctrl_hwnd_raw.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            // SAFETY: `ctrl_hwnd` es la ventana controladora creada por `PanelHost`.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_HOST_COMMAND, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn add_panel(&self, panel_id: String, edge: AppBarEdge, is_dock: bool, style: BarThemeStyle) {
        self.push(HostCommand::AddPanel {
            panel_id,
            edge,
            is_dock,
            style,
        });
    }

    pub fn update_panel(&self, panel_id: String, is_dock: bool, style: BarThemeStyle) {
        self.push(HostCommand::UpdatePanel {
            panel_id,
            is_dock,
            style,
        });
    }

    pub fn remove_panel(&self, panel_id: String) {
        self.push(HostCommand::RemovePanel { panel_id });
    }

    pub fn sync_panels(&self, panels: Vec<(String, AppBarEdge, bool, BarThemeStyle)>) {
        self.push(HostCommand::SyncPanels(panels));
    }

    pub fn request_shutdown(&self) {
        self.shutdown_requested.store(true, Ordering::SeqCst);
        self.push(HostCommand::Shutdown);
    }
}

struct ManagedPanelState {
    panel_id: String,
    is_dock: AtomicBool,
    can_close: AtomicBool,
    menu_open: AtomicBool,
    edit_mode: Arc<AtomicBool>,
    dragging: AtomicBool,
    drag_started: AtomicBool,
    drag_start_x: AtomicI32,
    drag_start_y: AtomicI32,
    drag_last_edge: AtomicU8,
    last_view_sig: AtomicU64,
    menu_state: Mutex<PanelMenuState>,
    style: Mutex<BarThemeStyle>,
    menu_handler: Arc<Mutex<Option<HostMenuHandler>>>,
    click_handler: Arc<Mutex<Option<HostClickHandler>>>,
    edge_drag_handler: Arc<Mutex<Option<HostEdgeDragHandler>>>,
}

struct ManagedPanel {
    panel_id: String,
    edge: AppBarEdge,
    is_dock: bool,
    auto_hide: bool,
    revealed: bool,
    hide_ticks: u8,
    visible_rect: WorkAreaRect,
    hwnd: HWND,
    state_ptr: *mut ManagedPanelState,
    appbar_registered: bool,
}

impl ManagedPanel {
    #[allow(dead_code)]
    fn height_px(&self) -> i32 {
        // SAFETY: `state_ptr` permanece válido mientras `ManagedPanel` exista.
        unsafe {
            (*self.state_ptr)
                .style
                .lock()
                .map(|s| s.bar_height_px.max(1))
                .unwrap_or(40)
        }
    }

    fn style_snapshot(&self) -> BarThemeStyle {
        // SAFETY: `state_ptr` permanece válido mientras `ManagedPanel` exista.
        unsafe {
            (*self.state_ptr)
                .style
                .lock()
                .map(|s| s.clone())
                .unwrap_or_default()
        }
    }

    fn destroy(&mut self) {
        if !self.hwnd.is_invalid() {
            // SAFETY: Detiene el reloj antes de destruir la ventana.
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
            // SAFETY: Limpia `GWLP_USERDATA` antes de `DestroyWindow`.
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        if !self.state_ptr.is_null() {
            // SAFETY: `state_ptr` ya no es accesible desde el `wnd_proc`.
            unsafe {
                drop(Box::from_raw(self.state_ptr));
            }
            self.state_ptr = std::ptr::null_mut();
        }
    }
}

/// Host RAII que administra múltiples ventanas de barra/dock en el hilo UI principal.
pub struct PanelHost {
    hinstance: HINSTANCE,
    ctrl_hwnd: HWND,
    ctrl_state_ptr: *mut HostCtrlState,
    ctrl_hwnd_raw: Arc<AtomicIsize>,
    queue: Arc<Mutex<VecDeque<HostCommand>>>,
    shutdown_requested: Arc<AtomicBool>,
    edit_mode: Arc<AtomicBool>,
    mode: WorkAreaMode,
    menu_handler: Arc<Mutex<Option<HostMenuHandler>>>,
    click_handler: Arc<Mutex<Option<HostClickHandler>>>,
    edge_drag_handler: Arc<Mutex<Option<HostEdgeDragHandler>>>,
    windows_changed_handler: Arc<Mutex<Option<WindowsChangedHandler>>>,
    win_hooks: Option<winwatch::WindowEventHooks>,
    autohide_timer_active: bool,
    panels: Vec<ManagedPanel>,
}

impl PanelHost {
    pub fn new(mode: WorkAreaMode) -> Result<Self, Win32Error> {
        // SAFETY: `GetModuleHandleW(None)` devuelve el módulo del ejecutable actual.
        let hmodule = unsafe { GetModuleHandleW(None) }.map_err(Win32Error::ModuleHandleFailed)?;
        let hinstance = HINSTANCE(hmodule.0);

        ensure_window_class_registered(hinstance)?;
        ensure_host_classes_registered(hinstance)?;

        // SAFETY: Ventana top-level oculta (sin `HWND_MESSAGE`) para que `RegisterShellHookWindow`
        // reciba notificaciones `SHELLHOOK` de forma fiable en Windows 11.
        let ctrl_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("WlasmaPanelHostCtrl"),
                w!("Wlasma Panel Host"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(Win32Error::WindowCreationFailed)?;

        let windows_changed_handler = Arc::new(Mutex::new(None));
        let shellhook_msg = winwatch::shellhook_message_id();
        let ctrl_state_ptr = Box::into_raw(Box::new(HostCtrlState {
            windows_changed_handler: Arc::clone(&windows_changed_handler),
            shellhook_msg,
        }));

        // SAFETY: Adjunta `ctrl_state_ptr` a `ctrl_hwnd` antes de instalar hooks.
        unsafe {
            SetWindowLongPtrW(ctrl_hwnd, GWLP_USERDATA, ctrl_state_ptr as isize);
        }

        let win_hooks = Some(winwatch::WindowEventHooks::install(ctrl_hwnd));

        Ok(Self {
            hinstance,
            ctrl_hwnd,
            ctrl_state_ptr,
            ctrl_hwnd_raw: Arc::new(AtomicIsize::new(ctrl_hwnd.0 as isize)),
            queue: Arc::new(Mutex::new(VecDeque::new())),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            edit_mode: Arc::new(AtomicBool::new(false)),
            mode,
            menu_handler: Arc::new(Mutex::new(None)),
            click_handler: Arc::new(Mutex::new(None)),
            edge_drag_handler: Arc::new(Mutex::new(None)),
            windows_changed_handler,
            win_hooks,
            autohide_timer_active: false,
            panels: Vec::new(),
        })
    }

    pub fn handle(&self) -> PanelHostHandle {
        PanelHostHandle {
            ctrl_hwnd_raw: Arc::clone(&self.ctrl_hwnd_raw),
            queue: Arc::clone(&self.queue),
            shutdown_requested: Arc::clone(&self.shutdown_requested),
        }
    }

    pub fn set_context_menu_handler<F>(&self, handler: F)
    where
        F: Fn(String, ContextMenuAction) + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.menu_handler.lock() {
            *slot = Some(Arc::new(handler));
        }
    }

    pub fn set_slot_click_handler<F>(&self, handler: F)
    where
        F: Fn(String, String) + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.click_handler.lock() {
            *slot = Some(Arc::new(handler));
        }
    }

    pub fn set_edge_drag_handler<F>(&self, handler: F)
    where
        F: Fn(String, AppBarEdge, bool) + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.edge_drag_handler.lock() {
            *slot = Some(Arc::new(handler));
        }
    }

    pub fn set_windows_changed_handler<F>(&self, handler: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        if let Ok(mut slot) = self.windows_changed_handler.lock() {
            *slot = Some(Arc::new(handler));
        }
    }

    pub fn add_panel_sync(
        &mut self,
        panel_id: String,
        edge: AppBarEdge,
        is_dock: bool,
        style: BarThemeStyle,
    ) -> Result<(), Win32Error> {
        if self.panels.iter().any(|p| p.panel_id == panel_id) {
            return Ok(());
        }

        let (screen_w, _) = query_primary_screen_size()?;
        let init_w = if is_dock {
            dock_width_for_screen(screen_w)
        } else {
            screen_w
        };
        let init_h = style.bar_height_px.max(1);

        // SAFETY: La clase `WlasmaManagedPanelWindow` ya fue registrada.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
                w!("WlasmaManagedPanelWindow"),
                w!("Wlasma Panel"),
                WS_POPUP,
                0,
                0,
                init_w,
                init_h,
                None,
                None,
                Some(self.hinstance),
                None,
            )
        }
        .map_err(Win32Error::WindowCreationFailed)?;

        self.edit_mode.store(style.edit_mode, Ordering::SeqCst);
        let menu_state = style.menu_state;
        let state_ptr = Box::into_raw(Box::new(ManagedPanelState {
            panel_id: panel_id.clone(),
            is_dock: AtomicBool::new(is_dock),
            can_close: AtomicBool::new(false),
            menu_open: AtomicBool::new(false),
            edit_mode: Arc::clone(&self.edit_mode),
            dragging: AtomicBool::new(false),
            drag_started: AtomicBool::new(false),
            drag_start_x: AtomicI32::new(0),
            drag_start_y: AtomicI32::new(0),
            drag_last_edge: AtomicU8::new(edge_to_u8(edge)),
            last_view_sig: AtomicU64::new(0),
            menu_state: Mutex::new(menu_state),
            style: Mutex::new(style),
            menu_handler: Arc::clone(&self.menu_handler),
            click_handler: Arc::clone(&self.click_handler),
            edge_drag_handler: Arc::clone(&self.edge_drag_handler),
        }));

        // SAFETY: Adjunta `state_ptr` al `HWND` antes de mostrarlo.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        let appbar_registered = if self.mode == WorkAreaMode::AppBar {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uCallbackMessage: WM_APPBAR_CALLBACK,
                ..Default::default()
            };
            // SAFETY: Registro estándar AppBar cuando no se oculta la taskbar nativa.
            unsafe { SHAppBarMessage(ABM_NEW, &mut abd) != 0 }
        } else {
            false
        };

        // SAFETY: Muestra la ventana y programa el reloj de 1 segundo.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetTimer(Some(hwnd), CLOCK_TIMER_ID, CLOCK_INTERVAL_MS, None);
        }

        self.panels.push(ManagedPanel {
            panel_id,
            edge,
            is_dock,
            auto_hide: false,
            revealed: true,
            hide_ticks: 0,
            visible_rect: WorkAreaRect {
                left: 0,
                top: 0,
                right: init_w,
                bottom: init_h,
            },
            hwnd,
            state_ptr,
            appbar_registered,
        });

        self.relayout_all();
        Ok(())
    }

    pub fn update_panel_sync(&mut self, panel_id: &str, is_dock: bool, style: BarThemeStyle) {
        let Some(panel) = self.panels.iter_mut().find(|p| p.panel_id == panel_id) else {
            return;
        };
        panel.is_dock = is_dock;
        // SAFETY: `state_ptr` es válido mientras el panel siga en `self.panels`.
        unsafe {
            (*panel.state_ptr).is_dock.store(is_dock, Ordering::SeqCst);
            (*panel.state_ptr).last_view_sig.store(0, Ordering::SeqCst);
            if let Ok(mut guard) = (*panel.state_ptr).style.lock() {
                *guard = style;
            }
        }
        self.relayout_all();
    }

    pub fn remove_panel_sync(&mut self, panel_id: &str) {
        if self.panels.len() <= 1 {
            return;
        }
        if let Some(idx) = self.panels.iter().position(|p| p.panel_id == panel_id) {
            let mut removed = self.panels.remove(idx);
            removed.destroy();
            self.relayout_all();
        }
    }

    pub fn sync_panels_sync(&mut self, desired: Vec<(String, AppBarEdge, bool, BarThemeStyle)>) {
        // Destruye paneles que ya no están en `desired`.
        let mut keep = Vec::with_capacity(self.panels.len());
        for mut panel in self.panels.drain(..) {
            if desired.iter().any(|(id, _, _, _)| id == &panel.panel_id) {
                keep.push(panel);
            } else {
                panel.destroy();
            }
        }
        self.panels = keep;

        // Actualiza existentes o crea nuevos en el orden declarado.
        for (id, edge, is_dock, style) in desired {
            self.edit_mode.store(style.edit_mode, Ordering::SeqCst);
            if let Some(panel) = self.panels.iter_mut().find(|p| p.panel_id == id) {
                panel.edge = edge;
                panel.is_dock = is_dock;
                // SAFETY: `state_ptr` permanece válido mientras el panel esté en `self.panels`.
                unsafe {
                    (*panel.state_ptr).is_dock.store(is_dock, Ordering::SeqCst);
                    (*panel.state_ptr).drag_last_edge.store(edge_to_u8(edge), Ordering::SeqCst);
                    (*panel.state_ptr).last_view_sig.store(0, Ordering::SeqCst);
                    if let Ok(mut ms) = (*panel.state_ptr).menu_state.lock() {
                        *ms = style.menu_state;
                    }
                    if let Ok(mut guard) = (*panel.state_ptr).style.lock() {
                        *guard = style;
                    }
                }
            } else {
                let _ = self.add_panel_sync(id, edge, is_dock, style);
            }
        }

        self.relayout_all();
    }

    fn relayout_all(&mut self) {
        let Ok((screen_w, screen_h)) = query_primary_screen_size() else {
            return;
        };

        let can_close = self.panels.len() > 1;
        let default_margin = dock_float_margin_px();
        let in_edit = self.edit_mode.load(Ordering::SeqCst);
        let mut any_autohide = false;
        let specs: Vec<(AppBarEdge, bool, bool, Option<i32>, i32, i32)> = self
            .panels
            .iter()
            .map(|p| {
                let snap = p.style_snapshot();
                if snap.auto_hide {
                    any_autohide = true;
                }
                (
                    p.edge,
                    p.is_dock,
                    snap.auto_hide,
                    snap.panel_width_px,
                    snap.bar_height_px.max(1),
                    snap.float_margin_px.unwrap_or(default_margin),
                )
            })
            .collect();
        let (rects, desktop_wa) = compute_multi_panel_layout_with_visibility(&specs, screen_w, screen_h);

        for (panel, rect) in self.panels.iter_mut().zip(rects.iter()) {
            let snap = panel.style_snapshot();
            panel.auto_hide = snap.auto_hide;
            panel.visible_rect = *rect;
            if !panel.auto_hide {
                panel.revealed = true;
                panel.hide_ticks = 0;
            }
            let show_now = !panel.auto_hide || in_edit || panel.revealed;
            let swp_flags = if show_now {
                SWP_NOACTIVATE | SWP_SHOWWINDOW
            } else {
                SWP_NOACTIVATE
            };
            // SAFETY: Actualiza `can_close`, posiciona y repinta el panel con el tamaño exacto.
            unsafe {
                (*panel.state_ptr)
                    .can_close
                    .store(can_close, Ordering::SeqCst);

                if panel.appbar_registered {
                    let mut abd = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        hWnd: panel.hwnd,
                        uEdge: panel.edge.to_u32(),
                        rc: RECT {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        },
                        ..Default::default()
                    };
                    SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                    if self.mode == WorkAreaMode::ExclusiveEdge {
                        abd.rc = RECT {
                            left: rect.left,
                            top: rect.top,
                            right: rect.right,
                            bottom: rect.bottom,
                        };
                    } else {
                        match panel.edge {
                            AppBarEdge::Top => abd.rc.bottom = abd.rc.top + rect.height(),
                            AppBarEdge::Bottom => abd.rc.top = abd.rc.bottom - rect.height(),
                            AppBarEdge::Left => abd.rc.right = abd.rc.left + rect.width(),
                            AppBarEdge::Right => abd.rc.left = abd.rc.right - rect.width(),
                        }
                    }
                    SHAppBarMessage(ABM_SETPOS, &mut abd);
                }

                let _ = SetWindowPos(
                    panel.hwnd,
                    Some(HWND_TOPMOST),
                    rect.left,
                    rect.top,
                    rect.width().max(1),
                    rect.height().max(1),
                    swp_flags,
                );
                let sig = render::compute_view_sig(rect.width().max(1), rect.height().max(1), &snap);
                (*panel.state_ptr).last_view_sig.store(sig, Ordering::SeqCst);
                render::update_bar_layer(panel.hwnd, &snap);
            }
        }

        // SAFETY: Arranca o detiene el timer de hover solo si algún panel tiene `auto_hide`.
        unsafe {
            if any_autohide && !self.autohide_timer_active {
                let _ = SetTimer(Some(self.ctrl_hwnd), AUTOHIDE_TIMER_ID, AUTOHIDE_POLL_MS, None);
                self.autohide_timer_active = true;
            } else if !any_autohide && self.autohide_timer_active {
                let _ = KillTimer(Some(self.ctrl_hwnd), AUTOHIDE_TIMER_ID);
                self.autohide_timer_active = false;
            }
        }

        if self.mode == WorkAreaMode::ExclusiveEdge {
            let _ = set_system_workarea_silent(desktop_wa);
            let _ = notify_workarea_change_for(desktop_wa, true);
        }
    }

    fn tick_autohide(&mut self) {
        let Ok((screen_w, screen_h)) = query_primary_screen_size() else {
            return;
        };
        let mut pt = POINT::default();
        // SAFETY: `GetCursorPos` es segura con un `POINT` válido.
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let in_edit = self.edit_mode.load(Ordering::SeqCst);
        for panel in &mut self.panels {
            if !panel.auto_hide {
                continue;
            }
            // SAFETY: `state_ptr` permanece válido mientras `panel` esté en `self.panels`.
            let (menu_open, dragging) = unsafe {
                let st = &*panel.state_ptr;
                (
                    st.menu_open.load(Ordering::SeqCst),
                    st.dragging.load(Ordering::SeqCst),
                )
            };
            if in_edit || menu_open || dragging {
                if !panel.revealed {
                    panel.revealed = true;
                    panel.hide_ticks = 0;
                    // SAFETY: Muestra el panel sin robar foco.
                    unsafe {
                        let _ = ShowWindow(panel.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            } else if !panel.revealed {
                if cursor_triggers_reveal(
                    panel.edge,
                    panel.visible_rect,
                    pt.x,
                    pt.y,
                    screen_w,
                    screen_h,
                ) {
                    panel.revealed = true;
                    panel.hide_ticks = 0;
                    // SAFETY: Revela el panel encima de ventanas sin robar foco.
                    unsafe {
                        let r = panel.visible_rect;
                        let _ = SetWindowPos(
                            panel.hwnd,
                            Some(HWND_TOPMOST),
                            r.left,
                            r.top,
                            r.width().max(1),
                            r.height().max(1),
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        let _ = ShowWindow(panel.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            } else if cursor_within_keep_open(panel.visible_rect, pt.x, pt.y) {
                panel.hide_ticks = 0;
            } else {
                panel.hide_ticks = panel.hide_ticks.saturating_add(1);
                if panel.hide_ticks >= 4 {
                    panel.revealed = false;
                    panel.hide_ticks = 0;
                    // SAFETY: Oculta únicamente este panel auto-hide.
                    unsafe {
                        let _ = ShowWindow(panel.hwnd, SW_HIDE);
                    }
                }
            }
        }
    }

    fn drain_commands(&mut self) {
        loop {
            let next = self.queue.lock().ok().and_then(|mut q| q.pop_front());
            let Some(cmd) = next else {
                break;
            };
            match cmd {
                HostCommand::AddPanel {
                    panel_id,
                    edge,
                    is_dock,
                    style,
                } => {
                    let _ = self.add_panel_sync(panel_id, edge, is_dock, style);
                }
                HostCommand::UpdatePanel {
                    panel_id,
                    is_dock,
                    style,
                } => {
                    self.update_panel_sync(&panel_id, is_dock, style);
                }
                HostCommand::RemovePanel { panel_id } => {
                    self.remove_panel_sync(&panel_id);
                }
                HostCommand::SyncPanels(panels) => {
                    self.sync_panels_sync(panels);
                }
                HostCommand::Shutdown => {
                    self.shutdown_requested.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    pub fn run_until_shutdown(&mut self) -> Result<(), Win32Error> {
        let mut msg = MSG::default();

        while !self.shutdown_requested.load(Ordering::SeqCst) {
            self.drain_commands();
            if self.shutdown_requested.load(Ordering::SeqCst) {
                break;
            }
            // SAFETY: Bucle estándar de mensajes Win32 en el hilo UI principal.
            let status = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            match status.0 {
                -1 => return Err(Win32Error::MessageLoopFailed),
                0 => break,
                _ => {
                    if msg.message == WM_HOST_COMMAND {
                        self.drain_commands();
                        continue;
                    }
                    if msg.message == WM_TIMER
                        && msg.hwnd == self.ctrl_hwnd
                        && msg.wParam.0 == AUTOHIDE_TIMER_ID
                    {
                        self.tick_autohide();
                        continue;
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

impl Drop for PanelHost {
    fn drop(&mut self) {
        self.ctrl_hwnd_raw.store(0, Ordering::SeqCst);
        self.win_hooks.take();
        for mut panel in self.panels.drain(..) {
            panel.destroy();
        }
        if self.autohide_timer_active && !self.ctrl_hwnd.is_invalid() {
            // SAFETY: Detiene el timer de hover antes de destruir `ctrl_hwnd`.
            unsafe {
                let _ = KillTimer(Some(self.ctrl_hwnd), AUTOHIDE_TIMER_ID);
            }
            self.autohide_timer_active = false;
        }
        if !self.ctrl_hwnd.is_invalid() {
            // SAFETY: Limpia `GWLP_USERDATA` antes de destruir la ventana controladora.
            unsafe {
                SetWindowLongPtrW(self.ctrl_hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.ctrl_hwnd);
            }
            self.ctrl_hwnd = HWND::default();
        }
        if !self.ctrl_state_ptr.is_null() {
            // SAFETY: `ctrl_state_ptr` ya no es accesible desde `host_ctrl_wnd_proc`.
            unsafe {
                drop(Box::from_raw(self.ctrl_state_ptr));
            }
            self.ctrl_state_ptr = std::ptr::null_mut();
        }
    }
}

fn ensure_host_classes_registered(hinstance: HINSTANCE) -> Result<(), Win32Error> {
    // SAFETY: Registra las clases de la ventana controladora y de los paneles gestionados.
    unsafe {
        let ctrl_wc = WNDCLASSW {
            lpfnWndProc: Some(host_ctrl_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("WlasmaPanelHostCtrl"),
            ..Default::default()
        };
        if RegisterClassW(&ctrl_wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WindowClassRegistrationFailed);
        }

        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let panel_wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(managed_panel_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: w!("WlasmaManagedPanelWindow"),
            ..Default::default()
        };
        if RegisterClassW(&panel_wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WindowClassRegistrationFailed);
        }
    }
    Ok(())
}

unsafe extern "system" fn host_ctrl_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if raw != 0 {
        let state = &*(raw as *const HostCtrlState);
        if state.shellhook_msg != 0 && msg == state.shellhook_msg {
            winwatch::schedule_debounce();
            return LRESULT(0);
        }
        if msg == WM_TIMER && wparam.0 == winwatch::WATCH_DEBOUNCE_TIMER_ID {
            let _ = KillTimer(Some(hwnd), winwatch::WATCH_DEBOUNCE_TIMER_ID);
            if winwatch::take_dirty() {
                let handler = state
                    .windows_changed_handler
                    .lock()
                    .ok()
                    .and_then(|s| s.clone());
                if let Some(cb) = handler {
                    cb();
                }
            }
            return LRESULT(0);
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_managed_context_menu(hwnd: HWND, pt: POINT) {
    let (panel_id, is_dock, can_close, edit_mode, menu_state, clicked_slot, handler) = {
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
        if raw == 0 {
            return;
        }
        let state = &*(raw as *const ManagedPanelState);
        if state
            .menu_open
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let panel_id = state.panel_id.clone();
        let is_dock = state.is_dock.load(Ordering::SeqCst);
        let can_close = state.can_close.load(Ordering::SeqCst);
        let edit_mode = state.edit_mode.load(Ordering::SeqCst);
        let menu_state = state.menu_state.lock().map(|m| *m).unwrap_or_default();
        let mut win_rc = RECT::default();
        let clicked_slot = if GetWindowRect(hwnd, &mut win_rc).is_ok() {
            let cx = pt.x - win_rc.left;
            let cy = pt.y - win_rc.top;
            state.style.lock().ok().and_then(|style| {
                style
                    .slots
                    .iter()
                    .find(|s| cx >= s.left && cx < s.right && cy >= s.top && cy < s.bottom)
                    .map(|s| s.widget_id.clone())
            })
        } else {
            None
        };
        let handler = state.menu_handler.lock().ok().and_then(|s| s.clone());
        (panel_id, is_dock, can_close, edit_mode, menu_state, clicked_slot, handler)
    };

    let chk = |on: bool| {
        if on {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        }
    };

    let mut selected_id = 0usize;
    if let Ok(hmenu) = CreatePopupMenu() {
        if !edit_mode {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_TOGGLE_EDIT_MODE,
                w!("Entrar en Modo Edición"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_RESTORE_AND_EXIT,
                w!("Restaurar taskbar y salir"),
            );
        } else {
            let _ = AppendMenuW(
                hmenu,
                chk(true),
                MENU_ID_TOGGLE_EDIT_MODE,
                w!("Salir de Modo Edición"),
            );

            let toggle_label = if is_dock {
                w!("Convertir en Barra")
            } else {
                w!("Convertir en Dock")
            };
            let _ = AppendMenuW(hmenu, MF_STRING, MENU_ID_TOGGLE_DOCK, toggle_label);
            let _ = AppendMenuW(
                hmenu,
                chk(menu_state.auto_hide),
                MENU_ID_TOGGLE_AUTO_HIDE,
                w!("Ocultar automáticamente (Auto-hide)"),
            );

            if let Ok(move_menu) = CreatePopupMenu() {
                let _ = AppendMenuW(move_menu, MF_STRING, MENU_ID_MOVE_TOP, w!("Arriba"));
                let _ = AppendMenuW(move_menu, MF_STRING, MENU_ID_MOVE_BOTTOM, w!("Abajo"));
                let _ = AppendMenuW(move_menu, MF_STRING, MENU_ID_MOVE_LEFT, w!("Izquierda"));
                let _ = AppendMenuW(move_menu, MF_STRING, MENU_ID_MOVE_RIGHT, w!("Derecha"));
                let _ = AppendMenuW(hmenu, MF_POPUP, move_menu.0 as usize, w!("Mover barra a"));
            }

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);

            if clicked_slot.is_some() {
                if let Ok(slot_menu) = CreatePopupMenu() {
                    let _ = AppendMenuW(
                        slot_menu,
                        MF_STRING,
                        MENU_ID_SLOT_MOVE_START,
                        w!("Mover a Izquierda (Start)"),
                    );
                    let _ = AppendMenuW(
                        slot_menu,
                        MF_STRING,
                        MENU_ID_SLOT_MOVE_CENTER,
                        w!("Mover al Centro (Center)"),
                    );
                    let _ = AppendMenuW(
                        slot_menu,
                        MF_STRING,
                        MENU_ID_SLOT_MOVE_END,
                        w!("Mover a Derecha (End)"),
                    );
                    let _ = AppendMenuW(slot_menu, MF_SEPARATOR, 0, None);
                    let _ = AppendMenuW(
                        slot_menu,
                        MF_STRING,
                        MENU_ID_SLOT_REMOVE,
                        w!("Quitar este elemento"),
                    );
                    let _ = AppendMenuW(
                        hmenu,
                        MF_POPUP,
                        slot_menu.0 as usize,
                        w!("Este elemento"),
                    );
                }
            }

            if let Ok(widgets_menu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_launcher),
                    MENU_ID_TOGGLE_W_LAUNCHER,
                    w!("Icono de menú (Wlasma)"),
                );
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_task_list),
                    MENU_ID_TOGGLE_W_TASKS,
                    w!("Lista de apps (Tasks)"),
                );
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_search),
                    MENU_ID_TOGGLE_W_SEARCH,
                    w!("Buscador"),
                );
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_system_status),
                    MENU_ID_TOGGLE_W_STATUS,
                    w!("Estado (Vol / Red / Bat)"),
                );
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_clock),
                    MENU_ID_TOGGLE_W_CLOCK,
                    w!("Reloj"),
                );
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.has_systray),
                    MENU_ID_TOGGLE_W_SYSTRAY,
                    w!("Bandeja (Tray)"),
                );
                let _ = AppendMenuW(widgets_menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(
                    widgets_menu,
                    chk(menu_state.clock_centered),
                    MENU_ID_TOGGLE_CLOCK_CENTER,
                    w!("Reloj al centro"),
                );
                let _ = AppendMenuW(
                    hmenu,
                    MF_POPUP,
                    widgets_menu.0 as usize,
                    w!("Elementos de esta barra"),
                );
            }

            if let Ok(tasks_menu) = CreatePopupMenu() {
                let _ = AppendMenuW(
                    tasks_menu,
                    chk(menu_state.task_show_labels),
                    MENU_ID_TOGGLE_TASK_LABELS,
                    w!("Mostrar etiquetas (títulos)"),
                );
                let _ = AppendMenuW(
                    tasks_menu,
                    chk(menu_state.task_show_icons),
                    MENU_ID_TOGGLE_TASK_ICONS,
                    w!("Mostrar iconos"),
                );
                let _ = AppendMenuW(
                    tasks_menu,
                    chk(menu_state.task_show_pinned),
                    MENU_ID_TOGGLE_TASK_PINNED,
                    w!("Mostrar apps ancladas"),
                );
                let _ = AppendMenuW(
                    tasks_menu,
                    chk(menu_state.task_group_by_app),
                    MENU_ID_TOGGLE_TASK_GROUP,
                    w!("Agrupar ventanas por app"),
                );
                let _ = AppendMenuW(
                    hmenu,
                    MF_POPUP,
                    tasks_menu.0 as usize,
                    w!("Opciones de apps (Tasks)"),
                );
            }

            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_CREATE_TOP_BAR,
                w!("Agregar nueva barra (Arriba)"),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_CREATE_BOTTOM_BAR,
                w!("Agregar nueva barra (Abajo)"),
            );
            if can_close {
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    MENU_ID_CLOSE_PANEL,
                    w!("Eliminar esta barra"),
                );
            }
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_RESET_NATIVE_BAR,
                w!("Restablecer a Barra nativa (abajo)"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_RESTORE_AND_EXIT,
                w!("Restaurar taskbar y salir"),
            );
        }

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
        let state = &*(raw as *const ManagedPanelState);
        state.menu_open.store(false, Ordering::SeqCst);
    }

    if let (Some(action), Some(cb)) = (
        crate::menu_id_to_action_with_slot(selected_id, clicked_slot),
        handler,
    ) {
        cb(panel_id, action);
    }
}

unsafe extern "system" fn managed_panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if raw != 0 {
                let state = &*(raw as *const ManagedPanelState);
                if let Ok(style) = state.style.lock() {
                    render::update_bar_layer(hwnd, &style);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == CLOCK_TIMER_ID {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if raw != 0 {
                    let state = &*(raw as *const ManagedPanelState);
                    if !state.menu_open.load(Ordering::SeqCst) {
                        let mut rc = RECT::default();
                        let (w, h) = if GetWindowRect(hwnd, &mut rc).is_ok() {
                            ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
                        } else {
                            (1, 1)
                        };
                        if let Ok(style) = state.style.lock() {
                            let sig = render::compute_view_sig(w, h, &style);
                            if state.last_view_sig.swap(sig, Ordering::SeqCst) != sig {
                                render::update_bar_layer(hwnd, &style);
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if raw != 0 {
                let state = &*(raw as *const ManagedPanelState);
                if state.edit_mode.load(Ordering::SeqCst) {
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    state.dragging.store(true, Ordering::SeqCst);
                    state.drag_started.store(false, Ordering::SeqCst);
                    state.drag_start_x.store(pt.x, Ordering::SeqCst);
                    state.drag_start_y.store(pt.y, Ordering::SeqCst);
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let drag_preview = {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if raw == 0 {
                    None
                } else {
                    let state = &*(raw as *const ManagedPanelState);
                    if !state.dragging.load(Ordering::SeqCst) {
                        None
                    } else {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let dx = (pt.x - state.drag_start_x.load(Ordering::SeqCst)).abs();
                        let dy = (pt.y - state.drag_start_y.load(Ordering::SeqCst)).abs();
                        if !state.drag_started.load(Ordering::SeqCst) && (dx > 14 || dy > 14) {
                            state.drag_started.store(true, Ordering::SeqCst);
                        }
                        if state.drag_started.load(Ordering::SeqCst) {
                            if let Ok((sw, sh)) = query_primary_screen_size() {
                                let edge = snap_edge_from_cursor(pt.x, pt.y, sw, sh);
                                let edge_u8 = edge_to_u8(edge);
                                if state.drag_last_edge.swap(edge_u8, Ordering::SeqCst) != edge_u8 {
                                    let handler = state
                                        .edge_drag_handler
                                        .lock()
                                        .ok()
                                        .and_then(|h| h.clone());
                                    handler.map(|cb| (state.panel_id.clone(), edge, cb))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }
                }
            };
            if let Some((panel_id, edge, cb)) = drag_preview {
                cb(panel_id, edge, false);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if raw != 0 {
                let state = &*(raw as *const ManagedPanelState);
                state.dragging.store(false, Ordering::SeqCst);
                state.drag_started.store(false, Ordering::SeqCst);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let drag_commit = {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if raw == 0 {
                    None
                } else {
                    let state = &*(raw as *const ManagedPanelState);
                    if state.dragging.swap(false, Ordering::SeqCst) {
                        let _ = ReleaseCapture();
                        if state.drag_started.swap(false, Ordering::SeqCst) {
                            let mut pt = POINT::default();
                            let _ = GetCursorPos(&mut pt);
                            if let Ok((sw, sh)) = query_primary_screen_size() {
                                let edge = snap_edge_from_cursor(pt.x, pt.y, sw, sh);
                                let handler = state
                                    .edge_drag_handler
                                    .lock()
                                    .ok()
                                    .and_then(|h| h.clone());
                                Some((state.panel_id.clone(), edge, handler))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                }
            };
            if let Some((panel_id, edge, handler)) = drag_commit {
                if let Some(cb) = handler {
                    cb(panel_id, edge, true);
                }
                return LRESULT(0);
            }

            let hit = {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
                if raw == 0 {
                    None
                } else {
                    let state = &*(raw as *const ManagedPanelState);
                    let slot_id = state.style.lock().ok().and_then(|style| {
                        style
                            .slots
                            .iter()
                            .find(|s| x >= s.left && x < s.right && y >= s.top && y < s.bottom)
                            .map(|s| s.widget_id.clone())
                    });
                    let handler = state.click_handler.lock().ok().and_then(|h| h.clone());
                    slot_id.zip(handler).map(|(wid, h)| (state.panel_id.clone(), wid, h))
                }
            };
            if let Some((panel_id, widget_id, cb)) = hit {
                cb(panel_id, widget_id);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            show_managed_context_menu(hwnd, pt);
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            let mut pt = POINT::default();
            if lparam.0 == -1 {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                pt.x = rc.left + 24;
                pt.y = rc.bottom;
            } else {
                let _ = GetCursorPos(&mut pt);
            }
            show_managed_context_menu(hwnd, pt);
            LRESULT(0)
        }
        WM_CLOSE | WM_DESTROY => LRESULT(0),
        WM_APPBAR_CALLBACK => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_multi_panel_layout, dock_width_for_screen};
    use crate::{AppBarEdge, WorkAreaRect};

    #[test]
    fn layout_top_and_bottom_bars_reserve_combined_workarea() {
        let (rects, wa) = compute_multi_panel_layout(
            &[(AppBarEdge::Top, false, 44), (AppBarEdge::Bottom, false, 40)],
            1920,
            1080,
            8,
        );
        assert_eq!(
            rects[0],
            WorkAreaRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 44
            }
        );
        assert_eq!(
            rects[1],
            WorkAreaRect {
                left: 0,
                top: 1040,
                right: 1920,
                bottom: 1080
            }
        );
        assert_eq!(
            wa,
            WorkAreaRect {
                left: 0,
                top: 44,
                right: 1920,
                bottom: 1040
            }
        );
    }

    #[test]
    fn layout_dock_is_centered_narrower_and_floating() {
        let (rects, wa) =
            compute_multi_panel_layout(&[(AppBarEdge::Top, true, 42)], 1920, 1080, 10);
        let expected_w = dock_width_for_screen(1920);
        assert!(expected_w < 1920);
        assert_eq!(rects[0].width(), expected_w);
        assert_eq!(rects[0].left, (1920 - expected_w) / 2);
        assert_eq!(rects[0].top, 10);
        assert_eq!(rects[0].bottom, 52);
        assert_eq!(wa.top, 62);
    }

    #[test]
    fn layout_two_stacked_top_bars_do_not_overlap() {
        let (rects, wa) = compute_multi_panel_layout(
            &[(AppBarEdge::Top, false, 40), (AppBarEdge::Top, false, 36)],
            1920,
            1080,
            8,
        );
        assert_eq!(rects[0].top, 0);
        assert_eq!(rects[0].bottom, 40);
        assert_eq!(rects[1].top, 40);
        assert_eq!(rects[1].bottom, 76);
        assert_eq!(wa.top, 76);
    }

    #[test]
    fn layout_left_and_right_bars_reserve_horizontal_workarea() {
        let (rects, wa) = compute_multi_panel_layout(
            &[(AppBarEdge::Left, false, 48), (AppBarEdge::Right, false, 48)],
            1920,
            1080,
            8,
        );
        assert_eq!(
            rects[0],
            WorkAreaRect {
                left: 0,
                top: 0,
                right: 48,
                bottom: 1080
            }
        );
        assert_eq!(
            rects[1],
            WorkAreaRect {
                left: 1872,
                top: 0,
                right: 1920,
                bottom: 1080
            }
        );
        assert_eq!(
            wa,
            WorkAreaRect {
                left: 48,
                top: 0,
                right: 1872,
                bottom: 1080
            }
        );
    }
}
