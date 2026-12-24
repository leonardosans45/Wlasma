//! Seguimiento de ventanas Win32 guiado por eventos (cero polling),
//! activación/minimización de ventanas y extracción de iconos `HICON -> RGBA` premultiplicado.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{w, BOOL, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows::Win32::Storage::FileSystem::{SearchPathW, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON,
    SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DeregisterShellHookWindow, DestroyIcon, DrawIconEx, EnumWindows, FindWindowExW,
    GetClassLongPtrW, GetClassNameW, GetForegroundWindow, GetPropW, GetWindow,
    GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, RegisterShellHookWindow, RegisterWindowMessageW,
    SendMessageTimeoutW, SetForegroundWindow, SetTimer, ShowWindow, SwitchToThisWindow, DI_NORMAL,
    GCLP_HICON, GCLP_HICONSM, GWL_EXSTYLE, GW_OWNER, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2,
    SMTO_ABORTIFHUNG, SW_RESTORE, SW_SHOWMINNOACTIVE, WM_GETICON, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;
const OBJID_WINDOW: i32 = 0;

/// ID del timer de debounce (30 ms) para agrupar ráfagas de eventos Win32.
pub const WATCH_DEBOUNCE_TIMER_ID: usize = 99;
const WATCH_DEBOUNCE_MS: u32 = 30;
const ICON_CACHE_MAX_ENTRIES: usize = 256;

/// Snapshot seguro de una ventana abierta de usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeWindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub aumid: Option<String>,
    pub exe: String,
    pub minimized: bool,
    pub active: bool,
}

/// Icono rasterizado en RGBA premultiplicado listo para dibujar en el búfer del panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconBitmapRgba {
    pub width: u32,
    pub height: u32,
    pub rgba_premul: Vec<u8>,
}

static DIRTY_FLAG: AtomicBool = AtomicBool::new(false);
static DEBOUNCE_TARGET_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static SHELLHOOK_MSG: OnceLock<u32> = OnceLock::new();
static ICON_CACHE: OnceLock<Mutex<HashMap<String, Option<IconBitmapRgba>>>> = OnceLock::new();

/// ID del mensaje de ventana registrado para `SHELLHOOK`.
pub(crate) fn shellhook_message_id() -> u32 {
    *SHELLHOOK_MSG.get_or_init(|| {
        // SAFETY: `RegisterWindowMessageW` es segura con un literal UTF-16 nulo-terminado.
        unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) }
    })
}

fn icon_cache() -> &'static Mutex<HashMap<String, Option<IconBitmapRgba>>> {
    ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if hwnd.is_invalid() {
        return;
    }
    if event != EVENT_SYSTEM_FOREGROUND && (id_object != OBJID_WINDOW || id_child != 0) {
        return;
    }
    schedule_debounce();
}

/// Marca las ventanas como "sucias" y programa un debounce de 30 ms en el hilo UI.
pub fn schedule_debounce() {
    DIRTY_FLAG.store(true, Ordering::SeqCst);
    let raw = DEBOUNCE_TARGET_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        let hwnd = HWND(raw as *mut c_void);
        // SAFETY: `hwnd` pertenece a `PanelHost` mientras `WindowEventHooks` está vivo.
        unsafe {
            let _ = SetTimer(Some(hwnd), WATCH_DEBOUNCE_TIMER_ID, WATCH_DEBOUNCE_MS, None);
        }
    }
}

/// Devuelve `true` si hubo eventos de ventana pendientes y limpia el flag.
pub fn take_dirty() -> bool {
    DIRTY_FLAG.swap(false, Ordering::SeqCst)
}

/// Hooks de eventos Win32 (`RegisterShellHookWindow` + `SetWinEventHook`) con limpieza RAII.
pub struct WindowEventHooks {
    target_hwnd: HWND,
    shell_hook_registered: bool,
    hooks: Vec<HWINEVENTHOOK>,
}

impl WindowEventHooks {
    pub fn install(target_hwnd: HWND) -> Self {
        DEBOUNCE_TARGET_HWND.store(target_hwnd.0 as isize, Ordering::SeqCst);

        // SAFETY: `target_hwnd` es la ventana de control oculta del hilo UI.
        let shell_hook_registered = unsafe { RegisterShellHookWindow(target_hwnd).as_bool() };

        let mut hooks = Vec::with_capacity(4);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];

        for (ev_min, ev_max) in ranges {
            // SAFETY: callback `extern "system"` vive toda la ejecución del programa.
            let h = unsafe {
                SetWinEventHook(
                    ev_min,
                    ev_max,
                    None,
                    Some(win_event_callback),
                    0,
                    0,
                    flags,
                )
            };
            if !h.is_invalid() {
                hooks.push(h);
            }
        }

        Self {
            target_hwnd,
            shell_hook_registered,
            hooks,
        }
    }
}

impl Drop for WindowEventHooks {
    fn drop(&mut self) {
        DEBOUNCE_TARGET_HWND.store(0, Ordering::SeqCst);
        for h in self.hooks.drain(..) {
            // SAFETY: `h` fue devuelto por `SetWinEventHook`.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        if self.shell_hook_registered && !self.target_hwnd.is_invalid() {
            // SAFETY: `target_hwnd` fue registrado con `RegisterShellHookWindow`.
            unsafe {
                let _ = DeregisterShellHookWindow(self.target_hwnd);
            }
            self.shell_hook_registered = false;
        }
    }
}

fn is_excluded_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "WlasmaAppBarWindow"
            | "WlasmaManagedPanelWindow"
            | "WlasmaPanelHostCtrl"
            | "Windows.UI.Core.CoreWindow"
            | "EdgeUiInputTopWndClass"
            | "EdgeUiInputWndClass"
    )
}

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut buf);
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe fn window_title(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    );
    hr.is_ok() && cloaked != 0
}

unsafe fn query_process_exe_and_aumid(hwnd: HWND) -> (String, Option<String>) {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return (String::new(), None);
    }

    let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return (String::new(), None);
    };

    let mut exe = String::new();
    let mut path_buf = vec![0u16; 512];
    let mut size = path_buf.len() as u32;
    if QueryFullProcessImageNameW(
        proc_handle,
        PROCESS_NAME_WIN32,
        PWSTR(path_buf.as_mut_ptr()),
        &mut size,
    )
    .is_ok()
    {
        exe = String::from_utf16_lossy(&path_buf[..size as usize]);
    }

    let mut aumid_len: u32 = 0;
    let _ = GetApplicationUserModelId(proc_handle, &mut aumid_len, None);
    let aumid = if aumid_len > 1 && aumid_len < 512 {
        let mut aumid_buf = vec![0u16; aumid_len as usize];
        let res = GetApplicationUserModelId(
            proc_handle,
            &mut aumid_len,
            Some(PWSTR(aumid_buf.as_mut_ptr())),
        );
        if res.0 == 0 {
            let trimmed = aumid_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(aumid_buf.len());
            let s = String::from_utf16_lossy(&aumid_buf[..trimmed]);
            if s.is_empty() { None } else { Some(s) }
        } else {
            None
        }
    } else {
        None
    };

    let _ = windows::Win32::Foundation::CloseHandle(proc_handle);
    (exe, aumid)
}

unsafe fn unwrap_uwp_child(hwnd: HWND) -> HWND {
    if let Ok(child) = FindWindowExW(
        Some(hwnd),
        None,
        w!("Windows.UI.Core.CoreWindow"),
        None,
    ) {
        if !child.is_invalid() {
            return child;
        }
    }
    hwnd
}

struct EnumState {
    fg: HWND,
    out: Vec<NativeWindowInfo>,
}

unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumState);

    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    if is_window_cloaked(hwnd) {
        return BOOL(1);
    }
    if !GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid() {
        return BOOL(1);
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    let is_app = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let is_tool = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    let is_no_activate = (ex_style & WS_EX_NOACTIVATE.0) != 0;
    let has_owner = GetWindow(hwnd, GW_OWNER).map(|o| !o.is_invalid()).unwrap_or(false);

    if !is_app && (has_owner || is_tool || is_no_activate) {
        return BOOL(1);
    }

    let class_name = window_class_name(hwnd);
    if is_excluded_class(&class_name) {
        return BOOL(1);
    }

    let title = window_title(hwnd);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    let (mut exe, mut aumid) = query_process_exe_and_aumid(hwnd);
    if exe.to_ascii_lowercase().ends_with("applicationframehost.exe") {
        let inner = unwrap_uwp_child(hwnd);
        if inner != hwnd {
            let (inner_exe, inner_aumid) = query_process_exe_and_aumid(inner);
            if !inner_exe.is_empty() {
                exe = inner_exe;
            }
            if inner_aumid.is_some() {
                aumid = inner_aumid;
            }
        }
    }

    let minimized = IsIconic(hwnd).as_bool();
    let active = hwnd == state.fg;

    state.out.push(NativeWindowInfo {
        hwnd: hwnd.0 as isize,
        title,
        aumid,
        exe,
        minimized,
        active,
    });

    BOOL(1)
}

/// Enumera las ventanas visibles de usuario candidatas a aparecer en la barra de tareas.
pub fn enumerate_task_windows() -> Vec<NativeWindowInfo> {
    // SAFETY: `EnumWindows` es síncrono y `state` vive en la pila durante toda la llamada.
    unsafe {
        let fg = GetForegroundWindow();
        let mut state = EnumState {
            fg,
            out: Vec::new(),
        };
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut state as *mut EnumState as isize),
        );
        state.out
    }
}

/// Enfoca, restaura o minimiza una ventana según su estado actual.
pub fn activate_or_toggle_window(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    // SAFETY: Validamos `IsWindow` antes de operar.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let fg = GetForegroundWindow();
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        } else if fg == hwnd {
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        } else {
            SwitchToThisWindow(hwnd, true);
            let _ = SetForegroundWindow(hwnd);
        }
    }
    true
}

unsafe fn query_hicon_from_window(hwnd: HWND) -> HICON {
    let candidates = [hwnd, unwrap_uwp_child(hwnd)];
    for target in candidates {
        for icon_kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut result: usize = 0;
            let ok = SendMessageTimeoutW(
                target,
                WM_GETICON,
                WPARAM(icon_kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                60,
                Some(&mut result),
            );
            if ok.0 != 0 && result != 0 {
                return HICON(result as *mut c_void);
            }
        }
        for cls_idx in [GCLP_HICON, GCLP_HICONSM] {
            let ptr = GetClassLongPtrW(target, cls_idx);
            if ptr != 0 {
                return HICON(ptr as *mut c_void);
            }
        }
        if candidates[0] == candidates[1] {
            break;
        }
    }
    HICON::default()
}

fn resolve_exe_path(exe_path: &str) -> String {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('/') {
        return trimmed.to_string();
    }
    let wide: Vec<u16> = trimmed.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 512];
    // SAFETY: `SearchPathW` busca en PATH / System32 con un buffer válido.
    let len = unsafe {
        SearchPathW(
            None,
            PWSTR(wide.as_ptr() as *mut u16),
            None,
            Some(&mut buf),
            None,
        )
    };
    if len > 0 && (len as usize) < buf.len() {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        trimmed.to_string()
    }
}

unsafe fn hicon_to_rgba_premul(hicon: HICON, size_px: u32) -> Option<IconBitmapRgba> {
    let size = size_px.clamp(8, 128) as i32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mem_dc: HDC = CreateCompatibleDC(None);
    if mem_dc.is_invalid() {
        return None;
    }

    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let Ok(dib): Result<HBITMAP, _> =
        CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
    else {
        let _ = DeleteDC(mem_dc);
        return None;
    };
    if dib.is_invalid() || bits_ptr.is_null() {
        let _ = DeleteDC(mem_dc);
        return None;
    }

    let old_obj = SelectObject(mem_dc, dib.into());
    let pixel_count = (size * size) as usize;
    let byte_len = pixel_count * 4;
    std::ptr::write_bytes(bits_ptr as *mut u8, 0, byte_len);

    let drawn = DrawIconEx(mem_dc, 0, 0, hicon, size, size, 0, None, DI_NORMAL).is_ok();
    let mut out = vec![0u8; byte_len];
    if drawn {
        let src = std::slice::from_raw_parts(bits_ptr as *const u8, byte_len);
        let any_alpha = src.chunks_exact(4).any(|c| c[3] != 0);
        if any_alpha {
            // Evitar doble premultiplicación si el icono ya viene premultiplicado.
            let already_premul = src
                .chunks_exact(4)
                .all(|c| c[0] <= c[3] && c[1] <= c[3] && c[2] <= c[3]);
            for i in 0..pixel_count {
                let b = src[i * 4];
                let g = src[i * 4 + 1];
                let r = src[i * 4 + 2];
                let a = src[i * 4 + 3];
                if already_premul {
                    out[i * 4] = r;
                    out[i * 4 + 1] = g;
                    out[i * 4 + 2] = b;
                    out[i * 4 + 3] = a;
                } else {
                    let af = a as f32 / 255.0;
                    out[i * 4] = (r as f32 * af).round() as u8;
                    out[i * 4 + 1] = (g as f32 * af).round() as u8;
                    out[i * 4 + 2] = (b as f32 * af).round() as u8;
                    out[i * 4 + 3] = a;
                }
            }
        } else {
            for i in 0..pixel_count {
                let b = src[i * 4];
                let g = src[i * 4 + 1];
                let r = src[i * 4 + 2];
                let a = if r != 0 || g != 0 || b != 0 { 255 } else { 0 };
                out[i * 4] = r;
                out[i * 4 + 1] = g;
                out[i * 4 + 2] = b;
                out[i * 4 + 3] = a;
            }
        }
    }

    SelectObject(mem_dc, old_obj);
    let _ = DeleteObject(dib.into());
    let _ = DeleteDC(mem_dc);

    if drawn {
        Some(IconBitmapRgba {
            width: size as u32,
            height: size as u32,
            rgba_premul: out,
        })
    } else {
        None
    }
}

/// Extrae el icono de una ventana o ejecutable en formato RGBA premultiplicado con caché acotada.
pub fn extract_app_icon_rgba(
    hwnd: Option<isize>,
    exe_path: &str,
    size_px: u32,
) -> Option<IconBitmapRgba> {
    let resolved = resolve_exe_path(exe_path);
    let key = format!("{}@{}", resolved.to_ascii_lowercase(), size_px);
    if !resolved.is_empty() {
        if let Ok(cache) = icon_cache().lock() {
            if let Some(hit) = cache.get(&key) {
                return hit.clone();
            }
        }
    }

    // SAFETY: Extraemos desde `HWND` o `SHGetFileInfoW` y liberamos el icono temporal si fue propio.
    let extracted = unsafe {
        let mut owned_icon: Option<HICON> = None;
        let mut icon = HICON::default();

        if let Some(raw) = hwnd {
            if raw != 0 {
                let h = HWND(raw as *mut c_void);
                if IsWindow(Some(h)).as_bool() {
                    icon = query_hicon_from_window(h);
                }
            }
        }

        if icon.is_invalid() && !resolved.is_empty() {
            let wide: Vec<u16> = resolved.encode_utf16().chain(std::iter::once(0)).collect();
            let base_flags =
                SHGFI_ICON | if size_px >= 24 { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
            let mut shfi = SHFILEINFOW::default();
            let mut res = SHGetFileInfoW(
                PWSTR(wide.as_ptr() as *mut u16),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut shfi),
                size_of::<SHFILEINFOW>() as u32,
                base_flags,
            );
            if res == 0 || shfi.hIcon.is_invalid() {
                res = SHGetFileInfoW(
                    PWSTR(wide.as_ptr() as *mut u16),
                    FILE_ATTRIBUTE_NORMAL,
                    Some(&mut shfi),
                    size_of::<SHFILEINFOW>() as u32,
                    base_flags | SHGFI_USEFILEATTRIBUTES,
                );
            }
            if res != 0 && !shfi.hIcon.is_invalid() {
                icon = shfi.hIcon;
                owned_icon = Some(shfi.hIcon);
            }
        }

        let bitmap = if !icon.is_invalid() {
            hicon_to_rgba_premul(icon, size_px)
        } else {
            None
        };

        if let Some(owned) = owned_icon {
            let _ = DestroyIcon(owned);
        }

        bitmap
    };

    if let Some(ref bmp) = extracted {
        if !resolved.is_empty() {
            if let Ok(mut cache) = icon_cache().lock() {
                if cache.len() >= ICON_CACHE_MAX_ENTRIES {
                    cache.clear();
                }
                cache.insert(key, Some(bmp.clone()));
            }
        }
    }

    extracted
}
