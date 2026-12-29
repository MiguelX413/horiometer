//! Exchanges JSON messages, one per line, with a command-line tool.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::source::ReadError;

pub const TIMEOUT: Duration = Duration::from_secs(30);

/// How long a tool may take to exit once its input closes.
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs `command`, sends it `requests`, and returns the first message for which
/// `is_answer` is true.
pub fn ask(
    mut command: Command,
    requests: &[Value],
    timeout: Duration,
    is_answer: impl Fn(&Value) -> bool,
) -> Result<Value, ReadError> {
    let program = command.get_program().to_string_lossy().into_owned();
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

    let (sender, messages) = mpsc::channel();
    thread::spawn(move || {
        BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok())
            .try_for_each(|message: Value| sender.send(message))
    });

    // A failed write means the tool has stopped, which also ends `messages`.
    let _ = requests
        .iter()
        .try_for_each(|request| writeln!(stdin, "{request}"));

    let deadline = Instant::now() + timeout;
    let answer = loop {
        let time_left = deadline.saturating_duration_since(Instant::now());
        match messages.recv_timeout(time_left) {
            Ok(message) if is_answer(&message) => break Ok(message),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => break Err(ReadError::TimedOut { program, timeout }),
            Err(RecvTimeoutError::Disconnected) => break Err(ReadError::Stopped { program }),
        }
    };

    drop(stdin);
    stop(child);
    answer
}

/// Waits for a tool to exit, and kills it only if it takes too long.
///
/// Killing it right away could interrupt it while it saves a renewed login.
fn stop(mut child: Child) {
    let deadline = Instant::now() + EXIT_TIMEOUT;
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    // Both calls fail only if the tool has already exited.
    let _ = child.kill();
    let _ = child.wait();
}

/// Keeps Windows from opening a console window for each tool the GUI runs.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_missing_program() {
        let command = Command::new("horiometer-no-such-program");
        let error = ask(command, &[], TIMEOUT, |_| true).unwrap_err();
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

        #[test]
        fn skips_other_output() {
            let command = sh(r#"read -r request; echo starting; echo '{"id":0}'; echo "$request""#);
            let request = json!({"id": 1});
            let answer = ask(
                command,
                std::slice::from_ref(&request),
                TIMEOUT,
                |message| message["id"] == 1,
            );
            assert_eq!(answer.unwrap(), request);
        }

        #[test]
        fn reports_an_early_exit() {
            let error = ask(sh("exit 1"), &[json!({})], TIMEOUT, |_| true).unwrap_err();
            assert!(matches!(error, ReadError::Stopped { .. }));
        }

        #[test]
        fn times_out() {
            let command = sh("cat > /dev/null");
            let error = ask(command, &[], Duration::from_millis(50), |_| true).unwrap_err();
            assert!(matches!(error, ReadError::TimedOut { .. }));
        }
    }
}
