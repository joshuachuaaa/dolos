#!/usr/bin/env bash
# resume-bash.sh <freehand|claude> <job> <message.md>
#
# A follow-up round in the job's session. pack.py copies the message into scratch/brief/task.md, replacing the previous
# task: put your answer first and the original brief below it. The log is appended to.
set -u
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
[ -f "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}" ] && . "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}"
: "${PIPELINE_LOGS:?set PIPELINE_LOGS in pipeline.env}"
# shellcheck source=bash-worker.sh
. "$here/bash-worker.sh"

[ $# -eq 3 ] || { echo "usage: resume-bash.sh <freehand|claude> <job> <message.md>" >&2; exit 2; }
kind=$1 job=$2 message=$3
worker_ready "$kind" || exit
case $job in *[!A-Za-z0-9._-]*|''|-*) echo "resume-bash: invalid job name" >&2; exit 2;; esac
session=$(python3 -c 'import json, sys
events = map(json.loads, sys.stdin)
print([e.get("session_id") or e["id"] for e in events if e["type"] == "session" or e.get("subtype") == "init"][-1])' \
  < "$PIPELINE_LOGS/$job.$kind.jsonl" 2>/dev/null) || { echo "resume-bash: $job has no $kind session to resume" >&2; exit 1; }
dir=$(cat "$PIPELINE_LOGS/$job.cwd") || exit 1
python3 "$here/pack.py" "$dir" "$message" || exit 1
run_worker "$kind" "$job" "$dir" "$session" "Your next task is in scratch/brief/task.md (it replaces the previous one): read it first. Keep your task list as before. Commit nothing. Run every command in the foreground. Your final message is your report."
status=$?
echo "$kind $job resume exit $status"
exit "$status"
