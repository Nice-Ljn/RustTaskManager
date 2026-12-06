"""Check the real UAC return path on a dedicated Task Manager window.

The test accepts only the app's initial read-only consent dialog. Windows UAC
still requires the user's confirmation. It never changes startup registrations.
"""

import argparse
import ctypes as ct
import json
import subprocess
import time
from pathlib import Path

import probe

SUCCESS = "\u542f\u52a8\u5f71\u54cd\u6765\u81ea"
WM_COMMAND = 0x0111
IDYES = 6
get_foreground = probe.bind(probe.user32, "GetForegroundWindow", probe.wt.HWND)
set_foreground = probe.bind(probe.user32, "SetForegroundWindow", probe.wt.BOOL, probe.wt.HWND)
show_window = probe.bind(probe.user32, "ShowWindow", probe.wt.BOOL, probe.wt.HWND, ct.c_int)


def consent_dialog(pid):
    dialog = None
    while dialog := probe.find_window(None, dialog, "#32770", None):
        owner = probe.wt.DWORD()
        probe.window_pid(dialog, ct.byref(owner))
        if owner.value == pid and probe.child_window(dialog, IDYES):
            return dialog
    return None


def run(exe, timeout):
    startup = subprocess.STARTUPINFO()
    startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    process = subprocess.Popen([str(exe.resolve(strict=True)), "--page=3"], startupinfo=startup)
    window = None
    try:
        window = probe.await_rows(process)
        topmost_before = bool(probe.window_style(window, -20) & 8)
        show_window(window, 1)
        set_foreground(window)
        probe.send(window, WM_COMMAND, 108)
        accepted = False
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError("The test window exited before authorization completed")
            if not accepted and (dialog := consent_dialog(process.pid)):
                probe.send(dialog, WM_COMMAND, IDYES)
                accepted = True
            status = probe.label(probe.child_window(window, 115))
            if accepted and SUCCESS in status:
                foreground = get_foreground() == window
                topmost_after = bool(probe.window_style(window, -20) & 8)
                report = {
                    "diagnostics_loaded": True,
                    "foreground_after_uac": foreground,
                    "topmost_before": topmost_before,
                    "topmost_after": topmost_after,
                    "status": status,
                }
                print(json.dumps(report, ensure_ascii=True, indent=2), flush=True)
                if not foreground or topmost_after != topmost_before:
                    raise AssertionError("Authorization did not restore the foreground correctly")
                return
            time.sleep(0.05)
        raise TimeoutError("Windows authorization was cancelled or did not complete")
    finally:
        if window:
            probe.post_message(window, probe.WM_CLOSE, 0, 0)
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.terminate()
            process.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=Path("target/release/rust-task-manager.exe"))
    parser.add_argument("--timeout", type=float, default=150)
    args = parser.parse_args()
    run(args.exe, args.timeout)
