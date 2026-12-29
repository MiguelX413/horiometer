use std::{sync::Arc, time::Duration};

use jiff::{SignedDuration, Timestamp};
use tokio::{
    select,
    task::{JoinError, JoinSet},
    time,
};

use crate::{
    Config, ConfigError, Limit,
    limit::format_duration,
    source::{ReadError, Source},
};

/// How long after a reset to read the account, since providers may need a moment to
/// apply it.
const RESET_DELAY: SignedDuration = SignedDuration::from_secs(5);

/// The index of an account and the result of reading it.
type IndexedResult = (usize, Result<Reading, ReadError>);

/// Keeps the readings of every account up to date.
///
/// Accounts are read concurrently, so a slow one does not delay the others.
pub struct Monitor {
    accounts: Vec<Account>,
    refresh_interval: SignedDuration,
    /// The readings in progress.
    readings: JoinSet<IndexedResult>,
}

impl Monitor {
    /// Starts reading every detected or configured account.
    ///
    /// # Errors
    ///
    /// Returns an error if there are no accounts.
    ///
    /// # Panics
    ///
    /// Panics if called outside a Tokio runtime.
    pub fn start(config: &Config) -> Result<Self, ConfigError> {
        let accounts: Vec<_> = config
            .all_accounts()
            .into_iter()
            .map(|account| Account::new(account.name.clone(), account.source()))
            .collect();
        if accounts.is_empty() {
            let path = Config::path().unwrap_or_else(|| "horiometer/config.toml".into());
            return Err(ConfigError::NoAccounts { path });
        }
        let refresh_interval = SignedDuration::from_mins(config.refresh_minutes.get().into());
        Ok(Self::with_accounts(accounts, refresh_interval))
    }

    fn with_accounts(accounts: Vec<Account>, refresh_interval: SignedDuration) -> Self {
        let mut monitor = Self {
            accounts,
            refresh_interval,
            readings: JoinSet::new(),
        };
        monitor.refresh();
        monitor
    }

    #[must_use]
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    /// Reads every account now, except those already being read.
    pub fn refresh(&mut self) {
        self.refresh_due(Timestamp::MAX);
    }

    /// Waits for the next change: a finished reading, or a new one that is due.
    ///
    /// Cancelling this loses nothing. Waiting does not count time while the
    /// computer sleeps, so call it again at least every few seconds.
    pub async fn update(&mut self) {
        let next_refresh = self
            .accounts
            .iter()
            .filter(|account| !account.refreshing)
            .map(|account| account.next_refresh)
            .min()
            .unwrap_or(Timestamp::MAX);
        let time_left = next_refresh.duration_since(Timestamp::now());

        select! {
            Some(reading) = self.readings.join_next() => self.finish(reading),
            () = time::sleep(Duration::try_from(time_left).unwrap_or_default()) => {
                self.refresh_due(Timestamp::now());
            }
        }
    }

    /// Handles finished readings and starts those that are due, without waiting.
    ///
    /// This is [`update`](Self::update) for programs whose main loop is not async.
    ///
    /// # Panics
    ///
    /// Panics if called outside a Tokio runtime.
    pub fn poll(&mut self) {
        while let Some(reading) = self.readings.try_join_next() {
            self.finish(reading);
        }
        self.refresh_due(Timestamp::now());
    }

    /// Waits for every reading in progress to finish.
    pub async fn wait(&mut self) {
        while let Some(reading) = self.readings.join_next().await {
            self.finish(reading);
        }
    }

    fn refresh_due(&mut self, now: Timestamp) {
        for (index, account) in self.accounts.iter_mut().enumerate() {
            if account.refreshing || account.next_refresh > now {
                continue;
            }
            account.refreshing = true;
            let source = Arc::clone(&account.source);
            self.readings.spawn(async move {
                let result = source.read().await.map(|limits| Reading {
                    limits,
                    taken_at: Timestamp::now(),
                });
                (index, result)
            });
        }
    }

    fn finish(&mut self, reading: Result<IndexedResult, JoinError>) {
        let (index, result) = reading.expect("readings do not panic");
        let account = &mut self.accounts[index];
        account.refreshing = false;
        match result {
            Ok(reading) => {
                account.reading = Some(reading);
                account.error = None;
            }
            Err(error) => account.error = Some(error),
        }
        account.schedule_refresh(Timestamp::now(), self.refresh_interval);
    }
}

pub struct Account {
    name: String,
    source: Arc<dyn Source>,
    reading: Option<Reading>,
    error: Option<ReadError>,
    refreshing: bool,
    next_refresh: Timestamp,
}

/// The limits of one account at one moment.
struct Reading {
    limits: Vec<Limit>,
    taken_at: Timestamp,
}

impl Account {
    fn new(name: String, source: Arc<dyn Source>) -> Self {
        Self {
            name,
            source,
            reading: None,
            error: None,
            refreshing: false,
            next_refresh: Timestamp::MIN,
        }
    }

    /// Schedules the next reading after `interval`, or sooner if a limit resets
    /// before then.
    ///
    /// Resets in the past do not count. Otherwise, a provider that keeps reporting
    /// an old reset would be asked again without pause.
    fn schedule_refresh(&mut self, now: Timestamp, interval: SignedDuration) {
        self.next_refresh = self
            .limits()
            .iter()
            .filter_map(|limit| limit.resets_at)
            .filter(|&reset| reset > now)
            .map(|reset| reset + RESET_DELAY)
            .fold(now + interval, Timestamp::min);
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
    use std::{collections::VecDeque, sync::Mutex};

    use async_trait::async_trait;

    use super::*;

    const INTERVAL: SignedDuration = SignedDuration::from_mins(5);

    type Answer = Result<Vec<Limit>, ReadError>;

    /// Answers each reading with the next scripted result.
    struct Script(Mutex<VecDeque<Answer>>);

    #[async_trait]
    impl Source for Script {
        async fn read(&self) -> Answer {
            self.0
                .lock()
                .unwrap()
                .pop_front()
                .expect("an unexpected reading")
        }
    }

    fn monitor<const N: usize>(answers: [Answer; N]) -> Monitor {
        let source = Script(Mutex::new(answers.into()));
        let account = Account::new("Test".to_owned(), Arc::new(source));
        Monitor::with_accounts(vec![account], INTERVAL)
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

    #[tokio::test]
    async fn refreshes_when_due() {
        let mut monitor = monitor([Ok(limits()), Err(offline())]);
        assert!(monitor.accounts[0].is_refreshing());
        monitor.update().await;
        assert!(!monitor.accounts[0].is_refreshing());
        assert_eq!(monitor.accounts[0].limits(), limits());

        let next_refresh = monitor.accounts[0].next_refresh;
        monitor.refresh_due(next_refresh - SignedDuration::from_secs(1));
        assert!(!monitor.accounts[0].is_refreshing());

        monitor.accounts[0].next_refresh = Timestamp::now();
        monitor.update().await;
        assert!(monitor.accounts[0].is_refreshing());
    }

    #[tokio::test]
    async fn polls_without_waiting() {
        let mut monitor = monitor([Ok(limits()), Err(offline())]);
        monitor.poll();
        assert!(monitor.accounts[0].is_refreshing());

        // Lets the reading run.
        tokio::task::yield_now().await;
        monitor.poll();
        assert_eq!(monitor.accounts[0].limits(), limits());

        monitor.accounts[0].next_refresh = Timestamp::now();
        monitor.poll();
        assert!(monitor.accounts[0].is_refreshing());
    }

    #[tokio::test]
    async fn refreshes_after_a_reset() {
        let mut monitor = monitor([Ok(limits())]);
        monitor.wait().await;
        let account = &mut monitor.accounts[0];
        let now = Timestamp::now();
        let minute = SignedDuration::from_mins(1);

        for (resets_at, expected) in [
            (now + minute, now + minute + RESET_DELAY),
            (now + INTERVAL * 2, now + INTERVAL),
            (now - minute, now + INTERVAL),
        ] {
            account.reading.as_mut().unwrap().limits[0].resets_at = Some(resets_at);
            account.schedule_refresh(now, INTERVAL);
            assert_eq!(account.next_refresh, expected);
        }
    }

    #[tokio::test]
    async fn keeps_the_last_reading_after_a_failure() {
        let mut monitor = monitor([Ok(limits()), Err(offline())]);
        monitor.wait().await;
        monitor.refresh();
        monitor.wait().await;

        let account = &monitor.accounts[0];
        let later = account.reading.as_ref().unwrap().taken_at + SignedDuration::from_mins(7);
        assert_eq!(account.limits(), limits());
        assert!(account.error().is_some());
        assert_eq!(account.status(later), "stale, from 7m ago: offline");
    }

    #[tokio::test]
    async fn recovers_from_a_failure() {
        let mut monitor = monitor([Err(offline()), Ok(limits())]);
        monitor.wait().await;
        assert_eq!(monitor.accounts[0].status(Timestamp::now()), "offline");

        monitor.refresh();
        monitor.wait().await;
        assert!(monitor.accounts[0].error().is_none());
        assert_eq!(monitor.accounts[0].limits(), limits());
    }

    #[tokio::test]
    async fn ignores_refreshes_while_reading() {
        // A second reading would find no answer and panic.
        let mut monitor = monitor([Ok(limits())]);
        monitor.refresh();
        monitor.wait().await;
        assert_eq!(monitor.accounts[0].limits(), limits());
    }
}
