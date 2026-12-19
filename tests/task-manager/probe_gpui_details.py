"""Check that explicit row clicks reopen GPUI details while refresh/sort keep it closed.

Run: python tests/task-manager/probe_gpui_details.py --report output/task-manager/verification/gpui-details.json
Requires Windows, Pillow, a Release build, and an interactive desktop. Only its
own Popen window receives messages. It never activates a window or clicks task
actions. Screenshots contain this application's client area only.
"""

import argparse
import ctypes as ct
from ctypes import wintypes as wt
from datetime import datetime
import hashlib
import json
from pathlib import Path
import subprocess
import threading
import time

from PIL import Image, ImageStat


ROOT = Path(__file__).resolve().parents[2]
USER = ct.WinDLL("user32", use_last_error=True)
GDI = ct.WinDLL("gdi32", use_last_error=True)
ENUM_PROC = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)


def bind(dll, name, result, *arguments):
    function = getattr(dll, name)
    function.restype = result
    function.argtypes = arguments
    return function


enum_windows = bind(USER, "EnumWindows", wt.BOOL, ENUM_PROC, wt.LPARAM)
window_pid = bind(USER, "GetWindowThreadProcessId", wt.DWORD, wt.HWND, ct.POINTER(wt.DWORD))
window_class = bind(USER, "GetClassNameW", ct.c_int, wt.HWND, wt.LPWSTR, ct.c_int)
is_window = bind(USER, "IsWindow", wt.BOOL, wt.HWND)
show_window = bind(USER, "ShowWindow", wt.BOOL, wt.HWND, ct.c_int)
window_rect = bind(USER, "GetWindowRect", wt.BOOL, wt.HWND, ct.POINTER(wt.RECT))
client_rect = bind(USER, "GetClientRect", wt.BOOL, wt.HWND, ct.POINTER(wt.RECT))
client_to_screen = bind(USER, "ClientToScreen", wt.BOOL, wt.HWND, ct.POINTER(wt.POINT))
window_dpi = bind(USER, "GetDpiForWindow", wt.UINT, wt.HWND)
get_dc = bind(USER, "GetWindowDC", wt.HDC, wt.HWND)
release_dc = bind(USER, "ReleaseDC", ct.c_int, wt.HWND, wt.HDC)
print_window = bind(USER, "PrintWindow", wt.BOOL, wt.HWND, wt.HDC, wt.UINT)
post_message = bind(USER, "PostMessageW", wt.BOOL, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
send_timeout = bind(
    USER, "SendMessageTimeoutW", wt.LPARAM, wt.HWND, wt.UINT, wt.WPARAM,
    wt.LPARAM, wt.UINT, wt.UINT, ct.POINTER(ct.c_size_t),
)
create_dc = bind(GDI, "CreateCompatibleDC", wt.HDC, wt.HDC)
create_bitmap = bind(GDI, "CreateCompatibleBitmap", wt.HBITMAP, wt.HDC, ct.c_int, ct.c_int)
select_object = bind(GDI, "SelectObject", wt.HGDIOBJ, wt.HDC, wt.HGDIOBJ)
delete_object = bind(GDI, "DeleteObject", wt.BOOL, wt.HGDIOBJ)
delete_dc = bind(GDI, "DeleteDC", wt.BOOL, wt.HDC)


class BitmapHeader(ct.Structure):
    _fields_ = [
        ("size", wt.DWORD), ("width", wt.LONG), ("height", wt.LONG),
        ("planes", wt.WORD), ("bits", wt.WORD), ("compression", wt.DWORD),
        ("image_size", wt.DWORD), ("x_density", wt.LONG), ("y_density", wt.LONG),
        ("colors", wt.DWORD), ("important_colors", wt.DWORD),
    ]


class BitmapInfo(ct.Structure):
    _fields_ = [("header", BitmapHeader), ("colors", wt.DWORD * 3)]


get_bits = bind(
    GDI, "GetDIBits", ct.c_int, wt.HDC, wt.HBITMAP, wt.UINT, wt.UINT,
    wt.LPVOID, ct.POINTER(BitmapInfo), wt.UINT,
)


class Probe:
    def __init__(self, process, report, destination, deadline):
        self.process = process
        self.report = report
        self.destination = destination
        self.deadline = deadline
        self.hwnd = None
        self.scale = None

    def require_own_window(self):
        if time.monotonic() >= self.deadline:
            raise TimeoutError("GPUI details probe exceeded its time limit")
        if self.process.poll() is not None or not self.hwnd or not is_window(self.hwnd):
            raise RuntimeError("Own probe process/window is no longer running")
        pid = wt.DWORD()
        window_pid(self.hwnd, ct.byref(pid))
        if pid.value != self.process.pid:
            raise RuntimeError("Refusing to address a window outside this Popen PID")

    def find_window(self):
        found = []

        @ENUM_PROC
        def visit(hwnd, _):
            pid = wt.DWORD()
            window_pid(hwnd, ct.byref(pid))
            if pid.value == self.process.pid:
                name = ct.create_unicode_buffer(128)
                window_class(hwnd, name, 128)
                if name.value == "Zed::Window":
                    found.append(int(hwnd))
            return True

        until = min(self.deadline, time.monotonic() + 12)
        while time.monotonic() < until and self.process.poll() is None:
            enum_windows(visit, 0)
            if found:
                self.hwnd = found[0]
                self.scale = window_dpi(self.hwnd) / 96
                self.require_own_window()
                show_window(self.hwnd, 4)  # SW_SHOWNOACTIVATE, never foreground.
                self.report.update(hwnd=self.hwnd, dpi=round(self.scale * 96))
                return
            time.sleep(0.05)
        raise TimeoutError("Own process did not create a GPUI window")

    def post(self, message, wparam=0, lparam=0):
        self.require_own_window()
        if not post_message(self.hwnd, message, wparam, lparam):
            raise ct.WinError(ct.get_last_error())

    def pause(self, seconds):
        if time.monotonic() + seconds >= self.deadline:
            raise TimeoutError("Insufficient time remaining for probe step")
        time.sleep(seconds)
        self.require_own_window()

    def capture(self, stage):
        self.require_own_window()
        result = ct.c_size_t()
        if not send_timeout(self.hwnd, 0, 0, 0, 2, 1000, ct.byref(result)):
            raise RuntimeError("Own GPUI window is not responding")
        frame, client, origin = wt.RECT(), wt.RECT(), wt.POINT()
        window_rect(self.hwnd, ct.byref(frame))
        client_rect(self.hwnd, ct.byref(client))
        client_to_screen(self.hwnd, ct.byref(origin))
        width, height = frame.right - frame.left, frame.bottom - frame.top
        if not 100 <= width <= 8192 or not 100 <= height <= 8192:
            raise RuntimeError("Unexpected own-window dimensions")
        source = get_dc(self.hwnd)
        memory = create_dc(source)
        bitmap = create_bitmap(source, width, height)
        previous = select_object(memory, bitmap)
        try:
            if not print_window(self.hwnd, memory, 2):
                raise RuntimeError("PrintWindow failed for the own GPUI window")
            info = BitmapInfo()
            info.header.size = ct.sizeof(BitmapHeader)
            info.header.width = width
            info.header.height = -height
            info.header.planes = 1
            info.header.bits = 32
            pixels = ct.create_string_buffer(width * height * 4)
            select_object(memory, previous)
            if get_bits(memory, bitmap, 0, height, pixels, ct.byref(info), 0) != height:
                raise RuntimeError("Could not read the captured GPUI window bitmap")
            image = Image.frombuffer("RGB", (width, height), pixels, "raw", "BGRX", 0, 1).copy()
            left, top = origin.x - frame.left, origin.y - frame.top
            image = image.crop((left, top, left + client.right, top + client.bottom))
            if max(ImageStat.Stat(image).stddev) < 2:
                raise RuntimeError("GPUI capture contains no rendered content")
            path = self.destination / f"{self.report['runId']}-{stage}.png"
            image.save(path)
            self.report["screenshots"].append({"stage": stage, "path": str(path)})
            return image
        finally:
            select_object(memory, previous)
            delete_object(bitmap)
            delete_dc(memory)
            release_dc(self.hwnd, source)

    def click(self, x, y):
        self.require_own_window()
        client = wt.RECT()
        client_rect(self.hwnd, ct.byref(client))
        if not 0 <= x < client.right / self.scale or not 0 <= y < client.bottom / self.scale - 110:
            raise RuntimeError("Refusing a click outside the own window or near task actions")
        coordinate = (round(y * self.scale) << 16) | round(x * self.scale)
        for message, flags in [(0x200, 0), (0x201, 1), (0x202, 0)]:
            self.post(message, flags, coordinate)
            self.pause(0.035)
        self.pause(0.35)

    def details(self, expected, stage):
        image = self.capture(stage)
        s = self.scale
        roi = image.crop((
            image.width - round(150 * s), image.height - round(100 * s),
            image.width - round(8 * s), image.height - round(22 * s),
        ))
        red = sum(r > 170 and r > g * 1.5 and r > b * 1.4 for r, g, b in roi.getdata())
        visible = red >= round(150 * s * s)
        check = {
            "stage": stage, "expectedDetailsVisible": expected,
            "actualDetailsVisible": visible, "redButtonPixels": red,
            "passed": visible == expected,
        }
        self.report["checks"].append(check)
        if visible != expected:
            raise AssertionError(f"{stage}: expected details {expected}, got {visible} ({red} red pixels)")
        return image

    def close_details(self):
        client = wt.RECT()
        client_rect(self.hwnd, ct.byref(client))
        self.click(client.right / self.scale - 36, 258)

    def search_pid(self):
        client = wt.RECT()
        client_rect(self.hwnd, ct.byref(client))
        self.click(client.right / self.scale / 2, 24)
        for character in str(self.process.pid):
            self.post(0x102, ord(character), 1)  # WM_CHAR, own focused search only.
        self.pause(0.6)

    def clear_search(self):
        client = wt.RECT()
        client_rect(self.hwnd, ct.byref(client))
        self.click(client.right / self.scale / 2, 24)
        for _ in str(self.process.pid):
            self.post(0x100, 8, 1)  # WM_KEYDOWN / VK_BACK.
            self.post(0x101, 8, (3 << 30) | 1)
            self.pause(0.025)
        self.pause(0.5)

    def expandable_row(self, image):
        s = self.scale
        for y in range(318, round(image.height / s) - 120, 30):
            patch = image.crop(tuple(round(v * s) for v in (24, y - 7, 34, y + 7)))
            color = ImageStat.Stat(patch).median
            ink = sum(max(abs(p[c] - color[c]) for c in range(3)) > 70 for p in patch.getdata())
            if ink >= 4 * s * s:
                return y
        return None

    def run(self, require_groups):
        self.find_window()
        self.pause(4)
        initial = self.capture("initial")
        logical = (initial.width / self.scale, initial.height / self.scale)
        if abs(logical[0] - 1440) > 2 or abs(logical[1] - 920) > 2:
            raise RuntimeError(f"Expected the default 1440x920 client layout, got {logical}")
        self.search_pid()
        self.details(True, "own-process-initial")
        self.close_details()
        self.details(False, "closed")
        self.pause(3.2)
        self.details(False, "closed-after-refresh")
        self.click(180, 318)
        self.details(True, "same-process-reopened")
        for index, name in enumerate(("overview", "performance", "memory", "network", "threads", "modules", "security")):
            self.click(1110 + 47 * index, 435)
            self.details(True, "tab-" + name)

        self.close_details()
        self.details(False, "closed-before-other-process")
        self.clear_search()
        self.click(248, 253)  # System category excludes this own interactive app.
        self.details(False, "closed-after-filter")
        self.click(420, 286)  # CPU header, selection synchronizes after sorting.
        self.pause(1.2)
        self.details(False, "closed-after-sort-and-refresh")
        self.click(180, 318)
        self.details(True, "other-process-reopened")

        self.click(101, 253)
        apps = self.details(True, "application-rows")
        group_y = self.expandable_row(apps)
        if group_y is None:
            self.report["groupCoverage"] = "skipped: no visible multiprocess application"
            if require_groups:
                raise AssertionError("No visible multiprocess application for group/child coverage")
            return
        self.click(180, group_y)
        self.close_details()
        self.details(False, "group-closed")
        self.click(180, group_y)
        self.details(True, "same-group-reopened")
        self.click(29, group_y)
        self.close_details()
        self.details(False, "closed-before-child")
        self.click(180, group_y + 30)
        self.details(True, "child-reopened")
        self.report["groupCoverage"] = "passed: group and child clicks reopened details"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=ROOT / "target/release/rust-task-manager.exe")
    parser.add_argument("--report", type=Path, default=ROOT / "output/task-manager/verification/gpui-details.json")
    parser.add_argument("--seconds", type=float, default=56)
    parser.add_argument("--require-groups", action="store_true")
    args = parser.parse_args()
    executable = args.exe.resolve(strict=True)
    destination = args.report.resolve()
    destination.parent.mkdir(parents=True, exist_ok=True)
    if executable.name.lower() != "rust-task-manager.exe":
        parser.error("--exe must point to rust-task-manager.exe")
    bind(USER, "SetProcessDpiAwarenessContext", wt.BOOL, ct.c_void_p)(ct.c_void_p(-4))
    seconds = min(max(args.seconds, 15), 56)
    started = time.monotonic()
    report = {
        "runId": "gpui-details-" + datetime.now().strftime("%Y%m%d-%H%M%S"),
        "started": datetime.now().astimezone().isoformat(), "exe": str(executable),
        "sha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
        "maximumSeconds": seconds + 3, "screenshots": [], "checks": [],
    }
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = 0
    process = subprocess.Popen(
        [str(executable)], cwd=ROOT, startupinfo=startup,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    report["pid"] = process.pid
    done, timed_out = threading.Event(), threading.Event()

    def watchdog():
        if not done.wait(max(0, seconds - (time.monotonic() - started))):
            timed_out.set()
            if process.poll() is None:
                process.kill()  # Only this Popen process handle.

    threading.Thread(target=watchdog, daemon=True).start()
    probe = Probe(process, report, destination.parent, started + seconds)
    try:
        probe.run(args.require_groups)
        report["passed"] = True
    except Exception as error:
        report.update(passed=False, error=repr(error))
    finally:
        if process.poll() is None:
            try:
                probe.post(0x10)  # WM_CLOSE, own verified hwnd only.
                process.wait(timeout=2)
            except (RuntimeError, TimeoutError, subprocess.TimeoutExpired):
                process.kill()
                report["forcedOwnProcessCleanup"] = True
        try:
            process.wait(timeout=1)
        except subprocess.TimeoutExpired:
            report.update(passed=False, cleanupError="Own process did not exit after cleanup")
        done.set()
        report.update(exitCode=process.poll(), elapsedSeconds=round(time.monotonic() - started, 3))
        if timed_out.is_set():
            report.update(passed=False, error="Probe exceeded its maximum duration")
        destination.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"passed": report["passed"], "report": str(destination), "checks": len(report["checks"])}))
    if not report["passed"]:
        raise SystemExit(report.get("error", report.get("cleanupError", "GPUI details regression")))


if __name__ == "__main__":
    main()
