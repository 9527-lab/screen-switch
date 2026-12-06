# 架构说明

ScreenSwitch 让两台电脑共用一台显示器：通过 DDC/CI 切换显示器输入源，并让键盘、鼠标和剪贴板跟随当前画面所在的电脑。本文描述代码组织和关键流程，帮助修改前快速定位。

## 1. 技术栈与进程模型

```mermaid
flowchart LR
  UI["React 界面 (src/)"] -- "Tauri invoke / event" --> Core["Rust 后端 (src-tauri/src/)"]
  Core -- "子进程 + 私有配置" --> Engine["Deskflow 引擎 (deskflow-core)"]
  Core -- "子进程" --> DDC["DDC 辅助程序 (m1ddc / intel-ddc / monitor.ps1)"]
  Core <-- "UDP 48219 发现/配对/通知" --> Peer["对端 ScreenSwitch"]
  Core <-- "TCP 48219 切换控制, 48221 剪贴板/文件/诊断" --> Peer
  Engine <-- "TCP 48220 键鼠 (TLS)" --> PeerEngine["对端 Deskflow 引擎"]
```

- **界面**：一个 Vite 构建的 React 应用，按窗口标签渲染不同入口：`main`（切换/设置）、`overlay`（切屏动画）、粘贴进度 HUD、macOS 菜单栏面板（`src/tray/`）。
- **后端**：Tauri 2 应用，负责状态存储、局域网协议、DDC 调用、Deskflow 生命周期、权限检查和托盘。
- **Deskflow 引擎**：固定上游版本 + ScreenSwitch 补丁编译的 `deskflow-core`，作为子进程运行，配置、证书和日志都在应用私有目录，不读写系统全局 Deskflow 设置。
- **DDC 辅助程序**：Apple Silicon 用 `m1ddc`，Intel Mac 用 `intel-ddc`，Windows 用 DXVA2 PowerShell 桥。

## 2. 目录结构

```text
src/                     React 界面（App、Overlay、托盘面板、hooks、services、i18n）
src-tauri/src/           Rust 后端（见第 3 节）
src-tauri/resources/     打包资源：vendor/ 为第三方源码；deskflow/、native/ 由脚本生成（不入库）
native/macos/ddc/        Intel Mac DDC 辅助程序源码
native/macos/permission-flow/  macOS 授权引导（Swift Package，编译期静态链接）
native/windows/          Windows DDC PowerShell 桥
native/deskflow/         注入 Deskflow 源码树的头文件（路由、坐标映射）
scripts/engine/          下载、打补丁、编译 Deskflow 引擎
scripts/native/          编译/复制 DDC 辅助程序
scripts/pack/            macOS / Windows 打包
scripts/release/         发布到 GitHub Releases
scripts/lib/             脚本公共模块（下载校验、架构检查、发布资产、项目路径）
scripts/test/            需要真实环境的冒烟测试
tests/                   Node 单元测试（node:test）
docs/                    开发、架构、发布文档
```

## 3. 后端模块

| 模块                                      | 职责                                                                                    |
| ----------------------------------------- | --------------------------------------------------------------------------------------- |
| `desktop.rs`                              | 应用入口：插件、窗口、托盘、后台守护任务的启动与单实例处理                              |
| `commands.rs`                             | Tauri 命令与切换编排（`toggle_side` / `apply_side_locked`）、睡眠唤醒处理、键鼠共享守护 |
| `store.rs`、`model.rs`                    | 持久化设置（JSON）与配置模型                                                            |
| `ddc.rs`、`platform.rs`                   | DDC 输入源模型；调用各平台 DDC 辅助程序                                                 |
| `lan.rs`、`lan/pairing.rs`、`lan/link.rs` | 局域网发现、双向确认配对、签名心跳与切换通知（`Phase`）                                 |
| `device.rs`                               | 设备身份：持久 UUID + Ed25519 签名密钥                                                  |
| `input_control.rs`                        | 单次切换的认证控制连接，协商 Deskflow 角色和证书指纹                                    |
| `sharing.rs`                              | Deskflow 会话：解包运行时、生成配置、启动/监控/重启引擎、路由信箱                       |
| `peer_services.rs`、`peer_services/*`     | Noise 加密数据通道：剪贴板文本/图片、按需文件传输、原生粘贴、诊断导出                   |
| `permissions.rs`、`permissions/*`         | 辅助功能、输入监控、本地网络、防火墙检查与用户主动授权                                  |
| `shortcut.rs`                             | 全局快捷键注册；Deskflow 作为 Host 时让出快捷键                                         |
| `display_wake.rs`、`system_wake.rs`       | 唤醒显示器；监听系统休眠/唤醒和显示器熄屏/亮屏                                          |
| `diagnostics.rs`                          | 用户主动开启的 JSONL 诊断日志（有大小上限，不记录剪贴板内容）                           |
| `tray/`                                   | 托盘菜单与 macOS 菜单栏面板                                                             |

## 4. 关键流程

### 4.1 配对

两端打开“局域网设备”后通过 UDP 广播互相发现；一端发起、另一端确认，双方交换并保存对方的设备 ID 与公钥（`PeerBinding`）。之后所有通知、心跳和数据通道都用该密钥签名或认证，IP 只作为最近地址缓存。

### 4.2 切换显示器

```mermaid
sequenceDiagram
  participant A as 发起端
  participant B as 对端
  participant M as 显示器
  A->>B: Probe（签名）
  B-->>A: Ready（端口、是否共享键鼠、防火墙状态）
  A->>B: Wake（唤醒目标电脑的显示输出）
  B-->>A: WakeReady
  A->>B: Preview（两端显示切屏动画）
  A->>M: DDC 写入目标输入源
  A->>B: Applied（失败则 Cancel）
  A->>B: 控制连接：协商 Deskflow Host/Receiver
  Note over A,B: 画面所在端作为 Receiver，键鼠所在端作为 Host
```

- 只有用户在本机触发的切换才会写 DDC；对端只响应签名通知。
- 切回本机（`Side::Local`）在对端离线时也能通过本地 DDC 完成。

### 4.3 键鼠共享

- 角色由**切换目标**决定，与键鼠插在哪台电脑无关：画面所在的电脑运行 Deskflow **Receiver**（client），它自己的键鼠照常工作；另一台运行 **Host**（server），把它的键鼠转发过来（`sharing::host_for_target`）。二者用 TLS 和互相校验的证书指纹连接。
- ScreenSwitch 通过私有“路由信箱”（`SCREENSWITCH_ROUTE_DIR/route`）让引擎把输入切到指定电脑，并等待 `route-result` 回执。
- Host 端持有会话（`desired_input`），由 `supervise_input_sharing` 守护：断线后按退避重连，只要对端仍应答签名心跳（例如对端应用正在重启更新），失败只退避不放弃。
- 会话只在以下情况释放：用户切换、对端发来 `Phase::Release`（休眠或熄屏）、本机休眠、关闭键鼠共享或解绑、对端心跳超时（15 秒），或连续重连失败超过 2 分钟。
- Host 端的 Deskflow 在钩子层拦截切换快捷键和 `Ctrl+Alt+Shift+F12`，任何时候都能把画面和键鼠收回本机。

### 4.4 DDC 只写不读

显示器对输入源（VCP `0x60`）的读回值普遍不可信：有的型号一直返回固定值，有的返回与当前画面无关的输入源（实测 U27G4 显示 DP 1 时读回 18，即 HDMI 2）。因此：

- 切换方向、键鼠会话的建立与释放、休眠唤醒处理**一律不读取** DDC 输入源，只依据两端签名确认过的切换记录（`SwitchTargets`）和明确事件。
- 读回只用于设置页的协议探测（判断 `input` / `input-alt` 哪种命令有应答），不解释读回的数值。
- 手动按显示器 OSD 切换输入源时程序无法感知，按切换快捷键即可让状态重新对齐。

### 4.5 剪贴板与文件

- 文本和图片（PNG，必要时转换为平台原生格式）直接通过加密通道同步。
- 复制文件时只同步清单（名称、大小、不透明 ID）；在对端粘贴时才按 ID 拉取文件、落到临时目录，再以原生文件引用重新触发粘贴。
- 内容哈希防回环，避免两端互相覆盖。

### 4.6 Deskflow 引擎补丁

`scripts/engine/prepare.mjs` 下载固定 revision 的 Deskflow 源码并校验哈希，`scripts/engine/patch.mjs` 对源码做精确替换（每处上下文必须唯一匹配，否则构建失败），并拷入 `native/deskflow/` 的头文件。补丁内容包括：路由信箱、主屏入口坐标映射、接收端可见区域与光标恢复、关闭引擎自带剪贴板、权限/防火墙探针和传输心跳日志。补丁输入的哈希决定 `.engine-cache` 缓存键，并随发布附带完整对应源码。

## 5. 安全边界

- 局域网协议只信任配对时保存的公钥；所有通知带时间戳和防重放校验。
- 数据通道使用 Noise 加密，并对握手记录做设备签名。
- 诊断日志只在用户开启时记录，导出双端日志需要两端都开启。
- 发布包使用 Tauri 更新签名（minisign）校验，应用只从公开的 GitHub Releases 获取更新。
