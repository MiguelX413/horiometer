# horiometer
A monitor for AI usage limits, written in Rust.

## Usage
```sh
cargo run --release -p horiometer-tui
```

Accounts refresh every five minutes, or when you press `r`. If a refresh fails, the
last values stay on screen and are marked as stale.

## Configuration
Without a configuration file, horiometer watches the default logins of the
[Codex](https://github.com/openai/codex) and
[Claude Code](https://github.com/anthropics/claude-code) command-line tools.

To change that, create `horiometer/config.toml` in your configuration directory:
`~/.config` on Linux, `~/Library/Application Support` on macOS, or `%APPDATA%` on
Windows.

```toml
refresh_minutes = 5

[[accounts]]
name = "Personal"
source = "claude-cli"

[[accounts]]
name = "Work"
source = "codex-cli"
config_dir = "~/.codex-work"
```

`source` is `claude-cli` or `codex-cli`. `config_dir` selects another login of the
same tool. To create the one above:

```sh
mkdir ~/.codex-work
CODEX_HOME=~/.codex-work codex login
```

Claude Code uses `CLAUDE_CONFIG_DIR` instead of `CODEX_HOME`.

If a tool is not on your `PATH`, set `command` to its location. On Windows, a tool
installed with npm also needs its extension, such as `command = "codex.cmd"`.
