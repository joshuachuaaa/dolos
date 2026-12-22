#!/usr/bin/env python3
import json
import sys
import time
from datetime import datetime, timezone

PRICES = {"claude-opus-5-6": (4, 0.20, 5, 8, 20), "claude-opus-5-5": (4, 0.20, 5, 8, 20)}

hook = json.load(sys.stdin)


def read():
    replies, first, model, here = {}, None, "", False
    with open(hook["transcript_path"], encoding="utf-8") as transcript:
        for line in transcript:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            first = first or event.get("timestamp")
            message = event.get("message") or {}
            if event.get("type") == "assistant" and message.get("usage"):
                replies[message.get("id")] = message["usage"]
                model = message.get("model") or model
                here = here or any(block.get("id") == hook.get("tool_use_id") for block in message["content"])
    return replies, first, model, here


for _ in range(20):
    replies, first, model, here = read()
    if here:
        break
    time.sleep(0.05)


def parts(usage):
    count = lambda key: usage.get(key) or 0
    hour = (usage.get("cache_creation") or {}).get("ephemeral_1h_input_tokens") or 0
    return (count("input_tokens"), count("cache_read_input_tokens"), count("cache_creation_input_tokens") - hour, hour,
            count("output_tokens"))


if not replies:
    sys.exit()
used = [parts(usage) for usage in replies.values()]
total = [sum(column) for column in zip(*used)]
price = PRICES.get(model.split("[")[0])
cost = f"${sum(n * p for n, p in zip(total, price)) / 1e6:.2f}" if price else "$?"
minutes = 0.0
if first:
    started = datetime.fromisoformat(first.replace("Z", "+00:00"))
    minutes = (datetime.now(timezone.utc) - started).total_seconds() / 60
line = (f"[harness] turn {len(used)} | context {sum(used[-1][:4])} tokens | "
        f"total in {sum(total[:4])} (cached {total[1]}) out {total[4]} | {cost} | {minutes:.1f} min elapsed")
print(json.dumps({"hookSpecificOutput": {"hookEventName": hook["hook_event_name"], "additionalContext": line}}))
