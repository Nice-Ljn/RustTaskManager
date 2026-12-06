"""Check system-entry arguments and window reuse without registering a replacement."""

import argparse
import ctypes as ct
import json
import shutil
import subprocess
import tempfile
import winreg
from pathlib import Path

import probe

ENTRY_KEY = (
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"
    r"\Image File Execution Options\taskmgr.exe"
)
show_window = probe.bind(probe.user32, "ShowWindow", probe.wt.BOOL, probe.wt.HWND, ct.c_int)
is_visible = probe.bind(probe.user32, "IsWindowVisible", probe.wt.BOOL, probe.wt.HWND)
system_directory = probe.bind(
    probe.kernel32, "GetSystemDirectoryW", probe.wt.UINT, probe.wt.LPWSTR, probe.wt.UINT
)
set_position = probe.bind(
    probe.user32,
    "SetWindowPos",
    probe.wt.BOOL,
    probe.wt.HWND,
    probe.wt.HWND,
    ct.c_int,
    ct.c_int,
    ct.c_int,
    ct.c_int,
    probe.wt.UINT,
)


def registration():
    values = {}
    try:
        key = winreg.OpenKey(
            winreg.HKEY_LOCAL_MACHINE, ENTRY_KEY, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY
        )
    except FileNotFoundError:
        return values
    with key:
        for name in ("Debugger", "RustTaskManager.Debugger", "UseFilter"):
            try:
                values[name] = winreg.QueryValueEx(key, name)
            except FileNotFoundError:
                pass
    return values


def run(exe):
    before = registration()
    with tempfile.TemporaryDirectory(prefix="task-manager-entry-") as folder:
        folder = Path(folder).resolve()
        assert folder.is_relative_to(Path(tempfile.gettempdir()).resolve())
        app = folder / "rust-task-manager.exe"
        shutil.copy2(exe.resolve(strict=True), app)
        startup = subprocess.STARTUPINFO()
        startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        process = subprocess.Popen([str(app), "--page=0"], startupinfo=startup)
        window = None
        try:
            window = probe.await_rows(process)
            assert set_position(window, None, -4000, -4000, 0, 0, 0x15)
            directory = ct.create_unicode_buffer(32768)
            assert 0 < system_directory(directory, len(directory)) < len(directory)
            for target in ("taskmgr.exe", str(Path(directory.value) / "Taskmgr.exe")):
                show_window(window, 0)
                assert not is_visible(window)
                entry = subprocess.Popen(
                    [str(app), "--system-task-manager", target, "/1"],
                    startupinfo=startup,
                )
                try:
                    assert entry.wait(timeout=15) == 0
                except subprocess.TimeoutExpired:
                    entry.terminate()
                    entry.wait(timeout=5)
                    raise
                assert process.poll() is None
                assert is_visible(window), "Existing hidden window was not restored"
            assert registration() == before, (
                "The system registration changed during a read-only check"
            )
            print(
                json.dumps(
                    {
                        "entry_forms_checked": 2,
                        "existing_instance_reused": True,
                        "hidden_window_restored": True,
                        "system_registration_unchanged": True,
                    },
                    indent=2,
                )
            )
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
    run(parser.parse_args().exe)
