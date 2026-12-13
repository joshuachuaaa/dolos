![version](https://img.shields.io/badge/version-0.1.0-blue)
![status](https://img.shields.io/badge/status-in%20development-yellow)
![rust](https://img.shields.io/badge/rust-1.97-orange?logo=rust)
![edition](https://img.shields.io/badge/edition-2024-orange)
![license](https://img.shields.io/badge/license-MIT-green)
![platform](https://img.shields.io/badge/platform-Linux-lightgrey)
![built with](https://img.shields.io/badge/built%20with-ratatui-purple)

# Dolos

A terminal dashboard that watches your coding agents (agy and Codex) work.

![Dolos watching three agents](assets/screenshot.png)

## Install

From the repository root, run `cargo install --path .` or build locally with
`cargo build --release`. The minimum Rust version is 1.85.

## Usage

```sh
dolos examples/demo
dolos <folder>
dolos <file>...
dolos --snapshot <folder>
dolos --snapshot --ansi --size 144x29 examples/demo
dolos --snapshot-detail csv-reader examples/demo
```

Dolos picks up new jobs and appended log lines every half second. Snapshots
print one frame as plain text by default. Add `--ansi` to keep terminal colours.

## Keys

| Screen | Keys |
| --- | --- |
| Board | Arrows or `h j k l` move between jobs. Press `↓` or `j` on the bottom grid row to enter Finished. Keep moving down to see older jobs. `Enter` opens the selected job's history. |
| History | `↑ ↓` or `k j` scroll. `PgUp PgDn` move a page. `Home` jumps to the start, `End` follows new entries and `Esc` returns to the board. |
| Both | `q` or `Ctrl-C` quits. |

## Working panels and Finished

The grid shows work in progress, including stalled jobs and jobs waiting on
background tasks. Each panel names the job, worker and worktree. The first
line shows run time, model, effort, Codex speed, time since the last event,
tokens and changed files.
Below it are the current action, background tasks, last failed command,
checklist and latest message. A successful retry clears the failure, including
when the same program runs the same script with different arguments.

Finished lists ended jobs newest first. Each row shows the worker, model,
run time and time since the job ended. A green ✓ marks success with a short
message. A red ✗ shows why the job stopped. The list takes up to about a
third of the screen, with `+N more` for older jobs. A new run in the same log
returns its job to the grid. History keeps earlier runs, command exits and
final reports.

A yellow Codex model label means the recorded effort or speed differs from the
expected `max` and `fast`. Change either with `--expect-effort high` or
`--expect-tier normal`. These flags only affect highlighting.

## Log formats

Save each worker's stdout as JSON Lines and capture stderr separately.
Put the worktree path in `<job>.cwd` beside the logs. Append resumed runs
to the same file.

- For **agy** (Google's Antigravity CLI) in headless stream-json mode, use
  `<job>.agy.jsonl` and `<job>.agy.err`. Dolos splits the effort from
  `init.model` and uses `init.cwd` when the side file is absent.
- For **Codex** `exec --json`, use `<job>.codex.jsonl` and `<job>.codex.err`.
  Dolos matches the thread ID to a rollout under `~/.codex/sessions/`.
  On startup, Dolos matches completed items in order to recover their times.
  A running command uses the last known session time before it started.
  When a time is missing or item types diverge, Dolos leaves the timing blank.
  Applied settings give the model, effort and tier. The latest turn overrides
  model and effort. Priority service appears as `fast`, otherwise `normal`.

The demo uses synthetic logs and bundled sessions. It runs without an agent account.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

[MIT](LICENSE)
