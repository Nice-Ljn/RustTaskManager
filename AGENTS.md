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
- read-only SRUM integration test: `cargo test --locked live_system_history -- --ignored --nocapture` (requires Windows SRUM service and existing history).
- read-only GPU integration test: `cargo test --locked live_gpu_telemetry -- --ignored --nocapture` (requires a hardware GPU and its display driver).
- read-only startup diagnostic check: `.\target\release\rust-task-manager.exe --check-startup-diagnostics | Out-String` (uses Windows UAC when required; reports counts/errors without exporting diagnostic contents).
- lint: `cargo clippy --locked --all-targets -- -D warnings`.
- format check: `cargo fmt --all -- --check`.
- coverage: `cargo llvm-cov --locked --summary-only`. Install with `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov --locked`.
- live interaction and memory measurement: `.\.venv\Scripts\python.exe .\tests\task-manager\probe.py --seconds 60`.
- interactive UAC foreground check: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_foreground.py` (read-only startup diagnostics; the user must confirm Windows UAC).
- read-only system-entry probe: `.\.venv\Scripts\python.exe .\tests\task-manager\probe_replacement.py` (uses an isolated executable copy and leaves real Task Manager registration unchanged).
- restore this app's system-entry replacement: `.\target\release\rust-task-manager.exe --restore-system-task-manager | Out-String`; fallback in an administrator PowerShell: `powershell -NoProfile -File assets/restore-task-manager.ps1`.

## Coding Style & Naming Conventions

Use the formatter and linter standard for the chosen language, and commit their configuration. Do not mix formatting-only edits with behavioral changes. Use descriptive names: `PascalCase` for types, `camelCase` or `snake_case` according to language convention for functions and variables, and lowercase, separator-based file names. Keep public interfaces documented and avoid unexplained abbreviations.

## Testing Guidelines

Add tests with every bug fix and user-visible behavior change. Keep tests deterministic and independent of network services unless explicitly marked as integration tests. Name tests using the framework's discovery convention, such as `test_*.py` or `*.test.ts`. New tooling should include coverage reporting, with changed code expected to be meaningfully exercised.

## Commit & Pull Request Guidelines

The Git repository at the workspace root tracks only the standalone Rust Task Manager. Its scope is defined by the allowlist in `.gitignore`; the Nexus Mods Python project and local outputs remain outside version control. Keep the existing Rust source and test paths. Add new project-wide files, assets, or documentation to the allowlist when needed. The repository overview is `README.task-manager.md`; `README.md` documents the local Python project. Use `git status` to inspect changes and `git log --oneline` to inspect history.

Use short, imperative subjects, optionally with Conventional Commit prefixes (for example, `feat: add process grouping`). Pull requests should explain the motivation, summarize changes, list verification performed, link relevant issues, and include screenshots for visual changes.
