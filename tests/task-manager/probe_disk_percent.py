"""Check Release process disk percentages with two equal-frequency local writers."""

import argparse
import json
import multiprocessing
import os
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

import probe
from probe_io_parity import cells, resource_units

PHASE_SECONDS = 18
WRITES_PER_SECOND = 16
SMALL = 4096
LARGE = 262144


def write_load(path, sizes, pipe):
    try:
        with path.open("xb", buffering=0) as output:
            output.write(bytes(SMALL))
            os.fsync(output.fileno())
            pipe.send("ready")
            if not pipe.poll(30):
                return
            start = pipe.recv()
            for phase, size in enumerate(sizes):
                block = bytes([phase + 1]) * size
                for n in range(PHASE_SECONDS * WRITES_PER_SECOND):
                    when = start + phase * PHASE_SECONDS + n / WRITES_PER_SECOND
                    time.sleep(max(0, when - time.monotonic()))
                    output.seek((n % 32) * size)
                    output.write(block)
                    os.fsync(output.fileno())
        pipe.send("finished")
        pipe.poll(20)  # Keep the idle process observable until the parent closes its pipe.
    finally:
        pipe.close()


def row_percent(app, view, search, disk_column, pid_column, pid):
    probe.search(search, str(pid))
    count = max(disk_column, pid_column or 0) + 1
    rows = cells(app._handle, view, count)
    values = [
        row[disk_column]
        for row in rows
        if row[disk_column].endswith("%") and (pid_column is None or row[pid_column] == str(pid))
    ]
    return float(values[0][:-1]) if len(values) == 1 else None


def measure(app, window, folder):
    view = probe.child_window(window, 106)
    search = probe.child_window(window, 103)
    header = probe.send(view, 0x101F)  # LVM_GETHEADER
    count = probe.send(header, 0x1200)  # HDM_GETITEMCOUNT
    titles = cells(app._handle, view, count, headers=True)[0]
    disk = next((n for n, title in enumerate(titles) if title.startswith("磁盘")), None)
    if disk is None:
        raise RuntimeError("The Processes page must have its Disk column visible")
    status = probe.label(probe.child_window(window, 115))
    if "已暂停" in status or "4.0 秒" in status:
        raise RuntimeError("Use normal or high refresh speed for this 18-second workload")
    pid_col = titles.index("PID") if "PID" in titles else None
    writers = []
    pipes = []
    try:
        for i, sizes in enumerate(((LARGE, SMALL), (SMALL, LARGE))):
            parent, child = multiprocessing.Pipe()
            process = multiprocessing.Process(
                target=write_load, args=(folder / str(i), sizes, child)
            )
            process.start()
            child.close()
            writers.append(process)
            pipes.append(parent)
        for pipe in pipes:
            if not pipe.poll(15) or pipe.recv() != "ready":
                raise TimeoutError("A local writer did not start")
        start = time.monotonic() + 0.25
        for pipe in pipes:
            pipe.send(start)
        samples = []
        while (age := time.monotonic() - start) < 2 * PHASE_SECONDS + 13:
            values = [row_percent(app, view, search, disk, pid_col, w.pid) for w in writers]
            samples.append({"seconds": round(age, 3), "percent": values})
            time.sleep(0.8)
        for pipe in pipes:
            if not pipe.poll(1) or pipe.recv() != "finished":
                raise RuntimeError("A writer did not complete its scheduled requests")
        ranges = [
            (9, 17.5),
            (PHASE_SECONDS + 9, 2 * PHASE_SECONDS - 0.5),
            (2 * PHASE_SECONDS + 9, 2 * PHASE_SECONDS + 13),
        ]
        medians = []
        for begin, end in ranges:
            pairs = [
                s["percent"]
                for s in samples
                if begin <= s["seconds"] < end and all(v is not None for v in s["percent"])
            ]
            if len(pairs) < 3:
                raise RuntimeError(f"Too few readable disk samples during {begin}–{end} seconds")
            medians.append([statistics.median(col) for col in zip(*pairs, strict=True)])
        for large, small in (medians[0], medians[1][::-1]):
            if large <= small or large < 3 * small:
                raise AssertionError(
                    f"Disk percentage did not follow the larger transfer: {medians}"
                )
        if medians[2] != [0, 0]:
            raise AssertionError(f"Concluded transfers stayed in the disk window: {medians[2]}")
        return {
            "block_bytes": [LARGE, SMALL],
            "writes_per_second_per_pid": WRITES_PER_SECOND,
            "seconds_per_active_phase": PHASE_SECONDS,
            "pids": [w.pid for w in writers],
            "median_percent_by_phase": medians,
            "samples": samples,
        }
    finally:
        for pipe in pipes:
            pipe.close()
        for writer in writers:
            writer.join(1)
            if writer.is_alive():
                writer.terminate()
                writer.join(5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    exe = Path(__file__).resolve().parents[2] / "target/release/rust-task-manager.exe"
    startup = subprocess.STARTUPINFO()
    startup.dwFlags = subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    with tempfile.TemporaryDirectory(prefix="rtm-disk-share-") as folder:
        app = subprocess.Popen([str(exe), "--page=0"], startupinfo=startup)
        window = None
        try:
            window = probe.await_rows(app)
            with resource_units(window) as set_percent:
                set_percent(True)
                report = measure(app, window, Path(folder))
        finally:
            if window:
                probe.post_message(window, probe.WM_CLOSE, 0, 0)
            try:
                app.wait(5)
            except subprocess.TimeoutExpired:
                app.terminate()
                app.wait(5)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps({key: val for key, val in report.items() if key != "samples"}))


if __name__ == "__main__":
    main()
