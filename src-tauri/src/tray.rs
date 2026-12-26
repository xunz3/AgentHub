//! System tray icon, context menu, popover positioning, and window helpers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::image::Image;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Rect, WebviewWindow};

pub const TRAY_ID: &str = "agent-hub-tray";

const MENU_SHOW_MAIN: &str = "show_main";
const MENU_REFRESH: &str = "refresh";
const MENU_QUIT: &str = "quit";

const POPOVER_FALLBACK_WIDTH: f64 = 380.0;
const POPOVER_FALLBACK_HEIGHT: f64 = 520.0;
const POPOVER_MARGIN_LOGICAL: f64 = 8.0;
const FOCUS_HIDE_DEBOUNCE_MS: u64 = 250;

static LAST_FOCUS_HIDE_MS: AtomicU64 = AtomicU64::new(0);

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Record that the tray popover was just hidden due to focus loss so an immediate
/// left-click on the tray icon does not bounce it right back open on macOS.
pub fn mark_tray_hidden_by_blur() {
    LAST_FOCUS_HIDE_MS.store(now_epoch_ms(), Ordering::SeqCst);
}

/// Build and register the system tray icon, right-click menu, and left-click popover toggle.
pub fn init_tray(app: &AppHandle) -> tauri::Result<()> {
    let icon = Image::from_bytes(include_bytes!("../icons/tray-icon.png"))?;

    let show_main_item = MenuItemBuilder::with_id(MENU_SHOW_MAIN, "打开主看板").build(app)?;
    let refresh_item = MenuItemBuilder::with_id(MENU_REFRESH, "立即刷新").build(app)?;
    let quit_item = MenuItemBuilder::with_id(MENU_QUIT, "退出 Agent Hub").build(app)?;

    let menu = MenuBuilder::new(app)
        .item(&show_main_item)
        .item(&refresh_item)
        .separator()
        .item(&quit_item)
        .build()?;

    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Agent Hub · Idle")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW_MAIN => {
                let _ = show_main_window(app);
            }
            MENU_REFRESH => {
                crate::trigger_refresh(app.clone());
            }
            MENU_QUIT => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                toggle_popover(tray.app_handle(), Some(rect));
            }
        });

    #[cfg(target_os = "macos")]
    let builder = builder.icon_templated(icon);

    #[cfg(not(target_os = "macos"))]
    let builder = builder.icon(icon);

    builder.build(app)?;
    Ok(())
}

/// Update tray icon tooltip (and macOS menu bar title badge) with live running count.
pub fn update_tray_badge(app: &AppHandle, running_count: u32) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };

    let tooltip = if running_count > 0 {
        format!("Agent Hub · {running_count} active")
    } else {
        "Agent Hub · Idle".to_string()
    };
    let _ = tray.set_tooltip(Some(&tooltip));

    #[cfg(target_os = "macos")]
    {
        let title = if running_count > 0 {
            format!(" ⚡{running_count}")
        } else {
            String::new()
        };
        let _ = tray.set_title(Some(&title));
    }
}

/// Hide the tray popover and bring the main dashboard window to front.
pub fn show_main_window(app: &AppHandle) -> Result<(), String> {
    if let Some(tray_win) = app.get_webview_window("tray") {
        let _ = tray_win.hide();
    }
    if let Some(main_win) = app.get_webview_window("main") {
        main_win.show().map_err(|e| e.to_string())?;
        let _ = main_win.unminimize();
        main_win.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Both entry points share the same panel and focus-loss behavior.
#[tauri::command]
pub fn toggle_orb_popover(app: AppHandle) {
    toggle_popover(&app, None);
}

fn toggle_popover(app: &AppHandle, rect: Option<Rect>) {
    let Some(tray_win) = app.get_webview_window("tray") else {
        return;
    };

    if tray_win.is_visible().unwrap_or(false) {
        let _ = tray_win.hide();
        return;
    }

    // If the popover just auto-hid because clicking the menu bar icon stole focus,
    // treat this click as closing the popover rather than immediately re-opening it.
    let last_blur = LAST_FOCUS_HIDE_MS.load(Ordering::SeqCst);
    if now_epoch_ms().saturating_sub(last_blur) < FOCUS_HIDE_DEBOUNCE_MS {
        LAST_FOCUS_HIDE_MS.store(0, Ordering::SeqCst);
        return;
    }

    if let Some(rect) = rect {
        position_popover_near_tray(&tray_win, rect);
    } else if let Some(orb) = app.get_webview_window("orb") {
        if let Err(error) = position_popover_near_orb(&tray_win, &orb) {
            eprintln!("[agent-hub] could not position orb panel: {error}");
            let _ = tray_win.center();
        }
    } else {
        return;
    }
    let _ = tray_win.show();
    let _ = tray_win.set_focus();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MonitorBounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// Pure positioning helper for the tray popover window.
///
/// - When the tray icon rect is degenerate (`0,0,0,0`, common on Linux Wayland/AppIndicator),
///   places the popover at the top-right (within `margin`) of the monitor instead of `(0, 0)`.
/// - Otherwise centers horizontally below the icon (or above when the icon sits in the lower half
///   of the monitor, such as bottom panels) and clamps within monitor bounds.
fn compute_popover_position(
    icon_pos: PhysicalPosition<i32>,
    icon_size: PhysicalSize<u32>,
    win_size: PhysicalSize<u32>,
    monitor: Option<MonitorBounds>,
    margin: i32,
) -> PhysicalPosition<i32> {
    let win_w = win_size.width as i32;
    let win_h = win_size.height as i32;
    let is_degenerate =
        icon_size.width == 0 && icon_size.height == 0 && icon_pos.x == 0 && icon_pos.y == 0;

    if is_degenerate {
        return match monitor {
            Some(mon) => {
                let mon_left = mon.x;
                let mon_top = mon.y;
                let mon_right = mon_left + mon.width as i32;
                let mon_bottom = mon_top + mon.height as i32;

                let min_x = mon_left + margin;
                let max_x = (mon_right - win_w - margin).max(min_x);
                let min_y = mon_top + margin;
                let max_y = (mon_bottom - win_h - margin).max(min_y);

                let x = (mon_right - win_w - margin).clamp(min_x, max_x);
                let y = (mon_top + margin).clamp(min_y, max_y);
                PhysicalPosition::new(x, y)
            }
            None => PhysicalPosition::new(margin, margin),
        };
    }

    let mut x = icon_pos.x + (icon_size.width as i32 / 2) - (win_w / 2);
    let mut y = icon_pos.y + icon_size.height as i32 + margin;

    if let Some(mon) = monitor {
        let mon_left = mon.x;
        let mon_top = mon.y;
        let mon_right = mon_left + mon.width as i32;
        let mon_bottom = mon_top + mon.height as i32;

        // On panels positioned at the bottom of the screen, place popover above the icon.
        let mon_mid_y = mon_top + (mon.height as i32 / 2);
        if icon_pos.y > mon_mid_y {
            y = icon_pos.y - win_h - margin;
        }

        let min_x = mon_left + margin;
        let max_x = (mon_right - win_w - margin).max(min_x);
        x = x.clamp(min_x, max_x);

        let min_y = mon_top + margin;
        let max_y = (mon_bottom - win_h - margin).max(min_y);
        y = y.clamp(min_y, max_y);
    }

    PhysicalPosition::new(x, y)
}

/// Position the tray popover centered below (or above on bottom panels) the tray icon,
/// clamped within the containing monitor bounds.
fn position_popover_near_tray(tray_win: &WebviewWindow, rect: Rect) {
    let default_scale = tray_win.scale_factor().unwrap_or(1.0);
    let approx_pos = rect.position.to_physical::<i32>(default_scale);
    let approx_size = rect.size.to_physical::<u32>(default_scale);
    let is_approx_degenerate =
        approx_pos.x == 0 && approx_pos.y == 0 && approx_size.width == 0 && approx_size.height == 0;

    // Find the monitor containing the tray icon (skipping hit-test for degenerate 0,0,0,0 rects
    // common on Wayland/AppIndicator), falling back to current/primary monitor.
    let monitor = if is_approx_degenerate {
        tray_win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| tray_win.primary_monitor().ok().flatten())
    } else {
        tray_win
            .available_monitors()
            .ok()
            .and_then(|monitors| {
                monitors.into_iter().find(|m| {
                    let m_pos = m.position();
                    let m_size = m.size();
                    approx_pos.x >= m_pos.x
                        && approx_pos.x <= m_pos.x + m_size.width as i32
                        && approx_pos.y >= m_pos.y
                        && approx_pos.y <= m_pos.y + m_size.height as i32
                })
            })
            .or_else(|| tray_win.current_monitor().ok().flatten())
            .or_else(|| tray_win.primary_monitor().ok().flatten())
    };

    let scale = monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .unwrap_or(default_scale);

    let icon_pos = rect.position.to_physical::<i32>(scale);
    let icon_size = rect.size.to_physical::<u32>(scale);

    let margin = (POPOVER_MARGIN_LOGICAL * scale).round() as i32;
    let bounds = monitor.as_ref().map(|m| {
        // macOS shares the panel with the orb. Use the destination display's
        // usable rectangle even if the panel last opened on another display.
        #[cfg(target_os = "macos")]
        let (pos, size) = (&m.work_area().position, &m.work_area().size);
        #[cfg(not(target_os = "macos"))]
        let (pos, size) = (m.position(), m.size());
        MonitorBounds {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
        }
    });

    let preferred =
        LogicalSize::new(POPOVER_FALLBACK_WIDTH, POPOVER_FALLBACK_HEIGHT).to_physical(scale);
    #[cfg(target_os = "macos")]
    let win_size = {
        // An orb click on a cramped display may have shrunk the shared window.
        // Always start from its preferred size when returning to the tray.
        let size = bounds.map_or(preferred, |area| fit_panel(preferred, area, margin));
        let _ = tray_win.set_size(size.to_logical::<f64>(scale));
        size
    };
    #[cfg(not(target_os = "macos"))]
    let win_size = tray_win
        .outer_size()
        .ok()
        .filter(|s| s.width > 0 && s.height > 0)
        .unwrap_or(preferred);

    let target = compute_popover_position(icon_pos, icon_size, win_size, bounds, margin);
    #[cfg(target_os = "macos")]
    let _ = tray_win.set_position(target.to_logical::<f64>(scale));
    #[cfg(not(target_os = "macos"))]
    let _ = tray_win.set_position(tauri::Position::Physical(target));
}

/// Keep the window itself inside the usable area. Clamping only its origin
/// leaves the footer behind the Dock on short displays.
fn fit_panel(preferred: PhysicalSize<u32>, area: MonitorBounds, margin: i32) -> PhysicalSize<u32> {
    let inset = 2 * margin as u32;
    PhysicalSize::new(
        preferred.width.min(area.width.saturating_sub(inset).max(1)),
        preferred
            .height
            .min(area.height.saturating_sub(inset).max(1)),
    )
}

/// Choose the wider side in the destination monitor's physical coordinates.
/// Return both dimensions and position so a narrowed panel never covers the orb.
fn orb_panel_layout(
    orb: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    preferred: PhysicalSize<u32>,
    area: MonitorBounds,
    margin: i32,
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    let left = area.x + margin;
    let top = area.y + margin;
    let right = area.x + area.width as i32 - margin;
    let bottom = area.y + area.height as i32 - margin;
    let mut panel = fit_panel(preferred, area, margin);
    let before = orb.x - left - margin;
    let after = right - (orb.x + size.width as i32) - margin;
    panel.width = panel.width.min(before.max(after).max(1) as u32);
    let width = panel.width as i32;
    let height = panel.height as i32;
    let x = if before > after {
        orb.x - width - margin
    } else {
        orb.x + size.width as i32 + margin
    };
    let y = orb.y + (size.height as i32 - height) / 2;
    let position = PhysicalPosition::new(
        x.clamp(left, (right - width).max(left)),
        y.clamp(top, (bottom - height).max(top)),
    );
    (position, panel)
}

fn position_popover_near_orb(panel: &WebviewWindow, orb: &WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = orb.current_monitor()?.or(orb.primary_monitor()?) else {
        return panel.center();
    };
    // The hidden panel can still be on a display with a different scale factor.
    // Convert via logical points and use the orb display's menu/Dock-safe area.
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let preferred = LogicalSize::new(POPOVER_FALLBACK_WIDTH, POPOVER_FALLBACK_HEIGHT);
    let (target, size) = orb_panel_layout(
        orb.outer_position()?,
        orb.outer_size()?,
        preferred.to_physical(scale),
        MonitorBounds {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width,
            height: work.size.height,
        },
        (POPOVER_MARGIN_LOGICAL * scale).round() as i32,
    );
    panel.set_size(size.to_logical::<f64>(scale))?;
    panel.set_position(target.to_logical::<f64>(scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hd_monitor() -> MonitorBounds {
        MonitorBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }
    }

    #[test]
    fn orb_opens_inward_and_avoids_menu_bar_and_dock() {
        let work = MonitorBounds {
            x: 0,
            y: 38,
            width: 1440,
            height: 800,
        };
        let at = |x, y| {
            orb_panel_layout(
                PhysicalPosition::new(x, y),
                PhysicalSize::new(76, 76),
                PhysicalSize::new(380, 520),
                work,
                8,
            )
            .0
        };
        assert_eq!(at(10, 38), PhysicalPosition::new(94, 46));
        assert_eq!(at(1350, 760), PhysicalPosition::new(962, 310));
        assert_eq!(at(1200, 400), PhysicalPosition::new(812, 178));
    }

    #[test]
    fn orb_handles_retina_display_left_of_primary_and_small_work_areas() {
        let mut work = MonitorBounds {
            x: -2880,
            y: 76,
            width: 2880,
            height: 1600,
        };
        let orb = PhysicalPosition::new(-180, 80);
        let size = PhysicalSize::new(152, 152);
        let panel = PhysicalSize::new(760, 1040);
        assert_eq!(
            orb_panel_layout(orb, size, panel, work, 16),
            (PhysicalPosition::new(-956, 92), panel)
        );
        work.width = 700;
        work.height = 900;
        assert_eq!(
            orb_panel_layout(orb, size, panel, work, 16),
            (
                PhysicalPosition::new(-2864, 92),
                PhysicalSize::new(668, 868)
            )
        );
    }

    #[test]
    fn orb_layout_fits_short_displays_and_restores_full_size_at_the_edge() {
        let preferred = PhysicalSize::new(380, 520);
        let work = MonitorBounds {
            x: 0,
            y: 32,
            width: 700,
            height: 475,
        };
        let orb = PhysicalSize::new(76, 76);
        let at = |x| orb_panel_layout(PhysicalPosition::new(x, 200), orb, preferred, work, 8);
        // A centered orb leaves only 296 points on either side after margins.
        assert_eq!(
            at(312),
            (PhysicalPosition::new(396, 40), PhysicalSize::new(296, 459))
        );
        assert_eq!(
            at(624),
            (PhysicalPosition::new(236, 40), PhysicalSize::new(380, 459))
        );
        assert_eq!(fit_panel(preferred, hd_monitor(), 8), preferred);
    }

    #[test]
    fn orb_panel_never_overlaps_the_button_or_crosses_the_work_area() {
        for scale in [1, 2] {
            for (w, h) in [(700, 475), (800, 575), (1440, 800), (1080, 1810)] {
                let area = MonitorBounds {
                    x: -w * scale,
                    y: 38 * scale,
                    width: (w * scale) as u32,
                    height: (h * scale) as u32,
                };
                let margin = 8 * scale;
                let side = 76 * scale;
                let button = PhysicalSize::new(side as u32, side as u32);
                let preferred = PhysicalSize::new(380 * scale as u32, 520 * scale as u32);
                for x in (area.x..=-side).step_by(17) {
                    for y in (area.y..=area.y + h * scale - side).step_by(23) {
                        let (pos, panel) = orb_panel_layout(
                            PhysicalPosition::new(x, y),
                            button,
                            preferred,
                            area,
                            margin,
                        );
                        let right = pos.x + panel.width as i32;
                        assert!(pos.x >= area.x + margin && right <= -margin);
                        assert!(
                            pos.y >= area.y + margin
                                && pos.y + panel.height as i32 <= area.y + h * scale - margin
                        );
                        assert!(right + margin <= x || pos.x >= x + side + margin);
                    }
                }
            }
        }
    }

    #[test]
    fn positions_below_top_bar_icon_centered() {
        let pos = compute_popover_position(
            PhysicalPosition::new(1000, 0),
            PhysicalSize::new(24, 24),
            PhysicalSize::new(380, 520),
            Some(hd_monitor()),
            8,
        );
        // Center of icon = 1012; popover left = 1012 - 190 = 822; y = 24 + 8 = 32.
        assert_eq!(pos, PhysicalPosition::new(822, 32));
    }

    #[test]
    fn positions_above_bottom_panel_icon() {
        let pos = compute_popover_position(
            PhysicalPosition::new(1500, 1040),
            PhysicalSize::new(28, 36),
            PhysicalSize::new(380, 520),
            Some(hd_monitor()),
            8,
        );
        // Center of icon = 1514; x = 1514 - 190 = 1324; y = 1040 - 520 - 8 = 512.
        assert_eq!(pos, PhysicalPosition::new(1324, 512));
    }

    #[test]
    fn falls_back_to_top_right_for_degenerate_zero_rect() {
        let pos = compute_popover_position(
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(0, 0),
            PhysicalSize::new(380, 520),
            Some(hd_monitor()),
            16,
        );
        // Top-right within margin: x = 1920 - 380 - 16 = 1524; y = 0 + 16 = 16.
        assert_eq!(pos, PhysicalPosition::new(1524, 16));

        // Secondary monitor with non-zero origin.
        let secondary = MonitorBounds {
            x: 1920,
            y: 100,
            width: 1280,
            height: 720,
        };
        let pos_secondary = compute_popover_position(
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(0, 0),
            PhysicalSize::new(380, 520),
            Some(secondary),
            12,
        );
        assert_eq!(pos_secondary, PhysicalPosition::new(2808, 112));
    }

    #[test]
    fn falls_back_safely_for_degenerate_zero_rect_without_monitor() {
        let pos = compute_popover_position(
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(0, 0),
            PhysicalSize::new(380, 520),
            None,
            8,
        );
        assert_eq!(pos, PhysicalPosition::new(8, 8));
    }

    #[test]
    fn clamps_popover_to_monitor_bounds() {
        // Right edge overflow on top bar.
        let right = compute_popover_position(
            PhysicalPosition::new(1900, 0),
            PhysicalSize::new(24, 24),
            PhysicalSize::new(380, 520),
            Some(hd_monitor()),
            8,
        );
        assert_eq!(right, PhysicalPosition::new(1532, 32));

        // Left edge overflow on top bar.
        let left = compute_popover_position(
            PhysicalPosition::new(4, 0),
            PhysicalSize::new(24, 24),
            PhysicalSize::new(380, 520),
            Some(hd_monitor()),
            8,
        );
        assert_eq!(left, PhysicalPosition::new(8, 32));

        // Tiny monitor smaller than popover clamps to (mon_left + margin, mon_top + margin).
        let tiny = MonitorBounds {
            x: 50,
            y: 60,
            width: 300,
            height: 400,
        };
        let clamped_tiny = compute_popover_position(
            PhysicalPosition::new(0, 0),
            PhysicalSize::new(0, 0),
            PhysicalSize::new(380, 520),
            Some(tiny),
            8,
        );
        assert_eq!(clamped_tiny, PhysicalPosition::new(58, 68));
    }
}
