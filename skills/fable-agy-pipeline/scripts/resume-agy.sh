#!/usr/bin/env bash
# resume-agy.sh <job> <message.md>
#
# A follow-up round in the job's agy conversation (same model and mode). pack.py copies the message and what it names
# into scratch/brief/task.md, replacing the previous task: put your answer first and the original brief below it.
# The log is appended to <logs>/<job>.agy.jsonl.
set -u
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=/dev/null
[ -f "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}" ] && . "${PIPELINE_ENV:-$HOME/.config/fable-agy-pipeline/pipeline.env}"
: "${PIPELINE_LOGS:?set PIPELINE_LOGS in pipeline.env}"
model=${PIPELINE_AGY_MODEL:-gemini-4-neon-xhigh}

[ $# -eq 2 ] || { echo "usage: resume-agy.sh <job> <message.md>" >&2; exit 2; }
job=$1 message=$2
case $job in *[!A-Za-z0-9._-]*|''|-*) echo "resume-agy: invalid job name" >&2; exit 2;; esac
log=$PIPELINE_LOGS/$job.agy.jsonl
conv=$(head -1 "$log" | python3 -c "import json,sys; print(json.loads(sys.stdin.readline())['conversation_id'])") || exit 1
dir=$(cat "$PIPELINE_LOGS/$job.cwd") || exit 1
python3 "$here/pack.py" "$dir" "$message" || exit 1
cd "$dir" || exit 1
umask 022
agy --conversation "$conv" -p "Your next task is in scratch/brief/task.md (it replaces the previous one): read it first. Keep your checklist as before. Use git only through the terminal; never open .git with the file reader. Run every command in the foreground and wait for it to finish; never start a background task. Your final message is your report." \
  --model "$model" --mode auto --settings "{\"permissions\":{\"allow\":[\"read_file($dir/.git)\"]}}" \
  --output-format stream-json >> "$log" 2>> "$PIPELINE_LOGS/$job.agy.err"
status=$?
echo "agy $job resume exit $status"
exit "$status"
