#!/usr/bin/env python3
import json
import sys
import time

model, effort, cwd = sys.argv[1:4]
finished = False


def write(event):
    event["at"] = int(time.time() * 1000)
    print(json.dumps(event, ensure_ascii=False), flush=True)


for line in sys.stdin:
    try:
        event = json.loads(line)
    except ValueError:
        sys.stderr.write(line)
        continue
    if event.get("type") == "session" or event.get("subtype") == "init":
        event.update(model=model, effort=effort, cwd=cwd)
    finished = event.get("type") == "result"
    write(event)
if not finished:
    reason = "The worker stopped without a result (see the .err file)"
    write({"type": "result", "status": "error", "summary": reason, "is_error": True, "result": reason})
