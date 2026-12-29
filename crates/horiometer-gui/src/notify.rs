//! Desktop notifications about limits that fill up or reset.

use std::{
    collections::{HashMap, hash_map::Entry},
    thread,
};

use horiometer_core::{Account, Limit};
use jiff::{Timestamp, ZonedDateTime};
use notify_rust::{Notification, NotificationResponse};
use tokio::sync::mpsc::UnboundedSender;

use crate::Action;

/// By how many points usage may fall without counting as a reset, since providers
/// sometimes correct it.
const CORRECTION: f32 = 5.0;

pub struct Notifier {
    /// The percentages to announce. If there are none, resets are not announced either.
    thresholds: Vec<u8>,
    /// Told to open the window when the user clicks a notification.
    actions: UnboundedSender<Action>,
    /// The last state of each limit, by the index of its account and its label.
    seen: HashMap<(usize, String), Seen>,
}

impl Notifier {
    pub fn new(thresholds: Vec<u8>, actions: UnboundedSender<Action>) -> Self {
        Self {
            thresholds,
            actions,
            seen: HashMap::new(),
        }
    }

    /// Announces what changed since the last call.
    pub fn update(&mut self, accounts: &[Account]) {
        if self.thresholds.is_empty() {
            return;
        }
        let now = ZonedDateTime::now();
        for (index, account) in accounts.iter().enumerate() {
            for limit in account.limits() {
                let event = match self.seen.entry((index, limit.label.clone())) {
                    Entry::Occupied(mut seen) => {
                        seen.get_mut()
                            .update(limit, &self.thresholds, now.timestamp())
                    }
                    Entry::Vacant(entry) => {
                        entry.insert(Seen::new(limit));
                        None
                    }
                };
                if let Some(event) = event {
                    let (name, label) = (account.name(), &limit.label);
                    let summary = match event {
                        Event::Reached => {
                            format!("{name}: {label} limit {:.0}% used", limit.used_percent)
                        }
                        Event::Reset => format!("{name}: {label} limit has reset"),
                    };
                    let body = match limit.resets_at {
                        Some(_) => limit.reset_text(&now),
                        None => String::new(),
                    };
                    self.show(summary, body);
                }
            }
        }
    }

    fn show(&self, summary: String, body: String) {
        let actions = self.actions.clone();
        // Waiting for a click blocks until the notification closes.
        thread::spawn(move || {
            let mut notification = Notification::new();
            notification
                .appname("horiometer")
                .summary(&summary)
                .body(&body);
            // Linux reports clicks only for this action. Elsewhere, it would add a button.
            if cfg!(target_os = "linux") {
                notification.action("default", "Open");
            }
            let result = notification.show().and_then(|shown| {
                shown.wait_for_response(|response: &NotificationResponse| {
                    if response.is_default_action() {
                        // This fails only while the program exits.
                        let _ = actions.send(Action::Open);
                    }
                })
            });
            if let Err(error) = result {
                eprintln!("could not show a notification: {error}");
            }
        });
    }
}

#[derive(Debug, PartialEq)]
enum Event {
    /// Usage reached a threshold.
    Reached,
    /// A limit that was used up has reset.
    Reset,
}

struct Seen {
    limit: Limit,
    /// The highest usage since the limit last reset.
    peak: f32,
}

impl Seen {
    fn new(limit: &Limit) -> Self {
        Self {
            limit: limit.clone(),
            peak: limit.used_percent,
        }
    }

    fn update(&mut self, limit: &Limit, thresholds: &[u8], now: Timestamp) -> Option<Event> {
        if *limit == self.limit {
            return None;
        }
        let used = limit.used_percent;
        let reset_passed = self.limit.resets_at.is_some_and(|reset| reset <= now)
            && limit.resets_at.is_none_or(|reset| reset > now);
        let has_reset = reset_passed || used < self.peak - CORRECTION;
        let was_used_up = self.peak >= 100.0;
        let announced = if has_reset { 0.0 } else { self.peak };
        *self = Self {
            limit: limit.clone(),
            peak: announced.max(used),
        };

        if has_reset && was_used_up && used < 100.0 {
            return Some(Event::Reset);
        }
        thresholds
            .iter()
            .map(|&threshold| f32::from(threshold))
            .any(|threshold| announced < threshold && threshold <= used)
            .then_some(Event::Reached)
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    const START: Timestamp = Timestamp::UNIX_EPOCH;

    /// Feeds readings of the usage and the reset time, taken a minute apart, and
    /// collects the events. Times are in minutes after the first reading.
    fn events(readings: &[(f32, Option<i64>)]) -> Vec<Option<Event>> {
        let after = |minutes| START + SignedDuration::from_mins(minutes);
        let mut limits = readings.iter().map(|&(used_percent, reset)| Limit {
            label: "5-hour".to_owned(),
            used_percent,
            resets_at: reset.map(after),
        });
        let mut seen = Seen::new(&limits.next().unwrap());
        limits
            .zip(1..)
            .map(|(limit, minute)| seen.update(&limit, &[25, 50, 75, 90, 100], after(minute)))
            .collect()
    }

    #[test]
    fn announces_each_threshold_once() {
        let readings = [24.9, 25.0, 30.0, 80.0, 89.9, 100.0, 100.0].map(|used| (used, None));
        let reached = || Some(Event::Reached);
        assert_eq!(
            events(&readings),
            [reached(), None, reached(), None, reached(), None]
        );
    }

    #[test]
    fn ignores_corrections() {
        let readings = [70.0, 75.0, 74.0, 71.0, 75.0].map(|used| (used, None));
        assert_eq!(events(&readings), [Some(Event::Reached), None, None, None]);
    }

    #[test]
    fn announces_the_reset_of_a_used_up_limit() {
        let reset = [Some(Event::Reset)];
        assert_eq!(events(&[(100.0, Some(1)), (0.0, Some(300))]), reset);
        assert_eq!(events(&[(100.0, Some(1)), (0.0, None)]), reset);
        // The provider may reset a limit early.
        assert_eq!(events(&[(100.0, Some(60)), (2.0, Some(60))]), reset);
    }

    #[test]
    fn announces_thresholds_again_after_a_reset() {
        let readings = [(80.0, Some(1)), (3.0, Some(300)), (26.0, Some(300))];
        assert_eq!(events(&readings), [None, Some(Event::Reached)]);
        // Usage may already be high again at the first reading.
        let readings = [(26.0, Some(1)), (27.0, Some(300))];
        assert_eq!(events(&readings), [Some(Event::Reached)]);
    }

    #[test]
    fn waits_for_the_provider_to_apply_a_reset() {
        let readings = [(100.0, Some(1)), (99.0, Some(1)), (0.0, Some(300))];
        assert_eq!(events(&readings), [None, Some(Event::Reset)]);
    }
}
