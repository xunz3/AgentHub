//! Opt-in macOS/Windows integration check. Run on a graphical desktop after npm run build:
//! cargo run -p agent-hub --release --features tauri/custom-protocol --example orb_follow
//! No external input is synthesized. Only this test app's own windows move.

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {}

#[cfg(any(target_os = "macos", windows))]
fn main() {
    use agent_hub_lib::{create_desktop_orb, handle_window_event, tray};
    use std::io::Write;

    // Record startup before entering the event loop. In headless shells even creating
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
        let message = "Native orb check timed out. Run in a graphical session.";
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
            tray::set_orb_visible,
            tray::toggle_orb_popover,
            tray::resize_orb_panel,
            get_running_count,
            get_cached_snapshot
        ])
        .setup(move |app| {
            writeln!(log, "Desktop ready")?;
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

#[cfg(any(target_os = "macos", windows))]
#[tauri::command]
fn get_running_count() -> u32 {
    0
}

#[cfg(any(target_os = "macos", windows))]
#[tauri::command]
fn get_cached_snapshot() -> agent_hub_lib::models::DashboardSnapshot {
    agent_hub_lib::models::DashboardSnapshot {
        running_count: 0,
        quotas: vec![],
        sessions: vec![],
        collected_at: "2026-01-01T00:00:00Z".into(),
    }
}

#[cfg(any(target_os = "macos", windows))]
fn long_snapshot() -> agent_hub_lib::models::DashboardSnapshot {
    use agent_hub_lib::models::{AgentQuotaSummary, QuotaKind, QuotaStatus, QuotaWindow};
    let mut snapshot = get_cached_snapshot();
    snapshot.quotas.push(AgentQuotaSummary {
        agent_id: "test".into(),
        display_name: "Test".into(),
        kind: QuotaKind::CodingPlan,
        plan_name: None,
        status: QuotaStatus::Ok,
        status_message: None,
        windows: (0..10)
            .map(|i| QuotaWindow {
                label: format!("Model {i} · 5h"),
                used_percent: 25.,
                window_minutes: 300,
                resets_at: None,
            })
            .collect(),
        balance: None,
        activity: None,
        updated_at: snapshot.collected_at.clone(),
    });
    snapshot
}

#[cfg(any(target_os = "macos", windows))]
fn check(
    orb: &tauri::WebviewWindow,
    log: &mut std::fs::File,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::{io::Write, thread::sleep, time::Duration};
    use tauri::{Emitter, LogicalPosition, Manager};

    let app = orb.app_handle();
    let wait_for = |test: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if test() {
                return true;
            }
            sleep(Duration::from_millis(50));
        }
        false
    };
    if !wait_for(&|| orb.is_visible().unwrap_or(false))
        || app.get_webview_window("orb-panel").is_some()
    {
        return Err("the orb did not start collapsed".into());
    }
    // Exercise the actual WebView -> command path, including lazy creation.
    // Direct Rust calls cannot catch a synchronous WebView2 IPC deadlock.
    let click = || orb.eval("document.querySelector('.desktop-orb').click()");
    let visible = || {
        app.get_webview_window("orb-panel")
            .is_some_and(|p| p.is_visible().unwrap_or(false))
    };
    let monitor = orb.current_monitor()?.ok_or("no display")?;
    let scale = monitor.scale_factor();
    let button = orb.outer_size()?.to_logical::<f64>(scale);
    writeln!(log, "orb size {button:?}")?;
    if (button.width - 76.).abs() > 1. || (button.height - 76.).abs() > 1. {
        return Err("unexpected native orb size".into());
    }
    let work = monitor.work_area();
    let origin = work.position.to_logical::<f64>(scale);
    let bounds = work.size.to_logical::<f64>(scale);
    let right = bounds.width - 76.0;
    let bottom = bounds.height - 76.0;
    let place = |x: f64, y: f64| orb.set_position(LogicalPosition::new(origin.x + x, origin.y + y));
    writeln!(log, "work area {work:?}, scale {scale}")?;
    place(16., bottom / 2.)?;
    click()?;
    if !wait_for(&visible) {
        writeln!(
            log,
            "panel created: {}",
            app.get_webview_window("orb-panel").is_some()
        )?;
        return Err("the first click did not open the panel".into());
    }
    let panel = app.get_webview_window("orb-panel").ok_or("missing panel")?;
    sleep(Duration::from_millis(500));
    if !orb.is_always_on_top()? || !panel.is_always_on_top()? {
        return Err("the orb and panel must stay on top".into());
    }
    #[cfg(windows)]
    {
        // A real pointer-down can transfer focus before the webview decides
        // whether to start a drag. Reproduce that transfer with our own HWNDs.
        let (tx, rx) = std::sync::mpsc::channel();
        panel.on_window_event(move |event| {
            if let tauri::WindowEvent::Focused(false) = event {
                let _ = tx.send(());
            }
        });
        let button = orb.clone();
        orb.run_on_main_thread(move || {
            // SAFETY: explicitly activate only our own non-activating test orb.
            if let Ok(hwnd) = button.hwnd() {
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow(hwnd);
                }
            }
        })?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "focus did not transfer to the orb")?;
        if !visible() {
            return Err("focus transfer to the orb collapsed the panel".into());
        }
        writeln!(log, "Panel stayed open on focus transfer to the orb")?;
    }

    // Check actual window frames. Allow one logical pixel of DPI rounding.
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
            || (size.width - 248.).abs() > 1.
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
    // Cross the midpoint in both directions and approach the work area
    // edges. The side should change only when space runs out.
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
    click()?;
    if !wait_for(&|| !visible()) {
        return Err("the second click did not close the panel".into());
    }
    place(right - 20., bottom / 2.)?;
    sleep(Duration::from_millis(100));
    if panel.is_visible()? {
        return Err("moving a collapsed orb reopened its panel".into());
    }
    click()?;
    if !wait_for(&visible) {
        return Err("the panel did not reopen".into());
    }
    verify(log, true)?;

    // Exercise the webview's ResizeObserver and IPC, including the scroll cap.
    let compact = panel.outer_size()?;
    app.emit(agent_hub_lib::EVENT_SNAPSHOT_UPDATED, long_snapshot())?;
    if !wait_for(&|| {
        panel
            .outer_size()
            .is_ok_and(|size| (size.to_logical::<f64>(scale).height - 236.).abs() <= 1.)
    }) {
        return Err("long summary did not reach its scroll cap".into());
    }
    app.emit(agent_hub_lib::EVENT_SNAPSHOT_UPDATED, get_cached_snapshot())?;
    if !wait_for(&|| panel.outer_size().ok() == Some(compact)) || !visible() {
        return Err("panel failed to shrink after a snapshot update".into());
    }
    writeln!(log, "Panel grew to 236 and returned to its compact size")?;

    #[cfg(windows)]
    {
        use tauri::Listener;

        // Transfer focus to an unrelated test window without sending input
        // to the user's desktop or starting the dashboard's data providers.
        let outside = tauri::WebviewWindowBuilder::new(
            app,
            "outside",
            tauri::WebviewUrl::External("about:blank".parse()?),
        )
        .inner_size(100., 100.)
        .skip_taskbar(true)
        .build()?;
        outside.set_focus()?;
        if !wait_for(&|| !visible()) {
            return Err("the panel stayed visible after losing focus".into());
        }
        writeln!(log, "Outside focus dismissed the panel")?;
        let set_appearance = |theme: &str, visible: bool| {
            app.emit(
                "appearance-changed",
                serde_json::json!({"theme": theme, "orbVisible": visible}),
            )
        };
        set_appearance("light", false)?;
        if !wait_for(&|| !orb.is_visible().unwrap_or(true)) {
            return Err("the appearance setting did not hide the orb".into());
        }
        set_appearance("light", true)?;
        if !wait_for(&|| orb.is_visible().unwrap_or(false)) || visible() {
            return Err("the orb did not return collapsed".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            // SAFETY: read the active top-level window for this test thread.
            let active = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
            let _ = tx.send(outside.hwnd().ok() == Some(active));
        })?;
        if !rx.recv_timeout(Duration::from_secs(2))? {
            return Err("showing the orb stole focus".into());
        }
        writeln!(log, "Re-enabling the orb preserved focus")?;

        click()?;
        if !wait_for(&visible) {
            return Err("the re-enabled orb did not open".into());
        }
        set_appearance("light", false)?;
        if !wait_for(&|| !orb.is_visible().unwrap_or(true) && !visible()) {
            return Err("disabling the orb left a panel behind".into());
        }
        writeln!(log, "Disabling the expanded orb hid both windows")?;

        // A system close must change the same preference as the dashboard
        // switch. Hiding the native windows alone would leave it checked.
        set_appearance("dark", true)?;
        if !wait_for(&|| orb.is_visible().unwrap_or(false)) {
            return Err("could not enable the orb for the close check".into());
        }
        // Change the theme after the close listener was registered.
        set_appearance("light", true)?;
        click()?;
        if !wait_for(&visible) {
            return Err("could not open the panel for the close check".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.once("appearance-changed", move |event| {
            let _ = tx.send(event.payload().to_owned());
        });
        orb.close()?;
        let change = rx.recv_timeout(Duration::from_secs(2));
        // Leave this probe's isolated web storage ready for the next run.
        orb.eval("localStorage.removeItem('agent-hub:appearance')")?;
        let change = change.map_err(|_| "closing the orb did not update the appearance setting")?;
        let change: serde_json::Value = serde_json::from_str(&change)?;
        if change["orbVisible"] != false || change["theme"] != "light" {
            return Err("closing the orb did not preserve the current theme and switch off".into());
        }
        if !wait_for(&|| !orb.is_visible().unwrap_or(true) && !visible()) {
            return Err("closing the orb left a window visible".into());
        }
        set_appearance("light", true)?;
        if !wait_for(&|| orb.is_visible().unwrap_or(false)) || visible() {
            return Err("a single settings change did not restore the collapsed orb".into());
        }
        writeln!(
            log,
            "System close synced the setting and one toggle restored the orb"
        )?;
    }
    Ok(())
}
