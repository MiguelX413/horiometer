//! Terminal monitor for AI usage limits.

mod print;
mod view;

use std::{io, process::ExitCode, time::Duration};

use clap::Parser;
use horiometer_core::{Config, Monitor};
use jiff::Timestamp;
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
};

/// How long to wait for a key before redrawing.
const TICK: Duration = Duration::from_millis(250);

/// Shows how much of your AI usage limits is spent and when they reset.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Print the limits once and exit
    #[arg(long)]
    once: bool,

    /// Like --once, but with tab-separated fields for scripts: account, limit,
    /// percent used, and reset time in Unix seconds (empty if unknown)
    #[arg(long)]
    tsv: bool,
}

fn main() -> anyhow::Result<ExitCode> {
    let args = Args::parse();
    let config = Config::load()?;
    let mut monitor = Monitor::start(&config, || {});

    if !(args.once || args.tsv) {
        ratatui::run(|terminal| run(terminal, monitor))?;
        return Ok(ExitCode::SUCCESS);
    }

    monitor.wait();
    let limits = print::limits(monitor.accounts());
    if args.tsv {
        print::tsv(io::stdout().lock(), &limits)?;
    } else {
        print::table(io::stdout().lock(), &limits, Timestamp::now())?;
    }
    Ok(report_errors(&monitor))
}

/// Prints the error of each account that could not be read.
fn report_errors(monitor: &Monitor) -> ExitCode {
    let mut exit_code = ExitCode::SUCCESS;
    for account in monitor.accounts() {
        if let Some(error) = account.error() {
            eprintln!("{}: {error}", account.name());
            exit_code = ExitCode::FAILURE;
        }
    }
    exit_code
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
