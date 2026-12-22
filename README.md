![version](https://img.shields.io/badge/version-0.1.0-blue)
![status](https://img.shields.io/badge/status-in%20development-yellow)
![rust](https://img.shields.io/badge/rust-1.97-orange?logo=rust)
![edition](https://img.shields.io/badge/edition-2024-orange)
![license](https://img.shields.io/badge/license-MIT-green)
![platform](https://img.shields.io/badge/platform-Linux-lightgrey)
![built with](https://img.shields.io/badge/built%20with-ratatui-purple)

# Dolos

A terminal dashboard that watches Claude, Freehand, agy, Codex and OpenCode
jobs. Watching logs works offline. You can also ask OpenCode to trace code
through a Git folder, and build features with the pipeline that comes with it.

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

A background thread scans for new logs and appended records, then waits half
a second before the next poll. You can quit while the first scan is in
progress. Dolos drops deleted directory entries and marks missing
explicit files as unavailable. A replacement or detected rewrite starts a
fresh history. Use regular files on local storage for logs and side files.

Snapshots print one plain text frame. Add `--ansi` to keep terminal colours.
If two jobs share a name, pass the log path to `--snapshot-detail`. Snapshots
allow up to two seconds of waiting for background replies in total.

## Check for overlapping work

Open `dolos examples/team` and press `f` to see files grouped by overlap.
The demo uses synthetic logs. These commands also work offline without an
agent account.

```sh
dolos --snapshot-files examples/team
dolos --snapshot-stats --rates examples/team/rates.json examples/team
dolos --diagnose-preview examples/team/verify.agy.jsonl
```

The Files view shows reads (`R`), writes (`W`) and both (`R+W`) in each
job's latest run. On the board, `[f]` marks possible conflicts.

- **Writers** means multiple active jobs wrote or started writing the same
  path. **Read/write** means a reader and a writer share a path.
- **Merge risk** and **Linked R/W** flag overlaps at the same repository
  path across linked Git worktrees. The working copies are separate.
- **Shared read** and **Ended** rows stay visible without raising alerts.
  A new run clears that job's previous file list.

Use absolute worktree paths in the logs or `<job>.cwd` files so Dolos can
match relative filenames across jobs. It tracks structured file operations
and infers a few simple reads such as `cat src/lib.rs`. It cannot see every
read or prove that two accesses happened simultaneously.

While a job runs, Dolos also asks Git which files in its worktree have changed
since its log began, about every ten seconds. This finds writes made through a
shell, which the log does not name. Some changes stay uncredited:

- Git cannot tell who changed a file, so give each job its own worktree. Jobs
  that worked in the same one at the same time are credited only with the
  writes in their logs.
- Ignored files and work the job has already committed do not appear.
- A job that ended before you opened Dolos shows only what its log names.

## Compare worker performance

Press `s` or run `dolos --snapshot-stats <folder>` to group runs by worker
and model. **Runs** includes ongoing work. **OK** counts successes and
**Stop** includes failures and incomplete runs replaced by a new run.
**Mean OK** averages successful runs with known durations. **Retry %** is
the share of commands with a recorded exit code that repeated a failed
command in the same run. Wider terminals show the raw counts too.

Dolos uses reported USD costs when available. To estimate missing costs
from token counts, pass `--rates <file>` to the board or a snapshot.
Use the full model name without the worker prefix. For OpenCode, include
the provider and variant from the run header even when the table shortens
them. Prices are USD per million tokens. The demo uses fictional rates.

```json
{
  "lumen-2-low": {"input": 1.0, "output": 3.0}
}
```

Estimates use one input rate including cached tokens and one output rate
including reasoning. `~` means estimated, `*` indicates a partial total
and `—` means no value is available. No pricing service is contacted.

## Explore a source folder with OpenCode

Use `--explore` when you want a repository question answered with file and
line references. The model receives the question and the results of the tools
it calls. This may incur provider charges. Choose a folder whose contents
you can share, including local edits.

Install OpenCode v2 (tested with 2.6.4) and sign in to a provider in OpenCode.
The default model is DeepSeek V4.1 Flash on LithosAI,
`lithosai/deepseek-ai/DeepSeek-V4.1-Flash-fast#max`. To use another, list yours with
`opencode models` and name one in `DOLOS_OPENCODE_MODEL`, for example in your
shell's startup file. Dolos uses OpenCode's existing credentials.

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

## Diagnose a failure

Run `dolos --diagnose-preview <job-log>` to inspect the proposed prompt
locally. It includes the latest run's stop reason, last unresolved command
failure, up to four tool errors and up to sixteen observed file paths. Dolos
omits raw tool output and withholds some common credential patterns. Check
the preview and the source folder for sensitive data before sharing either.

To send the prompt and allow read-only exploration through the configured
model, run the following with your own source folder and failed job log.
This uses the same limits as `--explore` and may incur provider charges.

```sh
dolos --diagnose src scratch/build.agy.jsonl scratch/diagnosis.opencode.jsonl
```

Dolos rebuilds the prompt from the log at invocation time. The model can
suggest a cause, a fix and a way to verify it. Dolos never starts a diagnosis
automatically.

## Keys

| Screen | Keys |
| --- | --- |
| Board | Arrows or `h j k l` move between jobs. Press `↓` or `j` on the bottom grid row to enter Finished. Keep moving down to see older jobs. `Enter` opens the selected job's history. `f` opens Files and `s` opens Performance. |
| Files and Performance | `↑ ↓` or `k j` scroll. `PgUp PgDn` move a page. `Home End` jump to the ends. Use `f` or `s` to switch or toggle views and `Esc` to return to the board. |
| History | `↑ ↓` or `k j` scroll. `PgUp PgDn` move a page. `Home` jumps to the start, `End` follows new entries and `Esc` returns to the board. |
| Any | `q` or `Ctrl-C` quits. |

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
- For **Freehand** (Microsoft's one-tool harness) `-p --json`, use
  `<job>.freehand.jsonl` (tested with 0.1.6). Its only tool is `bash`, so its
  writes come from Git. Its events have no times and name the model only at
  the end. `launch-bash.sh` adds both. Without them, Dolos uses the time it
  first sees each event. Token counts arrive with the final result.
- For **Claude Code** `-p --output-format stream-json --verbose`, use
  `<job>.claude.jsonl` (tested with 2.1.354). `launch-bash.sh` adds the times
  and the effort. The cost is Claude Code's own figure at list prices, also
  when a Claude plan pays. Tokens and cost arrive with the final result.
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

## Bash-only workers

`skills/fable-agy-pipeline/scripts/launch-bash.sh` gives a task to a worker with a prompt of about 200 words and one
tool, `bash`, in the way of Microsoft's [Freehand](https://github.com/microsoft/FreeHand). It works in any Git
repository and needs no settings file. Choose a worker:

| Worker | Runs | Install | Sign in once |
| --- | --- | --- | --- |
| `freehand` | Freehand itself, on GPT-6.3 Astra | [Freehand](https://github.com/microsoft/FreeHand#install) | `freehand login` for a ChatGPT plan |
| `claude` | Claude Code cut down to the same design, on Claude Opus 5.6 | [Claude Code](https://code.claude.com/docs) 2.1.354 or later | `CLAUDE_CONFIG_DIR=~/.config/dolos-claude claude auth login` for a Claude plan |
| `agy` | Google's Antigravity CLI cut down to the same design, on Gemini Neon | [Antigravity CLI](https://antigravity.google/docs) | `agy login` for a Google plan |

All three also need Linux, Python 3 and [bubblewrap](https://github.com/containers/bubblewrap) (`bwrap`). In a ChatGPT
Business workspace, an organization admin must first allow plan use for open source apps in the OpenAI admin console.
The Claude worker has its own sign-in so that it never picks up an account or an API key by accident. agy cannot show its
model a picture this way, so give work that depends on one to another worker.

Write the task in a file, with a line that says what "Done means", then run this inside your repository:

```sh
/path/to/dolos/skills/fable-agy-pipeline/scripts/launch-bash.sh claude fix-login ~/tasks/fix-login.md
```

It creates a worktree and a branch named `fix-login` from your current commit, prints the `dolos` command that shows
the job, and leaves the changes uncommitted for you to review. To send a follow-up in the same session, run
`resume-bash.sh claude fix-login <message file>`. The [scripts guide](skills/fable-agy-pipeline/scripts/README.md) lists
every script and why it works the way it does.

No worker asks before it runs a command. The sandbox lets it write only in the worktree, its own folder and a
private `/tmp`. It can still read your files and use the network, so give it work you trust.

To change the model, effort, branch prefix or folders, or to let commands write to a build cache, copy
`pipeline.env.example` to `~/.config/fable-agy-pipeline/pipeline.env` and edit it.

## Skill: fable-agy-pipeline

`skills/fable-agy-pipeline/` is a Claude Code skill for the workflow Dolos was built to watch. It tells the main session
what to achieve and what the limits are, and leaves the how to the model:

- An architect on Opus 5.6, whose one tool is also `bash`, plans and designs. For a small build the main session may do
  that itself.
- A worker with one tool, on the model you choose, builds in its own git worktree. Dolos shows its log.
- The main session reviews the work and lands it.
- Work on a database, permissions, money or deletion gets hidden checks, which a worker on another model runs. A
  script refuses to land a stage whose hidden checks have not passed.
- Each build keeps a `decisions.tsv` that you can audit.

To install it, copy the folder to `~/.claude/skills/fable-agy-pipeline/` and its `agents/opus-architect.md` to
`~/.claude/agents/`, copy `pipeline.env.example` to `~/.config/fable-agy-pipeline/pipeline.env` and fill it in, then
type `/fable-agy-pipeline` in Claude Code. The skill opens Dolos on the folder named by `PIPELINE_LOGS`. Set up two
workers as described above.

`PIPELINE_WORKER` (default `claude`) builds, and `PIPELINE_BACKUP_WORKER` (default `freehand`) checks its risky stages
and stands in when it cannot run. Either can be `claude`, `freehand` or `agy`; choose two on different models. You can
also name a worker for one build when you ask for it. To use the workers' prompt and
one tool in a Claude Code subagent, copy `agents/opus-bash.md` to `~/.claude/agents/` too.

Two more settings choose the Claude agents by name:

- `PIPELINE_ARCHITECT` designs and plans. The default, `opus-architect`, runs on Claude Opus 5.6 at `xhigh` effort and
  needs Claude Code 2.1.354 or later. To design with another model, such as Fable, copy `opus-architect.md`, change its
  `name` and `model`, and set the new name here.
- `PIPELINE_SUBAGENT` may also build, check or read, beside the workers. It is empty by default. Dolos does not
  show Claude subagents; follow them in Claude Code's task list.

Worker branches use the job's name, after `PIPELINE_BRANCH_PREFIX` if you set one. The
[scripts guide](skills/fable-agy-pipeline/scripts/README.md) covers the commands, the files and the known traps.

To update a copied installation, copy the folder and the agent files again, and add any new settings from
`pipeline.env.example` to your `pipeline.env`.

The short instructions and single tool follow Microsoft's [Freehand](https://github.com/microsoft/FreeHand) (MIT). The
pipeline also borrows several rules from [pstack](https://github.com/cursor/plugins/tree/main/pstack) by Lauren Tan
(MIT): say what done means before starting, prove it on the real thing, never let a builder judge its own work, question
the premise after two failed fixes, and turn a repeated mistake into a check instead of another instruction.

## Development

The code carries no comments, except instructions that a tool reads. Put a reason a reader needs in a name, a test or
a document.

GitHub Actions runs the following checks on pull requests and pushes to
`main`. Tests use synthetic logs, temporary repositories and local stubs.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## Licence

[MIT](LICENSE)
