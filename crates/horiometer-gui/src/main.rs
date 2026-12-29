//! Desktop monitor for AI usage limits.

// Without this, Windows opens a console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod session;
mod tray;
mod window;

use std::{error::Error, time::Duration};

use clap::Parser;
use eframe::egui::Color32;
use horiometer_core::{Config, ConfigError, Monitor};
use tokio::{
    runtime, select,
    sync::mpsc::{self, UnboundedReceiver},
    time,
};

use crate::tray::Tray;

/// How often to update the countdowns.
const TICK: Duration = Duration::from_secs(1);

/// Shows how much of your AI usage limits is spent and when they reset.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Start in the system tray, without opening the window
    #[arg(long)]
    hidden: bool,
}

/// A request from outside the window.
enum Action {
    Open,
    Refresh,
    Quit,
}

struct App {
    monitor: Result<Monitor, ConfigError>,
    /// `None` if there is nothing to monitor or the desktop has no tray.
    tray: Option<Tray>,
    actions: UnboundedReceiver<Action>,
    quitting: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    // The window runs on this thread, so readings need another.
    let runtime = runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let (sender, actions) = mpsc::unbounded_channel();

    #[cfg(target_os = "linux")]
    let session = match runtime.block_on(session::connect(sender.clone())) {
        Ok(session) => Some(session),
        Err(zbus::Error::NameTaken) => {
            if !args.hidden {
                runtime.block_on(session::open_running())?;
            }
            return Ok(());
        }
        Err(error) => {
            eprintln!("no tray icon: {error}");
            None
        }
    };
    let has_tray = || {
        #[cfg(target_os = "linux")]
        return session
            .as_ref()
            .is_some_and(|session| runtime.block_on(session::has_tray(session)));
        #[cfg(not(target_os = "linux"))]
        false
    };

    let monitor = Config::load().and_then(|config| Monitor::start(&config));
    let tray = if monitor.is_ok() && has_tray() {
        Some(Tray::new(sender)?)
    } else {
        None
    };
    let mut app = App {
        monitor,
        tray,
        actions,
        quitting: false,
    };

    if !args.hidden || app.tray.is_none() {
        window::run(&mut app)?;
    }
    // Wayland cannot hide a window, so each one is closed and later replaced.
    while !app.quitting && app.tray.is_some() && has_tray() {
        runtime.block_on(app.wait_in_tray());
        if !app.quitting {
            window::run(&mut app)?;
        }
    }
    Ok(())
}

impl App {
    /// Keeps the tray icon current until the user opens the window or quits.
    async fn wait_in_tray(&mut self) {
        let (Ok(monitor), Some(tray)) = (&mut self.monitor, &mut self.tray) else {
            return;
        };
        loop {
            tray.update(monitor.accounts());
            select! {
                Some(action) = self.actions.recv() => match action {
                    Action::Open => return,
                    Action::Refresh => monitor.refresh(),
                    Action::Quit => {
                        self.quitting = true;
                        return;
                    }
                },
                () = monitor.update() => {}
                () = time::sleep(TICK) => {}
            }
        }
    }
}

/// Picks a new color at each milestone, like the terminal program.
fn color(percent: f32) -> Color32 {
    match percent {
        100.0.. => Color32::from_rgb(190, 75, 190),
        90.0.. => Color32::from_rgb(210, 65, 60),
        75.0.. => Color32::from_rgb(215, 160, 30),
        50.0.. => Color32::from_rgb(70, 165, 85),
        25.0.. => Color32::from_rgb(40, 165, 180),
        _ => Color32::from_rgb(65, 120, 215),
    }
}
