//! Exchanges JSON messages, one per line, with a command-line tool.

use std::{process::Stdio, time::Duration};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time,
};

use crate::source::ReadError;

pub const TIMEOUT: Duration = Duration::from_secs(30);

/// How long a tool may take to exit once its input closes.
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs `command`, sends it `requests`, and returns the first message for which
/// `is_answer` is true.
pub async fn ask(
    mut command: Command,
    requests: &[Value],
    timeout: Duration,
    is_answer: impl Fn(&Value) -> bool,
) -> Result<Value, ReadError> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    hide_console(&mut command);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| ReadError::Spawn {
            program: program.clone(),
            error,
        })?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut lines = BufReader::new(stdout).lines();

    let exchange = async {
        for request in requests {
            let line = format!("{request}\n");
            stdin.write_all(line.as_bytes()).await.ok()?;
        }
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(message) = serde_json::from_str(&line)
                && is_answer(&message)
            {
                return Some(message);
            }
        }
        None
    };
    let answer = match time::timeout(timeout, exchange).await {
        Ok(Some(message)) => Ok(message),
        Ok(None) => Err(ReadError::Stopped { program }),
        Err(_) => Err(ReadError::TimedOut { program, timeout }),
    };

    // Closing its input asks the tool to exit. Killing it right away could
    // interrupt it while it saves a renewed login.
    drop(stdin);
    let exit = async {
        while let Ok(Some(_)) = lines.next_line().await {}
        child.wait().await
    };
    if time::timeout(EXIT_TIMEOUT, exit).await.is_err() {
        // Fails only if the tool has already exited.
        let _ = child.kill().await;
    }
    answer
}

/// Keeps Windows from opening a console window for each tool the GUI runs.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reports_a_missing_program() {
        let command = Command::new("horiometer-no-such-program");
        let error = ask(command, &[], TIMEOUT, |_| true).await.unwrap_err();
        assert!(matches!(error, ReadError::Spawn { .. }));
    }

    #[cfg(unix)]
    mod unix {
        use serde_json::json;

        use super::*;

        fn sh(script: &str) -> Command {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            command
        }

        #[tokio::test]
        async fn skips_other_output() {
            let command = sh(r#"read -r request; echo starting; echo '{"id":0}'; echo "$request""#);
            let request = json!({"id": 1});
            let is_answer = |message: &Value| message["id"] == 1;
            let answer = ask(command, std::slice::from_ref(&request), TIMEOUT, is_answer).await;
            assert_eq!(answer.unwrap(), request);
        }

        #[tokio::test]
        async fn reports_an_early_exit() {
            let error = ask(sh("exit 1"), &[json!({})], TIMEOUT, |_| true)
                .await
                .unwrap_err();
            assert!(matches!(error, ReadError::Stopped { .. }));
        }

        #[tokio::test]
        async fn times_out() {
            let command = sh("cat > /dev/null");
            let error = ask(command, &[], Duration::from_millis(50), |_| true)
                .await
                .unwrap_err();
            assert!(matches!(error, ReadError::TimedOut { .. }));
        }
    }
}
