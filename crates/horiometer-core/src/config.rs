use std::{
    fs, io,
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;

use crate::{claude::ClaudeCli, codex::CodexCli, source::Source};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub refresh_minutes: NonZeroU16,
    pub accounts: Vec<AccountConfig>,
}

#[derive(Debug, Deserialize, PartialEq)]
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

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not read {}: {error}", .path.display())]
    Read { path: PathBuf, error: io::Error },
    #[error("invalid configuration in {}:\n{error}", .path.display())]
    Parse {
        path: PathBuf,
        error: toml::de::Error,
    },
}

impl Config {
    /// Loads `horiometer/config.toml` from the user's configuration directory,
    /// or the default configuration if there is no such file.
    ///
    /// # Errors
    ///
    /// Returns an error if the file exists but cannot be read or is invalid.
    pub fn load() -> Result<Self, ConfigError> {
        match dirs::config_dir() {
            Some(dir) => Self::load_from(dir.join("horiometer").join("config.toml")),
            None => Ok(Self::default()),
        }
    }

    fn load_from(path: PathBuf) -> Result<Self, ConfigError> {
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(ConfigError::Read { path, error }),
        };
        toml::from_str(&text).map_err(|error| ConfigError::Parse { path, error })
    }
}

impl Default for Config {
    /// Watches the default login of each supported tool.
    fn default() -> Self {
        let account = |name: &str, source| AccountConfig {
            name: name.to_owned(),
            source,
            command: None,
            config_dir: None,
        };
        Self {
            refresh_minutes: const { NonZeroU16::new(5).unwrap() },
            accounts: vec![
                account("ChatGPT", SourceKind::CodexCli),
                account("Claude", SourceKind::ClaudeCli),
            ],
        }
    }
}

impl AccountConfig {
    pub(crate) fn source(&self) -> Arc<dyn Source> {
        let command = |default: &str| match &self.command {
            Some(command) => expand_home(command),
            None => default.into(),
        };
        let config_dir = self.config_dir.as_deref().map(expand_home);
        match self.source {
            SourceKind::ClaudeCli => Arc::new(ClaudeCli {
                command: command("claude"),
                config_dir,
            }),
            SourceKind::CodexCli => Arc::new(CodexCli {
                command: command("codex"),
                config_dir,
            }),
        }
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

            [[accounts]]
            name = "Work"
            source = "codex-cli"
            config_dir = "~/.codex-work"
            "#,
        )
        .unwrap();

        assert_eq!(config.refresh_minutes.get(), 10);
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

    #[test]
    fn keeps_default_accounts_when_none_are_listed() {
        let config: Config = toml::from_str("refresh_minutes = 1").unwrap();
        assert_eq!(config.accounts, Config::default().accounts);
    }

    #[test]
    fn rejects_mistakes() {
        for text in [
            "refresh_minutes = 0",
            "refresh_seconds = 30",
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
