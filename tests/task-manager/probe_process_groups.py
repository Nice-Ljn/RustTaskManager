"""Verify the Release process groups for two shared Shell frames and independent Chrome trees."""

import argparse
import ctypes as ct
import json
import os
import subprocess
import tempfile
import time
from contextlib import ExitStack, contextmanager
from ctypes import wintypes as wt
from functools import partial
from pathlib import Path

import probe
from probe_io_parity import cells

CALCULATOR = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
CLOCK = "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App"
FRAME = "ApplicationFrameWindow"
CORE = "Windows.UI.Core.CoreWindow"
is_visible = probe.bind(probe.user32, "IsWindowVisible", wt.BOOL, wt.HWND)
is_iconic = probe.bind(probe.user32, "IsIconic", wt.BOOL, wt.HWND)
show = probe.bind(probe.user32, "ShowWindowAsync", wt.BOOL, wt.HWND, ct.c_int)
dwm_attribute = probe.bind(
    ct.WinDLL("dwmapi"), "DwmGetWindowAttribute", wt.LONG, wt.HWND, wt.DWORD, ct.c_void_p, wt.DWORD
)
app_id = probe.bind(
    probe.kernel32, "GetApplicationUserModelId", wt.LONG, wt.HANDLE, ct.POINTER(wt.UINT), wt.LPWSTR
)


def windows(parent, cls):
    previous = None
    while previous := probe.find_window(parent, previous, cls, None):
        yield previous


def pid_of(hwnd):
    pid = wt.DWORD()
    probe.window_pid(hwnd, ct.byref(pid))
    return pid.value


def package_identity(pid):
    handle = probe.open_process(0x1000, False, pid)
    if not handle:
        return None
    try:
        size = wt.UINT(256)
        value = ct.create_unicode_buffer(size.value)
        if app_id(handle, ct.byref(size), value) == 0:
            return value.value
    finally:
        probe.close_handle(handle)
    return None


def frame_for(identity, *, visible=True):
    for frame in windows(None, FRAME):
        cloaked = wt.DWORD()
        dwm_attribute(frame, 14, ct.byref(cloaked), ct.sizeof(cloaked))
        if visible and (cloaked.value or not is_visible(frame)):
            continue
        for child in windows(frame, CORE):
            pid = pid_of(child)
            if package_identity(pid) == identity:
                return frame, pid_of(frame), pid
    return None


def until(read, description):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if result := read():
            return result
        time.sleep(0.15)
    raise TimeoutError(description)


@contextmanager
def packaged_window(identity):
    existing = frame_for(identity)
    if existing:
        yield existing
        return
    prior = set(windows(None, FRAME))
    minimized = {frame for frame in prior if is_iconic(frame)}
    subprocess.run(["explorer.exe", "shell:AppsFolder\\" + identity], check=False)
    result = until(lambda: frame_for(identity), f"{identity} did not expose a visible Shell frame")
    try:
        yield result
    finally:
        if frame_for(identity, visible=False) == result:
            if result[0] not in prior:
                probe.post_message(result[0], probe.WM_CLOSE, 0, 0)
            elif result[0] in minimized:
                show(result[0], 6)


@contextmanager
def browser(exe, title):
    with tempfile.TemporaryDirectory(prefix="rtm-chrome-") as folder:
        proc = subprocess.Popen(
            [
                exe,
                f"--user-data-dir={folder}",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-mode",
                "--disable-background-networking",
                "--disable-sync",
                "--window-position=-8000,-8000",
                f"data:text/html,<title>{title}</title>",
            ],
            stderr=subprocess.DEVNULL,
        )
        try:
            until(
                lambda: any(
                    pid_of(w) == proc.pid and title in probe.label(w)
                    for w in windows(None, "Chrome_WidgetWin_1")
                ),
                f"Chrome did not show {title}",
            )
            yield proc.pid
        finally:
            if proc.poll() is None:
                for w in windows(None, "Chrome_WidgetWin_1"):
                    if pid_of(w) == proc.pid:
                        probe.post_message(w, probe.WM_CLOSE, 0, 0)
                try:
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    proc.terminate()
                    proc.wait(timeout=5)


def renderers(parent_pid):
    script = (
        f'Get-CimInstance Win32_Process -Filter "ParentProcessId={parent_pid}" '
        "| Where-Object { $_.Name -eq 'chrome.exe' -and $_.CommandLine -like '*--type=renderer*' } "
        "| Select-Object -ExpandProperty ProcessId"
    )
    result = subprocess.check_output(
        ["powershell", "-NoProfile", "-Command", script], creationflags=subprocess.CREATE_NO_WINDOW
    )
    return sorted(int(pid) for pid in result.split())


class Processes:
    def __init__(self, process, window):
        self.process = process
        self.window = window
        self.nav, self.edit, self.view = (probe.child_window(window, n) for n in (100, 103, 106))
        count = probe.send(probe.send(self.view, 0x101F), 0x1200)
        columns = cells(process._handle, self.view, count, headers=True)[0]
        self.pid_column = columns.index("PID") if "PID" in columns else None

    def selected_details_pid(self):
        table = probe.child_window(self.window, 126)
        handle = self.process._handle
        selected = probe.send(table, 0x100C, -1, 2)
        if selected >= probe.send(table, probe.LVM_GETITEMCOUNT):
            return None
        count = probe.send(probe.send(table, 0x101F), 0x1200)
        columns = cells(handle, table, count, headers=True)[0]
        if "PID" not in columns:
            raise RuntimeError("The Details PID column must be visible for this check")
        column = columns.index("PID")
        return int(cells(handle, table, column + 1, row_index=selected)[0][column])

    def details_for_row(self, row, query):
        probe.send(self.view, probe.WM_KEYDOWN, 0x24)  # Home
        for _ in range(row):
            if probe.send(self.view, 0x100C, -1, 2) == row:
                break
            probe.send(self.view, probe.WM_KEYDOWN, probe.VK_DOWN)
        if probe.send(self.view, 0x100C, -1, 2) != row:
            raise AssertionError(f"Could not select row {row} for {query}")
        probe.send(self.window, probe.WM_COMMAND, 157)
        if probe.send(self.nav, probe.LB_GETCURSEL) != 5 or probe.label(self.edit) != query:
            raise AssertionError(f"Go to details lost the page or search for {query}")
        details_pid = self.selected_details_pid()
        if details_pid is None:
            raise AssertionError(f"No details row selected for {query}")
        probe.select_page(self.window, self.nav, 0)
        if probe.label(self.edit) != query:
            raise AssertionError(f"Returning to Processes lost the search for {query}")
        return details_pid

    def group(self, pid, *, expect_app=False):
        probe.select_page(self.window, self.nav, 0)
        probe.search(self.edit, str(pid))

        def read():
            rows = cells(self.process._handle, self.view, (self.pid_column or 0) + 1)
            if len(rows) < 2:
                return None
            if self.pid_column and not any(row[self.pid_column] == str(pid) for row in rows):
                return None
            # The previous sample can already contain the packaged process while
            # its frame is still opening. Keep the Processes page active for a new sample.
            if expect_app and not app_category(rows[0][0]):
                return None
            return rows

        rows = until(read, f"Rust did not show PID {pid} in the expected category")
        # The filtered list contains its category, its application and any matching child.
        details_pid = self.details_for_row(1, str(pid))
        result = {
            "category": rows[0][0],
            "name": rows[1][0],
            "details_pid": details_pid,
        }
        if details_pid != pid:
            member = self.details_for_row(2, str(pid))
            if member != pid:
                raise AssertionError(f"The matching child row for {pid} selected PID {member}")
            result["member_details_pid"] = member
        return result


def app_category(label):
    return any(name in label for name in ("应用", "應用程式", "Apps"))


def check_app(group, expected):
    if group["details_pid"] != expected or not app_category(group["category"]):
        raise AssertionError(f"Expected application PID {expected}, saw {group}")


def check_package(view, identity, pid):
    group = view.group(pid, expect_app=True)
    if package_identity(group["details_pid"]) != identity:
        raise AssertionError(f"The group for {identity} selected a different application: {group}")
    return group


def check_frames(view, exe):
    prior = set(windows(None, FRAME))
    with packaged_window(CALCULATOR) as calc, packaged_window(CLOCK) as clock:
        if calc[1] != clock[1] or len({calc[1], calc[2], clock[2]}) != 3:
            raise AssertionError(
                "These apps must have separate content PIDs sharing one frame host"
            )
        result = {}
        for identity, (_, host, pid) in [(CALCULATOR, calc), (CLOCK, clock)]:
            group = check_package(view, identity, pid)
            result[identity] = {"content_pid": pid, "host_pid": host, **group}
        result["host"] = view.group(calc[1])
        if result["host"]["details_pid"] in (clock[2], calc[2]):
            raise AssertionError(f"An application still owns the shared host: {result}")
        owned = {
            identity: (frame, host, pid, probe.label(frame))
            for identity, (frame, host, pid) in [(CALCULATOR, calc), (CLOCK, clock)]
            if frame not in prior
        }
        if owned:
            try:
                for frame, _, _, _ in owned.values():
                    show(frame, 6)  # SW_MINIMIZE

                until(
                    lambda: all(is_iconic(item[0]) for item in owned.values()),
                    "Could not minimize the fixture windows",
                )
                # A fresh sampler must recover the owner without ever seeing the attached HWND.
                with manager(exe) as fresh:
                    for identity, (frame, _, pid, _) in owned.items():
                        group = check_package(fresh, identity, pid)
                        result[identity]["minimized_cold_start"] = group
                        result[identity]["content_detached"] = not any(
                            pid_of(w) == pid for w in windows(frame, CORE)
                        ) and any(pid_of(w) == pid for w in windows(None, CORE))
            finally:
                for frame, host, _, title in owned.values():
                    if pid_of(frame) == host and is_iconic(frame) and probe.label(frame) == title:
                        show(frame, 9)  # SW_RESTORE
                until(
                    lambda: all(
                        frame_for(identity) == item[:3] for identity, item in owned.items()
                    ),
                    "Could not restore the fixture windows",
                )
        return result


def check_browsers(view):
    candidates = (
        Path(os.environ[root]) / "Google/Chrome/Application/chrome.exe"
        for root in ("ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA")
        if root in os.environ
    )
    chrome = next((exe for exe in candidates if exe.is_file()), None)
    if chrome is None:
        raise RuntimeError("This check requires Google Chrome")
    with ExitStack() as stack:
        roots = [stack.enter_context(browser(chrome, f"RTM group {i}")) for i in (1, 2)]
        result = []
        for root in roots:
            group = view.group(root, expect_app=True)
            check_app(group, root)
            children = until(partial(renderers, root), f"No renderer for {root}")
            for pid in children:
                check_app(view.group(pid, expect_app=True), root)
            result.append({"browser_pid": root, "renderer_pids": children, **group})
        return result


@contextmanager
def manager(exe):
    startup = subprocess.STARTUPINFO()
    startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    app = subprocess.Popen([str(exe.resolve(strict=True)), "--page=0"], startupinfo=startup)
    hwnd = None
    try:
        hwnd = probe.await_rows(app)
        yield Processes(app, hwnd)
    finally:
        if hwnd:
            probe.post_message(hwnd, probe.WM_CLOSE, 0, 0)
        try:
            app.wait(timeout=6)
        except subprocess.TimeoutExpired:
            app.terminate()
            app.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=Path("target/release/rust-task-manager.exe"))
    parser.add_argument("--case", choices=("frames", "browsers", "both"), default="both")
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with manager(args.exe) as view:
        results = {}
        if args.case in ("frames", "both"):
            results["frames"] = check_frames(view, args.exe)
        if args.case in ("browsers", "both"):
            results["browsers"] = check_browsers(view)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
