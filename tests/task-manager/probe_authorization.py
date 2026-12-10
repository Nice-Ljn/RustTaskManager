"""Run the disposable-process authorization check; Windows UAC is confirmed by the user."""

import argparse
import ctypes as ct
import json
import subprocess
import time
from pathlib import Path

import probe

enum_callback = ct.WINFUNCTYPE(probe.wt.BOOL, probe.wt.HWND, probe.wt.LPARAM)
enum_children = probe.bind(
    probe.user32, "EnumChildWindows", probe.wt.BOOL, probe.wt.HWND, enum_callback, probe.wt.LPARAM
)


def dialog_text(dialog):
    labels = []

    @enum_callback
    def collect(child, _):
        labels.append(probe.label(child))
        return True

    enum_children(dialog, collect, 0)
    return "|".join(labels)


def run(exe, report, timeout):
    started = time.monotonic()
    process = subprocess.Popen(
        [str(exe.resolve(strict=True)), "--check-privileged-actions"],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    accepted = set()
    try:
        while process.poll() is None:
            if time.monotonic() - started > timeout:
                raise TimeoutError("User confirmation did not complete before the deadline")
            dialog = None
            while dialog := probe.find_window(None, dialog, "#32770", None):
                pid = probe.wt.DWORD()
                probe.window_pid(dialog, ct.byref(pid))
                if pid.value != process.pid:
                    continue
                # Only the non-elevated check's yes/no confirmation. This never
                # clicks a consent.exe window or the Windows secure desktop.
                if probe.child_window(dialog, 6) and probe.child_window(dialog, 7):
                    text = dialog_text(dialog)
                    key = (
                        "dump"
                        if "\u5185\u5b58\u8f6c\u50a8" in text
                        else "affinity"
                        if "\u5904\u7406\u5668\u5173\u8054\u6027" in text
                        else None
                    )
                    if key is None:
                        continue
                    if key in accepted:
                        continue
                    probe.post_message(dialog, probe.WM_COMMAND, 6, 0)
                    accepted.add(key)
            time.sleep(0.05)
        stdout, stderr = process.communicate()
        result = {
            "exit_code": process.returncode,
            "elapsed_seconds": round(time.monotonic() - started, 2),
            "app_confirmation_actions": sorted(accepted),
            "stdout": stdout.decode("utf-8", errors="replace"),
            "stderr": stderr.decode("utf-8", errors="replace"),
        }
        report.parent.mkdir(parents=True, exist_ok=True)
        report.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
        print(json.dumps(result, ensure_ascii=True, indent=2))
        return process.returncode
    finally:
        if process.poll() is None:
            process.terminate()
            process.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=Path("target/release/rust-task-manager.exe"))
    parser.add_argument(
        "--report",
        type=Path,
        default=Path("output/task-manager/verification/privileged-actions.json"),
    )
    parser.add_argument("--timeout", type=float, default=180)
    args = parser.parse_args()
    raise SystemExit(run(args.exe, args.report, args.timeout))
