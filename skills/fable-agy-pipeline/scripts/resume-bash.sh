#!/usr/bin/env bash
set -u
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
[ -f "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}" ] && . "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}"
# shellcheck source=bash-worker.sh
. "$here/bash-worker.sh"

[ $# -eq 3 ] || { echo "usage: resume-bash.sh <claude|freehand|agy> <job> <message.md>" >&2; exit 2; }
kind=$1 job=$2 message=$3
worker_ready "$kind" || exit
worker_defaults "$message" || exit
case $job in *[!A-Za-z0-9._-]*|''|-*) echo "resume-bash: invalid job name" >&2; exit 2;; esac
session=$(python3 -c 'import json, sys
events = map(json.loads, sys.stdin)
starts = [e for e in events if "init" in (e.get("subtype"), e.get("event")) or e.get("type") == "session"]
print(next(starts[-1][key] for key in ("session_id", "conversation_id", "id") if key in starts[-1]))' \
  < "$PIPELINE_LOGS/$job.$kind.jsonl" 2>/dev/null) || { echo "resume-bash: $job has no $kind session to resume" >&2; exit 1; }
dir=$(cat "$PIPELINE_LOGS/$job.cwd") || exit 1
python3 "$here/pack.py" "$dir" "$message" || exit 1
run_worker "$kind" "$job" "$dir" "$session" "Your next task is in scratch/brief/task.md (it replaces the previous one): read it first. Keep your task list as before. Commit nothing.$foreground Your final message is your report."
status=$?
echo "$kind $job resume exit $status"
exit "$status"
