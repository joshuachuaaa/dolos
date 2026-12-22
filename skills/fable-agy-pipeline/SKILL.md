---
name: fable-agy-pipeline
description: Build a planned feature stage by stage with an architect subagent designing (Opus 5.6 or Fable), agy or Claude subagents building, Dolos watching and the main session reviewing and landing. Use only when the user types /fable-agy-pipeline or asks for this pipeline by name.
---

# An architect designs, workers build, Dolos watches, you review

A pipeline for building approved work in stages, several lines at once, with an independent check on every risky
stage. You are the main session: you plan the order, brief the architect, launch workers, review, check and land.
You do not write product code yourself.

| Role | Who | Does |
| --- | --- | --- |
| Architect | The subagent `PIPELINE_ARCHITECT` names: by default `opus-architect` (Opus 5.6, in `agents/`), or another such as a `fable-architect` | Designs and plans. Writes each build's plan, every stage brief and every held-back check file, and makes the design decisions. |
| Worker | agy (the model in the config, for example `gemini-4-neon-xhigh`) | Builds one stage from its brief, in its own git worktree, and reports. |
| Claude subagent | The one `PIPELINE_SUBAGENT` names, for example an agent on Opus 5.6 | Takes a stage, a check or the reading for a design beside agy. See "Claude subagents" below. |
| Dashboard | Dolos | Shows a panel per running agy worker from its log. |
| Reviewer and lander | You (the main session) | Reviews each stage, runs the independent check, fixes small landing issues, gates and merges. |

## Setup (once per session)

1. Read the config file named by `PIPELINE_ENV` (default `~/.config/fable-agy-pipeline/pipeline.env`; see
   `pipeline.env.example` beside this file). It names the repository, where worktrees go, the optional branch prefix,
   the base branch, the folder for briefs, the folder for worker logs, read-only folders a brief may point at (design
   boards), the architect, the Claude subagent that may work beside agy, and the worker model.
2. Open Dolos on the log folder in a terminal tab the user can see: `dolos "$PIPELINE_LOGS"`. If a Dolos tab is open
   on another folder, stop it and open this one.
3. Read the build folders in `$PIPELINE_BRIEFS` (`build-<feature>/plan.md` and the stage briefs written so far) and
   the user's recorded decisions before planning anything.

## A stage, start to finish

1. **Design.** Ask the architect (`$PIPELINE_ARCHITECT`, by default `opus-architect`) for `plan.md` when the build is
   new, then for each stage's brief, with a held-back file (`holdback-<stage>.md`) when the stage touches the database,
   permissions, money or deletion. Give it the plan, the approved pictures, the code paths, the form of the earlier
   briefs in the same folder, and the folders a brief may name files from (`PIPELINE_BRIEFS`, `PIPELINE_SHARED_ROOTS`).
   Say that decisions are its own and will be reported to the user. If its quota is out, use the fallback the user has
   allowed (for example another architect, or a general-purpose subagent on another model at high effort); a network
   error is resumed, never replaced. Write a brief yourself only when you run on the architect's model and the stage is
   one round that needs no held-back file.
2. **Check the brief.** Settle the names it marks "confirm" by reading the code, and append reviewer notes for
   anything changed since it was written (migration numbers, what landed). Every brief must carry the line: "Run every
   command in the foreground and wait for it to finish; never start a background task."
3. **Build.** `scripts/launch-agy.sh <job> <brief.md>` creates the worktree `<repo>-<job>` on branch `<job>`.
   A nonempty `PIPELINE_BRANCH_PREFIX` is prepended to the branch name. The base is `$PIPELINE_BASE` or
   `main` by default. Fetch first for a remote base, or pass `- <ref>` to start from another branch.
   The script copies the brief and what it names into `scratch/` and runs agy.
   Its log is `$PIPELINE_LOGS/<job>.agy.jsonl`; the final report is the last line's `result.response`. Start it in the
   background and wait for the notification; do not poll. Keep at most as many database-heavy jobs as the machine's
   test slots allow.
4. **Review.** Read the report and the diff. Check that no existing assertion was removed or loosened and that every
   changed existing test changed for a reason the brief allows. Commit with files staged by name (never
   `git add -A`), in the repository's commit style. If the worker stopped on a stop condition, settle a question of
   fact yourself and send a design question to the architect, which answers in `ruling-<stage>.md`. Put the answer in a
   message file and run `scripts/resume-agy.sh <job> <message.md>`; the message replaces the worker's task, so append
   the original brief below your answer.
5. **Independent check** (database, permission, money or deletion stages). Launch a second agy job from the committed
   stage (`launch-agy.sh <job>-held <held.md> - <commit>`), with a header saying another worker built it, tests go in
   new files only, a failure is a finding, and nothing is committed. The checker is never the agent that built the
   stage. Held-back files are never copied into a builder's worktree (`pack.py` refuses them). A finding goes back to
   the builder as a fix round; then rerun the held tests yourself. If a held expectation is wrong by design, change it
   with a reviewer comment, never silently.
6. **Land.** Merge the base branch and the held-check branch into the stage branch, then:
   - renumber timestamped migrations above the base branch's newest and grep for the old numbers;
   - regenerate generated files and refresh pinned counts and test-name lists (a refresh that writes only when every
     test passes must be rerun after fixes; check the file actually changed);
   - when two branches each pinned a count for a different set, take the number the generator prints after the merge;
   - re-pin any size budget that moved at its measured size, within its stated limit;
   - run the full gate once. A failure that only appears under load is rerun alone and must say "passed" before you
     land; never loosen a limit;
   - land on the base branch: fast-forward it and push, or, where it is protected, push the stage branch, open a
     merge request into it and merge when its pipeline is green; then update the feature list.
7. **Report** in three short parts: done, being built, not being built.

## Claude subagents

agy is the default builder. When `PIPELINE_SUBAGENT` names a Claude Code subagent, it may work beside agy. Give it:

- a stage agy has failed twice, or a change smaller than the brief agy would need;
- the independent check of a stage agy built;
- the reading for a dossier, when a design needs facts from many files.

For a stage or a check:

1. Run `scripts/launch-agy.sh --prompt` with the arguments agy would get: `<job> <brief.md>` to build a stage,
   `<job> <brief.md> - <base> resume` to take over one that agy started, `<job>-held <held.md> - <commit>` to check
   one. It prepares the worktree and the brief as usual, then prints the worker's instructions instead of running agy.
2. Start the subagent with those instructions, word for word.
3. Review, check and land as usual. Send a fix round to the same subagent as a message; `resume-agy.sh` resumes agy
   jobs only.

Nothing stops a subagent reading outside its worktree, so never tell a builder where the build folder or a held-back
file is. Dolos does not show subagents; follow them in Claude Code's own task list.

## Bash-only workers

Two workers can build a stage in agy's place when the user asks for one. Each has a prompt of about 200 words and one
tool, `bash`, and needs a frontier model:

- `freehand`: Microsoft's Freehand, on the user's own `freehand login`.
- `claude`: Claude Code cut down to the same design, on its own sign-in (`PIPELINE_CLAUDE_HOME`). Never point it at
  another account or at an API key on your own.

They take the same brief, worktree and arguments as agy:

- `scripts/launch-bash.sh <freehand|claude> <job> <brief.md>` instead of `launch-agy.sh`, and `scripts/resume-bash.sh
  <freehand|claude> <job> <message.md>` for a fix round. The log is `$PIPELINE_LOGS/<job>.<kind>.jsonl`; the report is
  the last line's `summary` (Freehand) or `result` (Claude).
- Neither asks before it runs a command, so the script runs them in bubblewrap, where they can write only in the
  worktree. A command that needs another folder, such as a build cache, fails until `PIPELINE_WRITABLE` names it. They
  can still read the user's files and use the network. Never turn the sandbox off on your own.
- Review, check and land as usual.

The `opus-bash` subagent (`agents/opus-bash.md`) is the same idea inside this session, on its account. Claude Code adds
some 290 words to its prompt, it has no sandbox or usage line, and Dolos does not show it.

## Pitfalls

- agy's headless run can end while its agent waits on a background command ("root agent idle; waiting for N
  background task(s)"), before its report. The foreground line in the brief helps; when it still ends early, read
  what it finished and run the remaining tests yourself.
- Start long runs with the tool's own background mode, never with `&`: a `&` job never notifies you.
- Do not edit the launch scripts while jobs run (the shell reads them as it goes).
- agy cannot read outside its worktree; everything a brief names must be under `$PIPELINE_BRIEFS` or a folder in
  `PIPELINE_SHARED_ROOTS` so `pack.py` can copy it in. It copies only files named by full path and passes over the rest
  without a warning, so check its "copied N item(s)" line at every launch.
- Parallel stages collide at landing (pinned counts, catalogue lists, migration numbers). Land them one at a time and
  decide the migration order before the second lands.
- Check a reviewer's own shortcuts too: a check that matched a line's presence instead of "passed" once let a stage
  land early.

## Rules

- Ask the user before any deploy, migration on a real database, CI run, new cost or permanent deletion.
- Use the architect, the worker model and the subagent the config names. Never switch one on your own.
- Keep at most the planned number of database-heavy jobs at once; keep the pipeline full when a job ends.
- Record the user's decisions where the builds can read them (for example `docs/boards.md`), and report the
  architect's decisions at the end.
