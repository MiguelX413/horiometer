//! The system tray icon and its menu.

use std::{error::Error, f32::consts::TAU, sync::Arc};

use eframe::egui::Color32;
use horiometer_core::Account;
use jiff::ZonedDateTime;
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

use crate::{Action, color};

/// The width and height of the icon in pixels.
const SIZE: u8 = 64;

pub struct Tray {
    icon: TrayIcon,
    /// The pixels of the current icon.
    pixels: Vec<u8>,
    menu: Menu,
    /// The accounts and limits at the top of the menu.
    lines: Vec<MenuItem>,
}

impl Tray {
    /// Shows the icon and sends what the user picks to `actions`.
    pub fn new(actions: UnboundedSender<Action>) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let menu = Menu::with_items(&[
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id("open", "Open", true, None),
            &MenuItem::with_id("refresh", "Refresh", true, None),
            &MenuItem::with_id("quit", "Quit", true, None),
        ])?;
        let pixels = draw_gauge(0.0, Color32::GRAY);
        let icon = TrayIconBuilder::new()
            .with_id("horiometer")
            .with_title("horiometer")
            .with_tooltip("horiometer")
            .with_icon(to_icon(&pixels))
            .with_menu(Box::new(menu.clone()))
            .with_menu_on_left_click(false)
            .build()?;

        // Sending fails only while the program exits.
        let clicks = actions.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = clicks.send(Action::Open);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = actions.send(match event.id.as_ref() {
                "open" => Action::Open,
                "refresh" => Action::Refresh,
                "quit" => Action::Quit,
                _ => return,
            });
        })));

        Ok(Self {
            icon,
            pixels,
            menu,
            lines: Vec::new(),
        })
    }

    pub fn update(&mut self, accounts: &[Account]) {
        self.update_icon(accounts);
        self.update_menu(&describe(accounts, &ZonedDateTime::now()));
    }

    /// Shows the most-used limit of all accounts, in gray if any reading is stale
    /// or missing.
    fn update_icon(&mut self, accounts: &[Account]) {
        let used = accounts
            .iter()
            .flat_map(Account::limits)
            .map(|limit| limit.used_percent)
            .fold(0.0, f32::max);
        let is_current = accounts
            .iter()
            .all(|account| account.error().is_none() && !account.limits().is_empty());
        let color = if is_current {
            color(used)
        } else {
            Color32::GRAY
        };

        let pixels = draw_gauge(used, color);
        if pixels != self.pixels {
            // An outdated icon is no reason to stop the program.
            let _ = self.icon.set_icon(Some(to_icon(&pixels)));
            self.pixels = pixels;
        }
    }

    /// Changes only the lines that differ, so that an open menu stays open.
    fn update_menu(&mut self, lines: &[String]) {
        for line in self.lines.drain(lines.len().min(self.lines.len())..) {
            self.menu.remove(&line).expect("the line is in the menu");
        }
        for (index, text) in lines.iter().enumerate() {
            match self.lines.get(index) {
                Some(line) if line.text() == *text => {}
                Some(line) => line.set_text(text),
                None => {
                    let line = MenuItem::new(text, false, None);
                    self.menu
                        .insert(&line, index)
                        .expect("the line is not in the menu yet");
                    self.lines.push(line);
                }
            }
        }
    }
}

/// Lists each account, followed by its limits.
fn describe(accounts: &[Account], now: &ZonedDateTime) -> Vec<String> {
    let mut lines = Vec::new();
    for account in accounts {
        let name = account.name();
        lines.push(
            if account.error().is_some() || account.limits().is_empty() {
                format!("{name}: {}", account.status(now.timestamp()))
            } else {
                name.to_owned()
            },
        );
        lines.extend(account.limits().iter().map(|limit| {
            let (label, used) = (&limit.label, limit.used_percent);
            format!("    {label}: {used:.0}%, {}", limit.reset_text(now))
        }));
    }
    // A single "&" would mark a keyboard shortcut.
    lines.iter().map(|line| line.replace('&', "&&")).collect()
}

fn to_icon(pixels: &[u8]) -> Icon {
    Icon::from_rgba(pixels.to_vec(), SIZE.into(), SIZE.into()).expect("the icon is square")
}

/// Draws a ring that fills clockwise from the top, as RGBA pixels.
fn draw_gauge(percent: f32, color: Color32) -> Vec<u8> {
    const RADIUS: f32 = 23.0;
    const THICKNESS: f32 = 14.0;

    let offset = |pixel: u8| f32::from(pixel) + 0.5 - f32::from(SIZE) / 2.0;
    let mut pixels = Vec::with_capacity(4 * usize::from(SIZE) * usize::from(SIZE));
    for y in (0..SIZE).map(offset) {
        for x in (0..SIZE).map(offset) {
            let turn = (x.atan2(-y) / TAU).rem_euclid(1.0);
            let opacity = if turn < percent / 100.0 { 1.0 } else { 0.3 };
            // Fades over one pixel to smooth the edges.
            let distance = (x.hypot(y) - RADIUS).abs();
            let coverage = (THICKNESS / 2.0 - distance + 0.5).clamp(0.0, 1.0);
            pixels.extend(
                color
                    .gamma_multiply(opacity * coverage)
                    .to_srgba_unmultiplied(),
            );
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The opacity at the middle of the ring's right and left sides.
    fn sides(percent: f32) -> (u8, u8) {
        let pixels = draw_gauge(percent, Color32::WHITE);
        let alpha = |x: usize| pixels[4 * (32 * usize::from(SIZE) + x) + 3];
        (alpha(55), alpha(8))
    }

    #[test]
    fn gauge_fills_clockwise() {
        let (empty, full) = (sides(0.0).0, 255);
        assert!(empty < full);
        assert_eq!(sides(0.0), (empty, empty));
        assert_eq!(sides(50.0), (full, empty));
        assert_eq!(sides(100.0), (full, full));
    }
}
