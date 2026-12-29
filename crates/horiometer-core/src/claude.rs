use std::path::PathBuf;

use async_trait::async_trait;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::{
    Limit, cli,
    source::{ReadError, Source},
};

const REQUEST_ID: &str = "usage";

/// Reads a Claude account's limits through Claude Code, without prompting a
/// model.
pub struct ClaudeCli {
    pub command: PathBuf,
    /// Overrides `CLAUDE_CONFIG_DIR`, which selects the login.
    pub config_dir: Option<PathBuf>,
}

#[async_trait]
impl Source for ClaudeCli {
    async fn read(&self) -> Result<Vec<Limit>, ReadError> {
        let mut command = Command::new(&self.command);
        command.args([
            "--print",
            "--verbose",
            "--input-format=stream-json",
            "--output-format=stream-json",
            "--no-session-persistence",
            // Keeps the user's hooks, plugins, and MCP servers from starting.
            "--safe-mode",
        ]);
        if let Some(dir) = &self.config_dir {
            command.env("CLAUDE_CONFIG_DIR", dir);
        }
        let request = json!({
            "type": "control_request",
            "request_id": REQUEST_ID,
            // Without `skip_behaviors`, Claude Code scans a week of transcripts.
            "request": {"subtype": "get_usage", "skip_behaviors": true},
        });
        let answer = cli::ask(command, &[request], cli::TIMEOUT, |message| {
            message["response"]["request_id"] == REQUEST_ID
        })
        .await?;
        parse(answer)
    }
}

fn parse(mut answer: Value) -> Result<Vec<Limit>, ReadError> {
    let usage = match serde_json::from_value(answer["response"].take())? {
        Response::Success { response } => response,
        Response::Error { error } => return Err(ReadError::Unavailable(error)),
    };
    let limits = usage.rate_limits.map_or_default(RateLimits::into_limits);
    if limits.is_empty() {
        return Err(ReadError::Unavailable(
            "Claude reported no limits; check that this account is logged in with a subscription"
                .to_owned(),
        ));
    }
    Ok(limits)
}

#[derive(Deserialize)]
#[serde(tag = "subtype", rename_all = "lowercase")]
enum Response {
    Success { response: Usage },
    Error { error: String },
}

#[derive(Deserialize)]
struct Usage {
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct RateLimits {
    five_hour: Option<Window>,
    seven_day: Option<Window>,
    seven_day_opus: Option<Window>,
    seven_day_sonnet: Option<Window>,
    model_scoped: Option<Vec<ModelWindow>>,
}

impl RateLimits {
    fn into_limits(self) -> Vec<Limit> {
        let named = [
            ("5-hour", self.five_hour),
            ("weekly", self.seven_day),
            ("Opus weekly", self.seven_day_opus),
            ("Sonnet weekly", self.seven_day_sonnet),
        ];
        let mut limits: Vec<_> = named
            .into_iter()
            .filter_map(|(label, window)| window?.into_limit(label.to_owned()))
            .collect();
        for model in self.model_scoped.unwrap_or_default() {
            let label = format!("{} weekly", model.display_name);
            // Opus and Sonnet may appear both here and in their own fields.
            if limits.iter().all(|limit| limit.label != label) {
                limits.extend(model.window.into_limit(label));
            }
        }
        limits
    }
}

#[derive(Deserialize)]
struct ModelWindow {
    display_name: String,
    #[serde(flatten)]
    window: Window,
}

#[derive(Deserialize)]
struct Window {
    utilization: Option<f32>,
    resets_at: Option<Timestamp>,
}

impl Window {
    /// Returns `None` if Claude does not know how much has been used.
    fn into_limit(self, label: String) -> Option<Limit> {
        Some(Limit {
            label,
            used_percent: self.utilization?,
            resets_at: self.resets_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn success(rate_limits: &Value) -> Value {
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": REQUEST_ID,
                "response": {"subscription_type": "pro", "rate_limits": rate_limits},
            },
        })
    }

    fn limit(label: &str, used_percent: f32, resets_at: Option<&str>) -> Limit {
        Limit {
            label: label.to_owned(),
            used_percent,
            resets_at: resets_at.map(|time| time.parse().unwrap()),
        }
    }

    #[test]
    fn lists_account_and_model_limits() {
        let reset = "2026-12-29T11:10:00+00:00";
        let answer = success(&json!({
            "five_hour": {"utilization": 18, "resets_at": reset},
            "seven_day": {"utilization": 2.5, "resets_at": null},
            "seven_day_opus": {"utilization": 7, "resets_at": null},
            "seven_day_sonnet": null,
            "model_scoped": [
                {"display_name": "Opus", "utilization": 7, "resets_at": null},
                {"display_name": "Fable", "utilization": 40, "resets_at": reset},
            ],
            "extra_usage": {"is_enabled": false},
        }));

        assert_eq!(
            parse(answer).unwrap(),
            [
                limit("5-hour", 18.0, Some(reset)),
                limit("weekly", 2.5, None),
                limit("Opus weekly", 7.0, None),
                limit("Fable weekly", 40.0, Some(reset)),
            ]
        );
    }

    #[test]
    fn skips_windows_without_usage() {
        let answer = success(&json!({
            "five_hour": {"utilization": null, "resets_at": null},
            "seven_day": {"utilization": 2, "resets_at": null},
            "model_scoped": null,
        }));
        assert_eq!(parse(answer).unwrap(), [limit("weekly", 2.0, None)]);
    }

    #[test]
    fn reports_a_logged_out_account() {
        let error = parse(success(&Value::Null)).unwrap_err();
        assert!(matches!(error, ReadError::Unavailable(_)));
    }

    #[test]
    fn passes_on_provider_errors() {
        let answer = json!({
            "response": {"subtype": "error", "request_id": REQUEST_ID, "error": "not supported"},
        });
        assert_eq!(parse(answer).unwrap_err().to_string(), "not supported");
    }
}
