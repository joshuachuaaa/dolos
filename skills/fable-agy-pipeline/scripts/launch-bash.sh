#!/usr/bin/env bash
# launch-bash.sh <freehand|claude> <job> <brief.md> [<worktree>|-] [<base>] [resume]
#
# A worker whose only tool is bash (see bash-worker.sh), with the arguments, worktree and brief of launch-agy.sh.
# Writes <logs>/<job>.<kind>.jsonl, <logs>/<job>.<kind>.err and <logs>/<job>.cwd. Without a pipeline.env it works on the
# repository you are in, from its current commit.
set -u
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
[ -f "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}" ] && . "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}"
# shellcheck source=bash-worker.sh
. "$here/bash-worker.sh"

[ $# -ge 3 ] || { echo "usage: launch-bash.sh <freehand|claude> <job> <brief.md> [<worktree>|-] [<base>] [resume]" >&2; exit 2; }
kind=$1
shift
worker_ready "$kind" || exit
worker_defaults "$2" || exit
# This checks the job name, makes the worktree and packs the brief. Its instructions are for a Claude subagent.
bash "$here/launch-agy.sh" --prompt "$@" >/dev/null || exit
job=$1 dir=${3:--}
[ "$dir" != - ] || dir=${PIPELINE_WORKTREES:-$(dirname "$PIPELINE_REPO")}/$(basename "$PIPELINE_REPO")-$job
dir=$(cd "$dir" && pwd) || exit 1
printf '%s\n' "$dir" > "$PIPELINE_LOGS/$job.cwd"
: > "$PIPELINE_LOGS/$job.$kind.jsonl"
: > "$PIPELINE_LOGS/$job.$kind.err"
echo "worktree: $dir"
echo "watch it: dolos '$PIPELINE_LOGS'"
note=""
[ "${5:-}" != resume ] || note=" A previous worker started this task. Its uncommitted changes are already here: read \`git status\` and \`git diff\` first, keep what is right and finish the rest."
run_worker "$kind" "$job" "$dir" "" "You are in $dir, a git worktree. Work only inside it, and put temporary files under scratch/. Your task is in scratch/brief/task.md: read it first, then the files beside it and any pictures under scratch/ that it names.$note Commit nothing. Run every command in the foreground. Post your steps as a Markdown task list (- [ ] step / - [x] step) when you start, and again whenever one finishes. Your final message is your report, as the task describes it."
status=$?
echo "$kind $job exit $status"
exit "$status"
