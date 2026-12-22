# Sourced by launch-bash.sh and resume-bash.sh: workers whose only tool is bash, in the way of Microsoft's Freehand.
#
#   freehand   Freehand itself, on `freehand login` (a ChatGPT plan).
#   claude     Claude Code cut down to the same design: a 200-word prompt, one tool and a usage line after each command.
#              It signs in separately, in PIPELINE_CLAUDE_HOME, so the account is chosen on purpose.
#
# Neither asks before it runs a command. bubblewrap lets them write only in the worktree, their own folder, a private
# /tmp and the folders in PIPELINE_WRITABLE. It does not limit what they read, the network, or sockets such as Docker's.

# worker_defaults <brief or message>: without a config file, work on the repository the user is in.
worker_defaults() {
  if [ -z "${PIPELINE_REPO:-}" ]; then
    PIPELINE_REPO=$(git rev-parse --show-toplevel 2>/dev/null) || {
      echo "bash worker: run this inside a Git repository, or set PIPELINE_REPO in pipeline.env" >&2
      return 2
    }
    PIPELINE_BASE=${PIPELINE_BASE:-HEAD}
    export PIPELINE_BASE
  fi
  PIPELINE_LOGS=${PIPELINE_LOGS:-${XDG_STATE_HOME:-$HOME/.local/state}/dolos/$(basename "$PIPELINE_REPO")}
  PIPELINE_BRIEFS=${PIPELINE_BRIEFS:-$(cd "$(dirname "$1")" 2>/dev/null && pwd)}
  export PIPELINE_REPO PIPELINE_LOGS PIPELINE_BRIEFS
}

# worker_ready <kind>: check the CLI and its sign-in, and set `state`, `model` and `effort`.
worker_ready() {
  case $1 in
    freehand)
      state=${FREEHAND_HOME:-$HOME/.freehand}
      model=${PIPELINE_FREEHAND_MODEL:-gpt-6.3-astra} effort=${PIPELINE_FREEHAND_EFFORT:-max};;
    claude)
      state=${PIPELINE_CLAUDE_HOME:-$HOME/.config/dolos-claude}
      model=${PIPELINE_CLAUDE_MODEL:-claude-opus-5-6} effort=${PIPELINE_CLAUDE_EFFORT:-xhigh};;
    *) echo "bash worker: choose freehand or claude, not '$1'" >&2; return 2;;
  esac
  command -v "$1" >/dev/null || {
    case $1 in
      freehand) echo "bash worker: install Freehand first: https://github.com/microsoft/FreeHand#install" >&2;;
      claude) echo "bash worker: install Claude Code first: https://code.claude.com/docs" >&2;;
    esac
    return 2
  }
  if [ "${PIPELINE_SANDBOX:-on}" != off ] && ! command -v bwrap >/dev/null; then
    echo "bash worker: install bubblewrap, or set PIPELINE_SANDBOX=off to run $1 with your full access" >&2
    return 2
  fi
  mkdir -p "$state" || return 1
  if [ "$1" = freehand ] && ! freehand status >/dev/null 2>&1; then
    echo "bash worker: sign in first: freehand login (a ChatGPT plan), or freehand login openai (an API key, billed per token)" >&2
    return 2
  fi
  if [ "$1" = claude ] && [ "${PIPELINE_CLAUDE_BILLING:-plan}" = plan ] && ! claude_env claude auth status >/dev/null 2>&1; then
    echo "bash worker: sign in first, with the account to use: CLAUDE_CONFIG_DIR=$state claude auth login" >&2
    return 2
  fi
}

# Run a command with this worker's sign-in and nothing of the Claude session that may be calling. An API key would be
# used before the plan and billed per token, so it is kept only when PIPELINE_CLAUDE_BILLING=api.
claude_env() {
  local name unset=()
  for name in $(compgen -e); do
    case $name in
      ANTHROPIC_API_KEY|ANTHROPIC_BASE_URL) [ "${PIPELINE_CLAUDE_BILLING:-plan}" = api ] || unset+=(-u "$name");;
      CLAUDE*|ANTHROPIC_*) unset+=(-u "$name");;
    esac
  done
  env "${unset[@]}" CLAUDE_CONFIG_DIR="$state" CLAUDE_CODE_SHELL="$(command -v bash)" ENABLE_TOOL_SEARCH=false \
    CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1 CLAUDE_CODE_EAGER_FLUSH=1 BASH_MAX_TIMEOUT_MS=3600000 DISABLE_AUTOUPDATER=1 "$@"
}

# run_worker <kind> <job> <worktree> <session or ""> <prompt>, after worker_ready
run_worker() {
  local kind=$1 job=$2 dir=$3 session=$4 prompt=$5 log=$PIPELINE_LOGS/$2.$1
  local box=() cmd=() path paths settings
  if [ "${PIPELINE_SANDBOX:-on}" != off ]; then
    box=(bwrap --die-with-parent --unshare-pid --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp
      --bind "$dir" "$dir" --bind "$state" "$state")
    IFS=: read -ra paths <<< "${PIPELINE_WRITABLE:-}"
    for path in "${paths[@]}"; do box+=(--bind "$path" "$path"); done
    # A builder that could read the held-back checks could build to them. Make them unreadable, and don't say where they are.
    while IFS= read -r -d '' path; do box+=(--ro-bind /dev/null "$path"); done \
      < <(find "$PIPELINE_BRIEFS" -type f \( -name 'holdback*.md' -o -name 'held-*.md' \) -print0 2>/dev/null)
    for path in $(compgen -e PIPELINE_); do box+=(--unsetenv "$path"); done
    box+=(--chdir "$dir" --)
  fi
  if [ "$kind" = freehand ]; then
    cmd=("${box[@]}" freehand ${session:+--resume "$session"} -p "$prompt" --json --model "$model" --effort "$effort")
  else
    settings=$(python3 -c 'import json, shlex, sys
hook = [{"hooks": [{"type": "command", "command": "python3 " + shlex.quote(sys.argv[1])}]}]
print(json.dumps({"attribution": {"commit": "", "pr": ""}, "hooks": {"PostToolUse": hook, "PostToolUseFailure": hook}}))' "$here/meter.py")
    cmd=(claude_env "${box[@]}" claude ${session:+--resume "$session"} -p "$prompt" --model "$model" --effort "$effort"
      --system-prompt-file "$here/../claude-prompt.md" --tools Bash --allowedTools Bash --setting-sources ""
      --strict-mcp-config --disable-slash-commands --settings "$settings" --output-format stream-json --verbose)
  fi
  (cd "$dir" && umask 022 && "${cmd[@]}" < /dev/null) 2>> "$log.err" \
    | python3 "$here/stamp.py" "$model" "$effort" "$dir" >> "$log.jsonl" 2>> "$log.err"
  local status=${PIPESTATUS[0]}
  if [ "$status" != 0 ]; then
    echo "bash worker: $kind failed; the end of $log.err:" >&2
    tail -n 5 "$log.err" >&2
  fi
  return "$status"
}
