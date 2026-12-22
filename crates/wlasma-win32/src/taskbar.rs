//! Ocultamiento y restauración reversible de la barra de tareas nativa de Windows
//! (`Shell_TrayWnd` y `Shell_SecondaryTrayWnd`) sin terminar `explorer.exe`.

use std::fmt;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, ShowWindow, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOW,
};

/// Resumen de ventanas de barra de tareas encontradas en la operación.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TaskbarSummary {
    pub primary_found: bool,
    pub secondary_count: usize,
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

/// Oculta la barra de tareas nativa principal y todas las barras secundarias (multimonitor).
pub fn hide_native_taskbar() -> TaskbarSummary {
    apply_taskbar_visibility(SW_HIDE)
}

/// Restaura la barra de tareas nativa principal y todas las barras secundarias (multimonitor).
pub fn restore_native_taskbar() -> TaskbarSummary {
    apply_taskbar_visibility(SW_SHOW)
}

/// Guard RAII que oculta la barra de tareas nativa al crearse y la restaura automáticamente en `Drop`.
pub struct NativeTaskbarGuard {
    active: bool,
    hidden_summary: TaskbarSummary,
}

impl NativeTaskbarGuard {
    /// Oculta la barra de tareas nativa y garantiza su restauración al salir del ámbito.
    pub fn acquire() -> Self {
        let hidden_summary = hide_native_taskbar();
        Self {
            active: true,
            hidden_summary,
        }
    }

    /// Resumen de barras ocultadas al adquirir el guard.
    pub fn summary(&self) -> TaskbarSummary {
        self.hidden_summary
    }

    /// Restaura la barra de tareas de forma inmediata y evita restaurarla dos veces en `Drop`.
    pub fn restore_now(&mut self) -> Option<TaskbarSummary> {
        if self.active {
            self.active = false;
            Some(restore_native_taskbar())
        } else {
            None
        }
    }
}

impl Drop for NativeTaskbarGuard {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            let _ = restore_native_taskbar();
        }
    }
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

    use super::TaskbarSummary;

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
}
