# horiometer
A monitor for AI usage limits, written in Rust.

## Usage
`horiometer` runs in a terminal, and `horiometer-gui` opens a window:

```sh
cargo install --path crates/horiometer
cargo install --path crates/horiometer-gui
```

Both refresh accounts every five minutes, when a limit resets, and on request. If a
refresh fails, the last values stay on screen and are marked as stale.

`horiometer-gui` also has a tray icon, which shows the most-used limit and turns gray
if a reading is stale or missing. Its menu lists every limit. Closing the window
leaves the icon running, unless the desktop has no tray; GNOME needs the
[AppIndicator extension](https://extensions.gnome.org/extension/615/appindicator-support/).
`horiometer-gui --hidden` starts without the window. Only one copy runs at a time, so
starting it again opens the window of the first.

It also notifies you when a limit reaches 25%, 50%, 75%, 90%, or 100%, and when a
used-up limit resets. Click a notification to open the window. To choose other
percentages, set `notify_at` in the [configuration](#configuration).

Bars change color at 25%, 50%, 75%, 90%, and 100% used.

`horiometer --once` prints the limits and exits:

```console
$ horiometer --once
ChatGPT  5-hour  100%  resets in 1h 11m (01:37)
ChatGPT  weekly   31%  resets in 6d 15h (Mon 15:33)
Claude   5-hour   28%  resets in 2h 44m (03:10)
Claude   weekly    3%  resets in 1d 8h (Wed 09:00)
```

Every run asks the providers again, so give `watch` a long interval, such as
`watch -n 300 horiometer --once`.

`horiometer --tsv` does the same for scripts. It separates the account, limit,
percent used, and reset time with tabs. The reset time is in Unix seconds, or empty
if the provider gave none.

```sh
horiometer --tsv | while IFS=$'\t' read -r account limit used resets_at; do
    echo "$account has used $used% of its $limit limit"
done
```

If an account cannot be read, both print its error to standard error, still print
the other accounts, and exit with status 1.

## Configuration
horiometer finds the [Codex](https://github.com/openai/codex) and
[Claude Code](https://github.com/anthropics/claude-code) command-line tools on your
`PATH` and shows the account each one is logged in to.

To add other accounts, create `horiometer/config.toml` in your configuration
directory: `~/.config` on Linux, `~/Library/Application Support` on macOS, or
`%APPDATA%` on Windows.

```toml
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

Claude Code uses `CLAUDE_CONFIG_DIR` instead of `CODEX_HOME`. If a tool is not on your
`PATH`, set `command` to its location.

These settings go above the first `[[accounts]]`:

```toml
refresh_minutes = 5      # the default
notify_at = [80, 95]     # notify at these percentages; [] turns notifications off
ignore = ["codex-cli"]   # do not detect this tool
detect = false           # do not detect any tool
```

## Development
CI has no accounts to read, so run the live test by hand after updating a tool:

```sh
cargo test -- --ignored
```
