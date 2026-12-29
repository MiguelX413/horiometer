//! The window's contents.

use std::{
    mem,
    sync::Arc,
    task::{self, Poll, Wake, Waker},
};

use eframe::{
    Frame, NativeOptions,
    egui::{
        CentralPanel, Context, Grid, ProgressBar, RichText, ScrollArea, Ui, UserAttentionType,
        ViewportBuilder, ViewportCommand,
    },
};
use horiometer_core::{Account, Limit};
use jiff::ZonedDateTime;

use crate::{Action, App, HIDES_WINDOW, TICK, color};

/// Runs the window until it closes.
///
/// `adds_tray` adds the tray icon first, since macOS allows that only once the event
/// loop runs.
pub fn run(app: &mut App, starts_hidden: bool, adds_tray: bool) -> eframe::Result {
    let options = NativeOptions {
        viewport: ViewportBuilder::default().with_inner_size([520.0, 320.0]),
        ..NativeOptions::default()
    };
    eframe::run_native(
        "horiometer",
        options,
        Box::new(|context| {
            if adds_tray {
                app.add_tray()?;
            }
            let waker = Arc::new(Redraw(context.egui_ctx.clone())).into();
            Ok(Box::new(Window {
                app,
                waker,
                starts_hidden,
            }))
        }),
    )
}

struct Window<'a> {
    app: &'a mut App,
    waker: Waker,
    /// Set until the window has been hidden at startup.
    starts_hidden: bool,
}

/// Redraws the window when an action arrives.
struct Redraw(Context);

impl Wake for Redraw {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

impl eframe::App for Window<'_> {
    fn logic(&mut self, ctx: &Context, _: &mut Frame) {
        // eframe shows every window after its first frame, even with `with_visible(false)`.
        if mem::take(&mut self.starts_hidden) {
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        let mut task = task::Context::from_waker(&self.waker);
        while let Poll::Ready(Some(action)) = self.app.actions.poll_recv(&mut task) {
            match action {
                Action::Open => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    // Wayland cannot focus a window, but may show a notification.
                    ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(
                        UserAttentionType::Informational,
                    ));
                }
                Action::Refresh => {
                    if let Ok(monitor) = &mut self.app.monitor {
                        monitor.refresh();
                    }
                }
                Action::Quit => {
                    self.app.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        let is_closing = ctx.input(|input| input.viewport().close_requested());
        if HIDES_WINDOW && is_closing && !self.app.quitting && self.app.tray.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        if let Ok(monitor) = &mut self.app.monitor {
            monitor.poll();
            self.app.notifier.update(monitor.accounts());
            if let Some(tray) = &mut self.app.tray {
                tray.update(monitor.accounts());
            }
            ctx.request_repaint_after(TICK);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut Frame) {
        CentralPanel::default().show(ui, |ui| match &mut self.app.monitor {
            Ok(monitor) => {
                if ui.button("Refresh").clicked() {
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
