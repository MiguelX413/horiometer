use std::{
    fs, io,
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Deserializer, de::Error as _};

use crate::{claude::ClaudeCli, codex::CodexCli, source::Source};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub refresh_minutes: NonZeroU16,
    /// The percentages of a limit at which to notify the user. If there are none,
    /// there are no notifications at all.
    #[serde(deserialize_with = "percentages")]
    pub notify_at: Vec<u8>,
    /// Whether to watch the default login of each installed tool.
    pub detect: bool,
    /// Tools that `detect` skips.
    pub ignore: Vec<SourceKind>,
    /// Accounts to watch in addition to the detected ones.
    pub accounts: Vec<AccountConfig>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AccountConfig {
    pub name: String,
    pub source: SourceKind,
    /// The program to run instead of the source's usual one.
    pub command: Option<PathBuf>,
    /// The tool's configuration directory, which selects the login.
    pub config_dir: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    ClaudeCli,
    CodexCli,
}

impl SourceKind {
    const ALL: [Self; 2] = [Self::CodexCli, Self::ClaudeCli];

    fn program(self) -> &'static str {
        match self {
            Self::ClaudeCli => "claude",
            Self::CodexCli => "codex",
        }
    }

    fn provider(self) -> &'static str {
        match self {
            Self::ClaudeCli => "Claude",
            Self::CodexCli => "ChatGPT",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not read {}: {error}", .path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("invalid configuration in {}:\n{error}", .path.display())]
    Parse {
        path: PathBuf,
        error: toml::de::Error,
    },
    #[error(
        "no accounts to watch; install a supported tool or add accounts to {}",
        .path.display()
    )]
    NoAccounts { path: PathBuf },
}

impl Config {
    /// The location of the configuration file, or `None` if the user has no
    /// configuration directory.
    #[must_use]
    pub fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("horiometer").join("config.toml"))
    }

    /// Loads the configuration file, or the default configuration if there is
    /// no such file.
    ///
    /// # Errors
    ///
    /// Returns an error if the file exists but cannot be read or is invalid.
    pub fn load() -> Result<Self, ConfigError> {
        Self::path().map_or_else(|| Ok(Self::default()), Self::load_from)
    }

    fn load_from(path: PathBuf) -> Result<Self, ConfigError> {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(ConfigError::Read { path, error }),
        };
        toml::from_str(&text).map_err(|error| ConfigError::Parse { path, error })
    }

    /// Lists the detected accounts, then the configured ones.
    pub(crate) fn all_accounts(&self) -> Vec<AccountConfig> {
        self.accounts_given(|program| which::which(program).is_ok())
    }

    fn accounts_given(&self, is_installed: impl Fn(&str) -> bool) -> Vec<AccountConfig> {
        let detected = SourceKind::ALL
            .into_iter()
            .filter(|kind| self.detect && !self.ignore.contains(kind))
            .filter(|kind| is_installed(kind.program()))
            .map(|kind| AccountConfig {
                name: kind.provider().to_owned(),
                source: kind,
                command: None,
                config_dir: None,
            });
        detected.chain(self.accounts.iter().cloned()).collect()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh_minutes: const { NonZeroU16::new(5).unwrap() },
            notify_at: vec![25, 50, 75, 90, 100],
            detect: true,
            ignore: Vec::new(),
            accounts: Vec::new(),
        }
    }
}

impl AccountConfig {
    pub(crate) fn source(&self) -> Arc<dyn Source> {
        let command = match &self.command {
            Some(command) => expand_home(command),
            None => self.source.program().into(),
        };
        // On Windows, this finds tools such as `codex.cmd`, which cannot be run
        // by the name `codex`.
        let command = which::which(&command).unwrap_or(command);
        let config_dir = self.config_dir.as_deref().map(expand_home);
        match self.source {
            SourceKind::ClaudeCli => Arc::new(ClaudeCli {
                command,
                config_dir,
            }),
            SourceKind::CodexCli => Arc::new(CodexCli {
                command,
                config_dir,
            }),
        }
    }
}

fn percentages<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let percentages = Vec::deserialize(deserializer)?;
    if percentages
        .iter()
        .all(|percent| (1..=100).contains(percent))
    {
        Ok(percentages)
    } else {
        Err(D::Error::custom("percentages must be from 1 to 100"))
    }
}

/// Replaces a leading `~` with the user's home directory.
fn expand_home(path: &Path) -> PathBuf {
    match (path.strip_prefix("~"), dirs::home_dir()) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_accounts() {
        let config: Config = toml::from_str(
            r#"
            refresh_minutes = 10
            notify_at = [80, 95]

            [[accounts]]
            name = "Work"
            source = "codex-cli"
            config_dir = "~/.codex-work"
            "#,
        )
        .unwrap();

        assert_eq!(config.refresh_minutes.get(), 10);
        assert_eq!(config.notify_at, [80, 95]);
        assert_eq!(
            config.accounts,
            [AccountConfig {
                name: "Work".to_owned(),
                source: SourceKind::CodexCli,
                command: None,
                config_dir: Some("~/.codex-work".into()),
            }]
        );
    }

    fn names(config: &str, is_installed: impl Fn(&str) -> bool) -> Vec<String> {
        let config: Config = toml::from_str(config).unwrap();
        config
            .accounts_given(is_installed)
            .into_iter()
            .map(|account| account.name)
            .collect()
    }

    #[test]
    fn detects_installed_tools() {
        assert_eq!(names("", |_| true), ["ChatGPT", "Claude"]);
        assert_eq!(names("", |program| program == "claude"), ["Claude"]);
        assert_eq!(names(r#"ignore = ["codex-cli"]"#, |_| true), ["Claude"]);
        assert_eq!(names("detect = false", |_| true), [""; 0]);
    }

    #[test]
    fn adds_configured_accounts_to_detected_ones() {
        let account = "[[accounts]]\nname = \"Personal\"\nsource = \"claude-cli\"";
        assert_eq!(names(account, |_| true), ["ChatGPT", "Claude", "Personal"]);
        assert_eq!(names(account, |_| false), ["Personal"]);
    }

    #[test]
    fn rejects_mistakes() {
        for text in [
            "refresh_minutes = 0",
            "refresh_seconds = 30",
            "notify_at = [0]",
            "notify_at = [50, 101]",
            "ignore = [\"codex\"]",
            "[[accounts]]\nname = \"Work\"\nsource = \"unknown\"",
            "[[accounts]]\nname = \"Work\"\nsource = \"codex-cli\"\nhome = \"/\"",
        ] {
            assert!(toml::from_str::<Config>(text).is_err(), "accepted {text:?}");
        }
    }

    #[test]
    fn uses_defaults_without_a_file() {
        let config = Config::load_from("no-such-directory/config.toml".into()).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn expands_only_a_leading_home() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_home(Path::new("~/tools")), home.join("tools"));
        assert_eq!(expand_home(Path::new("a/~/b")), Path::new("a/~/b"));
        assert_eq!(expand_home(Path::new("claude")), Path::new("claude"));
    }
}
