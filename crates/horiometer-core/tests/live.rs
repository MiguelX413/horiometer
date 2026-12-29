//! Reads the real accounts on this computer, to notice when a tool changes its
//! output. No prompts are sent.
//!
//! Run with `cargo test -- --ignored`.

use horiometer_core::{Config, Monitor};

#[tokio::test]
#[ignore = "needs an installed tool that is logged in to a plan"]
async fn reads_detected_accounts() {
    let mut monitor = Monitor::start(&Config::default());
    monitor.wait().await;

    assert!(!monitor.accounts().is_empty(), "no tools are installed");
    for account in monitor.accounts() {
        let name = account.name();
        if let Some(error) = account.error() {
            panic!("{name}: {error}");
        }
        for label in ["5-hour", "weekly"] {
            assert!(
                account.limits().iter().any(|limit| limit.label == label),
                "{name} has no {label} limit"
            );
        }
    }
}
