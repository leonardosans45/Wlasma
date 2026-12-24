//! Reglas puras de filtrado y agrupación de ventanas para `TaskList` (sin llamadas Win32).

use crate::schema::{PinnedApp, TaskListOptions};

/// Clases de ventana que nunca deben aparecer en `TaskList`.
pub const IGNORED_WINDOW_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "Windows.UI.Core.CoreWindow",
    "WlasmaAppBarWindow",
    "WlasmaManagedPanelWindow",
    "WlasmaPanelHostCtrl",
];

/// Hechos básicos de una ventana recopilados por `wlasma-win32::winwatch`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WinFacts {
    pub visible: bool,
    pub cloaked: bool,
    pub owned: bool,
    pub tool: bool,
    pub app_window: bool,
    pub no_activate: bool,
    pub deleted: bool,
    pub class: String,
}

/// Decide si una ventana debe aparecer como botón en `TaskList`.
pub fn counts_as_task(f: &WinFacts) -> bool {
    f.visible
        && !f.cloaked
        && !f.deleted
        && !IGNORED_WINDOW_CLASSES.contains(&f.class.as_str())
        && (f.app_window || (!f.owned && !f.tool && !f.no_activate))
}

/// Snapshot inmutable de una ventana abierta enviado desde `wlasma-win32`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub hwnd: isize,
    pub title: String,
    pub aumid: Option<String>,
    pub exe: String,
    pub minimized: bool,
    pub active: bool,
}

/// Entrada final lista para renderizar en un widget `TaskList`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    pub key: String,
    pub label: String,
    pub pinned_app_id: Option<String>,
    pub aumid: Option<String>,
    pub exe: String,
    pub windows: Vec<WindowSnapshot>,
    pub is_active: bool,
    pub is_running: bool,
}

fn same_ci(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

fn is_web_app(aumid: &str) -> bool {
    aumid.contains("_crx_")
}

fn versioned_parts(exe: &str) -> Option<(String, String)> {
    let lower = exe.to_ascii_lowercase();
    let mut parts = lower.rsplitn(3, '\\');
    let (name, dir, root) = (parts.next()?, parts.next()?, parts.next()?);
    let stem = name.strip_suffix(".exe")?;
    let version = dir
        .strip_prefix("app-")
        .or_else(|| dir.strip_prefix(stem)?.strip_prefix('-'))?;
    (version.starts_with(|c: char| c.is_ascii_digit()) && !root.is_empty())
        .then(|| (root.to_string(), name.to_string()))
}

fn same_program(pin_exe: &str, win_exe: &str) -> bool {
    if same_ci(pin_exe, win_exe) {
        return true;
    }
    let Some((root, name)) = versioned_parts(win_exe) else {
        return false;
    };
    match versioned_parts(pin_exe) {
        Some((r, n)) => r == root && n == name,
        None => pin_exe
            .to_ascii_lowercase()
            .rsplit_once('\\')
            .is_some_and(|(r, file)| r == root && (file == "update.exe" || file == name)),
    }
}

/// Comprueba si una ventana abierta corresponde a una aplicación anclada.
pub fn matches_pin(win: &WindowSnapshot, pin: &PinnedApp) -> bool {
    let pin_aumid = pin.aumid.as_deref().filter(|s| !s.is_empty());
    let win_aumid = win.aumid.as_deref().filter(|s| !s.is_empty());

    match (pin_aumid, win_aumid) {
        (Some(p), Some(w)) => same_ci(p, w),
        (None, Some(w)) if is_web_app(w) => false,
        _ => same_program(&pin.target, &win.exe),
    }
}

/// Clave de agrupación determinista para una ventana no anclada.
pub fn window_group_key(win: &WindowSnapshot) -> String {
    if let Some(id) = win.aumid.as_deref().filter(|s| !s.is_empty()) {
        return id.to_ascii_lowercase();
    }
    if !win.exe.is_empty() {
        return win.exe.to_ascii_lowercase();
    }
    format!("hwnd:{}", win.hwnd)
}

fn is_hidden(options: &TaskListOptions, key: &str, aumid: Option<&str>, exe: &str) -> bool {
    options.hidden_apps.iter().any(|h| {
        h.eq_ignore_ascii_case(key)
            || aumid.is_some_and(|a| a.eq_ignore_ascii_case(h))
            || (!exe.is_empty() && exe.eq_ignore_ascii_case(h))
    })
}

fn label_from_exe(exe: &str, title: &str) -> String {
    if !title.is_empty() {
        return title.to_string();
    }
    exe.rsplit('\\')
        .next()
        .and_then(|f| f.strip_suffix(".exe"))
        .unwrap_or("App")
        .to_string()
}

/// Reconcilia ventanas abiertas + apps ancladas respetando `TaskListOptions`.
pub fn reconcile_task_list(
    windows: &[WindowSnapshot],
    pinned: &[PinnedApp],
    options: &TaskListOptions,
) -> Vec<TaskEntry> {
    let mut entries: Vec<TaskEntry> = Vec::new();
    let mut matched = vec![false; windows.len()];

    if options.show_pinned {
        for pin in pinned {
            if is_hidden(options, &pin.id, pin.aumid.as_deref(), &pin.target) {
                continue;
            }
            let mut pin_windows = Vec::new();
            for (idx, win) in windows.iter().enumerate() {
                if !matched[idx] && matches_pin(win, pin) {
                    matched[idx] = true;
                    pin_windows.push(win.clone());
                }
            }
            let is_active = pin_windows.iter().any(|w| w.active);
            let is_running = !pin_windows.is_empty();
            entries.push(TaskEntry {
                key: pin.id.clone(),
                label: pin.label.clone(),
                pinned_app_id: Some(pin.id.clone()),
                aumid: pin.aumid.clone(),
                exe: pin.target.clone(),
                windows: pin_windows,
                is_active,
                is_running,
            });
        }
    }

    for (idx, win) in windows.iter().enumerate() {
        if matched[idx] {
            continue;
        }
        let group_key = window_group_key(win);
        if is_hidden(options, &group_key, win.aumid.as_deref(), &win.exe) {
            continue;
        }

        if options.group_by_app {
            if let Some(existing) = entries.iter_mut().find(|e| {
                e.pinned_app_id.is_none() && e.key.eq_ignore_ascii_case(&group_key)
            }) {
                existing.is_active |= win.active;
                existing.is_running = true;
                existing.windows.push(win.clone());
                continue;
            }
        }

        let entry_key = if options.group_by_app {
            group_key
        } else {
            format!("hwnd:{}", win.hwnd)
        };
        entries.push(TaskEntry {
            key: entry_key,
            label: label_from_exe(&win.exe, &win.title),
            pinned_app_id: None,
            aumid: win.aumid.clone(),
            exe: win.exe.clone(),
            windows: vec![win.clone()],
            is_active: win.active,
            is_running: true,
        });
    }

    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_as_task_filters_shell_cloaked_and_wlasma_windows() {
        let base = WinFacts {
            visible: true,
            class: "CabinetWClass".to_string(),
            ..Default::default()
        };
        assert!(counts_as_task(&base));
        assert!(!counts_as_task(&WinFacts {
            cloaked: true,
            ..base.clone()
        }));
        assert!(!counts_as_task(&WinFacts {
            class: "WlasmaManagedPanelWindow".to_string(),
            ..base.clone()
        }));
        assert!(!counts_as_task(&WinFacts {
            tool: true,
            ..base
        }));
    }

    #[test]
    fn matches_pin_handles_aumid_web_app_and_versioned_discord() {
        let discord_pin = PinnedApp {
            id: "discord".into(),
            label: "Discord".into(),
            target: r"C:\Users\u\AppData\Local\Discord\Update.exe".into(),
            args: Vec::new(),
            aumid: None,
            icon: None,
        };
        let discord_win = WindowSnapshot {
            hwnd: 1,
            title: "Discord".into(),
            aumid: None,
            exe: r"C:\Users\u\AppData\Local\Discord\app-1.0.9001\Discord.exe".into(),
            minimized: false,
            active: false,
        };
        assert!(matches_pin(&discord_win, &discord_pin));

        let chrome_pin = PinnedApp {
            id: "chrome".into(),
            label: "Chrome".into(),
            target: r"C:\Chrome\chrome.exe".into(),
            args: Vec::new(),
            aumid: None,
            icon: None,
        };
        let web_app_win = WindowSnapshot {
            hwnd: 2,
            title: "Music".into(),
            aumid: Some("Chrome._crx_abcdef".into()),
            exe: r"C:\Chrome\chrome.exe".into(),
            minimized: false,
            active: false,
        };
        assert!(!matches_pin(&web_app_win, &chrome_pin));
    }

    #[test]
    fn reconcile_respects_grouping_pinned_and_hidden() {
        let pins = vec![PinnedApp {
            id: "files".into(),
            label: "Archivos".into(),
            target: "explorer.exe".into(),
            args: Vec::new(),
            aumid: None,
            icon: None,
        }];
        let windows = vec![
            WindowSnapshot {
                hwnd: 10,
                title: "Doc 1".into(),
                aumid: None,
                exe: "notepad.exe".into(),
                minimized: false,
                active: true,
            },
            WindowSnapshot {
                hwnd: 11,
                title: "Doc 2".into(),
                aumid: None,
                exe: "notepad.exe".into(),
                minimized: false,
                active: false,
            },
        ];

        let grouped = reconcile_task_list(&windows, &pins, &TaskListOptions::default());
        assert_eq!(grouped.len(), 2); // files (pin) + notepad (2 ventanas agrupadas)
        assert_eq!(grouped[1].windows.len(), 2);

        let separate = reconcile_task_list(
            &windows,
            &pins,
            &TaskListOptions {
                show_pinned: false,
                group_by_app: false,
                ..Default::default()
            },
        );
        assert_eq!(separate.len(), 2);
        assert_eq!(separate[0].windows.len(), 1);

        let hidden = reconcile_task_list(
            &windows,
            &pins,
            &TaskListOptions {
                hidden_apps: vec!["notepad.exe".into()],
                ..Default::default()
            },
        );
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].key, "files");
    }
}
