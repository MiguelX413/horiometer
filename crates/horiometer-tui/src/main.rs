//! Terminal monitor for AI usage limits.

mod view;

use std::{io, time::Duration};

use horiometer_core::{Config, Monitor};
use jiff::Timestamp;
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
};

/// How long to wait for a key before redrawing.
const TICK: Duration = Duration::from_millis(250);

fn main() -> anyhow::Result<()> {
    let config = Config::load()?;
    let monitor = Monitor::start(&config, || {});
    ratatui::run(|terminal| run(terminal, monitor))?;
    Ok(())
}

fn run(terminal: &mut DefaultTerminal, mut monitor: Monitor) -> io::Result<()> {
    let mut scroll = 0;
    loop {
        let now = Timestamp::now();
        monitor.update(now);
        terminal.draw(|frame| view::draw(frame, monitor.accounts(), &mut scroll, now))?;

        if !event::poll(TICK)? {
            continue;
        }
        if let Event::Key(key) = event::read()?
            && key.is_press()
        {
            match key.code {
                _ if is_quit(key) => return Ok(()),
                KeyCode::Char('r') => monitor.refresh(),
                KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                _ => {}
            }
        }
    }
}

fn is_quit(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => true,
        // Raw mode delivers Ctrl+C as an ordinary key.
        KeyCode::Char('c') => key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}
