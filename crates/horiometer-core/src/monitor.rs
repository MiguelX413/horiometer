use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use jiff::{SignedDuration, Timestamp};

use crate::{
    Config, Limit,
    limit::format_duration,
    source::{ReadError, Source},
};

/// Keeps the readings of every configured account up to date.
///
/// Each account is read on its own thread, so a slow one does not delay the
/// others.
pub struct Monitor {
    accounts: Vec<Account>,
    refresh_interval: SignedDuration,
}

impl Monitor {
    /// Starts reading every account in `config`.
    ///
    /// `on_result` runs on a background thread whenever [`Monitor::update`] has
    /// a new result to collect.
    pub fn start(config: &Config, on_result: impl Fn() + Send + Sync + 'static) -> Self {
        let on_result: Arc<dyn Fn() + Send + Sync> = Arc::new(on_result);
        Self {
            accounts: config
                .accounts
                .iter()
                .map(|account| {
                    Account::start(
                        account.name.clone(),
                        account.source(),
                        Arc::clone(&on_result),
                    )
                })
                .collect(),
            refresh_interval: SignedDuration::from_mins(config.refresh_minutes.get().into()),
        }
    }

    #[must_use]
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    /// Collects finished readings and starts those that are due.
    ///
    /// Interfaces should call this about once a second.
    pub fn update(&mut self, now: Timestamp) {
        for account in &mut self.accounts {
            account.update(now, self.refresh_interval);
        }
    }

    /// Blocks until every reading in progress has finished.
    pub fn wait(&mut self) {
        for account in &mut self.accounts {
            account.wait(self.refresh_interval);
        }
    }

    /// Reads every account now, except those already being read.
    pub fn refresh(&mut self) {
        self.accounts.iter_mut().for_each(Account::refresh);
    }
}

pub struct Account {
    name: String,
    reading: Option<Reading>,
    error: Option<ReadError>,
    refreshing: bool,
    next_refresh: Timestamp,
    requests: Sender<()>,
    results: Receiver<Result<Reading, ReadError>>,
}

/// The limits of one account at one moment.
struct Reading {
    limits: Vec<Limit>,
    taken_at: Timestamp,
}

impl Account {
    fn start(
        name: String,
        source: Box<dyn Source>,
        on_result: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (requests, incoming_requests) = mpsc::channel();
        let (outgoing_results, results) = mpsc::channel();
        thread::spawn(move || {
            for () in incoming_requests {
                let result = source.read().map(|limits| Reading {
                    limits,
                    taken_at: Timestamp::now(),
                });
                if outgoing_results.send(result).is_err() {
                    break;
                }
                on_result();
            }
        });

        let mut account = Self {
            name,
            reading: None,
            error: None,
            refreshing: false,
            next_refresh: Timestamp::MAX,
            requests,
            results,
        };
        account.refresh();
        account
    }

    fn update(&mut self, now: Timestamp, refresh_interval: SignedDuration) {
        if let Ok(result) = self.results.try_recv() {
            self.finish(result, now + refresh_interval);
        }
        if now >= self.next_refresh {
            self.refresh();
        }
    }

    fn wait(&mut self, refresh_interval: SignedDuration) {
        if self.refreshing
            && let Ok(result) = self.results.recv()
        {
            self.finish(result, Timestamp::now() + refresh_interval);
        }
    }

    fn finish(&mut self, result: Result<Reading, ReadError>, next_refresh: Timestamp) {
        self.refreshing = false;
        self.next_refresh = next_refresh;
        match result {
            Ok(reading) => {
                self.reading = Some(reading);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn refresh(&mut self) {
        if !self.refreshing {
            self.refreshing = self.requests.send(()).is_ok();
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The limits from the last successful reading.
    #[must_use]
    pub fn limits(&self) -> &[Limit] {
        self.reading.as_ref().map_or(&[], |reading| &reading.limits)
    }

    #[must_use]
    pub fn is_refreshing(&self) -> bool {
        self.refreshing
    }

    /// Why the last attempt to read the account failed, if it did.
    ///
    /// Any [`limits`](Self::limits) are then left over from an earlier reading.
    #[must_use]
    pub fn error(&self) -> Option<&ReadError> {
        self.error.as_ref()
    }

    /// Describes the age of the reading and the last error, such as
    /// "updated 3m ago".
    #[must_use]
    pub fn status(&self, now: Timestamp) -> String {
        let age = |reading: &Reading| format_duration(now.duration_since(reading.taken_at));
        match (&self.reading, &self.error) {
            (Some(reading), Some(error)) => format!("stale, from {} ago: {error}", age(reading)),
            (Some(reading), None) => format!("updated {} ago", age(reading)),
            (None, Some(error)) => error.to_string(),
            (None, None) => "reading".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERVAL: SignedDuration = SignedDuration::from_mins(5);

    /// Answers each reading with the next scripted result.
    struct Script(Receiver<Result<Vec<Limit>, ReadError>>);

    impl Source for Script {
        fn read(&self) -> Result<Vec<Limit>, ReadError> {
            self.0.recv().unwrap()
        }
    }

    struct Fixture {
        account: Account,
        answers: Sender<Result<Vec<Limit>, ReadError>>,
        results: Receiver<()>,
    }

    impl Fixture {
        fn new() -> Self {
            let (answers, script) = mpsc::channel();
            let (on_result, results) = mpsc::channel();
            let account = Account::start(
                "Test".to_owned(),
                Box::new(Script(script)),
                Arc::new(move || on_result.send(()).unwrap()),
            );
            Self {
                account,
                answers,
                results,
            }
        }

        fn answer(&mut self, answer: Result<Vec<Limit>, ReadError>, now: Timestamp) {
            self.answers.send(answer).unwrap();
            self.results.recv().unwrap();
            self.account.update(now, INTERVAL);
        }
    }

    fn limits() -> Vec<Limit> {
        vec![Limit {
            label: "weekly".to_owned(),
            used_percent: 40.0,
            resets_at: None,
        }]
    }

    fn offline() -> ReadError {
        ReadError::Unavailable("offline".to_owned())
    }

    #[test]
    fn refreshes_when_due() {
        let mut fixture = Fixture::new();
        let now = Timestamp::now();
        assert!(fixture.account.is_refreshing());

        fixture.answer(Ok(limits()), now);
        assert!(!fixture.account.is_refreshing());
        assert_eq!(fixture.account.limits(), limits());

        fixture.account.update(now + INTERVAL / 2, INTERVAL);
        assert!(!fixture.account.is_refreshing());
        fixture.account.update(now + INTERVAL, INTERVAL);
        assert!(fixture.account.is_refreshing());
    }

    #[test]
    fn keeps_the_last_reading_after_a_failure() {
        let mut fixture = Fixture::new();
        fixture.answer(Ok(limits()), Timestamp::now());
        fixture.account.refresh();
        fixture.answer(Err(offline()), Timestamp::now());

        let account = &fixture.account;
        let later = account.reading.as_ref().unwrap().taken_at + SignedDuration::from_mins(7);
        assert_eq!(account.limits(), limits());
        assert!(account.error().is_some());
        assert_eq!(account.status(later), "stale, from 7m ago: offline");
    }

    #[test]
    fn recovers_from_a_failure() {
        let mut fixture = Fixture::new();
        fixture.answer(Err(offline()), Timestamp::now());
        assert_eq!(fixture.account.status(Timestamp::now()), "offline");

        fixture.account.refresh();
        fixture.answer(Ok(limits()), Timestamp::now());
        assert!(fixture.account.error().is_none());
        assert_eq!(fixture.account.limits(), limits());
    }

    #[test]
    fn waits_for_a_reading_in_progress() {
        let mut fixture = Fixture::new();
        fixture.answers.send(Ok(limits())).unwrap();
        fixture.account.wait(INTERVAL);
        assert_eq!(fixture.account.limits(), limits());

        // Returns at once when there is nothing to wait for.
        fixture.account.wait(INTERVAL);
    }

    #[test]
    fn ignores_refreshes_while_reading() {
        let mut fixture = Fixture::new();
        fixture.account.refresh();
        fixture.answer(Ok(limits()), Timestamp::now());

        // A second request would have made the account read again.
        fixture.answers.send(Ok(Vec::new())).unwrap();
        assert!(
            fixture
                .results
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err()
        );
    }
}
