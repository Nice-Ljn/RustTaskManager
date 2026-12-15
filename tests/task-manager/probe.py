"""Measure the Release app on its own Windows test window."""

import argparse
import ctypes as ct
import json
import math
import statistics
import subprocess
import time
from ctypes import wintypes as wt
from pathlib import Path

user32 = ct.WinDLL("user32", use_last_error=True)
kernel32 = ct.WinDLL("kernel32", use_last_error=True)
psapi = ct.WinDLL("psapi", use_last_error=True)

WM_CLOSE = 0x0010
WM_SETTEXT = 0x000C
WM_GETTEXT = 0x000D
WM_KEYDOWN = 0x0100
WM_COMMAND = 0x0111
VK_UP = 0x26
VK_DOWN = 0x28
LVM_GETITEMCOUNT = 0x1004
LB_GETCURSEL = 0x0188
LB_SETCURSEL = 0x0186
LB_GETCOUNT = 0x018B
GWL_STYLE = -16
WS_VISIBLE = 0x10000000
PAGES = 8
TABLE_PAGES = (2, 3, 4, 5, 6)


class MemoryCounters(ct.Structure):
    _fields_ = [
        ("size", wt.DWORD),
        ("faults", wt.DWORD),
        ("peak_working_set", ct.c_size_t),
        ("working_set", ct.c_size_t),
        ("peak_paged_pool", ct.c_size_t),
        ("paged_pool", ct.c_size_t),
        ("peak_nonpaged_pool", ct.c_size_t),
        ("nonpaged_pool", ct.c_size_t),
        ("pagefile", ct.c_size_t),
        ("peak_pagefile", ct.c_size_t),
        ("private_bytes", ct.c_size_t),
    ]


class PerformanceInfo(ct.Structure):
    _fields_ = [
        ("size", wt.DWORD),
        ("commit_total", ct.c_size_t),
        ("commit_limit", ct.c_size_t),
        ("commit_peak", ct.c_size_t),
        ("physical_total", ct.c_size_t),
        ("physical_available", ct.c_size_t),
        ("system_cache", ct.c_size_t),
        ("kernel_total", ct.c_size_t),
        ("kernel_paged", ct.c_size_t),
        ("kernel_nonpaged", ct.c_size_t),
        ("page_size", ct.c_size_t),
        ("handles", wt.DWORD),
        ("processes", wt.DWORD),
        ("threads", wt.DWORD),
    ]


def bind(library, name, result, *arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = arguments
    return function


find_window = bind(user32, "FindWindowExW", wt.HWND, wt.HWND, wt.HWND, wt.LPCWSTR, wt.LPCWSTR)
window_pid = bind(user32, "GetWindowThreadProcessId", wt.DWORD, wt.HWND, ct.POINTER(wt.DWORD))
child_window = bind(user32, "GetDlgItem", wt.HWND, wt.HWND, ct.c_int)
window_style = bind(user32, "GetWindowLongW", wt.LONG, wt.HWND, ct.c_int)
send_message = bind(
    user32,
    "SendMessageTimeoutW",
    wt.LPARAM,
    wt.HWND,
    wt.UINT,
    wt.WPARAM,
    wt.LPARAM,
    wt.UINT,
    wt.UINT,
    ct.POINTER(ct.c_size_t),
)
post_message = bind(user32, "PostMessageW", wt.BOOL, wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM)
open_process = bind(kernel32, "OpenProcess", wt.HANDLE, wt.DWORD, wt.BOOL, wt.DWORD)
close_handle = bind(kernel32, "CloseHandle", wt.BOOL, wt.HANDLE)
memory_info = bind(
    psapi, "GetProcessMemoryInfo", wt.BOOL, wt.HANDLE, ct.POINTER(MemoryCounters), wt.DWORD
)
performance_info = bind(psapi, "GetPerformanceInfo", wt.BOOL, ct.POINTER(PerformanceInfo), wt.DWORD)
handle_count = bind(kernel32, "GetProcessHandleCount", wt.BOOL, wt.HANDLE, ct.POINTER(wt.DWORD))
gui_resources = bind(user32, "GetGuiResources", wt.DWORD, wt.HANDLE, wt.DWORD)


def send(window, message, wparam=0, lparam=0):
    result = ct.c_size_t()
    if not send_message(window, message, wparam, lparam, 3, 2000, ct.byref(result)):
        raise TimeoutError(f"Windows message {message:#x} failed: {ct.get_last_error()}")
    return result.value


def search(edit, value):
    text = ct.create_unicode_buffer(value)
    send(edit, WM_SETTEXT, lparam=ct.addressof(text))


def label(window):
    text = ct.create_unicode_buffer(512)
    send(window, WM_GETTEXT, len(text), ct.addressof(text))
    return text.value


def select_page(window, navigation, page):
    send(navigation, LB_SETCURSEL, page)
    send(window, WM_COMMAND, 100 | (1 << 16), navigation)
    if send(navigation, LB_GETCURSEL) != page:
        raise RuntimeError(f"Could not switch to page {page}")


def await_rows(process):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Task Manager exited during startup: {process.returncode}")
        window = None
        while window := find_window(None, window, "RustTaskManagerWindow", None):
            pid = wt.DWORD()
            window_pid(window, ct.byref(pid))
            if pid.value == process.pid:
                tasks = child_window(window, 106)
                if tasks and send(tasks, LVM_GETITEMCOUNT) > 1:
                    return window
                break
        time.sleep(0.05)
    raise TimeoutError("Task Manager did not populate its process list")


def read_memory(handle):
    own = MemoryCounters(size=ct.sizeof(MemoryCounters))
    system = PerformanceInfo(size=ct.sizeof(PerformanceInfo))
    if not memory_info(handle, ct.byref(own), own.size):
        raise ct.WinError(ct.get_last_error())
    if not performance_info(ct.byref(system), system.size):
        raise ct.WinError(ct.get_last_error())
    return (
        own.private_bytes / 2**20,
        own.working_set / 2**20,
        system.commit_total / system.commit_limit * 100.0,
        (1.0 - system.physical_available / system.physical_total) * 100.0,
    )


def measure_phases(window, handle, seconds):
    navigation = child_window(window, 100)
    status = child_window(window, 115)
    select_page(window, navigation, 0)
    refresh = label(status)
    if any(marker in refresh for marker in ("已暂停", "已暫停", "Paused")):
        raise RuntimeError("Sampling is paused; the probe does not change user preferences")
    metrics = ("private_mib", "working_set_mib", "handles", "gdi_objects", "user_objects")
    report = {"requested_seconds": seconds, "initial_status": refresh, "phases": {}}
    started = time.monotonic()
    for name in ("processes", "switching", "recovery"):
        if name != "switching":
            select_page(window, navigation, 0)
        phase_start = time.monotonic()
        end = phase_start + seconds / 3
        samples = []
        page = None
        while (now := time.monotonic()) < end or not samples:
            # Only navigate our hidden app. Startup diagnostics and system actions are excluded.
            target = (5, 1, 6, 0)[int((now - phase_start) // 5) % 4] if name == "switching" else 0
            if target != page:
                select_page(window, navigation, target)
                page = target
            private, working, _, _ = read_memory(handle)
            handles = wt.DWORD()
            if not handle_count(handle, ct.byref(handles)):
                raise ct.WinError(ct.get_last_error())
            gui = []
            for kind in (0, 1):
                ct.set_last_error(0)
                count = gui_resources(handle, kind)
                if not count and ct.get_last_error():
                    raise ct.WinError(ct.get_last_error())
                gui.append(count)
            values = (round(private, 3), round(working, 3), handles.value, *gui)
            samples.append(
                {
                    "seconds": round(time.monotonic() - started, 3),
                    "page": page,
                    **dict(zip(metrics, values, strict=True)),
                }
            )
            time.sleep(min(1.0, max(0.0, end - time.monotonic())))
        summary = {}
        for key in metrics:
            values = [sample[key] for sample in samples]
            k = max(1, len(values) // 4)
            summary[key] = {
                "peak": max(values),
                "end": values[-1],
                "first_quarter_median": statistics.median(values[:k]),
                "last_quarter_median": statistics.median(values[-k:]),
            }
        report["phases"][name] = {"summary": summary, "samples": samples}
    report["elapsed_seconds"] = round(time.monotonic() - started, 2)
    report["final_status"] = label(status)
    return report


def panel_loading(status):
    return status.startswith(
        ("正在读取", "正在讀取", "正在采集", "正在採集", "Reading ", "Collecting ")
    ) or any(
        marker in status
        for marker in (
            "正在读取 Windows 使用量",
            "正在讀取 Windows 使用量",
            "Reading Windows usage",
        )
    )


def measure_page_latency(window, first):
    navigation, table, status = (child_window(window, item) for item in (100, 126, 115))

    def visit(page):
        start = time.perf_counter()
        select_page(window, navigation, page)
        initial_rows = send(table, LVM_GETITEMCOUNT)
        rows = initial_rows
        first_ms = None
        while time.perf_counter() - start < 25:
            if rows and first_ms is None:
                first_ms = round((time.perf_counter() - start) * 1000, 1)
            text = label(status)
            if not panel_loading(text):
                rows = send(table, LVM_GETITEMCOUNT)
                complete_ms = round((time.perf_counter() - start) * 1000, 1)
                return {
                    "page": page,
                    "immediate_rows": initial_rows,
                    "first_rows_ms": complete_ms if rows and first_ms is None else first_ms,
                    "complete_ms": complete_ms,
                    "rows": rows,
                    "status": text,
                }
            time.sleep(0.01)
            rows = send(table, LVM_GETITEMCOUNT)
        raise TimeoutError(f"Page {page} did not finish loading: {label(status)}")

    pages = (2, 3) if first == "history" else (3, 2)
    initial = [visit(page) for page in pages]
    repeats = []
    for _ in range(3):
        visit(6)  # Let Services replace the last process snapshot before returning.
        repeats.extend(visit(page) for page in pages)
    return {"first": initial, "repeat": repeats}


def measure(window, handle, pid, seconds, all_pages=True):
    navigation, edit, tasks, devices, table, status = (
        child_window(window, identifier) for identifier in (100, 103, 106, 107, 126, 115)
    )
    if not all((navigation, edit, tasks, devices, status)):
        raise RuntimeError("Expected native page navigation and process and device lists")
    if all_pages and (not table or send(navigation, LB_GETCOUNT) != PAGES):
        raise RuntimeError("Expected the five data pages and the Settings page")
    rows = {}
    if all_pages:
        for page in TABLE_PAGES:
            select_page(window, navigation, page)
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                text = label(status)
                if not panel_loading(text):
                    break
                time.sleep(0.05)
            else:
                raise TimeoutError(f"The sampler did not return data for page {page}")
            rows[str(page)] = send(table, LVM_GETITEMCOUNT)
        if not rows["5"] or not rows["6"]:
            raise RuntimeError("Details and Services were empty")
        select_page(window, navigation, 7)
        if not window_style(child_window(window, 300), GWL_STYLE) & WS_VISIBLE:
            raise RuntimeError("The Settings controls were hidden")
        select_page(window, navigation, 0)
    timings = []
    memory = []
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        start = time.perf_counter()
        search(edit, str(pid))
        if not 0 < send(tasks, LVM_GETITEMCOUNT) < 10:
            raise RuntimeError("Search by the probe's Task Manager PID did not filter the list")
        search(edit, "")
        send(navigation, WM_KEYDOWN, VK_DOWN)
        if send(navigation, LB_GETCURSEL) != 1 or send(devices, LB_GETCOUNT) < 2:
            raise RuntimeError("Could not switch to the live Performance page")
        if all_pages:
            for page in TABLE_PAGES:
                select_page(window, navigation, page)
                if not window_style(table, GWL_STYLE) & WS_VISIBLE:
                    raise RuntimeError(f"The table for page {page} was hidden")
            select_page(window, navigation, 7)
            select_page(window, navigation, 0)
        else:
            send(navigation, WM_KEYDOWN, VK_UP)
        if send(navigation, LB_GETCURSEL) != 0 or send(tasks, LVM_GETITEMCOUNT) < 10:
            raise RuntimeError("Could not switch back to the Processes page")
        timings.append((time.perf_counter() - start) * 1000)
        memory.append(read_memory(handle))
        time.sleep(0.25)
    private, working_set, commit, physical = zip(*memory, strict=True)
    p95 = timings[0]
    if len(timings) > 1:
        p95 = statistics.quantiles(timings, n=100, method="inclusive")[94]
    return {
        "duration_seconds": seconds,
        "iterations": len(timings),
        "interaction_p95_ms": round(p95, 2),
        "interaction_max_ms": round(max(timings), 2),
        "private_mib_peak": round(max(private), 2),
        "private_mib_at_end": round(private[-1], 2),
        "working_set_mib_peak": round(max(working_set), 2),
        "system_commit_percent": [round(min(commit), 2), round(max(commit), 2)],
        "physical_used_percent": [round(min(physical), 2), round(max(physical), 2)],
        "refresh_status": label(status),
        "data_page_rows": rows,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=Path("target/release/rust-task-manager.exe"))
    parser.add_argument("--seconds", type=float, default=60)
    parser.add_argument("--visible", action="store_true")
    parser.add_argument(
        "--page-latency",
        choices=("history", "startup"),
        help="measure first rows, complete data and repeat visits, starting with this page",
    )
    parser.add_argument(
        "--phased",
        action="store_true",
        help="hidden idle, page switching and recovery memory/handle test",
    )
    parser.add_argument(
        "--report", type=Path, help="write JSON, including individual phased samples"
    )
    parser.add_argument(
        "--two-pages", action="store_true", help="measure the original two-page flow"
    )
    args = parser.parse_args()
    if not math.isfinite(args.seconds) or args.seconds <= 0:
        parser.error("--seconds must be positive")
    if args.phased and (args.two_pages or args.visible):
        parser.error("--phased must run hidden and cannot be combined with --two-pages")
    if args.page_latency and (args.phased or args.two_pages or args.visible):
        parser.error("--page-latency runs alone in a hidden window")
    startup = subprocess.STARTUPINFO()
    if not args.visible:
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
    command = [str(args.exe.resolve(strict=True))]
    if args.page_latency:
        command.append("--page=0")
    process = subprocess.Popen(command, startupinfo=startup)
    window = None
    handle = None
    try:
        window = await_rows(process)
        handle = open_process(0x1000, False, process.pid)
        if not handle:
            raise ct.WinError(ct.get_last_error())
        if args.page_latency:
            result = measure_page_latency(window, args.page_latency)
        elif args.phased:
            result = measure_phases(window, handle, args.seconds)
        else:
            result = measure(window, handle, process.pid, args.seconds, not args.two_pages)
        if args.report:
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(json.dumps(result, indent=2), encoding="utf-8")
        if args.phased:
            result["phases"] = {key: data["summary"] for key, data in result["phases"].items()}
        print(json.dumps(result, indent=2))
    finally:
        if handle:
            close_handle(handle)
        if window:
            post_message(window, WM_CLOSE, 0, 0)
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.terminate()
            process.wait(timeout=5)


if __name__ == "__main__":
    main()
