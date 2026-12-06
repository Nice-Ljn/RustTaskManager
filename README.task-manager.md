# Rust 任务管理器

面向 Windows 11 的原生任务管理器，使用 Rust 和 Win32 实现。提供进程、性能、应用历史记录、启动应用、用户、详细信息、服务和设置八个页面。完整功能、权限说明及验证范围见 [使用说明](docs/task-manager.md)。

应用采用后台采样和 Win32 虚拟列表，性能图表保留最近约 60 秒的数据。界面支持搜索、排序、应用进程分组、深浅色主题、磨砂背景和通知区域图标。刷新速度可选择 0.5 秒、1 秒、4 秒或暂停；实际采样间隔也受系统负载影响。

## 功能概览

| 页面 | 主要功能 |
| --- | --- |
| 进程 | 可展开的应用进程组，CPU、内存、磁盘、网络及 GPU 用量，效率模式、结束任务、应用切换和资源管理器重启。 |
| 性能 | CPU、内存、磁盘、网络、GPU/NPU 曲线；CPU 逻辑处理器视图、多引擎图表及可读取的设备和驱动信息。 |
| 应用历史记录 | 读取 Windows SRUM 历史，或查看本程序采样期间累计的本地 CPU 和网络用量。 |
| 启动应用 | 查看和启用/禁用桌面及打包启动项，读取启动诊断中的 CPU、磁盘用量和启动影响。 |
| 用户 | 按登录会话汇总资源用量，展开查看进程，并按 Windows 权限提供会话连接、断开、注销和消息操作。 |
| 详细信息 | 43 个附加可选列，进程树、优先级、处理器组关联性、等待链分析和内存转储。 |
| 服务 | 查看状态、PID、描述和服务宿主组，按服务支持的控制项启动、停止、重启、暂停或继续。 |
| 设置 | 保存起始页、刷新速度、主题、始终置顶和最小化行为，并提供系统任务管理器入口替代开关。 |

应用名称和图标通过 Windows Shell、应用注册信息及文件资源读取；无法读取的指标显示为 `—`。

## 仓库范围

Git 仓库位于工作区根目录，仅跟踪 Rust 任务管理器。当前工作区中的 Nexus Mods Python 项目、浏览器会话、下载内容、截图、诊断输出及构建产物均由 `.gitignore` 排除。克隆本仓库不需要 Nexus Mods 项目。

- `src/task-manager/`：应用源码，入口为 `main.rs`。
- `tests/task-manager/`：Rust 测试和可选的 Windows 交互探测脚本。
- `assets/`：任务管理器图标、应用清单、图标生成和系统入口恢复脚本。
- `docs/task-manager.md`：使用说明、实机验证记录和已知限制。
- `Cargo.toml`、`Cargo.lock`、`build.rs`：依赖、锁文件和 Windows 资源构建。

保留现有源码和测试目录结构，确保 Rust 的相对测试路径及构建资源路径有效。新增根目录文件、资源或文档时，需要在 `.gitignore` 的允许列表中加入对应路径。

## 构建与运行

当前主要验证环境为 Windows 11 x64。需要 Rust MSVC 工具链、Visual Studio C++ 生成工具和 Windows SDK；安装 Visual Studio 时可选择「使用 C++ 的桌面开发」工作负载。应用本身不依赖 Python，后面的交互探测脚本才需要 Python。

首次获取源码：

```powershell
git clone https://github.com/Nice-Ljn/RustTaskManager.git
cd RustTaskManager
```

在仓库根目录构建并启动；如果当前终端找不到 C++ 工具链或 Windows SDK，可使用 Visual Studio 的 Developer PowerShell：

```powershell
cargo build --release --locked
.\target\release\rust-task-manager.exe
```

程序默认使用普通权限，受限操作按需请求 Windows UAC 授权。

首次打开后，可从侧栏切换页面。进程页可按应用名称、进程名或 PID 搜索，其他列表页按各自支持的字段搜索；单击列表列头可排序。性能页选择设备查看曲线，右键图表可切换相应视图或复制数据。在设置中调整刷新速度和主题。

构建时会嵌入仓库中的应用图标和清单，无需手动复制资源。需要在 Windows 11 上重新生成图标时运行：

```powershell
powershell -NoProfile -File assets/task-manager-icon.ps1
```

## 权限和系统入口

普通查看使用当前用户权限。读取受限启动诊断，以及部分进程和服务操作遇到拒绝访问时，可请求一次性 UAC 授权重试；管理员辅助进程完成操作后退出，主窗口保持普通权限。取消授权会保留主窗口，受保护进程仍可能拒绝操作。

「设置 → 替代系统任务管理器」默认关闭。启用后，Ctrl+Shift+Esc 和 Windows 安全界面中的任务管理器入口会打开 Rust 版；该设置影响本机所有用户，并在需要时请求管理员授权。开启后应保留可执行文件的路径，移动或删除程序前先关闭替代。

可以在设置中关闭，也可从仓库根目录恢复系统入口：

```powershell
.\target\release\rust-task-manager.exe --restore-system-task-manager | Out-String
```

程序无法启动时，可在管理员 PowerShell 中运行备用恢复脚本：

```powershell
powershell -NoProfile -File assets/restore-task-manager.ps1
```

该脚本仅移除与本程序所有权标记一致的接管配置。

## 历史记录和本地数据

- 系统应用历史默认读取当前用户最近 30 天的 SRUM 记录；实际保留范围和更新延迟取决于 Windows。CPU 时间按基准频率换算，是估值。
- 本地采集历史保存到 `%LOCALAPPDATA%\RustTaskManager\app-history-v1.tsv`，最多 768 条，与系统历史分别显示。删除按钮只清空本地记录。
- 主题、刷新速度、起始页及可选列等设置按 Windows 用户保存。启动诊断授权结果只缓存在本次会话中。
- 开发探测输出位于 `output/`，构建产物位于 `target/`，均不纳入 Git。

## 开发检查

```powershell
cargo test --locked
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

可选的只读硬件与系统历史集成检查：

```powershell
cargo test --locked live_system_history -- --ignored --nocapture
cargo test --locked live_process_classification -- --ignored --nocapture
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

可单独检查启动诊断读取链路；权限不足时会请求 UAC，命令只报告记录数量或错误阶段：

```powershell
.\target\release\rust-task-manager.exe --check-startup-diagnostics | Out-String
```

## 已知限制

本项目以 Windows 11 任务管理器的功能对齐为目标，当前版本尚未完成全部行为与界面的逐项对照。

- SRUM 查询和部分进程数据依赖 Windows 私有接口，兼容性受系统版本及架构影响；系统历史清除、日期范围和 CPU 时间校准尚未完全对齐原版。
- GPU/NPU 引擎、温度、磁盘及网络的可读指标由硬件、驱动和权限决定。缺失数据保留未知，不用零值代替。
- 浏览器标签页、特殊宿主和多应用包的识别仍有限制；启动影响等级及实际数值还需要与原版逐项核对。
- 打包启动任务控制依赖 Windows 注册表实现。真实跨用户操作、多处理器组和跨权限操作尚未在所有环境中验证。

具体差距、实机测量条件和验证记录见 [完整使用说明](docs/task-manager.md)。文档中引用的 `output/` 报告和截图是开发环境生成的本地文件，未随仓库发布。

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

## 许可证

本项目使用 MIT 许可证，见 [LICENSE](LICENSE)。
