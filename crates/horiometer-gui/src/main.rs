//! Desktop monitor for AI usage limits.

// Without this, Windows opens a console window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use eframe::{
    NativeOptions,
    egui::{
        CentralPanel, Color32, Context, Grid, ProgressBar, RichText, ScrollArea, Ui,
        ViewportBuilder,
    },
};
use horiometer_core::{Account, Config, ConfigError, Limit, Monitor};
use jiff::ZonedDateTime;
use tokio::runtime::{self, Runtime};

/// How often to update the countdowns.
const TICK: Duration = Duration::from_secs(1);

fn main() -> eframe::Result {
    let options = NativeOptions {
        viewport: ViewportBuilder::default().with_inner_size([520.0, 320.0]),
        ..NativeOptions::default()
    };
    eframe::run_native(
        "horiometer",
        options,
        Box::new(|_| Ok(Box::new(App::new()?))),
    )
}

struct App {
    /// Reads the accounts in the background.
    runtime: Runtime,
    monitor: Result<Monitor, ConfigError>,
}

impl App {
    fn new() -> std::io::Result<Self> {
        let runtime = runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let monitor = {
            let _guard = runtime.enter();
            Config::load().and_then(|config| Monitor::start(&config))
        };
        Ok(Self { runtime, monitor })
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if let Ok(monitor) = &mut self.monitor {
            let _guard = self.runtime.enter();
            monitor.poll();
            ctx.request_repaint_after(TICK);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        CentralPanel::default().show(ui, |ui| match &mut self.monitor {
            Ok(monitor) => {
                if ui.button("Refresh").clicked() {
                    let _guard = self.runtime.enter();
                    monitor.refresh();
                }
                ui.separator();
                show_accounts(ui, monitor.accounts());
            }
            Err(error) => {
                ui.label(error.to_string());
            }
        });
    }
}

fn show_accounts(ui: &mut Ui, accounts: &[Account]) {
    let now = ZonedDateTime::now();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (index, account) in accounts.iter().enumerate() {
            // Two accounts may share a name, but not a widget ID.
            ui.push_id(index, |ui| show_account(ui, account, &now));
            ui.add_space(12.0);
        }
    });
}

fn show_account(ui: &mut Ui, account: &Account, now: &ZonedDateTime) {
    ui.horizontal(|ui| {
        ui.heading(account.name());
        if account.is_refreshing() {
            ui.spinner();
        }
    });

    let has_failed = account.error().is_some();
    let status = RichText::new(account.status(now.timestamp()));
    ui.label(if has_failed {
        status.color(ui.visuals().warn_fg_color)
    } else {
        status.weak()
    });

    ui.scope(|ui| {
        if has_failed {
            ui.set_opacity(0.5);
        }
        Grid::new("limits").show(ui, |ui| {
            for limit in account.limits() {
                show_limit(ui, limit, now);
                ui.end_row();
            }
        });
    });
}

fn show_limit(ui: &mut Ui, limit: &Limit, now: &ZonedDateTime) {
    ui.label(&limit.label);
    ui.add(
        ProgressBar::new(limit.used_percent / 100.0)
            .desired_width(160.0)
            // Fully round ends would make a nearly empty bar look fuller.
            .corner_radius(2.0)
            .fill(color(limit.used_percent)),
    );
    ui.label(format!("{:.0}%", limit.used_percent));
    ui.label(limit.reset_text(now));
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
