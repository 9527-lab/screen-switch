# Deskflow 集成方案与实施计划

> 本文档基于当前项目（ScreenSwitch，Tauri 2 + React 19 + Rust）的增量改造设计。
> 目标：保留现有 DDC 显示器输入源切换能力，引入 Deskflow 作为键鼠共享引擎，
> 实现「显示跟随式」键鼠路由 —— 无论键鼠物理插在哪台电脑，输入都作用于显示器当前实际显示的那台电脑。

---

## 1. 当前项目架构分析

### 1.1 技术栈

- 后端：Rust / Tauri 2（`tray-icon`、`global-shortcut`、`autostart`、`single-instance`），`tokio` 已引入。
- 前端：React 19 + Vite + TypeScript，毛玻璃 UI，主窗口默认隐藏，仅通过托盘 / 快捷键唤出。
- 平台：macOS（`m1ddc`/`intel-ddc`）+ Windows（`monitor.ps1` PowerShell JSON-Lines 桥）。

### 1.2 Rust 模块现状

| 模块 | 职责 |
| --- | --- |
| `commands.rs` | Tauri 命令层：`state/scan_displays/detect/test_input/save/switch/toggle/...` |
| `platform.rs` | DDC 原生桥，封装 `m1ddc` / PowerShell 桥 |
| `ddc.rs` | `InputProtocol` / `ProtocolChoice` / `Profile` / `Reading` |
| `model.rs` | `Config { display_id, ddc_protocol, local_input, peer_input, shortcut }` |
| `store.rs` | `settings.json` 持久化（`Stored { version, config, profiles, locale }`） |
| `desktop.rs` | 托盘菜单、静默启动、autostart、overlay window、vibrancy、全局快捷键 |

### 1.3 已具备能力

- 单显示器两组输入源 DDC/CI 切换。
- 顶部状态栏托盘 + 全局快捷键 + 静默启动（macOS accessory activation policy）。
- Command+Tab 风格切换动画 overlay。
- `sync_state` 后台轮询同步当前输入源状态。

### 1.4 尚不具备能力

- 设备身份 / 发现 / 配对 / 连接管理。
- 局域网网络通信。
- Deskflow 运行引擎 / 进程管理。
- 键盘鼠标输入路由 / 仲裁。
- 结构化日志 / 诊断 / 远程调试。

---

## 2. Deskflow 调研结论（已通过源码验证）

> 源码位置：`/tmp/deskflow`（depth-1 clone，默认版本 1.27.0）。

### 2.1 构建与依赖

- CMake ≥ 3.24，Qt6 ≥ 6.7（Core/Widgets/Network），OpenSSL 3.0。
- macOS 需 `macdeployqt`；Windows 需 `windeployqt`。
- 我们最相关的是 `deskflow-core`（`src/apps/deskflow-core`），Server/Client 引擎。
- 许可证：`GPL-2.0-only WITH LicenseRef-OpenSSL-Exception`，另有 MIT/LGPL 组件。
  **GPL 义务必须体现在发布说明中。**

### 2.2 运行方式

```
deskflow-core server --settings <configFile>
deskflow-core client --settings <configFile>
```

- `CoreArgs.configOption`（短参数 `-s`）指定配置文件。
- 默认单实例通过 `QSharedMemory(kCoreBinName)` 防止重复启动；`--new-instance` 可绕过。
- 入口 `deskflow-core.cpp`：`createApp()` 返回 `ServerApp` 或 `ClientApp`，创建
  `CoreIpcServer` 并 `coreApp->run(coreThread)`，`QApplication::exec()` 驱动事件循环。

### 2.3 关键 IPC 结论（最重要）

`src/lib/deskflow/ipc/CoreIpcServer.cpp` 的 `processCommand()` **只处理 `stop` 一个命令**：

```cpp
if (command == "stop") { ... Q_EMIT stopProcessRequested(); }
else { LOG_WARN("unknown command"); }
```

`DaemonIpcServer` 也仅支持 `logLevel/configFile/start/stop/logPath/clearSettings`，
**没有任何动态切换目标 / 热路由 / 连接管理命令**。

**结论：当前 Deskflow Core IPC 不支持运行时切换输入目标。**

### 2.4 内部可复用的切换机制

`switchToScreen(name)` 是**配置文件里的 hotkey action**（`Config.cpp`），触发链路：

```
InputFilter::SwitchToComputerAction::perform()
  → Event(EventTypes::ServerSwitchToComputer, ..., DeliverImmediately)
  → Server::handleSwitchToComputerEvent()
  → Server::jumpToComputer(BaseClientProxy*)
```

`Server` 是运行中的核心对象，`ServerApp` 持有 `Server* m_server`（`getServerPtr()`）。
`ServerApp::reloadConfig()` 已支持运行中 `m_server->setConfig(*m_config)`（热重载，不重启）。

**结论：`jumpToComputer` / `handleSwitchToComputerEvent` 是理想的动态热路由扩展点，
无需重启引擎。** 我们需要为 Core IPC 增加一个最小命令（见 §4.1）。

---

## 3. 总体架构设计

```
Application
│
├── 现有 Display / DDC（保留）
│   ├── Display Detection
│   ├── DDC Controller
│   └── Display Input Source
│
├── Device Manager（新增）
│   ├── Device Identity（UUID + Ed25519）
│   ├── Device Discovery（mDNS/DNS-SD）
│   ├── Pairing（首次确认 + 签名认证）
│   └── Connection Manager
│
├── Deskflow Adapter（新增）
│   ├── Process Manager（常驻 deskflow-core）
│   ├── Configuration Manager（生成/热重载 config）
│   ├── Input Engine（运行状态）
│   └── Engine Monitor（健康检查 + 日志收集）
│
├── Input Router（新增）
│   ├── Input Source Resolver
│   ├── Display Target Resolver
│   ├── Local Input Bypass
│   ├── Remote Input Forwarder
│   └── Input Arbitration（租约 + epoch）
│
├── Display / Input Coordinator（新增）
│   ├── Display Switching（复用 DDC）
│   ├── Route Switching（调用 Deskflow switchToScreen）
│   └── State Reconciliation
│
└── Diagnostics（新增，diagnostic feature 隔离）
    ├── Local Log Collector
    ├── Remote Log Collector
    ├── Metrics Collector
    └── Diagnostic Export
```

---

## 4. Deskflow 集成方案（最小化扩展）

### 4.1 为 Deskflow Core 增加 `switchToScreen` 命令

在不重写输入核心的前提下，做**最小、明确**的补丁：

1. `CoreIpcServer.h` 增加信号 `void switchToScreenRequested(const QString &computer)`。
2. `CoreIpcServer::processCommand()` 增加分支：
   ```cpp
   if (command == "switchToScreen" && parts.size() == 2) {
     writeToClientSocket(clientSocket, "ok");
     Q_EMIT switchToScreenRequested(parts.at(1));
     return;
   }
   ```
3. `ServerApp` 增加方法：
   ```cpp
   void ServerApp::switchToScreen(const QString &name) {
     auto *info = new Server::SwitchToComputerInfo(name.toStdString());
     getEvents()->addEvent(Event(EventTypes::ServerSwitchToComputer,
         getEvents()->getSystemTarget(), info, Event::EventFlags::DeliverImmediately));
   }
   ```
4. `deskflow-core.cpp` 中 `dynamic_cast<ServerApp*>(coreApp)` 后连接新信号。

该补丁满足：
- 不重启引擎；复用现有 `ServerSwitchToComputer` → `jumpToComputer` 链路。
- 与 `stop` 命令风格一致，最小侵入。

### 4.2 常驻引擎 + 动态路由

- 每个设备常驻一个 `deskflow-core` 进程（Server 模式，配置含 `screens/links/options`）。
- Adapter 负责 config 生成、进程生命周期、状态监控、日志收集。
- 显示切换时，Coordinator 先执行现有 DDC 切换，再通过 IPC `switchToScreen <name>` 热路由。
- 键鼠事件**始终**走 Deskflow 原生输入链路（本地直通时由 `Server` 自身判断
  `m_active == serverComputer` 直接注入，不走网络；远端转发走常驻 TLS 连接），
  **不经过前端、不经过 Tauri IPC**。

### 4.3 配置格式（Classic Synergy 风格）

```ini
section: screens
    A:
    B:
end
section: links
    A:
        right = B
    B:
        left = A
end
section: options
    switchToScreen(A) = ...   # 可选，热路由由 IPC 驱动
end
```

---

## 5. 自动发现与可信连接

- **发现**：mDNS / DNS-SD（`_screenswitch._tcp`），设备名 + `device_id` + 公钥指纹作为 TXT 记录。
  不做高频网段扫描。
- **身份**：稳定 `device_id`（UUID，持久化，不随 IP 变）。
- **认证**：Ed25519。首次配对弹窗确认，用户核对公钥指纹；之后自动认证。
  IP 地址只作为临时网络端点，不作为身份。

---

## 6. 键鼠低延迟优化

- 鼠标移动允许合并旧未发送事件；键盘/鼠标按键按下与抬起严格保序。
- 文件传输与键鼠通道分离，不得阻塞键鼠。
- 常驻连接，避免切屏重连。
- 本地直通不增加网络延迟。
- 指标：`input_event_created/sent/received/injected`、`input_route_latency_ms`、
  `network_rtt_ms`、`network_jitter_ms`、`input_queue_depth`、`dropped_mouse_move_count`，p50/p95/p99。
- 目标：稳定局域网端到端 p95 ≤ 10~15ms（需真机验证）。

---

## 7. 诊断模式（默认不进发布包）

- Cargo feature `diagnostic` + 独立管理通道（不复用高频键鼠通道）。
- 协议：`DIAG_HELLO / LOG_SUBSCRIBE / LOG_BATCH / LOG_LEVEL_SET / METRICS_QUERY / DIAG_EXPORT ...`
- `tracing` + `tracing-subscriber` + `tracing-appender`，结构化 JSONL，按日期滚动。
- 日志**不记录**按键内容、剪贴板、文件正文、私钥。
- 时间线同时记录 UTC 与单调时钟耗时。

---

## 8. 分阶段实施计划

| 阶段 | 内容 | 验收 |
| --- | --- | --- |
| P0（当前） | 架构分析 + 基础模块（device/input_router/diagnostics） | `cargo check` + 单元测试 |
| P1 | Deskflow 源码补丁 + 构建（macOS/Windows）+ Adapter 进程管理 | 引擎可常驻、可热切换 |
| P2 | mDNS 发现 + Ed25519 配对 + 连接管理 | 双机自动发现/认证 |
| P3 | Input Router + Coordinator + DDC 联动 | 切屏即热路由 |
| P4 | 性能优化 + 指标 + 诊断 | p50/p95/p99 达标 |
| P5 | 双机/三机真机测试 | 按 §10 测试矩阵 |

---

## 9. 尚未解决 / 需真机验证

- Deskflow 官方发布包是否可直接解包复用，还是必须从源码 + Qt6 构建（当前环境需确认 CMake/Qt/OpenSSL）。
- macOS 上 `deskflow-core` 的输入注入需辅助功能（Accessibility）权限，与现有 DDC 无冲突但需引导授权。
- `ServerSwitchToComputer` 是否在「键鼠来源 == 显示目标」时能保证本地直通（需在 Server 代码中确认
  `m_active == serverComputer` 分支的注入路径，避免重复注入）。
- 输入仲裁、断线卡键清理、快速连续切屏竞争，需真机验证。

---

## 10. 最终验收标准

> 用户切换显示器输入源后，无论键鼠插在哪台电脑，输入都自动作用于当前显示器实际显示的那台电脑；
> 键鼠来源与显示目标相同时本地直通，不进行无意义的远端转发。
