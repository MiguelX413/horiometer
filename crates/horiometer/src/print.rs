//! Prints limits once, for people or for scripts.

use std::io::{self, Write};

use horiometer_core::{Account, Limit};
use jiff::ZonedDateTime;

/// Pairs every limit with the name of its account.
pub fn limits(accounts: &[Account]) -> Vec<(&str, &Limit)> {
    accounts
        .iter()
        .flat_map(|account| account.limits().iter().map(|limit| (account.name(), limit)))
        .collect()
}

pub fn table(
    mut out: impl Write,
    limits: &[(&str, &Limit)],
    now: &ZonedDateTime,
) -> io::Result<()> {
    let name_width = limits.iter().map(|(name, _)| width(name)).max();
    let label_width = limits.iter().map(|(_, limit)| width(&limit.label)).max();
    let (name_width, label_width) = (name_width.unwrap_or(0), label_width.unwrap_or(0));

    for (name, limit) in limits {
        writeln!(
            out,
            "{name:name_width$}  {:label_width$}  {:3.0}%  {}",
            limit.label,
            limit.used_percent,
            limit.reset_text(now),
        )?;
    }
    Ok(())
}

fn width(text: &str) -> usize {
    text.chars().count()
}

pub fn tsv(mut out: impl Write, limits: &[(&str, &Limit)]) -> io::Result<()> {
    for (name, limit) in limits {
        let resets_at = limit
            .resets_at
            .map_or_default(|reset| reset.as_second().to_string());
        writeln!(
            out,
            "{}\t{}\t{}\t{resets_at}",
            tsv_field(name),
            tsv_field(&limit.label),
            limit.used_percent,
        )?;
    }
    Ok(())
}

/// Replaces the characters that would end a field or a line.
fn tsv_field(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use jiff::{SignedDuration, Timestamp, tz::TimeZone};

    use super::*;

    fn samples() -> [Limit; 2] {
        let limit = |label: &str, used_percent, resets_at| Limit {
            label: label.to_owned(),
            used_percent,
            resets_at,
        };
        let reset = Timestamp::UNIX_EPOCH + SignedDuration::from_mins(90);
        [
            limit("5-hour", 100.0, Some(reset)),
            limit("Some Model weekly", 7.25, None),
        ]
    }

    #[test]
    fn aligns_the_table() {
        let [first, second] = &samples();
        let limits = [("Work", first), ("Me", second)];
        let mut out = Vec::new();
        let now = Timestamp::UNIX_EPOCH.to_zoned_datetime(TimeZone::UTC);
        table(&mut out, &limits, &now).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Work  5-hour             100%  resets in 1h 30m (01:30)\n\
             Me    Some Model weekly    7%  no reset time\n"
        );
    }

    #[test]
    fn separates_fields_with_tabs() {
        let [first, second] = &samples();
        let mut out = Vec::new();
        tsv(&mut out, &[("Work", first), ("a\tb\nc", second)]).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Work\t5-hour\t100\t5400\n\
             a b c\tSome Model weekly\t7.25\t\n"
        );
    }
}
