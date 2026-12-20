---
name: fable-agy-pipeline
description: Build a planned feature stage by stage with Fable designing, agy building, Dolos watching and the main session reviewing and landing. Use only when the user types /fable-agy-pipeline or asks for this pipeline by name.
---

# Fable designs, agy builds, Dolos watches, you review

A pipeline for building approved work in stages, several lines at once, with an independent check on every risky
stage. You are the main session: you plan the order, brief the architect, launch workers, review, check and land.
You do not write product code or stage briefs yourself.

| Role | Who | Does |
| --- | --- | --- |
| Architect | Fable, through the `fable-architect` subagent | Writes each build's plan, every stage brief and every held-back check file, and makes the design decisions. |
| Worker | agy (the model in the config, for example `gemini-4-neon-xhigh`) | Builds one stage from its brief, in its own git worktree, and reports. |
| Dashboard | Dolos | Shows a panel per running worker from its log. |
| Reviewer and lander | You (the main session) | Reviews each stage, runs the independent check, fixes small landing issues, gates and merges. |

## Setup (once per session)

1. Read the config file named by `PIPELINE_ENV` (default `~/.config/fable-agy-pipeline/pipeline.env`; see
   `pipeline.env.example` beside this file). It names the repository, where worktrees go, the optional branch prefix, the
   base branch, the folder for briefs, the folder for worker logs, read-only folders a brief may point at (design boards), and the
   worker model.
2. Open Dolos on the log folder in a terminal tab the user can see: `dolos "$PIPELINE_LOGS"`. If a Dolos tab is open
   on another folder, stop it and open this one.
3. Read the build folders in `$PIPELINE_BRIEFS` (`build-<feature>/plan.md` and the stage briefs written so far) and
   the user's recorded decisions before planning anything.

## A stage, start to finish

1. **Design.** Ask Fable (`fable-architect`) for the stage brief, and for a held-back file when the stage touches the
   database, permissions, money or deletion. Give it the plan, the approved pictures, the code paths, the form of the
   earlier briefs in the same folder, and say that decisions are its own and will be reported to the user. If Fable
   answers that its quota is out, use the fallback the user has allowed (for example a general-purpose subagent on
   another model at high effort); a network error is resumed, never replaced. Never write a brief yourself.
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
   `git add -A`), in the repository's commit style. If the worker stopped on a stop condition, answer it in a message
   file and run `scripts/resume-agy.sh <job> <message.md>`; the message replaces the worker's task, so append the
   original brief below your answer.
5. **Independent check** (database, permission, money or deletion stages). Launch a second agy job from the committed
   stage (`launch-agy.sh <job>-held <held.md> - <commit>`), with a header saying another worker built it, tests go in
   new files only, a failure is a finding, and nothing is committed. Held-back files are never copied into a builder's
   worktree (`pack.py` refuses them). A finding goes back to the builder as a fix round; then rerun the held tests
   yourself. If a held expectation is wrong by design, change it with a reviewer comment, never silently.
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

## Pitfalls

- agy's headless run can end while its agent waits on a background command ("root agent idle; waiting for N
  background task(s)"), before its report. The foreground line in the brief helps; when it still ends early, read
  what it finished and run the remaining tests yourself.
- Start long runs with the tool's own background mode, never with `&`: a `&` job never notifies you.
- Do not edit the launch scripts while jobs run (the shell reads them as it goes).
- agy cannot read outside its worktree; everything a brief names must be under `$PIPELINE_BRIEFS` or a folder in
  `PIPELINE_SHARED_ROOTS` so `pack.py` can copy it in.
- Parallel stages collide at landing (pinned counts, catalogue lists, migration numbers). Land them one at a time and
  decide the migration order before the second lands.
- Check a reviewer's own shortcuts too: a check that matched a line's presence instead of "passed" once let a stage
  land early.

## Rules

- Ask the user before any deploy, migration on a real database, CI run, new cost or permanent deletion.
- Never switch a worker's model on your own.
- Keep at most the planned number of database-heavy jobs at once; keep the pipeline full when a job ends.
- Record the user's decisions where the builds can read them (for example `docs/boards.md`), and report the
  architect's decisions at the end.
