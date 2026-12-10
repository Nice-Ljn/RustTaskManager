"""Summarize captured native UI and Rust startup exports without changing either app."""

import csv
import json
from collections import defaultdict, deque
from pathlib import Path


def analyze(folder):
    native = json.loads((folder / "native-processes.json").read_text(encoding="utf-8-sig"))
    raw = (folder / "rust-startup-impact.tsv").read_bytes()
    text = raw.decode("utf-16" if raw.startswith((b"\xff\xfe", b"\xfe\xff")) else "utf-8-sig")
    rust = list(csv.DictReader(text.splitlines(), delimiter="\t"))
    rows = []
    for element in native["startup_after_refresh"]:
        if element["class"] == "TmViewItemSelector":
            rows.append({"name": element["name"], "cells": []})
        elif element["class"] == "TmRowTextElement" and rows:
            rows[-1]["cells"].append(element["name"])
    by_name = defaultdict(deque)
    for row in rows:
        by_name[row["name"]].append(row)
    comparisons = []
    for row in rust:
        name = row["名称"]
        counterpart = by_name[name].popleft() if by_name[name] else None
        fields = counterpart["cells"] if counterpart else []
        comparisons.append(
            {
                "name": name,
                "source": row["来源"],
                "found_in_native": bool(counterpart),
                "publisher_matches": bool(fields) and fields[1] == row["发布者"],
                "status_matches": bool(fields) and fields[2] == row["状态"],
                "rust_status": row["状态"],
                "native_status": fields[2] if fields else None,
                "rust_impact": row["启动影响"],
                "native_impact": fields[3] if fields else None,
                "rust_cpu_ms": row["CPU (ms)"],
                "rust_disk_bytes": row["磁盘 I/O (字节)"],
                "native_cpu": fields[5] if len(fields) > 5 else None,
                "native_disk": fields[4] if len(fields) > 4 else None,
            }
        )
    report = {
        "native_capture_time": native["time"],
        "native_error": native["error"],
        "startup_rows": comparisons,
        "matched_names": sum(r["found_in_native"] for r in comparisons),
        "matched_publishers": sum(r["publisher_matches"] for r in comparisons),
        "matched_states": sum(r["status_matches"] for r in comparisons),
        "rust_measured_rows": sum(r["rust_cpu_ms"] != "未测量" for r in comparisons),
    }
    (folder / "native-comparison.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    print(json.dumps({k: v for k, v in report.items() if k != "startup_rows"}, indent=2))


if __name__ == "__main__":
    analyze(Path(__file__).resolve().parents[2] / "output/task-manager/verification")
