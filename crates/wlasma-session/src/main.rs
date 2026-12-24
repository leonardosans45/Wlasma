//! Binario ejecutable principal de Wlasma (Hito 5B - Layout declarativo por zonas + IPC + Multi-barra/Dock).

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use wlasma_ipc::{
    default_pipe_name, PanelInfo, PanelMode as IpcPanelMode, ShellCommand, ShellResponse,
    WindowInfo,
};
use wlasma_layout::{
    build_native_bar_layout, build_preset, compute_panel_width, default_layout_path,
    layout_panel_zones, load_or_default, native_bar_panel, reconcile_task_list,
    save_layout_atomic, ClockFormat, LayoutConfig, LayoutPreset, PanelConfig,
    PanelEdge as LayoutPanelEdge, PanelMode as LayoutPanelMode,
    PanelVisibility as LayoutPanelVisibility,
    TaskListOptions, WidgetConfig, WidgetKind, WidgetMeasure, WindowSnapshot, ZoneId,
};
use wlasma_theme::{
    AeroPaletteTokens, AeroProfile, FrameBorders, KdeThemePackage, PanelEdge as ThemePanelEdge,
    RgbaColor, ThemeSurfaceMetrics,
};
use wlasma_win32::{
    activate_or_toggle_window, enable_dpi_awareness, enumerate_task_windows, extract_app_icon_rgba,
    get_system_workarea, primary_screen_height, primary_screen_width,
    restore_native_taskbar_and_workarea, scale_for_system_dpi, serve_named_pipe, wake_named_pipe,
    AppBarEdge, BarColor, BarThemeStyle, ContextMenuAction, NativeTaskbarGuard, PanelHost,
    PanelHostHandle, PanelMenuState, RenderSlot, RenderSlotKind, WorkAreaMode,
};

#[derive(Clone)]
struct ActiveThemeState {
    theme_path: Option<String>,
    profile_override: Option<AeroProfile>,
}

const DEFAULT_BAR_HEIGHT_DP: i32 = 40;

struct SessionConfig {
    pipe_name: String,
    theme_path: Option<String>,
    profile_override: Option<AeroProfile>,
    layout_path: PathBuf,
    preset_override: Option<LayoutPreset>,
    hide_taskbar: bool,
    restore_only: bool,
    reset_layout: bool,
}

fn parse_args() -> Result<SessionConfig, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut theme_path = None;
    let mut profile_override = None;
    let mut layout_path = default_layout_path();
    let mut preset_override = None;
    let mut hide_taskbar = false;
    let mut restore_only = false;
    let mut reset_layout = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe_name = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --pipe".to_string())?;
            }
            "--theme" => {
                theme_path = Some(
                    args.next()
                        .ok_or_else(|| "falta la ruta después de --theme".to_string())?,
                );
            }
            "--profile" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --profile".to_string())?;
                profile_override = Some(raw.parse::<AeroProfile>()?);
            }
            "--layout" => {
                layout_path = PathBuf::from(
                    args.next()
                        .ok_or_else(|| "falta la ruta después de --layout".to_string())?,
                );
            }
            "--preset" => {
                let raw = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --preset".to_string())?;
                preset_override = Some(raw.parse::<LayoutPreset>()?);
            }
            "--hide-taskbar" => {
                hide_taskbar = true;
            }
            "--restore" => {
                restore_only = true;
            }
            "--reset-layout" => {
                reset_layout = true;
            }
            "-h" | "--help" => {
                println!(
                    "Uso: wlasma-session [--pipe <nombre_pipe>] [--theme <ruta_carpeta>] [--profile light|dark] [--layout <ruta_json>] [--preset winrust|pixelperch|muelle] [--hide-taskbar] [--restore]"
                );
                std::process::exit(0);
            }
            other => {
                return Err(format!("argumento desconocido: {other}"));
            }
        }
    }

    Ok(SessionConfig {
        pipe_name,
        theme_path,
        profile_override,
        layout_path,
        preset_override,
        hide_taskbar,
        restore_only,
        reset_layout,
    })
}

fn to_bar_color(color: RgbaColor) -> BarColor {
    BarColor::rgba(color.r, color.g, color.b, color.a)
}

fn layout_edge_to_appbar(edge: LayoutPanelEdge) -> AppBarEdge {
    match edge {
        LayoutPanelEdge::Top => AppBarEdge::Top,
        LayoutPanelEdge::Bottom => AppBarEdge::Bottom,
        LayoutPanelEdge::Left => AppBarEdge::Left,
        LayoutPanelEdge::Right => AppBarEdge::Right,
    }
}

fn appbar_edge_to_layout(edge: AppBarEdge) -> LayoutPanelEdge {
    match edge {
        AppBarEdge::Top => LayoutPanelEdge::Top,
        AppBarEdge::Bottom => LayoutPanelEdge::Bottom,
        AppBarEdge::Left => LayoutPanelEdge::Left,
        AppBarEdge::Right => LayoutPanelEdge::Right,
    }
}

fn native_to_snapshots() -> Vec<WindowSnapshot> {
    enumerate_task_windows()
        .into_iter()
        .map(|w| WindowSnapshot {
            hwnd: w.hwnd,
            title: w.title,
            aumid: w.aumid,
            exe: w.exe,
            minimized: w.minimized,
            active: w.active,
        })
        .collect()
}

fn layout_mode_to_ipc(mode: LayoutPanelMode) -> IpcPanelMode {
    match mode {
        LayoutPanelMode::Bar => IpcPanelMode::Bar,
        LayoutPanelMode::Dock => IpcPanelMode::Dock,
    }
}

fn ipc_mode_to_layout(mode: IpcPanelMode) -> LayoutPanelMode {
    match mode {
        IpcPanelMode::Bar => LayoutPanelMode::Bar,
        IpcPanelMode::Dock => LayoutPanelMode::Dock,
    }
}

fn dpi_scale_factor() -> f32 {
    scale_for_system_dpi(100) as f32 / 100.0
}

fn widget_measure_for(
    layout: &LayoutConfig,
    panel: &PanelConfig,
    zone: ZoneId,
    widget: &WidgetConfig,
    dpi: f32,
) -> WidgetMeasure {
    let is_bar = panel.mode == LayoutPanelMode::Bar;
    let s = |dp: i32| ((dp as f32) * dpi).round() as i32;

    match widget.kind {
        WidgetKind::Launcher => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(104),
            min_width: s(80),
            flexible: false,
        },
        WidgetKind::Search => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(92),
            min_width: s(64),
            flexible: false,
        },
        WidgetKind::Clock => {
            let fmt = widget
                .clock
                .as_ref()
                .map(|c| c.format)
                .unwrap_or(ClockFormat::TimeDate);
            let show_sec = widget.clock.as_ref().map(|c| c.show_seconds).unwrap_or(true);
            let dp = match (fmt, show_sec) {
                (ClockFormat::TimeDate, true) => 172,
                (ClockFormat::TimeDate, false) => 148,
                (ClockFormat::DayTime, _) => 136,
                (ClockFormat::TimeOnly, true) => 88,
                (ClockFormat::TimeOnly, false) => 68,
            };
            WidgetMeasure {
                widget_id: widget.id.clone(),
                zone,
                desired_width: s(dp),
                min_width: s(60),
                flexible: false,
            }
        }
        WidgetKind::SystemStatus => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(106),
            min_width: s(64),
            flexible: false,
        },
        WidgetKind::Systray => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(58),
            min_width: s(40),
            flexible: false,
        },
        WidgetKind::Separator => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(10),
            min_width: s(6),
            flexible: false,
        },
        WidgetKind::Spacer => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: s(24),
            min_width: s(8),
            flexible: true,
        },
        WidgetKind::TaskList => {
            let opts = widget.task_list.clone().unwrap_or_default();
            let pins = layout
                .effective_pinned_apps(&panel.id, Some(&widget.id))
                .unwrap_or(&[]);
            let live = native_to_snapshots();
            let entries = reconcile_task_list(&live, pins, &opts);
            let per_item = if opts.show_labels { s(136) } else { s(40) };
            let gap = s(6);
            let count = entries.len() as i32;
            let desired = if count > 0 {
                count * per_item + (count - 1) * gap
            } else if is_bar {
                s(120)
            } else {
                s(48)
            };
            WidgetMeasure {
                widget_id: widget.id.clone(),
                zone,
                desired_width: desired,
                min_width: s(44),
                flexible: is_bar,
            }
        }
        WidgetKind::Unknown => WidgetMeasure {
            widget_id: widget.id.clone(),
            zone,
            desired_width: 0,
            min_width: 0,
            flexible: false,
        },
    }
}

fn load_theme_package(
    theme_state: &ActiveThemeState,
) -> (Option<KdeThemePackage>, String, AeroPaletteTokens, ThemeSurfaceMetrics) {
    if let Some(ref path) = theme_state.theme_path {
        if let Ok(pkg) = KdeThemePackage::load_from_dir(path, theme_state.profile_override) {
            let name = pkg.metadata.name.clone();
            let tokens = pkg.aero_tokens.clone();
            let surface = pkg.surface.clone();
            return (Some(pkg), name, tokens, surface);
        }
    }
    let profile = theme_state.profile_override.unwrap_or(AeroProfile::DarkAero);
    let tokens = AeroPaletteTokens::defaults_for(profile);
    let surface = ThemeSurfaceMetrics::default();
    let name = format!("Default {profile}");
    (None, name, tokens, surface)
}

fn build_style_for_panel_config(
    layout: &LayoutConfig,
    panel: &PanelConfig,
    theme_state: &ActiveThemeState,
    screen_w: i32,
) -> Result<(BarThemeStyle, String, AeroPaletteTokens, ThemeSurfaceMetrics), String> {
    let dpi = dpi_scale_factor();
    let (pkg_opt, theme_name, tokens, surface) = load_theme_package(theme_state);

    let bar_height_px = scale_for_system_dpi(
        panel
            .height_dp
            .unwrap_or_else(|| {
                if pkg_opt.is_some() {
                    pkg_opt.as_ref().unwrap().recommended_bar_height_dip()
                } else {
                    DEFAULT_BAR_HEIGHT_DP
                }
            })
            .max(28),
    );
    let pad_l = scale_for_system_dpi(surface.margin_left.round() as i32).clamp(4, 20);
    let pad_r = scale_for_system_dpi(surface.margin_right.round() as i32).clamp(4, 20);
    let pad_t = scale_for_system_dpi(surface.margin_top.round() as i32).clamp(3, 10);
    let pad_b = scale_for_system_dpi(surface.margin_bottom.round() as i32).clamp(3, 10);
    let item_gap = scale_for_system_dpi(panel.item_gap_dp.max(2));

    let mut measures = Vec::new();
    let mut widget_lookup = Vec::new();
    for zone in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
        for widget in panel.zones.zone(zone) {
            if !widget.visible || widget.kind == WidgetKind::Unknown {
                continue;
            }
            measures.push(widget_measure_for(layout, panel, zone, widget, dpi));
            widget_lookup.push(widget);
        }
    }

    let zone_width = |z: ZoneId| -> i32 {
        let items: Vec<&WidgetMeasure> = measures.iter().filter(|m| m.zone == z).collect();
        if items.is_empty() {
            0
        } else {
            let sum: i32 = items.iter().map(|m| m.desired_width).sum();
            sum + item_gap * (items.len() as i32 - 1)
        }
    };
    let mut content_w = pad_l + pad_r + zone_width(ZoneId::Start) + zone_width(ZoneId::Center) + zone_width(ZoneId::End);
    let non_empty_zones = [ZoneId::Start, ZoneId::Center, ZoneId::End]
        .into_iter()
        .filter(|&z| measures.iter().any(|m| m.zone == z))
        .count() as i32;
    if non_empty_zones > 1 {
        content_w += item_gap * 2 * (non_empty_zones - 1);
    }

    let panel_w = compute_panel_width(panel, content_w, screen_w, dpi);
    let placements = layout_panel_zones(panel_w, bar_height_px, pad_l, pad_t.min(pad_b), item_gap, &measures);

    let is_dock = panel.mode == LayoutPanelMode::Dock;
    let appbar_edge = layout_edge_to_appbar(panel.edge);
    let theme_edge = match appbar_edge {
        AppBarEdge::Top => ThemePanelEdge::Top,
        AppBarEdge::Bottom => ThemePanelEdge::Bottom,
        AppBarEdge::Left | AppBarEdge::Right => ThemePanelEdge::Top,
    };
    let borders = if is_dock {
        FrameBorders::ALL
    } else {
        match appbar_edge {
            AppBarEdge::Top => FrameBorders::ONLY_BOTTOM,
            AppBarEdge::Bottom => FrameBorders::ONLY_TOP,
            AppBarEdge::Left | AppBarEdge::Right => FrameBorders::ALL,
        }
    };

    let panel_rgba_premul = pkg_opt.as_ref().and_then(|pkg| {
        pkg.render_panel_rgba(theme_edge, borders, panel_w as u32, bar_height_px as u32)
            .map(|buf| (panel_w as u32, bar_height_px as u32, buf))
    });

    let sprite_for = |w: u32, h: u32| -> Option<(u32, u32, Vec<u8>)> {
        pkg_opt
            .as_ref()
            .and_then(|pkg| pkg.render_task_item_rgba(w, h).map(|buf| (w, h, buf)))
    };

    let mut slots = Vec::new();
    for placement in placements {
        let Some(widget) = widget_lookup.iter().find(|w| w.id == placement.widget_id) else {
            continue;
        };
        let rw = placement.rect.width().max(1);
        let rh = placement.rect.height().max(1);

        match widget.kind {
            WidgetKind::Launcher => {
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: widget.label.clone().unwrap_or_else(|| "Wlasma".to_string()),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Launcher,
                    sprite_rgba_premul: sprite_for(rw as u32, rh as u32),
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::Search => {
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: widget.label.clone().unwrap_or_else(|| "Buscar".to_string()),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Search,
                    sprite_rgba_premul: sprite_for(rw as u32, rh as u32),
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::Clock => {
                let c = widget.clock.clone().unwrap_or_default();
                let show_date = !matches!(c.format, ClockFormat::TimeOnly);
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: String::new(),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Clock {
                        show_seconds: c.show_seconds,
                        show_date,
                    },
                    sprite_rgba_premul: sprite_for(rw as u32, rh as u32),
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::SystemStatus => {
                let opts = widget.system_status.clone().unwrap_or_default();
                let mut parts = Vec::new();
                if opts.show_volume {
                    parts.push("Vol");
                }
                if opts.show_network {
                    parts.push("Red");
                }
                if opts.show_battery {
                    parts.push("Bat");
                }
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: parts.join(" · "),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::SystemStatus,
                    sprite_rgba_premul: sprite_for(rw as u32, rh as u32),
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::Systray => {
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: widget.label.clone().unwrap_or_else(|| "Tray".to_string()),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Systray,
                    sprite_rgba_premul: sprite_for(rw as u32, rh as u32),
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::Separator => {
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: String::new(),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Separator,
                    sprite_rgba_premul: None,
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::Spacer => {
                slots.push(RenderSlot {
                    widget_id: widget.id.clone(),
                    label: String::new(),
                    left: placement.rect.left,
                    top: placement.rect.top,
                    right: placement.rect.right,
                    bottom: placement.rect.bottom,
                    kind: RenderSlotKind::Spacer,
                    sprite_rgba_premul: None,
                    icon_rgba_premul: None,
                });
            }
            WidgetKind::TaskList => {
                let opts: TaskListOptions = widget.task_list.clone().unwrap_or_default();
                let pins = layout
                    .effective_pinned_apps(&panel.id, Some(&widget.id))
                    .unwrap_or(&[]);
                let entries = reconcile_task_list(&native_to_snapshots(), pins, &opts);
                let gap = scale_for_system_dpi(5);
                let icon_size = if opts.show_labels {
                    scale_for_system_dpi(18).clamp(16, 24) as u32
                } else {
                    (rh - scale_for_system_dpi(12)).clamp(20, 30) as u32
                };
                let mut x = placement.rect.left;
                let item_w = if opts.show_labels {
                    let count = entries.len().max(1) as i32;
                    let avail = placement.rect.width().max(1);
                    ((avail - gap * (count - 1)) / count)
                        .clamp(scale_for_system_dpi(88), scale_for_system_dpi(164))
                } else {
                    rh.clamp(scale_for_system_dpi(34), scale_for_system_dpi(44))
                };
                for entry in entries {
                    if x + 20 > placement.rect.right {
                        break;
                    }
                    let right = (x + item_w).min(placement.rect.right);
                    let icon_exe = entry
                        .windows
                        .first()
                        .map(|w| w.exe.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&entry.exe);
                    let icon_rgba_premul = if opts.show_icons {
                        extract_app_icon_rgba(
                            entry.windows.first().map(|w| w.hwnd),
                            icon_exe,
                            icon_size,
                        )
                        .map(|bmp| (bmp.width, bmp.height, bmp.rgba_premul))
                    } else {
                        None
                    };
                    let lbl = if opts.show_labels {
                        entry.label
                    } else if icon_rgba_premul.is_none() {
                        entry
                            .label
                            .split_whitespace()
                            .take(2)
                            .filter_map(|w| w.chars().next())
                            .collect::<String>()
                    } else {
                        String::new()
                    };
                    let slot_id = if let Some(w) = entry.windows.first() {
                        format!("task:hwnd:{}", w.hwnd)
                    } else if let Some(ref pin_id) = entry.pinned_app_id {
                        format!("task:pin:{pin_id}")
                    } else {
                        format!("{}:{}", widget.id, entry.key)
                    };
                    slots.push(RenderSlot {
                        widget_id: slot_id,
                        label: lbl,
                        left: x,
                        top: placement.rect.top,
                        right,
                        bottom: placement.rect.bottom,
                        kind: RenderSlotKind::TaskItem {
                            active: entry.is_active,
                            running: entry.is_running,
                            show_active_indicator: opts.show_active_indicator,
                        },
                        sprite_rgba_premul: sprite_for((right - x).max(1) as u32, rh as u32),
                        icon_rgba_premul,
                    });
                    x = right + gap;
                }
            }
            WidgetKind::Unknown => {}
        }
    }

    let outer_radius = if is_dock {
        surface.corner_radius.max(12.0)
    } else {
        surface.corner_radius.max(0.0)
    };
    let capsule_radius = if outer_radius <= 0.0 {
        0.0
    } else {
        (outer_radius * 0.55).round()
    };

    let style = BarThemeStyle {
        title: "Wlasma".to_string(),
        theme_label: if is_dock {
            format!("{theme_name} · Dock")
        } else {
            format!("{theme_name} · {}", tokens.profile)
        },
        surface_window: to_bar_color(tokens.surface_window),
        surface_button: to_bar_color(tokens.surface_button),
        accent_selection: to_bar_color(tokens.accent_selection),
        accent_focus: to_bar_color(tokens.accent_focus),
        text_primary: to_bar_color(tokens.text_primary),
        text_secondary: to_bar_color(tokens.text_secondary),
        glass_border: to_bar_color(tokens.glass_border),
        glass_tint: to_bar_color(tokens.glass_tint),
        panel_opacity: surface.panel_opacity,
        outer_radius,
        capsule_radius,
        bar_height_px,
        panel_width_px: Some(panel_w),
        float_margin_px: Some(scale_for_system_dpi(panel.float_margin_dp)),
        padding_left: pad_l,
        padding_top: pad_t,
        padding_right: pad_r,
        padding_bottom: pad_b,
        panel_rgba_premul,
        brand_item_rgba_premul: None,
        clock_item_rgba_premul: None,
        slots,
        use_zone_slots: true,
        edit_mode: false,
        auto_hide: panel.visibility == LayoutPanelVisibility::AutoHide,
        menu_state: {
            let mut ms = PanelMenuState::default();
            ms.auto_hide = panel.visibility == LayoutPanelVisibility::AutoHide;
            for z in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
                for w in panel.zones.zone(z) {
                    if !w.visible {
                        continue;
                    }
                    match w.kind {
                        WidgetKind::Launcher => ms.has_launcher = true,
                        WidgetKind::TaskList => {
                            ms.has_task_list = true;
                            let o = w.task_list.clone().unwrap_or_default();
                            ms.task_show_labels = o.show_labels;
                            ms.task_show_icons = o.show_icons;
                            ms.task_show_pinned = o.show_pinned;
                            ms.task_group_by_app = o.group_by_app;
                        }
                        WidgetKind::Search => ms.has_search = true,
                        WidgetKind::SystemStatus => ms.has_system_status = true,
                        WidgetKind::Clock => {
                            ms.has_clock = true;
                            if z == ZoneId::Center {
                                ms.clock_centered = true;
                            }
                        }
                        WidgetKind::Systray => ms.has_systray = true,
                        _ => {}
                    }
                }
            }
            ms
        },
    };

    Ok((style, theme_name, tokens, surface))
}

fn build_all_panel_specs(
    layout: &LayoutConfig,
    theme_state: &ActiveThemeState,
    screen_w: i32,
) -> Vec<(String, AppBarEdge, bool, BarThemeStyle)> {
    let mut specs = Vec::with_capacity(layout.panels.len());
    for panel in &layout.panels {
        if let Ok((style, _, _, _)) =
            build_style_for_panel_config(layout, panel, theme_state, screen_w)
        {
            specs.push((
                panel.id.clone(),
                layout_edge_to_appbar(panel.edge),
                panel.mode == LayoutPanelMode::Dock,
                style,
            ));
        }
    }
    specs
}

fn persist_and_sync_layout(
    layout_path: &PathBuf,
    layout: &LayoutConfig,
    theme_state: &ActiveThemeState,
    host_handle: &PanelHostHandle,
    screen_w: i32,
) {
    if let Err(err) = save_layout_atomic(layout_path, layout) {
        eprintln!("[wlasma-session] No se pudo guardar wlasma-layout.json: {err}");
    }
    let specs = build_all_panel_specs(layout, theme_state, screen_w);
    host_handle.sync_panels(specs);
}

fn list_panel_infos(layout: &LayoutConfig, theme_state: &ActiveThemeState, screen_w: i32) -> Vec<PanelInfo> {
    layout
        .panels
        .iter()
        .map(|p| {
            let h = build_style_for_panel_config(layout, p, theme_state, screen_w)
                .map(|(s, _, _, _)| s.bar_height_px)
                .unwrap_or_else(|_| scale_for_system_dpi(DEFAULT_BAR_HEIGHT_DP));
            PanelInfo {
                panel_id: p.id.clone(),
                edge: p.edge.to_string(),
                mode: layout_mode_to_ipc(p.mode),
                visibility: p.visibility,
                height_px: h,
            }
        })
        .collect()
}

fn new_panel_config(id: String, edge: LayoutPanelEdge, mode: LayoutPanelMode) -> PanelConfig {
    native_bar_panel(id, edge, mode)
}

fn next_panel_id(layout: &LayoutConfig) -> String {
    let mut idx = layout.panels.len() + 1;
    loop {
        let candidate = format!("panel-{idx}");
        if layout.panel(&candidate).is_none() {
            return candidate;
        }
        idx += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_ipc_line(
    line: &str,
    screen_w: i32,
    stop_flag: &Arc<AtomicBool>,
    host_handle: &PanelHostHandle,
    theme_state: &Arc<Mutex<ActiveThemeState>>,
    layout_state: &Arc<Mutex<LayoutConfig>>,
    layout_path: &PathBuf,
) -> String {
    let response = match ShellCommand::from_jsonl(line) {
        Ok(ShellCommand::Ping) => ShellResponse::Pong,
        Ok(ShellCommand::LaunchApp { target }) => match wlasma_win32::launch_app(&target) {
            Ok(pid) => {
                println!("[wlasma-session] IPC LaunchApp: '{target}' lanzado (PID {pid})");
                ShellResponse::Launched { target }
            }
            Err(err) => ShellResponse::Error {
                message: err.to_string(),
            },
        },
        Ok(ShellCommand::SwitchTheme { path, profile }) => {
            let parsed_profile = match profile {
                Some(raw) => match raw.parse::<AeroProfile>() {
                    Ok(p) => Some(p),
                    Err(err) => {
                        return ShellResponse::Error { message: err }
                            .to_jsonl()
                            .unwrap_or_default();
                    }
                },
                None => None,
            };
            match KdeThemePackage::load_from_dir(&path, parsed_profile) {
                Ok(pkg) => {
                    let name = pkg.metadata.name.clone();
                    let prof = pkg.aero_tokens.profile.to_string();
                    let new_theme = ActiveThemeState {
                        theme_path: Some(path.clone()),
                        profile_override: parsed_profile,
                    };
                    if let Ok(mut ts) = theme_state.lock() {
                        *ts = new_theme.clone();
                    }
                    if let Ok(mut cfg) = layout_state.lock() {
                        cfg.theme.package_path = Some(path);
                        cfg.theme.profile_override = parsed_profile.map(|p| p.to_string());
                        persist_and_sync_layout(layout_path, &cfg, &new_theme, host_handle, screen_w);
                    }
                    println!("[wlasma-session] IPC SwitchTheme: '{name}' ({prof})");
                    ShellResponse::ThemeSwitched { name, profile: prof }
                }
                Err(err) => ShellResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        Ok(ShellCommand::GetLayout) => {
            let cfg = layout_state.lock().map(|g| g.clone()).unwrap_or_default();
            ShellResponse::Layout { config: cfg }
        }
        Ok(ShellCommand::ApplyPreset { preset }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let mut next = build_preset(preset);
            next.theme.package_path = ts.theme_path.clone();
            next.theme.profile_override = ts.profile_override.map(|p| p.to_string());
            if let Ok(mut cfg) = layout_state.lock() {
                *cfg = next.clone();
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
            }
            println!("[wlasma-session] IPC ApplyPreset: '{preset}' aplicado y guardado");
            ShellResponse::LayoutUpdated {
                message: format!("preset '{preset}' aplicado"),
            }
        }
        Ok(ShellCommand::SetPanelEdge { panel_id, edge }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.set_panel_edge(&panel_id, edge)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("{panel_id} movido a {edge}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::AddWidget {
            panel_id,
            zone,
            widget_id,
            kind,
            label,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let id = widget_id.unwrap_or_else(|| format!("{panel_id}-{zone}-{kind:?}").to_ascii_lowercase());
            let mut widget = WidgetConfig::new(id.clone(), kind);
            widget.label = label;
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.add_widget(&panel_id, zone, widget)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("widget '{id}' añadido en {panel_id}.{zone}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::MoveWidget {
            panel_id,
            widget_id,
            target_zone,
            target_index,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.move_widget(&panel_id, &widget_id, target_zone, target_index)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("widget '{widget_id}' movido a {panel_id}.{target_zone}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::RemoveWidget {
            panel_id,
            widget_id,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.remove_widget(&panel_id, &widget_id)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("widget '{widget_id}' eliminado de {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::SetWidgetVisible {
            panel_id,
            widget_id,
            visible,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.set_widget_visible(&panel_id, &widget_id, visible)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("widget '{widget_id}' visible={visible} en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::PinApp {
            panel_id,
            widget_id,
            app,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let app_id = app.id.clone();
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.pin_app_in_panel(&panel_id, widget_id.as_deref(), app)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("app '{app_id}' anclada en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::UnpinApp {
            panel_id,
            widget_id,
            app_id,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.unpin_app_in_panel(&panel_id, widget_id.as_deref(), &app_id)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("app '{app_id}' desanclada de {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::ReorderPinnedApp {
            panel_id,
            widget_id,
            app_id,
            new_index,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.reorder_pinned_app_in_panel(&panel_id, widget_id.as_deref(), &app_id, new_index)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("app '{app_id}' movida a posición {new_index} en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::HideTaskApp {
            panel_id,
            widget_id,
            app_key,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.hide_app_in_panel(&panel_id, widget_id.as_deref(), app_key.clone())?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("app '{app_key}' ocultada en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::UnhideTaskApp {
            panel_id,
            widget_id,
            app_key,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.unhide_app_in_panel(&panel_id, widget_id.as_deref(), &app_key)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("app '{app_key}' visible de nuevo en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::UpdateTaskListOptions {
            panel_id,
            widget_id,
            show_pinned,
            show_labels,
            show_icons,
            show_active_indicator,
            group_by_app,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.update_task_list_options(&panel_id, widget_id.as_deref(), |opts| {
                    if let Some(v) = show_pinned {
                        opts.show_pinned = v;
                    }
                    if let Some(v) = show_labels {
                        opts.show_labels = v;
                    }
                    if let Some(v) = show_icons {
                        opts.show_icons = v;
                    }
                    if let Some(v) = show_active_indicator {
                        opts.show_active_indicator = v;
                    }
                    if let Some(v) = group_by_app {
                        opts.group_by_app = v;
                    }
                })?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("opciones de TaskList actualizadas en {panel_id}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::CreatePanel {
            panel_id,
            edge,
            mode,
        }) => {
            let parsed_edge = match edge.parse::<LayoutPanelEdge>() {
                Ok(e) => e,
                Err(message) => {
                    return ShellResponse::Error { message }
                        .to_jsonl()
                        .unwrap_or_default();
                }
            };
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                let id = panel_id.unwrap_or_else(|| next_panel_id(&cfg));
                let panel = new_panel_config(id.clone(), parsed_edge, ipc_mode_to_layout(mode));
                cfg.add_panel(panel.clone())?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                let h = build_style_for_panel_config(&cfg, &panel, &ts, screen_w)
                    .map(|(s, _, _, _)| s.bar_height_px)
                    .unwrap_or_else(|_| scale_for_system_dpi(DEFAULT_BAR_HEIGHT_DP));
                Ok::<PanelInfo, wlasma_layout::LayoutError>(PanelInfo {
                    panel_id: id,
                    edge: parsed_edge.to_string(),
                    mode,
                    visibility: panel.visibility,
                    height_px: h,
                })
            }) {
                Some(Ok(panel)) => ShellResponse::PanelCreated { panel },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::SetPanelMode { panel_id, mode }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.set_panel_mode(&panel_id, ipc_mode_to_layout(mode))?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::PanelModeUpdated { panel_id, mode },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::RemovePanel { panel_id }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.remove_panel(&panel_id)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::PanelRemoved { panel_id },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::SetPanelVisibility {
            panel_id,
            visibility,
        }) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            match layout_state.lock().ok().map(|mut cfg| {
                cfg.set_panel_visibility(&panel_id, visibility)?;
                persist_and_sync_layout(layout_path, &cfg, &ts, host_handle, screen_w);
                Ok::<(), wlasma_layout::LayoutError>(())
            }) {
                Some(Ok(())) => ShellResponse::LayoutUpdated {
                    message: format!("panel '{panel_id}' visibility={visibility}"),
                },
                Some(Err(err)) => ShellResponse::Error {
                    message: err.to_string(),
                },
                None => ShellResponse::Error {
                    message: "error de bloqueo de layout".to_string(),
                },
            }
        }
        Ok(ShellCommand::ListPanels) => {
            let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let panels = layout_state
                .lock()
                .map(|cfg| list_panel_infos(&cfg, &ts, screen_w))
                .unwrap_or_default();
            ShellResponse::Panels { panels }
        }
        Ok(ShellCommand::ListWindows) => {
            let windows = enumerate_task_windows()
                .into_iter()
                .map(|w| WindowInfo {
                    hwnd: w.hwnd,
                    title: w.title,
                    aumid: w.aumid,
                    exe: w.exe,
                    minimized: w.minimized,
                    active: w.active,
                })
                .collect();
            ShellResponse::Windows { windows }
        }
        Ok(ShellCommand::ActivateWindow { hwnd }) => {
            if activate_or_toggle_window(hwnd) {
                ShellResponse::WindowActivated { hwnd }
            } else {
                ShellResponse::Error {
                    message: format!("ventana inválida o cerrada: {hwnd}"),
                }
            }
        }
        Ok(ShellCommand::Shutdown) => {
            println!("[wlasma-session] IPC Shutdown recibido. Cerrando sesión...");
            stop_flag.store(true, Ordering::SeqCst);
            host_handle.request_shutdown();
            ShellResponse::ShuttingDown
        }
        Err(err) => ShellResponse::Error {
            message: err.to_string(),
        },
    };

    response.to_jsonl().unwrap_or_else(|_| {
        "{\"type\":\"error\",\"message\":\"error de serialización\"}\n".to_string()
    })
}

fn main() -> ExitCode {
    enable_dpi_awareness();

    let config = match parse_args() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("[wlasma-session] {err}");
            return ExitCode::FAILURE;
        }
    };

    if config.restore_only {
        let (restored_wa, summary) = restore_native_taskbar_and_workarea();
        if let Some(rect) = restored_wa {
            println!("[wlasma-session] Workarea original restaurado: {rect}");
        }
        println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
        return ExitCode::SUCCESS;
    }

    let screen_w = match primary_screen_width() {
        Ok(w) => w,
        Err(err) => {
            eprintln!("[wlasma-session] Error al consultar pantalla principal: {err}");
            return ExitCode::FAILURE;
        }
    };

    let layout_path = config.layout_path;
    let mut initial_layout = if config.reset_layout {
        build_native_bar_layout()
    } else if let Some(preset) = config.preset_override {
        build_preset(preset)
    } else if !layout_path.exists() {
        build_native_bar_layout()
    } else {
        match load_or_default(&layout_path, LayoutPreset::WinRust) {
            Ok(cfg) if cfg.active_preset.is_some() => {
                println!(
                    "[wlasma-session] Migrando layout antiguo ({:?}) a Barra nativa (abajo).",
                    cfg.active_preset
                );
                let mut native = build_native_bar_layout();
                native.theme = cfg.theme;
                native
            }
            Ok(cfg) => cfg,
            Err(err) => {
                eprintln!(
                    "[wlasma-session] Error cargando '{}': {err}. Usando Barra nativa (abajo).",
                    layout_path.display()
                );
                build_native_bar_layout()
            }
        }
    };

    if config.theme_path.is_some() {
        initial_layout.theme.package_path = config.theme_path.clone();
    }
    if config.profile_override.is_some() {
        initial_layout.theme.profile_override = config.profile_override.map(|p| p.to_string());
    }
    if initial_layout.panels.is_empty() {
        initial_layout = build_native_bar_layout();
    }

    let effective_theme_path = initial_layout.theme.package_path.clone();
    let effective_profile = initial_layout
        .theme
        .profile_override
        .as_deref()
        .and_then(|s| s.parse::<AeroProfile>().ok());
    let theme_state = Arc::new(Mutex::new(ActiveThemeState {
        theme_path: effective_theme_path,
        profile_override: effective_profile,
    }));

    let _ = save_layout_atomic(&layout_path, &initial_layout);

    let _screen_h = primary_screen_height();
    let live_windows = Arc::new(Mutex::new(native_to_snapshots()));
    let preset_label = initial_layout
        .active_preset
        .map(|p| p.to_string())
        .unwrap_or_else(|| "Barra nativa".to_string());
    println!(
        "[wlasma-session] Iniciando Wlasma (Hito 5D - Drag 4 bordes + Modo Edición Plasma + Eventos Win32, layout '{preset_label}', {} panel(es), archivo={})",
        initial_layout.panels.len(),
        layout_path.display()
    );

    let shared_guard: Arc<Mutex<Option<NativeTaskbarGuard>>> = if config.hide_taskbar {
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = restore_native_taskbar_and_workarea();
            prev_hook(info);
        }));

        let guard = NativeTaskbarGuard::acquire();
        if let Some(orig) = guard.original_workarea() {
            println!("[wlasma-session] Workarea original respaldado: {orig}");
        }
        println!(
            "[wlasma-session] Barra de tareas nativa oculta ({}). Se restaurará automáticamente al salir.",
            guard.summary()
        );
        Arc::new(Mutex::new(Some(guard)))
    } else {
        Arc::new(Mutex::new(None))
    };

    let workarea_mode = if config.hide_taskbar {
        WorkAreaMode::ExclusiveEdge
    } else {
        WorkAreaMode::AppBar
    };

    let mut host = match PanelHost::new(workarea_mode) {
        Ok(h) => h,
        Err(err) => {
            eprintln!("[wlasma-session] Error al iniciar PanelHost: {err}");
            return ExitCode::FAILURE;
        }
    };

    let layout_state = Arc::new(Mutex::new(initial_layout.clone()));
    let edit_mode_flag = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let host_handle = host.handle();
    let pipe_name = config.pipe_name;

    {
        let menu_stop = Arc::clone(&stop_flag);
        let menu_host = host_handle.clone();
        let menu_pipe = pipe_name.clone();
        let menu_layout = Arc::clone(&layout_state);
        let menu_theme = Arc::clone(&theme_state);
        let menu_layout_path = layout_path.clone();
        let menu_edit_mode = Arc::clone(&edit_mode_flag);
        host.set_context_menu_handler(move |panel_id, action| match action {
            ContextMenuAction::ToggleEditMode => {
                let next = !menu_edit_mode.load(Ordering::SeqCst);
                menu_edit_mode.store(next, Ordering::SeqCst);
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(cfg) = menu_layout.lock() {
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = next;
                    }
                    menu_host.sync_panels(specs);
                }
                println!(
                    "[wlasma-session] Menú contextual: Modo Edición {}",
                    if next { "ACTIVADO" } else { "DESACTIVADO" }
                );
            }
            ContextMenuAction::ToggleClockCentered => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let info = cfg.panel(&panel_id).and_then(|p| {
                        for z in [ZoneId::Start, ZoneId::Center, ZoneId::End] {
                            if let Some(w) = p.zones.zone(z).iter().find(|w| w.kind == WidgetKind::Clock) {
                                return Some((w.id.clone(), z));
                            }
                        }
                        None
                    });
                    if let Some((wid, zone)) = info {
                        let target = if zone == ZoneId::Center { ZoneId::End } else { ZoneId::Center };
                        let _ = cfg.move_widget(&panel_id, &wid, target, None);
                        persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                        println!("[wlasma-session] Menú contextual: reloj en {panel_id} -> {target}");
                    }
                }
            }
            ContextMenuAction::ToggleTaskLabels => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let cur = cfg
                        .panel(&panel_id)
                        .and_then(|p| {
                            [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                .into_iter()
                                .flat_map(|z| p.zones.zone(z).iter())
                                .find(|w| w.kind == WidgetKind::TaskList)
                                .and_then(|w| w.task_list.as_ref())
                                .map(|o| o.show_labels)
                        })
                        .unwrap_or(true);
                    let _ = cfg.update_task_list_options(&panel_id, None, |o| o.show_labels = !cur);
                    persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                }
            }
            ContextMenuAction::ToggleTaskIcons => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let cur = cfg
                        .panel(&panel_id)
                        .and_then(|p| {
                            [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                .into_iter()
                                .flat_map(|z| p.zones.zone(z).iter())
                                .find(|w| w.kind == WidgetKind::TaskList)
                                .and_then(|w| w.task_list.as_ref())
                                .map(|o| o.show_icons)
                        })
                        .unwrap_or(true);
                    let _ = cfg.update_task_list_options(&panel_id, None, |o| o.show_icons = !cur);
                    persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                }
            }
            ContextMenuAction::ToggleTaskGroupByApp => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let cur = cfg
                        .panel(&panel_id)
                        .and_then(|p| {
                            [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                .into_iter()
                                .flat_map(|z| p.zones.zone(z).iter())
                                .find(|w| w.kind == WidgetKind::TaskList)
                                .and_then(|w| w.task_list.as_ref())
                                .map(|o| o.group_by_app)
                        })
                        .unwrap_or(true);
                    let _ = cfg.update_task_list_options(&panel_id, None, |o| o.group_by_app = !cur);
                    persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                }
            }
            ContextMenuAction::ToggleTaskShowPinned => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let cur = cfg
                        .panel(&panel_id)
                        .and_then(|p| {
                            [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                .into_iter()
                                .flat_map(|z| p.zones.zone(z).iter())
                                .find(|w| w.kind == WidgetKind::TaskList)
                                .and_then(|w| w.task_list.as_ref())
                                .map(|o| o.show_pinned)
                        })
                        .unwrap_or(true);
                    let _ = cfg.update_task_list_options(&panel_id, None, |o| o.show_pinned = !cur);
                    persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                }
            }
            ContextMenuAction::ToggleAutoHide => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let edit_now = menu_edit_mode.load(Ordering::SeqCst);
                if let Ok(mut cfg) = menu_layout.lock() {
                    let current = cfg
                        .panel(&panel_id)
                        .map(|p| p.visibility)
                        .unwrap_or(LayoutPanelVisibility::AlwaysVisible);
                    let next = match current {
                        LayoutPanelVisibility::AlwaysVisible => LayoutPanelVisibility::AutoHide,
                        LayoutPanelVisibility::AutoHide => LayoutPanelVisibility::AlwaysVisible,
                    };
                    if cfg.set_panel_visibility(&panel_id, next).is_ok() {
                        let _ = save_layout_atomic(&menu_layout_path, &cfg);
                        let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                        for spec in &mut specs {
                            spec.3.edit_mode = edit_now;
                        }
                        menu_host.sync_panels(specs);
                        println!(
                            "[wlasma-session] Menú contextual: {panel_id} -> visibility={next}"
                        );
                    }
                }
            }
            ContextMenuAction::ToggleDockMode => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let current = cfg.panel(&panel_id).map(|p| p.mode).unwrap_or(LayoutPanelMode::Bar);
                    let next = match current {
                        LayoutPanelMode::Bar => LayoutPanelMode::Dock,
                        LayoutPanelMode::Dock => LayoutPanelMode::Bar,
                    };
                    if cfg.set_panel_mode(&panel_id, next).is_ok() {
                        persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                        println!("[wlasma-session] Menú contextual: {panel_id} -> mode={next}");
                    }
                }
            }
            ContextMenuAction::CreateTopBar | ContextMenuAction::CreateBottomBar => {
                let edge = if action == ContextMenuAction::CreateTopBar {
                    AppBarEdge::Top
                } else {
                    AppBarEdge::Bottom
                };
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    let id = next_panel_id(&cfg);
                    let panel = new_panel_config(id.clone(), appbar_edge_to_layout(edge), LayoutPanelMode::Bar);
                    if cfg.add_panel(panel).is_ok() {
                        persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                        println!("[wlasma-session] Menú contextual: nueva barra creada id={id}, edge={edge}");
                    }
                }
            }
            ContextMenuAction::MoveToEdge(edge) => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let layout_edge = appbar_edge_to_layout(edge);
                if let Ok(mut cfg) = menu_layout.lock() {
                    if let Some(p) = cfg.panel_mut(&panel_id) {
                        p.edge = layout_edge;
                        persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                        println!(
                            "[wlasma-session] Menú contextual: {panel_id} movido a edge={edge}"
                        );
                    }
                }
            }
            ContextMenuAction::ToggleWidgetKind(kind_str) => {
                let target_kind = match kind_str.as_str() {
                    "launcher" => WidgetKind::Launcher,
                    "task_list" => WidgetKind::TaskList,
                    "search" => WidgetKind::Search,
                    "system_status" => WidgetKind::SystemStatus,
                    "clock" => WidgetKind::Clock,
                    "systray" => WidgetKind::Systray,
                    _ => return,
                };
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let edit_now = menu_edit_mode.load(Ordering::SeqCst);
                if let Ok(mut cfg) = menu_layout.lock() {
                    let existing_id = cfg.panel(&panel_id).and_then(|p| {
                        [ZoneId::Start, ZoneId::Center, ZoneId::End]
                            .into_iter()
                            .flat_map(|z| p.zones.zone(z).iter())
                            .find(|w| w.kind == target_kind)
                            .map(|w| w.id.clone())
                    });
                    if let Some(wid) = existing_id {
                        let _ = cfg.remove_widget(&panel_id, &wid);
                    } else {
                        let zone = match target_kind {
                            WidgetKind::Launcher | WidgetKind::Search | WidgetKind::TaskList => {
                                ZoneId::Start
                            }
                            _ => ZoneId::End,
                        };
                        let new_id = format!("{panel_id}-{kind_str}");
                        let mut w = WidgetConfig::new(new_id, target_kind);
                        if target_kind == WidgetKind::Launcher {
                            w.label = Some("Wlasma".to_string());
                        }
                        let _ = cfg.add_widget(&panel_id, zone, w);
                    }
                    if let Err(err) = save_layout_atomic(&menu_layout_path, &cfg) {
                        eprintln!("[wlasma-session] Error guardando layout: {err}");
                    }
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = edit_now;
                    }
                    menu_host.sync_panels(specs);
                }
            }
            ContextMenuAction::MoveClickedSlot { slot_id, zone } => {
                let Ok(target_zone) = zone.parse::<ZoneId>() else {
                    return;
                };
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let edit_now = menu_edit_mode.load(Ordering::SeqCst);
                if let Ok(mut cfg) = menu_layout.lock() {
                    let resolved_id = if slot_id.starts_with("task:") {
                        cfg.panel(&panel_id)
                            .and_then(|p| {
                                [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                    .into_iter()
                                    .flat_map(|z| p.zones.zone(z).iter())
                                    .find(|w| w.kind == WidgetKind::TaskList)
                                    .map(|w| w.id.clone())
                            })
                            .unwrap_or(slot_id)
                    } else {
                        slot_id
                    };
                    let _ = cfg.move_widget(&panel_id, &resolved_id, target_zone, None);
                    let _ = save_layout_atomic(&menu_layout_path, &cfg);
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = edit_now;
                    }
                    menu_host.sync_panels(specs);
                }
            }
            ContextMenuAction::RemoveClickedSlot { slot_id } => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let edit_now = menu_edit_mode.load(Ordering::SeqCst);
                if let Ok(mut cfg) = menu_layout.lock() {
                    let resolved_id = if slot_id.starts_with("task:") {
                        cfg.panel(&panel_id)
                            .and_then(|p| {
                                [ZoneId::Start, ZoneId::Center, ZoneId::End]
                                    .into_iter()
                                    .flat_map(|z| p.zones.zone(z).iter())
                                    .find(|w| w.kind == WidgetKind::TaskList)
                                    .map(|w| w.id.clone())
                            })
                            .unwrap_or(slot_id)
                    } else {
                        slot_id
                    };
                    let _ = cfg.remove_widget(&panel_id, &resolved_id);
                    let _ = save_layout_atomic(&menu_layout_path, &cfg);
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = edit_now;
                    }
                    menu_host.sync_panels(specs);
                }
            }
            ContextMenuAction::ResetToNativeBar => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                let edit_now = menu_edit_mode.load(Ordering::SeqCst);
                let mut new_cfg = build_native_bar_layout();
                new_cfg.theme.package_path = ts.theme_path.clone();
                new_cfg.theme.profile_override = ts.profile_override.map(|p| p.to_string());
                if let Ok(mut cfg) = menu_layout.lock() {
                    *cfg = new_cfg;
                    let _ = save_layout_atomic(&menu_layout_path, &cfg);
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = edit_now;
                    }
                    menu_host.sync_panels(specs);
                    println!("[wlasma-session] Menú contextual: restablecido a Barra nativa (abajo)");
                }
            }
            ContextMenuAction::CloseThisPanel => {
                let ts = menu_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                    theme_path: None,
                    profile_override: None,
                });
                if let Ok(mut cfg) = menu_layout.lock() {
                    if cfg.remove_panel(&panel_id).is_ok() {
                        persist_and_sync_layout(&menu_layout_path, &cfg, &ts, &menu_host, screen_w);
                        println!("[wlasma-session] Menú contextual: panel {panel_id} cerrado");
                    }
                }
            }
            ContextMenuAction::RestoreTaskbarAndExit => {
                println!(
                    "[wlasma-session] Menú contextual: Restaurar taskbar y salir solicitado."
                );
                menu_stop.store(true, Ordering::SeqCst);
                menu_host.request_shutdown();
                wake_named_pipe(&menu_pipe);
            }
        });
    }

    {
        let drag_layout = Arc::clone(&layout_state);
        let drag_theme = Arc::clone(&theme_state);
        let drag_host = host_handle.clone();
        let drag_layout_path = layout_path.clone();
        let drag_edit_mode = Arc::clone(&edit_mode_flag);
        host.set_edge_drag_handler(move |panel_id, edge, commit| {
            let ts = drag_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let edit_now = drag_edit_mode.load(Ordering::SeqCst);
            let layout_edge = appbar_edge_to_layout(edge);
            if let Ok(mut cfg) = drag_layout.lock() {
                if let Some(p) = cfg.panel_mut(&panel_id) {
                    p.edge = layout_edge;
                    if commit {
                        let _ = save_layout_atomic(&drag_layout_path, &cfg);
                        println!(
                            "[wlasma-session] Arrastre completado: {panel_id} -> edge={edge} (guardado)"
                        );
                    }
                    let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                    for spec in &mut specs {
                        spec.3.edit_mode = edit_now;
                    }
                    drag_host.sync_panels(specs);
                }
            }
        });
    }

    {
        let watch_windows = Arc::clone(&live_windows);
        let watch_layout = Arc::clone(&layout_state);
        let watch_theme = Arc::clone(&theme_state);
        let watch_host = host_handle.clone();
        let watch_edit_mode = Arc::clone(&edit_mode_flag);
        host.set_windows_changed_handler(move || {
            let fresh = native_to_snapshots();
            if let Ok(mut guard) = watch_windows.lock() {
                *guard = fresh;
            }
            let ts = watch_theme.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
                theme_path: None,
                profile_override: None,
            });
            let edit_now = watch_edit_mode.load(Ordering::SeqCst);
            if let Ok(cfg) = watch_layout.lock() {
                let mut specs = build_all_panel_specs(&cfg, &ts, screen_w);
                for spec in &mut specs {
                    spec.3.edit_mode = edit_now;
                }
                watch_host.sync_panels(specs);
            }
        });
    }

    {
        let click_layout = Arc::clone(&layout_state);
        host.set_slot_click_handler(move |panel_id, slot_id| {
            if let Some(raw_hwnd) = slot_id.strip_prefix("task:hwnd:") {
                if let Ok(hwnd) = raw_hwnd.parse::<isize>() {
                    activate_or_toggle_window(hwnd);
                }
            } else if let Some(pin_id) = slot_id.strip_prefix("task:pin:") {
                let target = click_layout.lock().ok().and_then(|cfg| {
                    cfg.effective_pinned_apps(&panel_id, None)
                        .and_then(|pins| pins.iter().find(|p| p.id == pin_id))
                        .map(|p| p.target.clone())
                });
                if let Some(target) = target {
                    let _ = wlasma_win32::launch_app(&target);
                }
            }
        });
    }

    {
        let ts = theme_state.lock().ok().map(|g| g.clone()).unwrap_or(ActiveThemeState {
            theme_path: None,
            profile_override: None,
        });
        let specs = build_all_panel_specs(&initial_layout, &ts, screen_w);
        host.sync_panels_sync(specs);
    }

    if let Ok(wa) = get_system_workarea() {
        println!("[wlasma-session] Workarea real confirmado por Windows: {wa}");
    }
    println!("[wlasma-session] Named Pipe IPC escuchando en: {pipe_name}");
    println!("[wlasma-session] Usa `wlasma-ctl shutdown`, clic derecho o Ctrl+C para salir limpiamente.");

    {
        let ctrlc_stop = Arc::clone(&stop_flag);
        let ctrlc_host = host_handle.clone();
        let ctrlc_pipe = pipe_name.clone();
        let ctrlc_guard = Arc::clone(&shared_guard);
        if let Err(err) = ctrlc::set_handler(move || {
            eprintln!("\n[wlasma-session] Señal de cierre recibida (Ctrl+C / cierre de consola). Restaurando...");
            ctrlc_stop.store(true, Ordering::SeqCst);
            ctrlc_host.request_shutdown();
            wake_named_pipe(&ctrlc_pipe);
            if let Ok(mut slot) = ctrlc_guard.lock() {
                if let Some(mut guard) = slot.take() {
                    if let Some((restored_wa, summary)) = guard.restore_now() {
                        if let Some(rect) = restored_wa {
                            eprintln!("[wlasma-session] Workarea original restaurado: {rect}");
                        }
                        eprintln!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
                    }
                }
            }
        }) {
            eprintln!("[wlasma-session] Error al instalar el manejador Ctrl+C: {err}");
            return ExitCode::FAILURE;
        }
    }

    let server_pipe = pipe_name.clone();
    let server_stop = Arc::clone(&stop_flag);
    let server_host = host_handle.clone();
    let server_layout = Arc::clone(&layout_state);
    let server_theme = Arc::clone(&theme_state);
    let server_layout_path = layout_path.clone();
    let ipc_thread = match thread::Builder::new()
        .name("wlasma-ipc-server".to_string())
        .spawn(move || {
            let handler_stop = Arc::clone(&server_stop);
            if let Err(err) = serve_named_pipe(&server_pipe, server_stop, move |line| {
                handle_ipc_line(
                    line,
                    screen_w,
                    &handler_stop,
                    &server_host,
                    &server_theme,
                    &server_layout,
                    &server_layout_path,
                )
            }) {
                eprintln!("[wlasma-session] Error en servidor Named Pipe: {err}");
            }
        }) {
        Ok(handle) => handle,
        Err(err) => {
            eprintln!("[wlasma-session] No se pudo iniciar el hilo IPC: {err}");
            return ExitCode::FAILURE;
        }
    };

    let loop_result = host.run_until_shutdown();

    stop_flag.store(true, Ordering::SeqCst);
    wake_named_pipe(&pipe_name);
    let _ = ipc_thread.join();

    drop(host);

    if let Ok(mut slot) = shared_guard.lock() {
        if let Some(mut guard) = slot.take() {
            if let Some((restored_wa, summary)) = guard.restore_now() {
                if let Some(rect) = restored_wa {
                    println!("[wlasma-session] Workarea original restaurado: {rect}");
                }
                println!("[wlasma-session] Barra de tareas nativa restaurada ({summary}).");
            }
        }
    }

    match loop_result {
        Ok(()) => {
            println!("[wlasma-session] Workarea liberado y servidor IPC detenido. Salida limpia.");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("[wlasma-session] Workarea liberado tras error en bucle de mensajes: {err}");
            ExitCode::FAILURE
        }
    }
}
