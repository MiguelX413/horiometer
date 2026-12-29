use std::{io, time::Duration};

use crate::Limit;

/// A way to read one account's limits, such as a command-line tool or a web API.
pub trait Source: Send {
    /// Reads the account's current limits, blocking until they arrive.
    ///
    /// # Errors
    ///
    /// Returns an error if the source cannot be reached or reports no limits.
    fn read(&self) -> Result<Vec<Limit>, ReadError>;
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("could not run `{program}`: {error}")]
    Spawn { program: String, error: io::Error },
    #[error("`{program}` stopped before answering")]
    Stopped { program: String },
    #[error("`{program}` did not answer within {} seconds", .timeout.as_secs())]
    TimedOut { program: String, timeout: Duration },
    #[error("could not understand the answer: {0}")]
    Json(#[from] serde_json::Error),
    /// The provider's own explanation, or why its answer has no limits.
    #[error("{0}")]
    Unavailable(String),
}
