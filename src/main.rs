//! RocketHUD: find the Rocket League match server from your own network traffic and
//! show its location and live ping. Observation only: it never touches the game.

// Release builds have no console window (see console.rs); dev builds keep the terminal.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod capture;
mod config;
mod console;
mod geo;
mod keys;
mod log;
mod overlay;
mod pad;
mod parse;
mod ping;
mod place;
mod ports;
mod rl_config;
mod schedule;
mod select;
mod sony;
mod system;
mod ui;
mod verify;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};
use clap::Parser;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::DefaultTerminal;

use app::{App, AppEvent, QUIT_REQUESTED, StopReason};
use config::{Cli, Settings};
use system::SingleInstance;

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // --help, --version or a wrong flag: clap has the text, we need a place for it.
            console::open();
            let _ = e.print();
            console::wait_for_enter();
            return ExitCode::from(e.exit_code() as u8);
        }
    };
    // Before the settings: a running 0.1.0 still uses its old settings folder.
    let Some(instance) = SingleInstance::acquire() else {
        console::error(
            "RocketHUD (or RocketPing, its old name) is already running. Look for its icon next to the clock (right click: Settings, Quit).",
        );
        return ExitCode::FAILURE;
    };
    let mut notes = config::move_old_folders();
    // Settings file (created with defaults on the first run), flags on top.
    let (file_settings, load_notes) = config::load();
    notes.extend(load_notes);
    let mut settings = file_settings.clone();
    cli.apply(&mut settings);
    notes.extend(settings.sanitize());

    // The overlay needs no console; everything else prints text.
    let use_console = cli.debug || cli.verify || !settings.overlay;
    if use_console {
        console::open();
    }

    let log_path = if cli.debug { start_debug_log(&cli, &settings) } else { None };
    if !notes.is_empty() {
        let text = notes.join("\n");
        log::debug(&format!("settings notes: {text}"));
        console::info(&format!("Settings: {text}"));
    }
    install_cleanup_handlers();
    system::yield_to_the_game();

    let result = run(&cli, settings, file_settings, log_path.as_deref());
    // Always stop pktmon and delete temp files, whatever happened.
    capture::emergency_cleanup();
    log::debug("cleanup done");
    drop(instance); // a new copy may start while this one still shows its summary

    if let Some(p) = &log_path {
        println!("\nDebug log: {}", p.display());
    }
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::debug(&format!("ERROR: {e:#}"));
            console::error(&format!("{e:#}"));
            ExitCode::FAILURE
        }
    };
    if use_console {
        console::wait_for_enter();
    }
    code
}
fn start_debug_log(cli: &Cli, settings: &Settings) -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name("rockethud-debug.log");
    if let Err(e) = log::init(&path) {
        eprintln!("Could not create the debug log {}: {e}", path.display());
        return None;
    }
    log::debug(&format!("RocketHUD {} debug log", env!("CARGO_PKG_VERSION")));
    if let Ok(out) = system::system_command("cmd.exe").args(["/c", "ver"]).output() {
        log::debug(&format!("Windows: {}", String::from_utf8_lossy(&out.stdout).trim()));
    }
    log::debug(&format!("flags: {cli:?}"));
    log::debug(&format!("settings file: {:?}", config::config_path()));
    log::debug(&format!("settings in use: {settings:?}"));
    Some(path)
}

/// Make sure pktmon is stopped on Ctrl+C, console close and panics.
fn install_cleanup_handlers() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::debug(&format!("PANIC: {info}"));
        capture::emergency_cleanup();
        default_hook(info);
    }));
    // Ctrl+C (outside the TUI's raw mode) or closing the console window: ask the UI
    // loop to quit cleanly (summary, cleanup). If it has not finished after 3 s, stop
    // pktmon and exit hard.
    let _ = ctrlc::set_handler(|| {
        log::debug("Ctrl+C / console close received");
        QUIT_REQUESTED.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(3));
        ratatui::restore();
        capture::emergency_cleanup();
        std::process::exit(130);
    });
}

fn is_admin() -> bool {
    // SAFETY: no arguments, returns a BOOL.
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

fn run(cli: &Cli, cfg: Settings, file_settings: Settings, log_path: Option<&Path>) -> Result<()> {
    println!("=== Rocket League server: location + live ping ===");

    if !is_admin() {
        bail!("Administrator rights are needed for the packet capture (pktmon). Right click rockethud.exe, choose 'Run as administrator'.");
    }
    let pids = ports::game_pids();
    log::debug(&format!("game pids: {pids:?}"));
    if pids.is_empty() {
        bail!("Rocket League is not running. Start the game first, then start RocketHUD.");
    }
    let game_ports = ports::game_udp_ports(&pids);
    log::debug(&format!("game UDP ports: {game_ports:?}"));
    if game_ports.is_empty() {
        bail!("No UDP ports found for the game. Are you online?");
    }
    if cli.verify {
        return verify::run(&cfg, &game_ports);
    }

    // Channels: all workers report to the app through one event channel.
    let (event_tx, event_rx) = mpsc::channel::<AppEvent>();
    let (ping_tx, ping_rx) = mpsc::channel();
    let (geo_tx, geo_rx) = mpsc::channel();
    let shutdown = Arc::new(AtomicBool::new(false));

    let _geo = geo::spawn_worker(geo::LocationSettings::from_settings(&cfg), geo_rx, event_tx.clone());
    let ping_thread = ping::spawn_worker(Duration::from_millis(cfg.ping_interval_ms), ping_rx, event_tx.clone());
    let timing = capture::CaptureTiming {
        safety_check_sec: cfg.safety_check_sec,
        recheck_capture_sec: cfg.recheck_capture_sec,
    };
    let capture_thread = capture::spawn_worker(timing, cfg.rules(), event_tx, shutdown.clone());

    let use_tui = !cfg.overlay;
    let overlay_settings = cfg.clone();
    let mut app = App::new(cfg, ping_tx.clone(), geo_tx);

    let mut loop_result = Ok(());
    let mut tui = use_tui;
    if !use_tui {
        // The overlay is the main view; this console only shows short messages.
        if let Err(e) = overlay::run(&mut app, &event_rx, overlay_settings, file_settings) {
            log::debug(&format!("overlay failed: {e:#}"));
            console::open();
            println!("Overlay could not start: {e:#}");
            println!("Falling back to the terminal panel.");
            std::thread::sleep(Duration::from_secs(2));
            tui = app.stop.is_none();
        }
    }
    if tui {
        // ratatui::init switches to the alternate screen and raw mode, and adds a panic
        // hook that restores the terminal before our own hook runs.
        let mut terminal = ratatui::init();
        loop_result = event_loop(&mut terminal, &mut app, &event_rx, log_path);
        ratatui::restore();
    }

    // Shut down the workers. The capture thread may be inside pktmon/etl2txt for a
    // moment; its Drop guard stops pktmon.
    println!("Stopping...");
    shutdown.store(true, Ordering::SeqCst);
    capture_thread.thread().unpark();
    let _ = ping_tx.send(ping::PingCmd::Stop);
    let _ = capture_thread.join();
    let _ = ping_thread.join();
    // The geo thread may be waiting on a slow HTTP request; it ends with the process.

    loop_result?;
    app.finish_current_match();
    print_summary(&app);

    match app.stop.take() {
        Some(StopReason::Fatal(e)) => bail!(e),
        Some(StopReason::GameClosed) => println!("Rocket League was closed - stopped."),
        _ => {}
    }
    Ok(())
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    events: &mpsc::Receiver<AppEvent>,
    log_path: Option<&Path>,
) -> Result<()> {
    loop {
        while let Ok(ev) = events.try_recv() {
            app.handle(ev);
        }
        if QUIT_REQUESTED.load(Ordering::SeqCst) {
            app.stop = Some(StopReason::UserQuit);
        }
        if app.stop.is_some() {
            return Ok(());
        }
        terminal.draw(|f| ui::draw(f, app, log_path))?;

        // Waiting for a key doubles as the frame timer (about 10 redraws per second).
        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()? {
                let ctrl_c = key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
                let quit = matches!(key.code, KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc);
                if key.kind == KeyEventKind::Press && (quit || ctrl_c) {
                    log::debug("user quit");
                    app.stop = Some(StopReason::UserQuit);
                    return Ok(());
                }
            }
    }
}

fn print_summary(app: &App) {
    println!();
    if app.finished.is_empty() {
        println!("No match was detected during this session.");
        return;
    }
    println!("Session summary:");
    for m in &app.finished {
        let s = &m.stats;
        let line = match s.avg() {
            Some(avg) => format!(
                "  {}: {} pings, avg {avg:.1} ms, min {}, max {}, jitter {:.1}, lost {} ({:.1}%)",
                m.server,
                s.sent,
                s.min().unwrap_or(0),
                s.max().unwrap_or(0),
                s.jitter(),
                s.lost,
                s.loss_pct()
            ),
            None => format!("  {}: {} pings sent, no replies (ICMP may be blocked).", m.server, s.sent),
        };
        println!("{line}");
        log::debug(&format!("summary: {line}"));
    }
}
