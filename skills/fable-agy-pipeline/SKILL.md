---
name: fable-agy-pipeline
description: Build a planned feature stage by stage with an Opus 5.6 architect planning and designing, bash-only Claude workers building (Freehand as backup), Dolos watching and the main session reviewing and landing. Use only when the user types /fable-agy-pipeline or asks for this pipeline by name.
---

# An architect designs, workers build, Dolos watches, you review

A pipeline for building approved work in stages, several lines at once, with an independent check on every risky
stage. You are the main session: you plan the order, brief the architect, launch workers, review, check and land.
You do not write product code yourself.

| Role | Who | Does |
| --- | --- | --- |
| Architect | The subagent `PIPELINE_ARCHITECT` names: by default `opus-architect` (Opus 5.6, in `agents/`) | Plans and designs. Writes each build's plan, every stage brief and every held-back check file, and makes the design decisions. |
| Worker | The one `PIPELINE_WORKER` names: by default `claude`, a bash-only Claude Code worker | Builds one stage from its brief, in its own git worktree, and reports. |
| Backup worker | The one `PIPELINE_BACKUP_WORKER` names: by default `freehand` | Checks the risky stages the worker built, and stands in when the worker cannot run. |
| Dashboard | Dolos | Shows a panel per running worker from its log. |
| Reviewer and lander | You (the main session) | Reviews each stage, runs the independent check, fixes small landing issues, gates and merges. |

## Size the work first

Use the least process that makes the result safe, and tell the user which you chose:

- **A small, clear change** in a file or two: make it directly, with a test. No architect, no worker.
- **One round of clear work**: a brief, one worker, your review.
- **Several stages, or anything touching the database, permissions, money or deletion**: the whole pipeline below.

One worker you can trust comes before several at once. Add lines only while you keep up with checking them.

## Setup (once per session)

1. Read the config file named by `PIPELINE_ENV` (default `~/.config/fable-agy-pipeline/pipeline.env`; see
   `pipeline.env.example` beside this file). It names the repository, where worktrees go, the optional branch prefix,
   the base branch, the folder for briefs, the folder for worker logs, read-only folders a brief may point at
   (designs, pictures), the guide to using the app, the architect, the worker and its backup, and a Claude subagent
   that may work beside them.
2. Open Dolos on the log folder in a terminal tab the user can see: `dolos "$PIPELINE_LOGS"`. If a Dolos tab is open
   on another folder, stop it and open this one.
3. Read the build folders in `$PIPELINE_BRIEFS` (`build-<feature>/plan.md` and the stage briefs written so far) and
   the user's recorded decisions before planning anything.

## A stage, start to finish

1. **Design.** Tell the architect (`$PIPELINE_ARCHITECT`) the goal in your own words, so that a misunderstanding shows
   before anything is built. Ask it for `plan.md` when the build is new, then for each stage's brief, with a held-back
   file (`holdback-<stage>.md`) when the stage touches the database, permissions, money or deletion. Give it the plan,
   the approved pictures, the code paths, the form of the earlier briefs in the same folder, and the folders a brief
   may name files from (`PIPELINE_BRIEFS`, `PIPELINE_SHARED_ROOTS`). When `PIPELINE_VERIFY` names a guide to using the
   app, give it that too, so that "Done means" is something a person would see. Say that decisions are its own and
   will be reported to the user. If its quota is out, use the fallback the user has allowed (for example another
   architect, or a general-purpose subagent on another model at high effort); a network error is resumed, never
   replaced. Write a brief yourself only when you run on the architect's model and the stage is one round that needs
   no held-back file.
2. **Check the brief.** It must say what "Done means" in terms a command or a person can observe. Settle the names it
   marks "confirm" by reading the code. Search the tests for anything that pins what the stage changes, such as a
   list, a count or a limit: one the brief forgot stops every worker at the end. Append reviewer notes for anything
   changed since it was written, such as what landed.
3. **Build.** `scripts/launch-bash.sh <worker> <job> <brief.md>` creates the worktree `<repo>-<job>` on branch `<job>`.
   A nonempty `PIPELINE_BRANCH_PREFIX` is prepended to the branch name. The base is `$PIPELINE_BASE` or
   `main` by default. Fetch first for a remote base, or pass `- <ref>` to start from another branch.
   The script copies the brief and what it names into `scratch/`, warns about what the worker would trip over, and
   runs it. Its log is `$PIPELINE_LOGS/<job>.<worker>.jsonl`; the report is in the last line. Start it in the
   background and wait for the notification; do not poll. Keep at most as many jobs with heavy tests as the machine
   can run at once.
4. **Review.** The report is a claim, not evidence. Read the diff, run the checks yourself, and where the stage
   changes something a person or a program uses, use it: run the command, call the endpoint, open the screen the way
   `PIPELINE_VERIFY` says, and keep the output or picture as evidence. When a change to a screen needs that guide and
   there is none, write it first. Check that no existing assertion was removed or loosened and that every changed
   existing test changed for a reason the brief allows. Commit with files staged by name (never `git add -A`), in the
   repository's commit style. If the worker stopped on a stop condition, settle a question of fact yourself and send a
   design question to the architect, which answers in `ruling-<stage>.md`. Put the answer in a message file and run
   `scripts/resume-bash.sh <worker> <job> <message.md>`; the message replaces the worker's task, so append the
   original brief below your answer. When two fix rounds fail the same check, stop fixing: write down what both
   assumed, test that, and take the answer to the architect.
5. **Independent check** (database, permission, money or deletion stages). Launch the backup worker from the committed
   stage (`launch-bash.sh <backup> <job>-held <held.md> - <commit>`): another vendor's model misses different things.
   Use a header saying another worker built it, tests go in new files only, a failure is a finding, and nothing is
   committed. The checker is never the agent that built the stage. Held-back files are never copied into a builder's
   worktree (`pack.py` refuses them). A finding goes back to the builder as a fix round; then rerun the held tests
   yourself. If a held expectation is wrong by design, change it and log why, never silently. The verdict is `passed`,
   `failed` or `not proven`, and not proven is not a pass. Log it with `log.py <build folder> <stage> "held check"
   <why> <commit> <verdict>`, naming the commit that was checked.
6. **Land.** A verdict covers only the commit it ran on. Merge the base branch and the held-check branch into the stage
   branch, then:
   - where the repository numbers its migrations, renumber the stage's above the base branch's newest and grep for the
     old numbers;
   - regenerate generated files and refresh any counts, lists or size budgets the repository's checks pin. Take the
     value its own tool prints after the merge, within any stated limit, and check that the file actually changed;
   - run the repository's full checks once. A failure that only appears under load is rerun alone and must say
     "passed" before you land. Never loosen a limit or skip a check to land; that is the user's decision;
   - run `scripts/landing.py <build folder> <stage> <worktree> <base branch>`. It refuses a stage that has held-back
     checks but no `passed` verdict, or whose code changed after the check. Then run the held tests again and log the
     new verdict; never land past a refusal;
   - land on the base branch: fast-forward it and push, or, where it is protected, push the stage branch, open a
     merge request into it and merge when its pipeline is green; then update any feature list the project keeps.
7. **Log it.** `scripts/log.py <build folder> <stage> <what> <why> <evidence> <result>` adds a row to `decisions.tsv`
   for each design decision, verdict and landing. The user can audit a build from that file without reading the chat.
8. **Report** in three short parts: done, being built, not being built.
9. **Learn.** When the same mistake has come up twice, make it impossible or make a check catch it: a type, a lint rule,
   a test, a warning in these scripts. Add a sentence to a brief or to this file only when no check can.

## Workers

`claude` and `freehand` have a prompt of about 200 words and one tool, `bash`. They need frontier models, and everything
they must know about a stage belongs in its brief, never in their prompt.

- `claude`: Claude Code cut down to that design, on its own sign-in (`PIPELINE_CLAUDE_HOME`). If that is the account you
  run on, its work draws on the same limits as yours.
- `freehand`: Microsoft's Freehand, on the user's `freehand login`.
- `agy`: Google's Antigravity CLI, started with `scripts/launch-agy.sh <job> <brief.md>` and resumed with
  `scripts/resume-agy.sh <job> <message.md>`.

Use the backup in the worker's place only when the worker is out of quota or cannot start, and say so in the log and
the report. Never point a worker at another account or at an API key on your own.

The bash-only workers never ask before a command, so the script runs them in bubblewrap, where they can write only in
the worktree. A command that needs another folder, such as a build cache, fails until `PIPELINE_WRITABLE` names it.
They can still read the user's files and use the network, except that they cannot read held-back files. Never turn
the sandbox off on your own.

## Claude subagents

When `PIPELINE_SUBAGENT` names a Claude Code subagent, it may do the reading for a dossier, a small stage or a check:

1. Run `scripts/launch-agy.sh --prompt` with the usual arguments: `<job> <brief.md>` to build a stage, `<job> <brief.md>
   - <base> resume` to take over one that a worker started, `<job>-held <held.md> - <commit>` to check one. It prepares
   the worktree and the brief, then prints the instructions instead of running a worker.
2. Start the subagent with those instructions, word for word.
3. Review, check and land as usual. Send a fix round to the same subagent as a message.

Nothing stops a subagent reading outside its worktree, so never tell a builder where the build folder or a held-back
file is. Dolos does not show subagents; follow them in Claude Code's own task list. `opus-bash` (`agents/opus-bash.md`)
is a subagent with the workers' prompt and one tool.

## Pitfalls

- agy's headless run can end while its agent waits on a background command ("root agent idle; waiting for N
  background task(s)"), before its report. Read what it finished and run the remaining tests yourself.
- Start long runs with the tool's own background mode, never with `&`: a `&` job never notifies you.
- Do not edit the launch scripts while jobs run (the shell reads them as it goes).
- A brief can hand over only files under `$PIPELINE_BRIEFS` or a folder in `PIPELINE_SHARED_ROOTS`, named by full path.
  `pack.py` warns about the rest: fix the brief rather than launch past a warning.
- Parallel stages collide at landing wherever both extend the same list, count or numbered sequence. Land them one at a
  time, and decide the order of anything numbered before the second lands.
- Check a reviewer's own shortcuts too: a check that matched a line's presence instead of "passed" once let a stage
  land early.

## Rules

- Ask the user before any deploy, migration on a real database, CI run, new cost or permanent deletion.
- Use the architect, the workers and the subagent the config names, and the backup only as described above.
- Keep at most the planned number of jobs with heavy tests at once; keep the pipeline full when a job ends.
- Record the user's decisions where the builds can read them (for example `docs/decisions.md`), and report the
  architect's decisions at the end.
