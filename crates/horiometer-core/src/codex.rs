use std::{collections::BTreeMap, path::PathBuf};

use async_trait::async_trait;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{
    Limit, cli,
    source::{ReadError, Source},
};

const REQUEST_ID: u32 = 1;

/// Reads a `ChatGPT` account's limits through the Codex CLI's app server.
pub struct CodexCli {
    pub command: PathBuf,
    /// Overrides `CODEX_HOME`, which selects the login.
    pub config_dir: Option<PathBuf>,
}

#[async_trait]
impl Source for CodexCli {
    async fn read(&self) -> Result<Vec<Limit>, ReadError> {
        let mut command = Command::new(&self.command);
        command.arg("app-server");
        if let Some(dir) = &self.config_dir {
            command.env("CODEX_HOME", dir);
        }
        let client = json!({"name": "horiometer", "version": env!("CARGO_PKG_VERSION")});
        let requests = [
            json!({"id": 0, "method": "initialize", "params": {"clientInfo": client}}),
            json!({"method": "initialized"}),
            json!({"id": REQUEST_ID, "method": "account/rateLimits/read"}),
        ];
        let answer = cli::ask(command, &requests, cli::TIMEOUT, |message| {
            message["id"] == REQUEST_ID
        })
        .await?;
        parse(answer)
    }
}

fn parse(answer: Value) -> Result<Vec<Limit>, ReadError> {
    let answer: Answer = serde_json::from_value(answer)?;
    if let Some(error) = answer.error {
        return Err(ReadError::Unavailable(error.message));
    }
    let limits: Vec<_> = answer.result.map_or_default(RateLimits::into_limits);
    if limits.is_empty() {
        return Err(ReadError::Unavailable(
            "Codex reported no limits".to_owned(),
        ));
    }
    Ok(limits)
}

#[derive(Deserialize)]
struct Answer {
    result: Option<RateLimits>,
    error: Option<RpcError>,
}

#[derive(Deserialize)]
struct RpcError {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimits {
    rate_limits: Bucket,
    /// Every bucket, including the one in `rate_limits`.
    rate_limits_by_limit_id: Option<BTreeMap<String, Bucket>>,
}

impl RateLimits {
    /// Lists the account-wide limits first, then those of single models.
    fn into_limits(self) -> Vec<Limit> {
        let main = self.rate_limits;
        let mut others = self.rate_limits_by_limit_id.unwrap_or_default();
        if let Some(id) = &main.limit_id {
            others.remove(id);
        }

        let mut limits: Vec<_> = main.windows().map(|window| window.to_limit(None)).collect();
        for (id, bucket) in &others {
            let name = bucket.limit_name.as_ref().unwrap_or(id);
            limits.extend(bucket.windows().map(|window| window.to_limit(Some(name))));
        }
        limits
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    limit_id: Option<String>,
    limit_name: Option<String>,
    primary: Option<Window>,
    secondary: Option<Window>,
}

impl Bucket {
    fn windows(&self) -> impl Iterator<Item = &Window> {
        self.primary.iter().chain(&self.secondary)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: f32,
    #[serde(rename = "windowDurationMins")]
    minutes: Option<u32>,
    resets_at: Option<i64>,
}

impl Window {
    fn to_limit(&self, model: Option<&str>) -> Limit {
        let window = self.minutes.map_or_else(|| "usage".to_owned(), window_name);
        Limit {
            label: match model {
                Some(model) => format!("{model} {window}"),
                None => window,
            },
            used_percent: self.used_percent,
            resets_at: self
                .resets_at
                .and_then(|seconds| Timestamp::from_second(seconds).ok()),
        }
    }
}

fn window_name(minutes: u32) -> String {
    const HOUR: u32 = 60;
    const DAY: u32 = 24 * HOUR;
    const WEEK: u32 = 7 * DAY;

    if minutes == WEEK {
        "weekly".to_owned()
    } else if minutes.is_multiple_of(DAY) {
        format!("{}-day", minutes / DAY)
    } else if minutes.is_multiple_of(HOUR) {
        format!("{}-hour", minutes / HOUR)
    } else {
        format!("{minutes}-minute")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_account_limits_before_model_limits() {
        let main = json!({
            "limitId": "codex",
            "limitName": null,
            "primary": {"usedPercent": 100, "windowDurationMins": 300, "resetsAt": 1_798_537_022},
            "secondary": {"usedPercent": 31, "windowDurationMins": 10_080, "resetsAt": null},
        });
        let model = json!({
            "limitId": "a_model",
            "limitName": "Some Model",
            "primary": {"usedPercent": 5, "windowDurationMins": 10_080, "resetsAt": null},
            "secondary": null,
        });
        let answer = json!({
            "id": REQUEST_ID,
            "result": {
                "rateLimits": main,
                "rateLimitsByLimitId": {"a_model": model, "codex": main},
            },
        });
        let limit = |label: &str, used_percent, resets_at| Limit {
            label: label.to_owned(),
            used_percent,
            resets_at,
        };

        assert_eq!(
            parse(answer).unwrap(),
            [
                limit("5-hour", 100.0, Timestamp::from_second(1_798_537_022).ok()),
                limit("weekly", 31.0, None),
                limit("Some Model weekly", 5.0, None),
            ]
        );
    }

    #[test]
    fn passes_on_provider_errors() {
        let message = "codex account authentication required to read rate limits";
        let answer = json!({"id": REQUEST_ID, "error": {"code": -32600, "message": message}});
        assert_eq!(parse(answer).unwrap_err().to_string(), message);
    }

    #[test]
    fn rejects_an_answer_without_limits() {
        let answer = json!({"id": REQUEST_ID, "result": {"rateLimits": {}}});
        assert!(matches!(parse(answer), Err(ReadError::Unavailable(_))));
    }

    #[test]
    fn names_windows() {
        let cases = [
            (300, "5-hour"),
            (10_080, "weekly"),
            (1_440, "1-day"),
            (90, "90-minute"),
        ];
        for (minutes, expected) in cases {
            assert_eq!(window_name(minutes), expected);
        }
    }
}
