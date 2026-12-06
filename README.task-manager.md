# Rust 任务管理器

面向 Windows 11 的原生任务管理器，使用 Rust 和 Win32 实现。提供进程、性能、应用历史记录、启动应用、用户、详细信息、服务和设置八个页面。完整功能、权限说明及验证范围见 [使用说明](docs/task-manager.md)。

## 仓库范围

Git 仓库位于工作区根目录，仅跟踪 Rust 任务管理器。当前工作区中的 Nexus Mods Python 项目、浏览器会话、下载内容、截图、诊断输出及构建产物均由 `.gitignore` 排除。克隆本仓库不需要 Nexus Mods 项目。

- `src/task-manager/`：应用源码，入口为 `main.rs`。
- `tests/task-manager/`：Rust 测试和可选的 Windows 交互探测脚本。
- `assets/`：任务管理器图标、应用清单、图标生成和系统入口恢复脚本。
- `docs/task-manager.md`：使用说明、实机验证记录和已知限制。
- `Cargo.toml`、`Cargo.lock`、`build.rs`：依赖、锁文件和 Windows 资源构建。

保留现有源码和测试目录结构，确保 Rust 的相对测试路径及构建资源路径有效。新增根目录文件、资源或文档时，需要在 `.gitignore` 的允许列表中加入对应路径。

## 构建与运行

需要 Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK。在仓库根目录运行：

```powershell
cargo build --release --locked
.\target\release\rust-task-manager.exe
```

程序默认使用普通权限，受限操作按需请求 Windows UAC 授权。

## 开发检查

```powershell
cargo test --locked
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

可选的只读硬件与系统历史集成检查：

```powershell
cargo test --locked live_system_history -- --ignored --nocapture
cargo test --locked live_gpu_telemetry -- --ignored --nocapture
```

覆盖率工具安装及报告：

```powershell
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --locked
cargo llvm-cov --locked --summary-only
```

交互探测脚本只使用 Python 标准库，可用 Python 3.11+ 运行；需要先完成 Release 构建：

```powershell
python tests/task-manager/probe.py --seconds 60
python tests/task-manager/probe_replacement.py
```

需要用户确认 Windows UAC 的只读授权返回前台检查：

```powershell
python tests/task-manager/probe_foreground.py
```

## Git

默认分支为 `main`，本地版本记录可通过以下命令查看：

```powershell
git status
git log --oneline
```

GitHub 远程仓库为 `Nice-Ljn/RustTaskManager`，远程名为 `origin`。获取远程记录和推送当前分支：

```powershell
git fetch origin
git push origin main
```

本项目使用 MIT 许可证，见 [LICENSE](LICENSE)。
