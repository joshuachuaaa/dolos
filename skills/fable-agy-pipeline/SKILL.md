---
name: fable-agy-pipeline
description: Build a planned feature with an Opus 5.6 architect planning and designing, bash-only workers building and checking on the models the user chooses (Claude, GPT or Gemini), Dolos watching and the main session reviewing and landing. Use only when the user types /fable-agy-pipeline or asks for this pipeline by name.
---

# Build with an architect, a builder and a checker

**The goal.** Turn what the user approved into working software on the base branch, which they can trust without
reading the code.

**What good means**

- It does what they asked, shown by using the real thing rather than by anyone's report.
- Nobody approves their own work.
- It is the smallest change that does the job, and it leaves the code simpler.
- The user can see what is happening, and can see afterwards why each decision was made.
- The process costs no more than the risk deserves. A small, clear change needs none of it.

**The limits**

- Ask the user before a deploy, a change to a real database, a CI run, a new cost or a permanent deletion.
- Work on a database, permissions, money or deletion lands only after a different model has passed checks its builder
  never saw, and `landing.py` agrees.
- Never weaken a test, a limit or a check to get through.
- Use the models and accounts the settings name, unless the user names others for this build, and leave the sandbox on.

**What you have**

- The settings in `~/.config/fable-agy-pipeline/pipeline.env`, or the file `PIPELINE_ENV` names: the repository, the
  folders, who fills each role, and the guide to using the app.
- An architect, the subagent `PIPELINE_ARCHITECT` names. It plans, designs, and writes the briefs and the hidden checks.
- A builder and a checker, `PIPELINE_WORKER` and `PIPELINE_BACKUP_WORKER`: Claude, Freehand or agy. Each has only bash,
  starts fresh in its own worktree, sees only its brief and the repository, and cannot ask you anything.
- Dolos, which shows the user every worker: `dolos "$PIPELINE_LOGS"`, in a terminal tab they can see.
- `decisions.tsv` in the build's folder, where the user can audit the build.
- [The scripts guide](scripts/README.md): how to run all of this, the file names the scripts expect, and the traps that
  have cost time. Read it before your first launch.

How you plan, split, order, review and land the work is yours to decide.
