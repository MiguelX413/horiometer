//! Terminal monitor for AI usage limits.

mod print;
mod view;

use std::{io, process::ExitCode, time::Duration};

use anyhow::{Context, bail};
use clap::Parser;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyModifiers};
use horiometer_core::{Config, Monitor};
use jiff::ZonedDateTime;
use ratatui::DefaultTerminal;
use tokio::{select, time};
use tokio_stream::StreamExt;

/// How often to redraw the countdowns.
const TICK: Duration = Duration::from_secs(1);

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

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<ExitCode> {
    let args = Args::parse();
    let config = Config::load()?;
    let mut monitor = Monitor::start(&config);

    if monitor.accounts().is_empty() {
        let path = Config::path().context("this user has no configuration directory")?;
        bail!(
            "no accounts to watch; install a supported tool or add accounts to {}",
            path.display()
        );
    }

    if !(args.once || args.tsv) {
        let result = run(ratatui::init(), monitor).await;
        ratatui::restore();
        result?;
        return Ok(ExitCode::SUCCESS);
    }

    monitor.wait().await;
    let limits = print::limits(monitor.accounts());
    if args.tsv {
        print::tsv(io::stdout().lock(), &limits)?;
    } else {
        print::table(io::stdout().lock(), &limits, &ZonedDateTime::now())?;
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

async fn run(mut terminal: DefaultTerminal, mut monitor: Monitor) -> io::Result<()> {
    let mut events = EventStream::new();
    let mut scroll = 0;
    loop {
        let now = ZonedDateTime::now();
        terminal.draw(|frame| view::draw(frame, monitor.accounts(), &mut scroll, &now))?;

        let event = select! {
            event = events.next() => event,
            () = monitor.update() => continue,
            () = time::sleep(TICK) => continue,
        };
        match event.transpose()? {
            Some(Event::Key(key)) if key.is_press() => match key.code {
                _ if is_quit(key) => return Ok(()),
                KeyCode::Char('r') => monitor.refresh(),
                KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                _ => {}
            },
            Some(_) => {}
            None => return Ok(()),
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
