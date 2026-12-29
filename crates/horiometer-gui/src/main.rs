//! Desktop monitor for AI usage limits.

// Without this, Windows opens a console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod notify;
#[cfg_attr(target_os = "linux", path = "session/linux.rs")]
#[cfg_attr(not(target_os = "linux"), path = "session/other.rs")]
mod session;
mod tray;
mod window;

use std::{error::Error, time::Duration};

use clap::Parser;
use eframe::egui::Color32;
use horiometer_core::{Config, ConfigError, Monitor};
use tokio::{
    runtime, select,
    sync::mpsc::{self, UnboundedReceiver, UnboundedSender},
    time,
};

use crate::{notify::Notifier, session::Session, tray::Tray};

/// How often to update the countdowns.
const TICK: Duration = Duration::from_secs(1);

/// Whether closing the window hides it.
///
/// Wayland cannot hide a window, so on Linux each one is closed and later replaced.
/// Elsewhere, the tray icon needs the window's event loop to keep running.
const HIDES_WINDOW: bool = cfg!(not(target_os = "linux"));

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
    notifier: Notifier,
    actions: UnboundedReceiver<Action>,
    action_sender: UnboundedSender<Action>,
    quitting: bool,
}

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let args = Args::parse();
    // The window runs on this thread, so readings need another.
    let runtime = runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let (action_sender, actions) = mpsc::unbounded_channel();

    let session = match runtime.block_on(Session::join(action_sender.clone())) {
        Ok(Some(session)) => Some(session),
        Ok(None) => {
            if !args.hidden {
                runtime.block_on(Session::open_running())?;
            }
            return Ok(());
        }
        Err(error) => {
            eprintln!("no tray icon: {error}");
            None
        }
    };
    let has_tray = || {
        session
            .as_ref()
            .is_some_and(|session| runtime.block_on(session.has_tray()))
    };

    let config = Config::load();
    let notify_at = config
        .as_ref()
        .map_or_else(|_| Vec::new(), |config| config.notify_at.clone());
    let mut app = App {
        monitor: config.and_then(|config| Monitor::start(&config)),
        tray: None,
        notifier: Notifier::new(notify_at, action_sender.clone()),
        actions,
        action_sender,
        quitting: false,
    };
    let uses_tray = app.monitor.is_ok() && has_tray();
    let starts_hidden = args.hidden && uses_tray;

    if HIDES_WINDOW {
        window::run(&mut app, starts_hidden, uses_tray)?;
        return Ok(());
    }
    if uses_tray {
        app.add_tray()?;
    }
    if !starts_hidden {
        window::run(&mut app, false, false)?;
    }
    while !app.quitting && uses_tray && has_tray() {
        runtime.block_on(app.wait_in_tray());
        if !app.quitting {
            window::run(&mut app, false, false)?;
        }
    }
    Ok(())
}

impl App {
    fn add_tray(&mut self) -> Result<(), Box<dyn Error + Send + Sync>> {
        self.tray = Some(Tray::new(self.action_sender.clone())?);
        Ok(())
    }

    /// Keeps the tray icon current until the user opens the window or quits.
    async fn wait_in_tray(&mut self) {
        let (Ok(monitor), Some(tray)) = (&mut self.monitor, &mut self.tray) else {
            return;
        };
        loop {
            tray.update(monitor.accounts());
            self.notifier.update(monitor.accounts());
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
