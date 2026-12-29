use jiff::{SignedDuration, Timestamp};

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

    /// Describes when the limit resets, such as "resets in 2h 13m".
    #[must_use]
    pub fn reset_text(&self, now: Timestamp) -> String {
        match self.resets_at {
            Some(reset) if reset > now => {
                format!("resets in {}", format_duration(reset.duration_since(now)))
            }
            Some(_) => "reset due".to_owned(),
            None => "no reset time".to_owned(),
        }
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
        let now = Timestamp::UNIX_EPOCH;
        let later = now + SignedDuration::from_mins(90);

        assert_eq!(limit(Some(later)).reset_text(now), "resets in 1h 30m");
        assert_eq!(limit(Some(now)).reset_text(now), "reset due");
        assert_eq!(limit(None).reset_text(now), "no reset time");
    }
}
