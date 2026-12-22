#!/usr/bin/env python3
"""pack.py <worktree> <brief.md>: copy what a brief names into <worktree>/scratch/ and write scratch/brief/task.md.

agy cannot read outside its worktree, so every file or folder the brief names by absolute path under PIPELINE_BRIEFS
or a PIPELINE_SHARED_ROOTS folder is copied in and the path rewritten. Held-back files (holdback*.md, held-*.md) are
never copied, so a builder never sees the checks that will be run on its work.
"""
import os
import re
import shutil
import sys


def load_env():
    """Read the pipeline config (simple KEY=value lines) under the environment's own values."""
    path = os.environ.get("PIPELINE_ENV", os.path.expanduser("~/.config/fable-agy-pipeline/pipeline.env"))
    values = {}
    if os.path.isfile(path):
        for line in open(path):
            line = line.strip()
            if line and not line.startswith("#") and "=" in line:
                key, value = line.split("=", 1)
                values[key.strip()] = value.strip().strip('"').strip("'")
    values.update({k: v for k, v in os.environ.items() if k.startswith("PIPELINE_")})
    return values


env = load_env()
if "PIPELINE_BRIEFS" not in env:
    sys.exit("pack: set PIPELINE_BRIEFS in pipeline.env")
ROOTS = {env["PIPELINE_BRIEFS"].rstrip("/") + "/": "scratch/brief/"}
for i, root in enumerate(r for r in env.get("PIPELINE_SHARED_ROOTS", "").split(":") if r):
    ROOTS[root.rstrip("/") + "/"] = f"scratch/shared{i}/" if i else "scratch/shared/"
HIDDEN = re.compile(r"(^|/)(holdback[^/]*|held-[^/]*)\.md$")

if len(sys.argv) != 3:
    sys.exit("usage: pack.py <worktree> <brief.md>")
worktree, brief = sys.argv[1], sys.argv[2]
text = open(brief).read()
copied = []


def copy(src, dst):
    if HIDDEN.search(src):
        sys.exit(f"pack: refusing to copy a held-back file: {src}")
    if any(src.rstrip("/") == r.rstrip("/") for r in ROOTS):
        sys.exit(f"pack: refusing to copy a whole root: {src}")
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    if os.path.isdir(src):
        shutil.copytree(src, dst, dirs_exist_ok=True,
                        ignore=lambda d, names: [n for n in names if HIDDEN.search(os.path.join(d, n))])
    else:
        shutil.copy2(src, dst)
    copied.append(dst)


def rewrite(match):
    path = match.group(0)
    for root, local in ROOTS.items():
        if path.startswith(root):
            rel = path[len(root):]
            src = root + rel.rstrip("/.,")
            dst = os.path.join(worktree, local + rel.rstrip("/.,"))
            if os.path.exists(src):
                # Pictures: bring the whole folder, so names beside the one named (other sizes, dark) also exist.
                if src.endswith(".png"):
                    copy(os.path.dirname(src), os.path.dirname(dst))
                else:
                    copy(src, dst)
            elif "*" in src:
                copy(os.path.dirname(src), os.path.dirname(dst))
            return local + rel
    return path


pattern = "(?:" + "|".join(re.escape(r) for r in ROOTS) + r")[^\s`)\],;]+"
# The worker cannot ask, so say now what it would trip over. Every machine has the system's own folders.
SYSTEM = ("/bin/", "/dev/", "/etc/", "/lib", "/opt/", "/proc/", "/sbin/", "/sys/", "/tmp/", "/usr/", "/var/")
for path in sorted(set(re.findall(r"(?<![\w.:/~$}-])/[\w.-]+(?:/[\w.-]+)+", re.sub(pattern, "", text)))):
    if os.path.exists(path.rstrip(".")) and not path.startswith((worktree, *SYSTEM)):
        print(f"pack: warning: not copied, it is outside the brief folders: {path}", file=sys.stderr)
if not re.search(r"\bdone means\b", text, re.IGNORECASE):
    print('pack: warning: the brief has no "Done means" line, so the worker must guess when to stop', file=sys.stderr)
text = re.sub(pattern, rewrite, text)
out = os.path.join(worktree, "scratch/brief/task.md")
os.makedirs(os.path.dirname(out), exist_ok=True)
open(out, "w").write(text)
print("pack: wrote scratch/brief/task.md; copied", len(copied), "item(s)")
for item in copied:
    print("  ", os.path.relpath(item, worktree))
