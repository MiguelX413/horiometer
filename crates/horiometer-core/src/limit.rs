use jiff::{SignedDuration, Timestamp, ZonedDateTime};

/// How much of one usage limit has been spent.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    /// The provider's window, such as "5-hour", after the model name if the
    /// limit covers only one model.
    pub label: String,
    pub used_percent: f32,
    /// `None` if the provider gave no reset time.
    pub resets_at: Option<Timestamp>,
}

/// How close a limit is to running out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Normal,
    /// At least 70% used.
    High,
    /// At least 90% used.
    Critical,
}

impl Limit {
    #[must_use]
    pub fn level(&self) -> Level {
        match self.used_percent {
            90.0.. => Level::Critical,
            70.0.. => Level::High,
            _ => Level::Normal,
        }
    }

    /// Describes when the limit resets, such as "resets in 2h 13m (17:40)".
    ///
    /// The clock time is in the time zone of `now`, with the weekday if it is on
    /// another day.
    #[must_use]
    pub fn reset_text(&self, now: &ZonedDateTime) -> String {
        let Some(reset) = self.resets_at else {
            return "no reset time".to_owned();
        };
        let time_left = reset.duration_since(now.timestamp());
        if !time_left.is_positive() {
            return "reset due".to_owned();
        }
        let reset = reset.to_zoned_datetime(now.time_zone().clone());
        let format = if reset.date() == now.date() {
            "%H:%M"
        } else {
            "%a %H:%M"
        };
        let time_left = format_duration(time_left);
        format!("resets in {time_left} ({})", reset.strftime(format))
    }
}

/// Formats a duration with its two largest units, such as "3d 4h" or "2h 13m".
///
/// Seconds appear only below one minute. Negative durations become "0s".
pub fn format_duration(duration: SignedDuration) -> String {
    let seconds = duration.as_secs().max(0);
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_two_largest_units() {
        let cases = [
            (-5, "0s"),
            (59, "59s"),
            (60, "1m"),
            (3_599, "59m"),
            (3_600, "1h 0m"),
            (86_399, "23h 59m"),
            (86_400, "1d 0h"),
            (273_600, "3d 4h"),
        ];
        for (seconds, expected) in cases {
            assert_eq!(
                format_duration(SignedDuration::from_secs(seconds)),
                expected
            );
        }
    }

    #[test]
    fn describes_resets() {
        let limit = |resets_at| Limit {
            label: "weekly".to_owned(),
            used_percent: 10.0,
            resets_at,
        };
        // A Tuesday evening, two hours behind UTC.
        let now: ZonedDateTime = "2026-12-29T22:00-02:00[-02:00]".parse().unwrap();
        let after = |minutes| Some(now.timestamp() + SignedDuration::from_mins(minutes));

        let cases = [
            (after(90), "resets in 1h 30m (23:30)"),
            (after(150), "resets in 2h 30m (Wed 00:30)"),
            (after(0), "reset due"),
            (None, "no reset time"),
        ];
        for (resets_at, expected) in cases {
            assert_eq!(limit(resets_at).reset_text(&now), expected);
        }
    }
}
