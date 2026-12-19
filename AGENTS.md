# Repository Guidelines

## Project Structure & Module Organization

This repository contains a Python Nexus Mods CDP collector. Keep the root focused on project-wide files such as `README.md`, dependency manifests, and tool configuration. Use a predictable layout:

- `src/` for application or library code.
- `tests/` for automated tests, mirroring the structure under `src/`.
- `assets/` for static files such as fixtures, images, or sample data.
- `docs/` for design notes and user-facing documentation.

Prefer small, cohesive modules over large multi-purpose files. Document any intentional departure from this layout in `README.md`.

## Build, Test, and Development Commands

Install with `python -m venv .venv` and `.\.venv\Scripts\python.exe -m pip install -e '.[dev]'`. Standard commands:

- build: `.\.venv\Scripts\python.exe -m build`.
- test with coverage: `.\.venv\Scripts\python.exe -m pytest`.
- lint: `.\.venv\Scripts\python.exe -m ruff check .`.
- format: `.\.venv\Scripts\python.exe -m ruff format .`.
- dev: `.\.venv\Scripts\python.exe -m nexus_mods --help`; `run.ps1` is the Windows launcher.

Update this guide and `README.md` with exact commands in the same change that introduces the tooling.

The standalone Windows 11 Rust Task Manager uses the MSVC Rust toolchain, C++ Build Tools, and a Windows SDK. Its source lives in `src/task-manager/` and its tests live in `tests/task-manager/`.

- build: `cargo build --release --locked`.
- regenerate application icon (Windows 11): `powershell -NoProfile -File assets/task-manager-icon.ps1`. The normal build embeds the checked-in ICO using `winresource` and the Windows SDK resource compiler.
- run: `.\target\release\rust-task-manager.exe`.
- test: `cargo test --locked`.
- Release GPUI sidebar check: `python tests/task-manager/probe_gpui_details.py --report output/task-manager/verification/gpui-details.json`. Requires Pillow (`python -m pip install Pillow`) and a visible multi-process app group.
- bounded process I/O UI probe without UAC: `python tests/task-manager/probe_io_parity.py --rust-only` (uses a temporary rate-limited Microsoft download; does not open the native Task Manager).
- concurrent disk percentage UI check: `python tests/task-manager/probe_disk_percent.py` (normal/high refresh, visible Disk column, two temporary local files, no UAC or network).
- read-only SRUM integration test: `cargo test --locked live_system_history -- --ignored --nocapture` (requires Windows SRUM service and existing history; the reset check writes only a temporary settings copy and reads it with Windows.Data.Json).
- read-only GPU integration test: `cargo test --locked live_gpu_telemetry -- --ignored --nocapture` (requires a hardware GPU and its display driver).
- process CPU utility integration test: `cargo test --locked live_process_utility -- --ignored --nocapture` (compares the test process with the sampled processor utility during bounded local work).
- read-only debugger provider check: `cargo test --locked live_debugger_provider -- --ignored --nocapture` (reads the local WMI method signature).
- read-only efficiency rules check: `cargo test --locked live_efficiency_rules -- --ignored --nocapture` (requires a saved Windows Task Manager efficiency exclusion list).
- Release efficiency action check: `python tests/task-manager/probe_efficiency.py --report output/task-manager/verification/efficiency-release.json`. Uses a dedicated window and two temporary child processes. Requires sampling enabled, the Details PID column and the default exclusions for the fixture names.
- all optional Windows integrations: `cargo test --locked -- --ignored --test-threads=1` (requires the hardware, Windows services, and apps listed below).
- read-only NUMA, NPU and WLAN inventory: `cargo test --locked live_performance_inventory -- --ignored --nocapture`. With a running local NPU workload, setting `RTM_NPU_TEST_PID` additionally verifies nonzero usage for that PID.
- read-only resident compressed memory check: `cargo test --locked live_compressed_memory -- --ignored --nocapture`.
- Edge task tree check with a disposable browser profile: `cargo test --locked live_edge_process_tree -- --ignored --nocapture`.
- Release process-group check: `python tests/task-manager/probe_process_groups.py --report output/task-manager/verification/process-groups-after.json`. Requires grouping by type, sampling enabled, the Details PID column, Windows Calculator and Clock with a shared Shell frame host, and Chrome. Use `--case frames` or `--case browsers` to run one fixture.
- installed-app activation check with Windows Calculator: `cargo test --locked live_history_activation -- --ignored --nocapture`.
- disk/network header check: `cargo test --locked live_io_headers -- --ignored --nocapture` (writes one disposable 8 MiB file, checks the physical-disk mean and filesystem counters, and compares the single-disk sample with the explicit PDH total).
- read-only startup inventory check: `cargo test --locked live_startup_inventory -- --ignored --nocapture` (re-reads packaged states and reports measurement availability without requesting UAC).
- read-only startup diagnostic check: `.\target\release\rust-task-manager.exe --check-startup-diagnostics | Out-String` (reports record counts and availability of per-item measurements; requests UAC only when the WDI files deny access).
- lint: `cargo clippy --locked --all-targets -- -D warnings`.
- format check: `cargo fmt --all -- --check`.
- coverage: `cargo llvm-cov --locked --summary-only`. Install with `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov --locked`.
- live interaction and memory measurement: `.\.venv\Scripts\python.exe .\tests\task-manager\probe.py --seconds 60`.
- Measure first rows and complete usage in a hidden release window with `python tests/task-manager/probe.py --page-latency history --report output/task-manager/verification/history-first.json`. Repeat with `--page-latency startup` and a separate report for the reverse order.
- unattended phased memory and handle measurement: `.\.venv\Scripts\python.exe .\tests\task-manager\probe.py --phased --seconds 360 --report output/task-manager/verification/memory-phases.json` (hidden window, no Startup page or UAC).
- interactive UAC foreground check: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_foreground.py` (checks read-only startup diagnostics; skips UAC when the files are readable, otherwise the user confirms Windows UAC).
- interactive UAC action check: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_authorization.py` (uses only its disposable process, confirms app dialogs, and leaves Windows UAC to the user).
- export startup comparison data: `.\target\release\rust-task-manager.exe --check-startup-impact | Out-String` (same diagnostic UAC path; prints names, publishers and measurements, without commands).
- native I/O comparison: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_io_parity.py --native-pid <original-taskmgr-pid>` (requires the original window and user UAC; bounded public download, no extraction; changes only search/visible units). Add `--disk-only` to compare just the disk percentages.
- summarize captured comparison: `.\.venv\Scripts\python.exe .\tests\task-manager\compare_native.py`.
- read-only system-entry probe: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_replacement.py` (uses an isolated executable copy and leaves real Task Manager registration unchanged).
- restore this app's system-entry replacement: `.\target\release\rust-task-manager.exe --restore-system-task-manager | Out-String`; fallback in an administrator PowerShell: `powershell -NoProfile -File assets/restore-task-manager.ps1`.

## Coding Style & Naming Conventions

Use the formatter and linter standard for the chosen language, and commit their configuration. Do not mix formatting-only edits with behavioral changes. Use descriptive names: `PascalCase` for types, `camelCase` or `snake_case` according to language convention for functions and variables, and lowercase, separator-based file names. Keep public interfaces documented and avoid unexplained abbreviations.

## Testing Guidelines

Add tests with every bug fix and user-visible behavior change. Keep tests deterministic and independent of network services unless explicitly marked as integration tests. Name tests using the framework's discovery convention, such as `test_*.py` or `*.test.ts`. New tooling should include coverage reporting, with changed code expected to be meaningfully exercised.

## Commit & Pull Request Guidelines

The Git repository at the workspace root tracks only the standalone Rust Task Manager. Its scope is defined by the allowlist in `.gitignore`; the Nexus Mods Python project and local outputs remain outside version control. Keep the existing Rust source and test paths. Add new project-wide files, assets, or documentation to the allowlist when needed. The repository overview is `README.md`. The local Python project documentation is `README.nexus-mods.local.md`. Use `git status` to inspect changes and `git log --oneline` to inspect history.

Use short, imperative subjects, optionally with Conventional Commit prefixes (for example, `feat: add process grouping`). Pull requests should explain the motivation, summarize changes, list verification performed, link relevant issues, and include screenshots for visual changes.
