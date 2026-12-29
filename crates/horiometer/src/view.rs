use horiometer_core::{Account, Limit};
use jiff::ZonedDateTime;
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Stylize},
    text::Line,
    widgets::{Paragraph, Wrap},
};

/// Draws every account, starting `scroll` lines down.
///
/// Lowers `scroll` if it is past the last line.
pub fn draw(frame: &mut Frame, accounts: &[Account], scroll: &mut u16, now: &ZonedDateTime) {
    let [body, footer] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());

    let lines: Vec<_> = accounts
        .iter()
        .flat_map(|account| account_lines(account, now))
        .collect();
    let last_line = lines.len().saturating_sub(1);
    *scroll = (*scroll).min(last_line.try_into().unwrap_or(u16::MAX));

    let accounts = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((*scroll, 0));
    frame.render_widget(accounts, body);
    frame.render_widget(Line::from("r refresh  ↑↓ scroll  q quit").dim(), footer);
}

fn account_lines<'a>(account: &'a Account, now: &ZonedDateTime) -> Vec<Line<'a>> {
    let mut status = account.status(now.timestamp());
    if account.is_refreshing() {
        status.push('…');
    }
    let status = if account.error().is_some() {
        status.yellow()
    } else {
        status.dim()
    };

    let limits = account.limits();
    let label_width = limits
        .iter()
        .map(|limit| limit.label.chars().count())
        .max()
        .unwrap_or_default();

    let mut lines = vec![Line::from(account.name().bold()), Line::from(status)];
    lines.extend(limits.iter().map(|limit| {
        let line = limit_line(limit, label_width, now);
        if account.error().is_some() {
            line.dim()
        } else {
            line
        }
    }));
    lines.push(Line::default());
    lines
}

fn limit_line(limit: &Limit, label_width: usize, now: &ZonedDateTime) -> Line<'static> {
    Line::from_iter([
        format!("  {:label_width$}  ", limit.label).into(),
        bar(limit.used_percent).fg(color(limit.used_percent)),
        format!(" {:3.0}%  {}", limit.used_percent, limit.reset_text(now)).into(),
    ])
}

/// Picks a new color at each milestone.
fn color(percent: f32) -> Color {
    match percent {
        100.0.. => Color::Magenta,
        90.0.. => Color::Red,
        75.0.. => Color::Yellow,
        50.0.. => Color::Green,
        25.0.. => Color::Cyan,
        _ => Color::Blue,
    }
}

/// Draws one cell for each 5%.
fn bar(percent: f32) -> String {
    (5..=100u8)
        .step_by(5)
        .map(|mark| if percent >= mark.into() { '█' } else { '░' })
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, Timestamp, tz::TimeZone};

    use super::*;

    #[test]
    fn shows_usage_and_reset() {
        let now = Timestamp::UNIX_EPOCH.to_zoned_datetime(TimeZone::UTC);
        let limit = Limit {
            label: "weekly".to_owned(),
            used_percent: 31.0,
            resets_at: Some(now.timestamp() + SignedDuration::from_hours(30)),
        };
        assert_eq!(
            limit_line(&limit, 8, &now).to_string(),
            "  weekly    ██████░░░░░░░░░░░░░░  31%  resets in 1d 6h (Fri 06:00)"
        );
    }

    #[test]
    fn changes_color_at_each_milestone() {
        let cases = [
            (0.0, Color::Blue),
            (24.9, Color::Blue),
            (25.0, Color::Cyan),
            (50.0, Color::Green),
            (75.0, Color::Yellow),
            (90.0, Color::Red),
            (99.9, Color::Red),
            (100.0, Color::Magenta),
        ];
        for (percent, expected) in cases {
            assert_eq!(color(percent), expected, "at {percent}%");
        }
    }

    #[test]
    fn fills_the_bar_only_at_the_limit() {
        assert_eq!(bar(0.0), "░".repeat(20));
        assert_eq!(bar(99.9), "█".repeat(19) + "░");
        assert_eq!(bar(100.0), "█".repeat(20));
        assert_eq!(bar(120.0), "█".repeat(20));
    }
}
