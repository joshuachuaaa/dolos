#!/usr/bin/env bash
# launch-agy.sh [--prompt] <job> <brief.md> [<worktree>|-] [<base>] [resume]
#
# With --prompt it prepares the worktree and the brief, then prints the instructions for a Claude subagent instead of
# running agy, and writes no log.
#
# Without a worktree argument (or with "-"), creates <worktrees>/<repo-name>-<job> from <base>
# (default $PIPELINE_BASE, else main). The branch is <job> with an optional PIPELINE_BRANCH_PREFIX.
# pack.py copies the brief and everything it names into <worktree>/scratch/
# (agy cannot read outside its worktree). A fifth argument "resume" tells the worker that a previous worker's
# uncommitted changes are already in the worktree.
#
# Writes <logs>/<job>.agy.jsonl (stream-json), <logs>/<job>.agy.err and <logs>/<job>.cwd (the worktree's path).
set -u
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
[ -f "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}" ] && . "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}"
: "${PIPELINE_REPO:?set PIPELINE_REPO in pipeline.env}" "${PIPELINE_LOGS:?set PIPELINE_LOGS in pipeline.env}"
model=${PIPELINE_AGY_MODEL:-gemini-4-neon-xhigh}
prefix=${PIPELINE_BRANCH_PREFIX:-}
worktrees=${PIPELINE_WORKTREES:-$(dirname "$PIPELINE_REPO")}

prompt=
[ "${1:-}" = --prompt ] && { prompt=1; shift; }
[ $# -ge 2 ] || { echo "usage: launch-agy.sh [--prompt] <job> <brief.md> [<worktree>|-] [<base>] [resume]" >&2; exit 2; }
job=$1 brief=$2 dir=${3:--} base=${4:-${PIPELINE_BASE:-main}} resume=${5:-}
# A leading "-" would reach git as an option when the branch prefix is empty.
case $job in *[!A-Za-z0-9._-]*|''|-*) echo "launch-agy: job names use letters, digits, . _ - only and do not start with -" >&2; exit 2;; esac

if [ "$dir" = - ]; then
  dir=$worktrees/$(basename "$PIPELINE_REPO")-$job
  if [ ! -d "$dir" ]; then
    git -C "$PIPELINE_REPO" worktree add -q -b "$prefix$job" "$dir" "$base" || exit 1
  fi
fi
mkdir -p "$PIPELINE_LOGS" "$dir/scratch" || exit 1
# Keep the brief and the worker's temporary files out of Git where the repository does not ignore scratch/ itself.
[ -e "$dir/scratch/.gitignore" ] || echo '*' > "$dir/scratch/.gitignore"
python3 "$here/pack.py" "$dir" "$brief" >&2 || exit 1
[ -n "$prompt" ] || printf '%s\n' "$dir" > "$PIPELINE_LOGS/$job.cwd"
cd "$dir" || exit 1
dir=$PWD
branch=$(git branch --show-current)
note=""
if [ "$resume" = resume ]; then
  note="A previous worker started this task and stopped before it finished. Its uncommitted changes are already in this worktree. Start by reading \`git status\` and \`git diff\`; keep what is right, fix what is not, and finish the task. Do not redo work that is already done and correct.
"
fi
task="Your working directory is $dir, a git worktree on branch $branch. Work only inside it: do not read or write files outside it. Everything you need is inside it. Your task is in scratch/brief/task.md: read it first, then the files beside it in scratch/brief/ and any pictures under scratch/ that it names. Use temporary directories under scratch/, never /tmp. Use git only through the terminal (git status, git diff, git log); never open the .git file or anything under .git with the file reader. Run every command in the foreground and wait for it to finish; never start a background task.
$note"
report="Your final message is your report, as the task describes it."
if [ -n "$prompt" ]; then
  # A subagent's shell opens in its parent's folder, and again for every command.
  printf '%s\n' "${task}Your shell does not open in the worktree. Start every command with \`cd \"$dir\" &&\` and give file tools full paths inside it. Commit nothing. $report"
  exit 0
fi
umask 022
agy -p "${task}Keep a checklist of your steps: post it as a Markdown task list (- [ ] step / - [x] step) in a message when you start, and post the updated list whenever a step finishes or the plan changes. $report" \
  --model "$model" --mode auto --settings "{\"permissions\":{\"allow\":[\"read_file($dir/.git)\"]}}" \
  --output-format stream-json > "$PIPELINE_LOGS/$job.agy.jsonl" 2> "$PIPELINE_LOGS/$job.agy.err"
status=$?
echo "agy $job exit $status"
exit "$status"
