"""Check the efficiency toolbar, context menus and Alt+M on two disposable processes."""

import argparse
import ctypes as ct
import json
import os
import shutil
import subprocess
import tempfile
import time
from contextlib import contextmanager
from ctypes import wintypes as wt
from pathlib import Path

import probe
from probe_foreground import consent_dialog
from probe_process_groups import manager, pid_of, until, windows

EFFICIENCY = 105
GO_TO_DETAILS = 157
enabled = probe.bind(probe.user32, "IsWindowEnabled", wt.BOOL, wt.HWND)
menu_state = probe.bind(probe.user32, "GetMenuState", wt.UINT, wt.HMENU, wt.UINT, wt.UINT)
priority = probe.bind(probe.kernel32, "GetPriorityClass", wt.DWORD, wt.HANDLE)
process_info = probe.bind(
    probe.kernel32, "GetProcessInformation", wt.BOOL, wt.HANDLE, ct.c_int, ct.c_void_p, wt.DWORD
)
thread_id = probe.bind(probe.kernel32, "GetCurrentThreadId", wt.DWORD)
attach = probe.bind(probe.user32, "AttachThreadInput", wt.BOOL, wt.DWORD, wt.DWORD, wt.BOOL)
get_keyboard = probe.bind(probe.user32, "GetKeyboardState", wt.BOOL, ct.c_void_p)
set_keyboard = probe.bind(probe.user32, "SetKeyboardState", wt.BOOL, ct.c_void_p)


def scheduling(child):
    power = (wt.DWORD * 3)(1, 0, 0)
    if not process_info(child._handle, 4, power, ct.sizeof(power)):  # ProcessPowerThrottling
        raise ct.WinError(ct.get_last_error())
    return [priority(child._handle), power[1], power[2]]


def select_fixture(view, pid, allowed):
    probe.select_page(view.window, view.nav, 0)
    probe.search(view.edit, str(pid))
    button = probe.child_window(view.window, EFFICIENCY)

    def choose():
        for row in range(probe.send(view.view, probe.LVM_GETITEMCOUNT)):
            probe.send(view.view, probe.WM_KEYDOWN, 0x24)  # Home
            for _ in range(row):
                probe.send(view.view, probe.WM_KEYDOWN, probe.VK_DOWN)
            if bool(enabled(button)) != allowed:
                continue
            # A search can also return the category and parent application rows.
            probe.send(view.window, probe.WM_COMMAND, GO_TO_DETAILS)
            if probe.send(view.nav, probe.LB_GETCURSEL) != 5:
                continue
            selected = view.selected_details_pid()
            probe.select_page(view.window, view.nav, 0)
            if selected == pid and probe.send(view.view, 0x100C, -1, 2) == row:
                return bool(enabled(button)) == allowed
        return False

    until(choose, f"Could not select fixture PID {pid} with toolbar enabled={allowed}")
    return button


def menu_flags(view, control):
    def popup():
        return next((w for w in windows(None, "#32768") if pid_of(w) == view.process.pid), None)

    probe.post_message(view.window, 0x7B, control, -1)  # WM_CONTEXTMENU, keyboard anchor
    window = until(popup, "Context menu did not open")
    try:
        menu = probe.send(window, 0x1E1)  # MN_GETHMENU
        flags = menu_state(menu, EFFICIENCY, 0)
        if flags == 0xFFFFFFFF:
            raise AssertionError("Efficiency mode is missing from the context menu")
        return flags
    finally:
        probe.post_message(view.window, 0x1F, 0, 0)  # WM_CANCELMODE
        until(lambda: not popup(), "Context menu did not close")


@contextmanager
def alt_m(view):
    # Only the hidden fixture window receives the shortcut. No desktop input is sent.
    caller = thread_id()
    target = probe.window_pid(view.window, None)
    if not attach(caller, target, True):
        raise ct.WinError(ct.get_last_error())
    try:
        previous = (ct.c_ubyte * 256)()
        if not get_keyboard(previous):
            raise ct.WinError(ct.get_last_error())
        keys = (ct.c_ubyte * 256).from_buffer_copy(previous)
        keys[0x12] = keys[0xA4] = 0x80  # VK_MENU, VK_LMENU
        if not set_keyboard(keys):
            raise ct.WinError(ct.get_last_error())
        try:
            if not probe.post_message(view.window, 0x104, ord("M"), (1 << 29) | 1):
                raise ct.WinError(ct.get_last_error())
            yield
        finally:
            set_keyboard(previous)
    finally:
        attach(caller, target, False)


def check(view, child, name, allowed):
    select_fixture(view, child.pid, allowed)
    initial = scheduling(child)
    process_flags = menu_flags(view, view.view)
    probe.send(view.window, probe.WM_COMMAND, GO_TO_DETAILS)
    assert view.selected_details_pid() == child.pid
    detail_flags = menu_flags(view, probe.child_window(view.window, 126))
    assert (process_flags & 3 == 0) == (detail_flags & 3 == 0) == allowed
    button = select_fixture(view, child.pid, allowed)

    def enabled_on_child():
        if dialog := consent_dialog(view.process.pid):
            message = " ".join(probe.label(w) for w in windows(dialog, "Static"))
            assert name.lower() in message.lower(), message
            probe.post_message(dialog, probe.WM_COMMAND, 6, 0)  # IDYES
        return scheduling(child)[2] & 1

    with alt_m(view):
        if allowed:
            until(enabled_on_child, "Alt+M did not enable efficiency mode on the fixture")
        else:
            time.sleep(0.4)
            assert not consent_dialog(view.process.pid)
            assert scheduling(child) == initial
    if allowed:
        until(lambda: probe.send(button, 0xF0) == 1 and enabled(button), "Button did not update")
        assert scheduling(child)[0] == 0x40  # IDLE_PRIORITY_CLASS
        probe.post_message(button, 0xF5, 0, 0)  # BM_CLICK
        until(lambda: scheduling(child) == [initial[0], 0, 0], "Button did not restore scheduling")
    return dict(
        toolbar_enabled=bool(enabled(button)),
        process_menu=process_flags,
        details_menu=detail_flags,
        initial=initial,
        final=scheduling(child),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=Path("target/release/rust-task-manager.exe"))
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    results = {}
    with tempfile.TemporaryDirectory(prefix="rtm-efficiency-") as folder, manager(args.exe) as view:
        for name, allowed in [("searchhost.exe", False), ("rtm-wait-child.exe", True)]:
            fixture = Path(folder) / name
            shutil.copyfile(Path(os.environ["SystemRoot"]) / "System32/cmd.exe", fixture)
            with subprocess.Popen(
                [str(fixture), "/d", "/q", "/c", "set /p hold="],
                stdin=subprocess.PIPE,
                stdout=subprocess.DEVNULL,
                creationflags=subprocess.CREATE_NO_WINDOW,
            ) as child:
                try:
                    results[name] = check(view, child, name, allowed)
                finally:
                    child.stdin.close()
    report = json.dumps(results, indent=2)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(report, encoding="utf-8")
    print(report)


if __name__ == "__main__":
    main()
