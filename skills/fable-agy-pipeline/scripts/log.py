#!/usr/bin/env python3
"""log.py <build folder> <stage> <what> <why> <evidence> <result>

Append one row to <build folder>/decisions.tsv: a decision, a verdict or a landing. Evidence is a pointer, such as a
commit or a log file. Rows are never edited: a wrong one gets a new row that says so.
"""
import os
import sys
from datetime import datetime

if len(sys.argv) != 7 or not all(cell.strip() for cell in sys.argv[2:]):
    sys.exit("usage: log.py <build folder> <stage> <what> <why> <evidence> <result>")
path = os.path.join(sys.argv[1], "decisions.tsv")
new = not os.path.exists(path)
row = [datetime.now().astimezone().isoformat(timespec="seconds"), *(" ".join(cell.split()) for cell in sys.argv[2:])]
with open(path, "a", encoding="utf-8") as log:
    if new:
        log.write("when\tstage\twhat\twhy\tevidence\tresult\n")
    log.write("\t".join(row) + "\n")
