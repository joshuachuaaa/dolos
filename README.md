![version](https://img.shields.io/badge/version-0.1.0-blue)
![status](https://img.shields.io/badge/status-in%20development-yellow)
![rust](https://img.shields.io/badge/rust-1.97-orange?logo=rust)
![edition](https://img.shields.io/badge/edition-2024-orange)
![license](https://img.shields.io/badge/license-MIT-green)
![platform](https://img.shields.io/badge/platform-Linux-lightgrey)
![built with](https://img.shields.io/badge/built%20with-ratatui-purple)

# Dolos

A terminal dashboard that watches agy, Codex and OpenCode jobs. Watching logs
works offline. You can also ask OpenCode to trace code through a Git folder.

![Dolos showing two working agents and two jobs in Finished](assets/screenshot.png)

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

Dolos scans for new logs and appended records, then waits half a second
before the next poll. It drops deleted directory entries and marks missing
explicit files as unavailable. A replacement or detected rewrite starts a
fresh history. Use regular files on local storage for logs and side files.

Snapshots print one plain text frame. Add `--ansi` to keep terminal colours.
If two jobs share a name, pass the log path to `--snapshot-detail`. Snapshots
allow up to two seconds of waiting for background replies in total.

## Explore a source folder with OpenCode

Use `--explore` when you want a repository question answered with file and
line references. The model receives the question and the results of the tools
it calls. This may incur provider charges. Choose a folder whose contents
you can share, including local edits.

Install OpenCode v2 (tested with 2.6.4) and configure LithosAI in OpenCode.
The default route is `lithosai/deepseek-ai/DeepSeek-V4.1-Flash-fast#max`.
Check available models with `opencode models`. To choose another configured
route, set `DOLOS_OPENCODE_MODEL`. Dolos uses OpenCode's existing credentials.

From this repository, run the following in a terminal.

```sh
mkdir -p scratch
dolos --explore src scratch/trace.opencode.jsonl "Where does a log line become a dashboard row? Cite files and lines."
dolos --snapshot-detail trace scratch
```

The command prints the answer and creates a new, owner-only log. Give each
run a fresh filename. To follow progress, open `dolos scratch` in another
terminal. In the pipeline, use a path like `"$PIPELINE_LOGS/trace.opencode.jsonl"`
to see it alongside the builders. Ordinary watching and snapshots never call
OpenCode or a model.

- OpenCode runs with a temporary agent profile that permits `glob`, `grep`
  and `read` (files and directories). Shell commands, edits and subagents
  are disabled. Each request has a 16-step limit and a five-minute timeout.
- The tools see a temporary copy of Git-tracked UTF-8 text under the chosen
  folder, including changes on disk. Dolos skips symlinks, hidden paths,
  JSONL logs, OpenCode project settings, agent instruction files and several
  common key and credential filenames. These filters cannot identify all
  secrets. Files above 1 MiB are skipped. For more than 10,000 eligible
  files or 64 MiB, choose a smaller folder.
- Dolos removes the copy when the command exits normally or handles Ctrl-C.
  The log includes tool targets, messages, timing, usage and errors. It omits
  raw tool output and reasoning text. Responses can quote source. OpenCode
  archives the session in its own storage.

To preview the history offline with a synthetic stream, run
`dolos --snapshot-detail walk tests/fixtures/opencode`.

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
tokens and changed files. Narrow panels shorten or omit fields. A dash
(`—`) means a value is unavailable. After ten minutes without an event
the panel shows the job as stalled.

Tokens include output and reasoning across runs. The file count covers
the whole worktree, including changes made outside the job. It counts
Git porcelain status entries with individual untracked files (`-uall`).
Working jobs in the same folder share a count, refreshed about every ten
seconds. Git has 250 ms to respond. Finished jobs stop requesting counts.

Below the numbers are the current action, background tasks, last failed
command, checklist and latest message. A successful retry clears the failure,
including when the same program runs the same script with different
arguments in the same directory.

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
to the same file. Removing a `.cwd` override restores the path from the log
when available. Live readers wait for a newline. Snapshots also accept a
complete final JSON object without one. Dolos flags unfinished records and
skips lines larger than 16 MiB.

- For **agy** (Google's Antigravity CLI) in headless stream-json mode, use
  `<job>.agy.jsonl` and `<job>.agy.err`. Dolos splits the effort from
  `init.model` and uses `init.cwd` when the side file is absent.
  Startup replay estimates event times from step durations, anchored to
  the log's modification time. Older stderr diagnostics are shown separately.
- For **OpenCode** `run --format json`, use `<job>.opencode.jsonl`.
  Dolos reads millisecond timestamps, groups tool steps into a single run
  and adds output and reasoning tokens across steps. The panel shows the
  last completed tool. History shows tool targets and durations. A
  `step_finish` with reason `tool-calls` keeps the job active, `stop` ends
  it successfully and an error marks it stopped. The explorer records the
  requested model and folder. Raw streams may omit both and can contain
  full tool output, so keep them private.
- For **Codex** `exec --json`, use `<job>.codex.jsonl` and `<job>.codex.err`.
  Dolos matches the thread ID to a rollout under `~/.codex/sessions/`.
  On startup, Dolos matches completed items in order to recover their times.
  A running command uses the last preceding session record as a lower
  bound on its start time. Missing or mismatched items have no event time.
  Run time and last activity can fall back to log creation and modification
  times. Live events use the time Dolos first sees them.

  The latest turn overrides model and effort from the latest settings.
  Priority service appears as `fast`, otherwise `normal`. Dolos checks for
  updated settings in the background and retries missing sessions with
  increasing delays of up to 30 seconds.

  Two or more consecutive Markdown tasks in an agent message replace the
  checklist. Use `- [x] Done` and `- [ ] Next` on separate lines. The first
  unchecked task is current while the job runs. The remaining prose appears
  in the panel and history. A newer `todo_list` event also replaces the list.

The demo uses synthetic logs and bundled sessions. It runs without an agent account.

## Skill: fable-agy-pipeline

`skills/fable-agy-pipeline/` is a Claude Code skill for the workflow Dolos was built to watch: Fable (an architect
subagent) designs each stage, agy workers build it in their own git worktrees, Dolos shows their logs, and the main
session reviews, runs an independent held-back check on risky stages, and lands them one at a time.

To install it, copy the folder to `~/.claude/skills/fable-agy-pipeline/`, copy `pipeline.env.example` to
`~/.config/fable-agy-pipeline/pipeline.env` and fill it in, then type `/fable-agy-pipeline` in Claude Code. The
skill opens Dolos on the folder named by `PIPELINE_LOGS`. It expects a `fable-architect` subagent and the `agy` CLI.

## Development

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Licence

[MIT](LICENSE)
