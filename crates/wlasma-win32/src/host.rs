//! Host multi-barra real en el hilo UI de Win32 (`PanelHost`) con soporte de modo Dock flotante
//! centrado, barras apiladas (`Top` / `Bottom`) y menú contextual por panel.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HWND_MESSAGE, HWND_TOPMOST, IDC_ARROW, MF_SEPARATOR, MF_STRING, MSG,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_NULL,
    WM_PAINT, WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::{
    ensure_window_class_registered, get_system_workarea, notify_workarea_change,
    query_primary_screen_size, render, scale_for_system_dpi, set_system_workarea, AppBarEdge,
    BarThemeStyle, ContextMenuAction, Win32Error, WorkAreaMode, WorkAreaRect, CLOCK_INTERVAL_MS,
    CLOCK_TIMER_ID, MENU_ID_CLOSE_PANEL, MENU_ID_CREATE_BOTTOM_BAR, MENU_ID_CREATE_TOP_BAR,
    MENU_ID_RESTORE_AND_EXIT, MENU_ID_TOGGLE_DOCK, WM_APPBAR_CALLBACK,
};

const WM_HOST_COMMAND: u32 = WM_USER + 20;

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
/// y el `workarea` libre resultante del escritorio.
pub fn compute_multi_panel_layout(
    panels: &[(AppBarEdge, bool, i32)],
    screen_w: i32,
    screen_h: i32,
    dock_margin: i32,
) -> (Vec<WorkAreaRect>, WorkAreaRect) {
    let mut top_cursor = 0i32;
    let mut bottom_cursor = screen_h;
    let mut rects = Vec::with_capacity(panels.len());

    for &(edge, is_dock, height_px) in panels {
        let h = height_px.max(1);
        match edge {
            AppBarEdge::Top => {
                if is_dock {
                    let w = dock_width_for_screen(screen_w);
                    let left = (screen_w - w) / 2;
                    let top = top_cursor + dock_margin;
                    let bottom = top + h;
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right: left + w,
                        bottom,
                    });
                    top_cursor = bottom + dock_margin;
                } else {
                    let bottom = top_cursor + h;
                    rects.push(WorkAreaRect {
                        left: 0,
                        top: top_cursor,
                        right: screen_w,
                        bottom,
                    });
                    top_cursor = bottom;
                }
            }
            AppBarEdge::Bottom => {
                if is_dock {
                    let w = dock_width_for_screen(screen_w);
                    let left = (screen_w - w) / 2;
                    let bottom = (bottom_cursor - dock_margin).max(h);
                    let top = (bottom - h).max(0);
                    rects.push(WorkAreaRect {
                        left,
                        top,
                        right: left + w,
                        bottom,
                    });
                    bottom_cursor = (top - dock_margin).max(0);
                } else {
                    let top = (bottom_cursor - h).max(0);
                    rects.push(WorkAreaRect {
                        left: 0,
                        top,
                        right: screen_w,
                        bottom: bottom_cursor,
                    });
                    bottom_cursor = top;
                }
            }
        }
    }

    let desktop_workarea = WorkAreaRect {
        left: 0,
        top: top_cursor,
        right: screen_w,
        bottom: bottom_cursor.max(top_cursor + 100).min(screen_h),
    };

    (rects, desktop_workarea)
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
    Shutdown,
}

type HostMenuHandler = Arc<dyn Fn(String, ContextMenuAction) + Send + Sync>;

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
    style: Mutex<BarThemeStyle>,
    menu_handler: Arc<Mutex<Option<HostMenuHandler>>>,
}

struct ManagedPanel {
    panel_id: String,
    edge: AppBarEdge,
    is_dock: bool,
    hwnd: HWND,
    state_ptr: *mut ManagedPanelState,
    appbar_registered: bool,
}

impl ManagedPanel {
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
    ctrl_hwnd_raw: Arc<AtomicIsize>,
    queue: Arc<Mutex<VecDeque<HostCommand>>>,
    shutdown_requested: Arc<AtomicBool>,
    mode: WorkAreaMode,
    menu_handler: Arc<Mutex<Option<HostMenuHandler>>>,
    panels: Vec<ManagedPanel>,
}

impl PanelHost {
    pub fn new(mode: WorkAreaMode) -> Result<Self, Win32Error> {
        // SAFETY: `GetModuleHandleW(None)` devuelve el módulo del ejecutable actual.
        let hmodule = unsafe { GetModuleHandleW(None) }.map_err(Win32Error::ModuleHandleFailed)?;
        let hinstance = HINSTANCE(hmodule.0);

        ensure_window_class_registered(hinstance)?;
        ensure_host_classes_registered(hinstance)?;

        // SAFETY: Ventana message-only usada exclusivamente para despertar el bucle UI.
        let ctrl_hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("WlasmaPanelHostCtrl"),
                w!("Wlasma Panel Host"),
                Default::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(Win32Error::WindowCreationFailed)?;

        Ok(Self {
            hinstance,
            ctrl_hwnd,
            ctrl_hwnd_raw: Arc::new(AtomicIsize::new(ctrl_hwnd.0 as isize)),
            queue: Arc::new(Mutex::new(VecDeque::new())),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
            mode,
            menu_handler: Arc::new(Mutex::new(None)),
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

        let state_ptr = Box::into_raw(Box::new(ManagedPanelState {
            panel_id: panel_id.clone(),
            is_dock: AtomicBool::new(is_dock),
            can_close: AtomicBool::new(false),
            menu_open: AtomicBool::new(false),
            style: Mutex::new(style),
            menu_handler: Arc::clone(&self.menu_handler),
        }));

        // SAFETY: Adjunta `state_ptr` al `HWND` antes de mostrarlo.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }

        let should_register_appbar = match self.mode {
            WorkAreaMode::AppBar => true,
            WorkAreaMode::ExclusiveEdge => {
                let screen_h = query_primary_screen_size().map(|(_, h)| h).unwrap_or(0);
                get_system_workarea()
                    .map(|wa| match edge {
                        AppBarEdge::Top => wa.top == 0,
                        AppBarEdge::Bottom => screen_h > 0 && wa.bottom == screen_h,
                    })
                    .unwrap_or(false)
            }
        };

        let appbar_registered = if should_register_appbar {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uCallbackMessage: WM_APPBAR_CALLBACK,
                ..Default::default()
            };
            // SAFETY: Registro estándar AppBar para que Windows adapte las ventanas al tamaño real.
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

    fn relayout_all(&mut self) {
        let Ok((screen_w, screen_h)) = query_primary_screen_size() else {
            return;
        };

        let can_close = self.panels.len() > 1;
        let specs: Vec<(AppBarEdge, bool, i32)> = self
            .panels
            .iter()
            .map(|p| (p.edge, p.is_dock, p.height_px()))
            .collect();
        let (rects, desktop_wa) =
            compute_multi_panel_layout(&specs, screen_w, screen_h, dock_float_margin_px());

        for (panel, rect) in self.panels.iter().zip(rects.iter()) {
            // SAFETY: Actualiza `can_close`, posiciona y repinta el panel con el tamaño exacto.
            unsafe {
                (*panel.state_ptr)
                    .can_close
                    .store(can_close, Ordering::SeqCst);

                if panel.appbar_registered {
                    let mut abd = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        hWnd: panel.hwnd,
                        uEdge: if panel.edge == AppBarEdge::Top {
                            windows::Win32::UI::Shell::ABE_TOP
                        } else {
                            windows::Win32::UI::Shell::ABE_BOTTOM
                        },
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
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let style = panel.style_snapshot();
                render::update_bar_layer(panel.hwnd, &style);
            }
        }

        if self.mode == WorkAreaMode::ExclusiveEdge {
            if get_system_workarea().ok() != Some(desktop_wa) {
                let _ = set_system_workarea(desktop_wa);
            }
            let _ = notify_workarea_change(true);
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
        for mut panel in self.panels.drain(..) {
            panel.destroy();
        }
        if !self.ctrl_hwnd.is_invalid() {
            // SAFETY: Destruye la ventana controladora message-only.
            unsafe {
                let _ = DestroyWindow(self.ctrl_hwnd);
            }
            self.ctrl_hwnd = HWND::default();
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
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_managed_context_menu(hwnd: HWND, pt: POINT) {
    let (panel_id, is_dock, can_close, handler) = {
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
        let handler = state.menu_handler.lock().ok().and_then(|s| s.clone());
        (panel_id, is_dock, can_close, handler)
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
        if can_close {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                MENU_ID_CLOSE_PANEL,
                w!("Cerrar esta barra"),
            );
        }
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
        let state = &*(raw as *const ManagedPanelState);
        state.menu_open.store(false, Ordering::SeqCst);
    }

    if let (Some(action), Some(cb)) = (crate::menu_id_to_action(selected_id), handler) {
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
                        if let Ok(style) = state.style.lock() {
                            render::update_bar_layer(hwnd, &style);
                        }
                    }
                }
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
}
