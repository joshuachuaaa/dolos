# The pipeline's scripts

The code has no comments, so this page says how to run each script and why the unusual parts are there. Settings come
from `pipeline.env` (see [`pipeline.env.example`](../pipeline.env.example)) or the environment.

| Script | Run it as | What it does |
| --- | --- | --- |
| `launch-bash.sh` | `<freehand\|claude> <job> <brief.md> [<worktree>\|-] [<base>] [resume]` | Starts a bash-only worker on a brief. Without a `pipeline.env` it works on the repository you are in, from its current commit. |
| `resume-bash.sh` | `<freehand\|claude> <job> <message.md>` | A follow-up in the same session. |
| `launch-agy.sh` | `[--prompt] <job> <brief.md> [<worktree>\|-] [<base>] [resume]` | The same for agy. With `--prompt` it only prepares the worktree and prints the instructions for a Claude subagent. |
| `resume-agy.sh` | `<job> <message.md>` | A follow-up in the same agy conversation. |
| `log.py` | `<build folder> <stage> <what> <why> <evidence> <result>` | Adds a row to the build's `decisions.tsv`. Rows are never edited: a wrong one gets a new row that says so. |
| `landing.py` | `<build folder> <stage> <worktree> <base branch>` | Refuses to land a stage that has held-back checks but no `passed` verdict, or whose code changed after the check. Merging the base branch does not count as a change. |
| `pack.py` | `<worktree> <brief.md>` | Copies the brief and every file it names into the worktree's `scratch/`, and warns about what the worker would trip over. The launch scripts call it. |

`bash-worker.sh`, `meter.py` and `stamp.py` are parts of the first two and are not run by hand.

- **Worktree:** without one, or with `-`, the script creates `<worktrees>/<repository>-<job>` on branch `<job>` from
  `<base>`, else `PIPELINE_BASE`, else `main`. `resume` as the last argument tells the worker that an earlier worker's
  uncommitted changes are already there.
- **Files written:** `<job>.<worker>.jsonl`, `<job>.<worker>.err` and `<job>.cwd` in `PIPELINE_LOGS`.
- **A follow-up replaces the task.** Put your answer first and the original brief below it.

## Why it works this way

- **Sandbox.** The bash-only workers never ask before a command, so bubblewrap lets them write only in the worktree,
  their own folder, a private `/tmp` and `PIPELINE_WRITABLE`. It does not limit what they read, the network, or sockets
  such as Docker's.
- **Held-back checks are unreadable to workers,** and the worker is not told where they are. A builder that could read
  them could build to them.
- **The Claude worker has its own sign-in,** and the calling session's settings are removed from its environment. An API
  key would be used before the plan and billed per token, so it is dropped unless `PIPELINE_CLAUDE_BILLING=api`.
- **The usage line** after each Claude command copies Freehand's meter. Its cost is the list price; a plan is not billed
  per token. The prices in `meter.py` are US dollars per million tokens, in this order: input, cache read, five-minute
  cache write, one-hour cache write, output. It waits briefly for the transcript, which Claude Code writes a moment after
  the reply.
- **`stamp.py`** adds the time to each event, and the model, effort and folder to the log, for workers that leave them out.
