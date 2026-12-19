# Rust 任务管理器

[Direct2D 进程首页对照实验方案](docs/task-manager-direct2d-plan.md)（待验证，当前版本使用 GPUI）

GPUI 窗口中的启动开关会写入 Windows 并重新读取状态，受限项只显示状态。连接页列出 TCP 和 UDP 端点，包括暂时没有流量的连接。速率按进程统计，同一 PID 的多行不能相加。

历史页按 Windows 应用包、桌面程序、系统目录和其他记录分类，组内默认按 CPU 时间降序。桌面程序优先使用快捷方式或文件资源中的中文名称，仍可搜索原文件名。历史列表按程序路径或应用标识加载图标。Windows 系统历史默认显示今天，高亮当前统计周期，可选近 7、30、60 天或自定义日期。每根柱上直接显示用量。CPU 时间是按处理器用量折算的累计值，与程序打开时长不同。单日按小时、多日按天绘图，超过 60 天时合并相邻日期。点击应用行的任意列可查看单个应用的 CPU 时间、总流量、接收、发送、按流量计费、非计费和通知流量。可查时长取决于 Windows 保留的记录。本地历史仅累计采样期间的用量。性能页右栏显示硬件信息，可查看实时内存、内存组合图和 GPU 各引擎。

面向 Windows 11 的原生任务管理器，使用 Rust 和 Win32 实现。提供进程、性能、应用历史记录、启动应用、用户、详细信息、服务和设置八个页面。完整功能、权限说明及验证范围见 [使用说明](docs/task-manager.md)。

应用采用后台采样和 Win32 虚拟列表。高、正常、低刷新档分别每 0.5、1、4 秒采样，性能图显示最近 30 秒、60 秒或 4 分钟，也可暂停刷新。搜索词可跨页面保留，按住 Ctrl 可暂时固定进程列表，方便选中正在变动的行。

主窗口启动时分别在后台读取应用历史和启动项。如果 Windows 还在统计当前用户的用量，应用历史会先显示已安装的应用名称，再补上 CPU 和网络数据。切回任一页面时立即显示上次读到的列表，刷新期间仍可浏览。

## 功能概览

| 页面 | 主要功能 |
| --- | --- |
| 进程 | 共 18 列，包括可选的「隔离」列。可展开 Edge 标签页、扩展和服务宿主。支持效率模式、结束任务和重启资源管理器，可将指定的应用窗口移到前面、最小化或最大化。 |
| 性能 | CPU 逻辑处理器及多 NUMA 节点图表、压缩内存、磁盘、Wi-Fi 网络名称与信号强度，以及可逐图选择引擎的 GPU/NPU 曲线。 |
| 应用历史记录 | 查看 Windows SRUM 或本地采样历史，切换已安装应用和所有进程的系统历史。从记录打开应用、联机搜索或查看可执行文件属性。 |
| 启动应用 | 启用或禁用桌面和打包启动项，查看运行状态及启动影响。有多条进程测量记录的启动项可展开，查看各进程的 CPU 和磁盘用量。 |
| 用户 | 按会话和进程查看资源，可选 GPU、NPU 利用率及对应引擎。支持完整账户名、切换账户、连接、断开、注销、发送消息和打开 Windows 用户账户管理。 |
| 详细信息 | 覆盖本机 Windows 11 原版的 56 列，另有 9 个扩展列。支持批量选择、列宽、顺序和排序恢复。支持优先级、关联性、等待链、已注册的即时调试器和进程转储。System 的实时内核转储支持中途取消。 |
| 服务 | 查看状态、PID、描述和服务宿主组，按服务支持的控制项启动、停止、重启、暂停或继续。 |
| 设置 | 保存或重置个人设置和列选择，配置系统任务管理器入口和实时内核转储，从「提供反馈」打开 Windows 反馈中心。通知区域图标显示实时 CPU 负载，悬停可查看内存、磁盘和网络。 |

进程页会把共用 Windows 窗口宿主的计算器、时钟列为各自的应用。浏览器辅助进程按 Windows 登记的应用标识或父进程链归组。[进程分组实测](docs/task-manager.md#进程分组实测)

应用名称和图标取自 Windows Shell、应用注册信息及文件资源。启动应用缺少测量时，CPU 和磁盘列按原版显示 `0 毫秒` 和 `0 MB`，等级显示「未计量」或「无」。

新增详细信息列的 Windows 计数器对照、转储完成窗口和八页操作均有[实机验证记录](docs/task-manager.md#2026-12-10-新增功能实测)。

## 仓库范围

Git 仓库位于工作区根目录，仅跟踪 Rust 任务管理器。当前工作区中的 Nexus Mods Python 项目、浏览器会话、下载内容、截图、诊断输出及构建产物均由 `.gitignore` 排除。克隆本仓库不需要 Nexus Mods 项目。

- `src/task-manager/`：应用源码，入口为 `main.rs`。
- `tests/task-manager/`：Rust 测试和可选的 Windows 交互探测脚本。
- `assets/`：任务管理器图标、图标生成和系统入口恢复脚本。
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

程序默认启动 GPUI 界面。进程页顶部显示 CPU、内存、磁盘、网络和 GPU 曲线。可在「全部」「应用」「后台进程」「系统进程」之间切换，按名称、PID 或程序路径搜索，按列排序和调整列宽。

多进程应用显示进程总数和资源汇总，点击名称前的箭头可展开或收起成员，包括后台辅助进程和孙进程。在「应用」筛选下也能查看这些成员；搜索会自动显示匹配的子进程，清除搜索后恢复原来的展开状态。刷新和排序会保留展开状态及所选进程。选中汇总行时侧栏显示应用合计，「结束应用」作用于该组的所有进程；选中成员时显示该进程的详情与操作。

关闭右侧详情后，再次点击同一进程、其他进程、应用组或子进程会重新显示详情。自动刷新、排序和筛选同步选择时保持详情的关闭状态。

应用组侧栏列出资源汇总、成员 PID 与用量、状态统计、当前成员累计用量和代表进程信息。GPU 和 NPU 显示成员最高使用率。缺少成员读数时，对应合计显示「—」。

单进程侧栏分为概览、性能、内存、网络、线程、模块和安全。网络端点、线程、模块和文件检查在打开标签时读取，点击「刷新快照」可重新查询。TCP、UDP 按 IPv4 和 IPv6 分别列出总数及最多 64 项。安全页仅离线验证本地文件的嵌入签名，不检查目录签名或证书吊销状态。将指针悬停在截断的值上可查看全文。

在 GPUI 窗口点击「性能」打开无侧栏的「全部设备」，可在「主次布局」和「平铺」之间切换。点击设备卡片或进程页顶部资源图打开对应详情，左侧出现设备列表。点击「展开查看」可放大逻辑处理器、引擎或读写、收发曲线。点击「全部设备」或顶部「性能」返回总览。部分指标取决于硬件和驱动提供的数据。

性能总览按实际设备数量和窗口宽度排布。主次布局下，三个设备采用上方主图、下方两张辅助图，四个设备排成两列两排；较多设备保留 CPU、内存和主 GPU 在首组。每组末排剩两张时均分宽度，剩一张时将最后四张排成两列两排。设备较多时保留曲线可读高度并支持纵向滚动，窄窗口减少列数，虚拟网卡独立分组。

首次打开后，可从侧栏切换页面。进程页可按应用名称、进程名或 PID 搜索，单击列表列头可排序。性能页选择设备查看曲线，按 Ctrl+C 复制当前设备数据。在设置中调整刷新速度和主题。界面启动时跟随 Windows 显示语言，提供简体中文、繁体中文和英文。其他语言优先使用系统任务管理器资源，自定义文字回退到英文。

构建时会嵌入仓库中的应用图标和 GPUI 提供的 Windows 清单，无需手动复制资源。需要在 Windows 11 上重新生成图标时运行：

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

- 系统应用历史从原版保存的最近一次重置时间开始，首次使用时参考 Windows 安装时间，最多回看 30 天。CPU 时间按应用汇总前台与后台周期，再使用 Windows 报告的最大处理器 MHz 换算到秒。[实机核对记录](docs/task-manager.md#应用历史记录-1)
- 系统历史页的「删除使用历史记录」更新原版和 Rust 版共用的统计起点。可选的本地模式单独保存 Rust 运行期间采集的最多 768 条记录，「清除本地历史」只重置本地模式。
- 主题、刷新速度、起始页、完整窗口与摘要窗口各自的位置和最大化状态、各页列宽、列顺序和排序、资源显示单位及性能侧栏图形按 Windows 用户保存。启动诊断授权结果只缓存在本次会话中。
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
cargo test --locked live_process_utility -- --ignored --nocapture
cargo test --locked live_debugger_provider -- --ignored --nocapture
cargo test --locked live_efficiency_rules -- --ignored --nocapture
cargo test --locked live_performance_inventory -- --ignored --nocapture
cargo test --locked live_compressed_memory -- --ignored --nocapture
cargo test --locked live_io_headers -- --ignored --nocapture
cargo test --locked live_startup_inventory -- --ignored --nocapture
```

独立 Edge 配置和已安装的 Windows 计算器可用于验证应用操作。

```powershell
cargo test --locked live_edge_process_tree -- --ignored --nocapture
cargo test --locked live_history_activation -- --ignored --nocapture
```

在具备相应硬件、系统服务和应用的 Windows 机器上，可以依次运行全部可选集成检查。

```powershell
cargo test --locked -- --ignored --test-threads=1
```

覆盖率工具安装及报告：

```powershell
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --locked
cargo llvm-cov --locked --summary-only
```

交互探测脚本使用 Python 3.11+，需要先完成 Release 构建。GPUI 详情检查还需要安装 Pillow（`python -m pip install Pillow`），并在桌面上运行至少一个多进程应用。

```powershell
python tests/task-manager/probe.py --seconds 60
python tests/task-manager/probe_gpui_details.py --report output/task-manager/verification/gpui-details.json
python tests/task-manager/probe.py --page-latency history --report output/task-manager/verification/history-first.json
python tests/task-manager/probe.py --page-latency startup --report output/task-manager/verification/startup-first.json
python tests/task-manager/probe_authorization.py
python tests/task-manager/probe_io_parity.py --native-pid <original-taskmgr-pid>
python tests/task-manager/probe_io_parity.py --rust-only
python tests/task-manager/probe_disk_percent.py
python tests/task-manager/probe_process_groups.py --report output/task-manager/verification/process-groups-after.json
python tests/task-manager/probe_efficiency.py --report output/task-manager/verification/efficiency-release.json
python tests/task-manager/compare_native.py
python tests/task-manager/probe.py --phased --seconds 360 --report output/task-manager/verification/memory-phases.json
python tests/task-manager/probe_replacement.py
```

只读启动诊断的前台检查。仅当诊断文件拒绝普通读取时，才需要用户确认 Windows UAC。

```powershell
python tests/task-manager/probe_foreground.py
```

第一条命令报告启动诊断的记录数量及逐项测量是否可用。第二条导出各启动项的状态、等级和用量。只有诊断文件拒绝普通读取时才会请求 UAC。

```powershell
.\target\release\rust-task-manager.exe --check-startup-diagnostics | Out-String
.\target\release\rust-task-manager.exe --check-startup-impact | Out-String
```

`probe_disk_percent.py` 在两个临时文件上以相同频率分别执行 4 KiB 和 256 KiB 写入，然后交换请求大小并停止写入。脚本读取 Release 进程页的磁盘百分比，需显示磁盘列并使用正常或高刷新速度。`probe_io_parity.py --native-pid <原版进程号> --disk-only` 仅对照两个窗口的磁盘列，并按时间戳配对读数。[本机双窗口实测结果](docs/task-manager.md#进程磁盘百分比)

## 已知限制

本项目以 Windows 11 任务管理器的功能对齐为目标，当前版本尚未完成全部行为与界面的逐项对照。

- 系统应用历史的 SRUM 接口和原版统计起点格式已在本机 Windows 11 x64 核对。其他 Windows 构建以及跨账户运行时的行为仍待实机验证。
- GPU/NPU 引擎、温度、磁盘及网络的可读指标由硬件、驱动和权限决定。缺失数据保留未知，不用零值代替。
- 本机 19 项启动应用的状态、影响、CPU、磁盘、名称和发布者均已与同次开机的原版窗口记录核对。原版在该次开机没有给出低、中、高等级，这些等级及非零用量用固定样本验证。[启动影响核对记录](docs/task-manager.md#启动影响)
- 打包启动任务优先读取 Windows 的有效状态，系统接口缺失时回退到清单和注册表。特殊宿主、多应用包、跨用户操作和多处理器组仍有待验证的场景。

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
