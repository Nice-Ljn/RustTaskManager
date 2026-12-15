"""Read both Task Managers during a bounded public test download (max 12 MiB)."""

import argparse
import ctypes as ct
import json
import os
import subprocess
import tempfile
import time
import winreg
from contextlib import contextmanager
from pathlib import Path

import probe


class Item(ct.Structure):
    _fields_ = [
        ("mask", probe.wt.UINT),
        ("row", ct.c_int),
        ("sub", ct.c_int),
        ("state", probe.wt.UINT),
        ("state_mask", probe.wt.UINT),
        ("text", ct.c_void_p),
        ("capacity", ct.c_int),
        ("image", ct.c_int),
        ("data", probe.wt.LPARAM),
        ("indent", ct.c_int),
        ("group_id", ct.c_int),
        ("columns", probe.wt.UINT),
        ("column_ptr", ct.c_void_p),
        ("format_ptr", ct.c_void_p),
        ("group", ct.c_int),
    ]


class Column(ct.Structure):
    _fields_ = [
        ("mask", ct.c_uint),
        ("format", ct.c_int),
        ("width", ct.c_int),
        ("text", ct.c_void_p),
        ("capacity", ct.c_int),
        ("subitem", ct.c_int),
        ("image", ct.c_int),
        ("order", ct.c_int),
        ("minimum", ct.c_int),
        ("default", ct.c_int),
        ("ideal", ct.c_int),
    ]


alloc = probe.bind(
    probe.kernel32,
    "VirtualAllocEx",
    ct.c_void_p,
    probe.wt.HANDLE,
    ct.c_void_p,
    ct.c_size_t,
    probe.wt.DWORD,
    probe.wt.DWORD,
)
free = probe.bind(
    probe.kernel32,
    "VirtualFreeEx",
    probe.wt.BOOL,
    probe.wt.HANDLE,
    ct.c_void_p,
    ct.c_size_t,
    probe.wt.DWORD,
)
write = probe.bind(
    probe.kernel32,
    "WriteProcessMemory",
    probe.wt.BOOL,
    probe.wt.HANDLE,
    ct.c_void_p,
    ct.c_void_p,
    ct.c_size_t,
    ct.c_void_p,
)
read = probe.bind(
    probe.kernel32,
    "ReadProcessMemory",
    probe.wt.BOOL,
    probe.wt.HANDLE,
    ct.c_void_p,
    ct.c_void_p,
    ct.c_size_t,
    ct.c_void_p,
)


def cells(handle, view, columns=7, *, headers=False, row_index=None):
    pointer = alloc(handle, None, 4096, 0x3000, 4)
    if not pointer:
        raise ct.WinError(ct.get_last_error())
    finished = False
    try:
        rows = []
        if row_index is None:
            indices = range(1 if headers else min(6, probe.send(view, probe.LVM_GETITEMCOUNT)))
        else:
            indices = (row_index,)
        for row in indices:
            values = []
            for column in range(columns):
                if headers:
                    item = Column(mask=4, text=pointer + ct.sizeof(Column), capacity=512)
                    message, index = 0x105F, column  # LVM_GETCOLUMNW
                else:
                    item = Item(
                        mask=1, row=row, sub=column, text=pointer + ct.sizeof(Item), capacity=512
                    )
                    message, index = 0x1073, row  # LVM_GETITEMTEXTW
                if not write(handle, pointer, ct.byref(item), ct.sizeof(item), None):
                    raise ct.WinError(ct.get_last_error())
                probe.send(view, message, index, pointer)
                text = ct.create_unicode_buffer(512)
                if not read(handle, item.text, text, ct.sizeof(text), None):
                    raise ct.WinError(ct.get_last_error())
                values.append(text.value)
            rows.append(values)
        finished = True
        return rows
    finally:
        # A timed-out window message may still reference this buffer. In that
        # case leave it allocated until the owned test app is closed.
        if finished:
            free(handle, pointer, 0, 0x8000)


@contextmanager
def resource_units(window, *, network=False):
    """Change the owned window's resource units and restore the saved preference."""
    name = "ResourceUnitsV1"
    with winreg.CreateKeyEx(
        winreg.HKEY_CURRENT_USER,
        r"Software\RustTaskManager",
        access=winreg.KEY_QUERY_VALUE | winreg.KEY_SET_VALUE | winreg.KEY_WOW64_64KEY,
    ) as key:
        try:
            previous = winreg.QueryValueEx(key, name)
        except FileNotFoundError:
            previous = None
        original = (
            previous[0][0] if previous and previous[1] == winreg.REG_BINARY and previous[0] else 0
        )
        current = original
        changed = False
        commands = ((2, 132), (4, 133)) if network else ((2, 132),)

        def set_units(desired):
            nonlocal current, changed
            for bit, command in commands:
                if current & bit != desired & bit:
                    probe.send(window, probe.WM_COMMAND, command)
                    current ^= bit
                    changed = True

        try:
            yield lambda percent: set_units(0xFF if percent else 0)
        finally:
            # Both callers close this window on exit. Restore its preference even if it died.
            if changed:
                try:
                    last = winreg.QueryValueEx(key, name)
                except FileNotFoundError:
                    last = None
                if last == (bytes([current & 7]), winreg.REG_BINARY):
                    if previous is None:
                        winreg.DeleteValue(key, name)
                    else:
                        winreg.SetValueEx(key, name, 0, previous[1], previous[0])


def run(native_pid, report_path=None, disk_only=False):
    root = Path(__file__).resolve().parents[2]
    name = "io-parity.json" if native_pid is not None else "io-rust-only.json"
    verification = root / "output/task-manager/verification"
    report_path = report_path or verification / name
    report_path.parent.mkdir(parents=True, exist_ok=True)
    startup = subprocess.STARTUPINFO()
    startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    curl_path = Path(os.environ["SystemRoot"]) / "System32/curl.exe"
    app = subprocess.Popen(
        [str(root / "target/release/rust-task-manager.exe"), "--page=0"], startupinfo=startup
    )
    window = None
    download = None
    admin = None
    try:
        window = probe.await_rows(app)
        with (
            tempfile.TemporaryDirectory(prefix="rtm-io-parity-") as folder,
            resource_units(window, network=not disk_only) as set_percent,
        ):
            set_percent(False)
            download = subprocess.Popen(
                [
                    str(curl_path),
                    "--disable",
                    *(["--config", "-"] if native_pid is not None else []),
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--connect-timeout",
                    "10",
                    "--max-time",
                    "60",
                    "--limit-rate",
                    "64k",
                    "--max-filesize",
                    "12582912",
                    "--output",
                    str(Path(folder) / "data"),
                    "https://download.sysinternals.com/files/ProcessExplorer.zip",
                ],
                stdin=subprocess.PIPE if native_pid is not None else subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                creationflags=0x08000000,
            )
            probe.search(probe.child_window(window, 103), str(download.pid))
            if native_pid is not None:
                # curl reads an empty config from stdin. Its PID is visible immediately,
                # and its transfer time limit starts only after the user accepts UAC.
                script = root / "tests/task-manager/probe_native.ps1"
                args = [
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    str(script),
                    "-TargetProcess",
                    str(native_pid),
                    "-Page",
                    "processes",
                    "-IoProcess",
                    str(download.pid),
                ]
                if disk_only:
                    args.append("-DiskOnly")
                arguments = subprocess.list2cmdline(args).replace("'", "''")
                command = (
                    "$ErrorActionPreference='Stop'\n"
                    "$p=Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden "
                    f"-PassThru -ArgumentList '{arguments}'\n"
                    "[Console]::Out.WriteLine('ready')\n[Console]::Out.Flush()\n"
                    "$p.WaitForExit(); exit $p.ExitCode"
                )
                admin = subprocess.Popen(
                    ["powershell.exe", "-NoProfile", "-Command", command],
                    stdout=subprocess.PIPE,
                    creationflags=0x08000000,
                )
                print(
                    "Waiting for Windows authorization before starting the test transfer.",
                    flush=True,
                )
                if admin.stdout.readline().strip() != b"ready":
                    raise RuntimeError("The native observer was not started")
                admin.stdout.close()
                download.stdin.close()
                download.stdin = None
                print(
                    "Native observer started; sampling the same workload in both windows.",
                    flush=True,
                )
            for _ in range(15):
                if download.poll() is not None:
                    raise RuntimeError("The test download ended before sampling")
                if (Path(folder) / "data").exists() and (
                    Path(folder) / "data"
                ).stat().st_size > 65536:
                    break
                time.sleep(1)
            report = {
                "pid": download.pid,
                "source": "Microsoft public ZIP download; never extracted or executed",
                "rust_values": cells(app._handle, probe.child_window(window, 106)),
            }
            set_percent(True)
            samples = []
            deadline = time.monotonic() + 80
            while True:
                if download.poll() is not None:
                    raise RuntimeError("Test download ended before the comparison finished")
                begin = time.time_ns() // 1_000_000
                values = cells(app._handle, probe.child_window(window, 106))
                end = time.time_ns() // 1_000_000
                samples.append(
                    {
                        "time": (begin + end) / 2000,
                        "begin_ms": begin,
                        "end_ms": end,
                        "values": values,
                    }
                )
                if admin is None and len(samples) >= 4:
                    break
                if admin is not None and admin.poll() is not None:
                    if admin.returncode:
                        raise RuntimeError(f"Native probe failed with exit code {admin.returncode}")
                    break
                if time.monotonic() >= deadline:
                    raise TimeoutError("Native probe did not complete")
                time.sleep(0.25 if admin is not None else 1)
            if admin is not None:
                native_file = "native-disk.json" if disk_only else "native-processes.json"
                native = json.loads((verification / native_file).read_text(encoding="utf-8-sig"))
                if native["pid"] != native_pid or native.get("io_pid") != download.pid:
                    raise RuntimeError("Native report belongs to a different comparison")
                pairs = []
                for t, values in zip(
                    native["sample_times_ms"], native["percent_samples"], strict=True
                ):
                    middle = (t["begin"] + t["end"]) / 2
                    closest = min(samples, key=lambda s: abs(s["time"] * 1000 - middle))
                    if abs(closest["time"] * 1000 - middle) > 1000:
                        raise RuntimeError("Native and Rust UI sampling windows did not overlap")
                    pairs.append(
                        {
                            "native_begin_ms": t["begin"],
                            "native_end_ms": t["end"],
                            "native_values": values,
                            "rust": closest,
                            "midpoint_gap_ms": round(abs(closest["time"] * 1000 - middle)),
                        }
                    )
                if not pairs:
                    raise RuntimeError("No native disk percentage samples were captured")
                report["paired_samples"] = pairs
            report["native_probe_exit"] = admin.returncode if admin is not None else None
            report["rust_percent_samples"] = samples
            report["download_still_running"] = download.poll() is None
            if download.poll() is None:
                download.terminate()
            _, error = download.communicate(timeout=5)
            report["download_bytes"] = (
                (Path(folder) / "data").stat().st_size if (Path(folder) / "data").exists() else 0
            )
            report["download_error"] = error.decode("utf-8", errors="replace")
            report_path.write_text(
                json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
            )
            print(
                json.dumps(
                    {
                        key: value
                        for key, value in report.items()
                        if key not in ("rust_percent_samples", "paired_samples")
                    },
                    ensure_ascii=True,
                    indent=2,
                )
            )
    finally:
        if admin and admin.poll() is None:
            admin.terminate()
            admin.wait(timeout=5)
        if download and download.poll() is None:
            download.terminate()
            download.wait(timeout=5)
        if window:
            probe.post_message(window, probe.WM_CLOSE, 0, 0)
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.terminate()
            app.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--native-pid", type=int)
    mode.add_argument(
        "--rust-only", action="store_true", help="Sample only Rust; never request UAC"
    )
    parser.add_argument("--report", type=Path, help="Override the comparison JSON output path")
    parser.add_argument("--disk-only", action="store_true", help="Compare disk only on Processes")
    args = parser.parse_args()
    if args.disk_only and args.native_pid is None:
        parser.error("--disk-only requires --native-pid")
    run(args.native_pid, args.report, args.disk_only)
