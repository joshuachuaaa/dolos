#!/usr/bin/env python3
import csv
import os
import subprocess
import sys

if len(sys.argv) != 5:
    sys.exit("usage: landing.py <build folder> <stage> <worktree> <base branch>")
build, stage, tree, base = sys.argv[1:]


def git(*args):
    done = subprocess.run(["git", "-C", tree, *args], capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"landing: git {args[0]} failed: {done.stderr.strip()}")
    return done.stdout


def patch(commit, files):
    start = git("merge-base", base, commit).strip()
    return git("diff", "--no-ext-diff", "--unified=0", start, commit, "--", *files)


def content(text):
    return [line for line in text.splitlines() if line[:1] in "+-" and line[:3] not in ("+++", "---")]


if git("status", "--porcelain").strip():
    sys.exit("landing: refused: the worktree has uncommitted changes")
if not os.path.exists(os.path.join(build, f"holdback-{stage}.md")):
    print(f"landing: stage {stage} has no held-back checks")
    sys.exit(0)
rows = []
log = os.path.join(build, "decisions.tsv")
if os.path.exists(log):
    with open(log, encoding="utf-8", newline="") as lines:
        rows = [row for row in csv.DictReader(lines, delimiter="\t", quoting=csv.QUOTE_NONE)
                if row["stage"] == stage and row["what"] == "held check"]
if not rows:
    sys.exit(f"landing: refused: decisions.tsv has no \"held check\" row for stage {stage}")
last = rows[-1]
if last["result"] != "passed":
    sys.exit(f"landing: refused: the last held check of stage {stage} says \"{last['result']}\", not \"passed\"")
checked = git("rev-parse", "--verify", "--end-of-options", last["evidence"] + "^{commit}").strip()
files = git("diff", "--name-only", "-z", git("merge-base", base, checked).strip(), checked).split("\0")[:-1]
if not files:
    sys.exit(f"landing: refused: {last['evidence']} changes nothing, so it is not the commit that was checked")
if content(patch(checked, files)) != content(patch("HEAD", files)):
    sys.exit(f"landing: refused: the stage's code changed after its held check at {checked[:9]}; run the check again")
now = git("diff", "--name-only", "-z", git("merge-base", base, "HEAD").strip(), "HEAD").split("\0")[:-1]
for extra in sorted(set(now) - set(files)):
    print(f"landing: added since the check, so read it: {extra}")
print(f"landing: stage {stage} passed its held check at {checked[:9]}, and its code has not changed since")
