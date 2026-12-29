//! Opt-in macOS integration check. Run on a graphical desktop after npm run build:
//! cargo run -p agent-hub --release --features tauri/custom-protocol --example orb_follow
//! No external input is synthesized. Only this test app's own windows move.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use agent_hub_lib::{create_desktop_orb, handle_window_event, tray};
    use std::io::Write;

    // Record startup before entering AppKit. In headless shells even creating
    // the application can block, before setup or any Tauri callback runs.
    let mut log = std::fs::File::create(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../target/orb-follow.log"
    ))
    .expect("cannot create orb test log");
    writeln!(log, "Starting native orb check").unwrap();
    let mut watchdog_log = log.try_clone().unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(20));
        let message = "Native orb check timed out. Run in a macOS graphical session.";
        let _ = writeln!(watchdog_log, "{message}");
        eprintln!("{message}");
        std::process::exit(124);
    });

    // Keep the probe independent of the production application's web storage,
    // provider credentials, menu-bar icon, and background snapshot collector.
    let mut context = agent_hub_lib::desktop_context();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "com.agenthub.orbcheck".into();
    tauri::Builder::default()
        .on_window_event(handle_window_event)
        .invoke_handler(tauri::generate_handler![
            tray::resize_orb_panel,
            get_running_count,
            get_cached_snapshot
        ])
        .setup(move |app| {
            writeln!(log, "AppKit ready")?;
            let orb = create_desktop_orb(app.handle())?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                // Screens and webviews need the main event loop to stay responsive.
                let result = check(&orb, &mut log);
                let _ = writeln!(log, "{result:?}");
                eprintln!("{result:?}");
                handle.exit(i32::from(result.is_err()));
            });
            Ok(())
        })
        .run(context)
        .expect("could not start native orb check");
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn get_running_count() -> u32 {
    0
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn get_cached_snapshot() -> serde_json::Value {
    serde_json::json!({"runningCount":0,"quotas":[],"sessions":[],"collectedAt":"2026-01-01T00:00:00Z"})
}

#[cfg(target_os = "macos")]
fn check(
    orb: &tauri::WebviewWindow,
    log: &mut std::fs::File,
) -> Result<(), Box<dyn std::error::Error>> {
    use agent_hub_lib::tray::toggle_orb_popover;
    use std::{io::Write, thread::sleep, time::Duration};
    use tauri::{LogicalPosition, Manager};

    let app = orb.app_handle();
    for _ in 0..100 {
        if orb.is_visible()? {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    if !orb.is_visible()? || app.get_webview_window("orb-panel").is_some() {
        return Err("the orb did not start collapsed".into());
    }
    let monitor = orb.current_monitor()?.ok_or("no display")?;
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let origin = work.position.to_logical::<f64>(scale);
    let bounds = work.size.to_logical::<f64>(scale);
    let right = bounds.width - 76.0;
    let bottom = bounds.height - 76.0;
    let place = |x: f64, y: f64| orb.set_position(LogicalPosition::new(origin.x + x, origin.y + y));
    writeln!(log, "work area {work:?}, scale {scale}")?;
    place(16., bottom / 2.)?;
    toggle_orb_popover(app.clone())?;
    let panel = app.get_webview_window("orb-panel").ok_or("missing panel")?;
    sleep(Duration::from_millis(500));

    // Check actual AppKit frames rather than calling the placement helper.
    // Allow a single logical point of rounding on non-Retina displays.
    let verify = |log: &mut std::fs::File, left: bool| -> Result<(), Box<dyn std::error::Error>> {
        let o = orb.outer_position()?.to_logical::<f64>(scale);
        let p = panel.outer_position()?.to_logical::<f64>(scale);
        let size = panel.outer_size()?.to_logical::<f64>(scale);
        let gap = if left {
            o.x - p.x - size.width
        } else {
            p.x - o.x - 76.
        };
        let center_y = (o.y + 38. - size.height / 2.)
            .clamp(origin.y + 8., origin.y + bounds.height - 8. - size.height);
        writeln!(
            log,
            "orb {o:?} panel {p:?} size {size:?} gap {gap} visible {}",
            panel.is_visible()?
        )?;
        if !panel.is_visible()?
            || (gap - 8.).abs() > 1.
            || (p.y - center_y).abs() > 1.
            || p.x < origin.x
            || p.x + size.width > origin.x + bounds.width
        {
            return Err("window attachment or edge correction failed".into());
        }
        Ok(())
    };
    verify(log, false)?;
    // Cross the midpoint in both directions, then approach the menu bar
    // and Dock. The side should change only when space runs out.
    for reverse in [false, true] {
        for step in 0..=20 {
            let t = step as f64 / 20.;
            let x = if reverse { right * (1. - t) } else { right * t };
            let y = if reverse {
                bottom * t
            } else {
                bottom * (1. - t)
            };
            place(x.round(), y.round())?;
            sleep(Duration::from_millis(65));
            let flipped = if reverse {
                x.round() < 264.
            } else {
                right - x.round() < 264.
            };
            verify(log, reverse != flipped)?;
        }
    }
    toggle_orb_popover(app.clone())?;
    place(right - 20., bottom / 2.)?;
    sleep(Duration::from_millis(100));
    if panel.is_visible()? {
        return Err("moving a collapsed orb reopened its panel".into());
    }
    toggle_orb_popover(app.clone())?;
    sleep(Duration::from_millis(100));
    verify(log, true)?;
    Ok(())
}
