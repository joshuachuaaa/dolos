# The pipeline's scripts

The code has no comments, so this page says how to run each script and why the unusual parts are there. Settings come
from `pipeline.env` (see [`pipeline.env.example`](../pipeline.env.example)) or the environment.

| Script | Run it as | What it does |
| --- | --- | --- |
| `launch-bash.sh` | `<claude\|freehand\|agy> <job> <brief.md> [<worktree>\|-] [<base>] [resume]` | Starts a bash-only worker on a brief. Without a `pipeline.env` it works on the repository you are in, from its current commit. |
| `resume-bash.sh` | `<claude\|freehand\|agy> <job> <message.md>` | A follow-up in the same session. |
| `prepare.sh` | `<job> <brief.md> [<worktree>\|-] [<base>] [resume]` | Prepares the worktree and prints the instructions for a Claude subagent. `launch-bash.sh` calls it. |
| `log.py` | `<build folder> <stage> <what> <why> <evidence> <result>` | Adds a row to the build's `decisions.tsv`. Rows are never edited: a wrong one gets a new row that says so. |
| `landing.py` | `<build folder> <stage> <worktree> <base branch>` | Refuses to land a stage that has held-back checks but no `passed` verdict, or whose code changed after the check. Merging the base branch does not count as a change. |
| `pack.py` | `<worktree> <brief.md>` | Copies the brief and every file it names into the worktree's `scratch/`, and warns about what the worker would trip over. The launch scripts call it. |

`bash-worker.sh`, `meter.py` and `stamp.py` are parts of the first two and are not run by hand.

- **Worktree:** without one, or with `-`, the script creates `<worktrees>/<repository>-<job>` on branch `<job>` from
  `<base>`, else `PIPELINE_BASE`, else `main`. `resume` as the last argument tells the worker that an earlier worker's
  uncommitted changes are already there.
- **Files written:** `<job>.<worker>.jsonl`, `<job>.<worker>.err` and `<job>.cwd` in `PIPELINE_LOGS`.
- **A follow-up replaces the task.** Put your answer first and the original brief below it.

## What the scripts expect

- **A build's folder** is `<PIPELINE_BRIEFS>/build-<feature>/`, with `plan.md`, `stage-<n>.md`, `holdback-<n>.md`,
  `ruling-<n>.md` and `decisions.tsv`.
- **A brief can hand over** only files under `PIPELINE_BRIEFS` or `PIPELINE_SHARED_ROOTS`, named by full path. Fix the
  brief when `pack.py` warns.
- **The hidden check.** Commit the stage first. Put the held-back checks in a second brief, `held-<n>-job.md`, under a
  note that another worker built this, that a failure is a finding and not something to fix, and that the checks go in
  new test files. Then run `launch-bash.sh <checker> <job>-held <that brief> - <commit>`.
- **Its verdict** is `passed`, `failed` or `not proven`. Record it with
  `log.py <build folder> <n> "held check" <why> <commit that was checked> <verdict>`; `landing.py` reads that row.
- **A Claude subagent** can stand in for a worker: `prepare.sh`, with the usual arguments, makes the worktree and
  prints the instructions to give it, word for word. Dolos does not show subagents, and nothing stops one reading
  outside its worktree, so never tell a builder where the build's folder is.

## Traps that have cost time

- A test that pins a list, a count or a limit the stage changes stops the worker at the very end. Find those before the
  launch.
- Two stages that extend the same list, count or numbered sequence collide when they land. Land them one at a time, and
  settle the order of anything numbered, such as migrations, before the second one.
- After merging the base branch, regenerate generated files and refresh pinned counts with the project's own tool.
- A test can fail only because the machine is busy. Run it alone, and count it as passed only when it says so.
- When two fixes fail the same check, what they both assumed is usually wrong.
- Start long runs with the background mode of your own tool, never with `&`: a `&` job never tells you it ended.
- The shell reads these scripts as they run, so do not edit them while jobs are running.
- agy can end its run while a background command is still going, before its report. Read what it finished, and run the
  rest of the tests yourself.
- agy cannot show its model a picture through a command. Give work that depends on one to another worker.
- A command that writes outside the worktree, such as to a build cache, fails until `PIPELINE_WRITABLE` names the
  folder.

## Why it works this way

- **Sandbox.** The bash-only workers never ask before a command, so bubblewrap lets them write only in the worktree,
  their own folder, a private `/tmp` and `PIPELINE_WRITABLE`. It does not limit what they read, the network, or sockets
  such as Docker's.
- **Held-back checks are unreadable to workers,** and the worker is not told where they are. A builder that could read
  them could build to them.
- **The agy worker is a custom agent,** `workers/agy.md`, which the launcher copies to `~/.gemini/config/agents/`. It
  has agy's shell and the short prompt; agy adds `manage_task`, for commands in the background. Its shell moves a
  command to the background after ten seconds, so its prompt says how to wait: a model that is not told keeps thinking
  until the command ends. `--no-server` keeps its commands inside the sandbox.
- **The Claude worker has its own sign-in,** and the calling session's settings are removed from its environment. An API
  key would be used before the plan and billed per token, so it is dropped unless `PIPELINE_CLAUDE_BILLING=api`.
- **Claude Code still adds its own text:** a line that says what it is, a description of Bash and a few facts about the
  machine. The description says to use dedicated tools, which the worker does not have, so `workers/claude.md` says
  otherwise. `--bare` would drop most of it, but it cannot sign in with a plan.
- **The usage line** after each Claude command copies Freehand's meter. Its cost is the list price; a plan is not
  billed per token. The prices in `meter.py` are US dollars per million tokens, in this order: input, cache read,
  five-minute cache write, one-hour cache write, output. It waits briefly for the transcript, which Claude Code writes
  a moment after the reply.
- **`stamp.py`** adds the time to each event, and the model, effort and folder to the log, for workers that leave them
  out.
