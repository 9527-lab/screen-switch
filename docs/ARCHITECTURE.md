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

| 模块                                         | 职责                                                                                                                                                                                                                              |
| -------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `desktop.rs`                                 | 应用入口：插件、窗口、托盘、后台守护任务的启动与单实例处理                                                                                                                                                                        |
| `commands.rs`                                | Tauri 命令与切换编排（`toggle_side` / `apply_side_locked`）、睡眠唤醒处理、键鼠共享守护                                                                                                                                           |
| `store.rs`、`model.rs`                       | 持久化设置（JSON）与配置模型                                                                                                                                                                                                      |
| `ddc.rs`、`platform.rs`                      | DDC 输入源模型；调用各平台 DDC 辅助程序                                                                                                                                                                                           |
| `lan.rs`、`lan/pairing.rs`、`lan/link.rs`    | 局域网发现、双向确认配对、签名心跳与切换通知（`Phase`）                                                                                                                                                                           |
| `device.rs`                                  | 设备身份：持久 UUID + Ed25519 签名密钥                                                                                                                                                                                            |
| `input_control.rs`                           | 单次切换的认证控制连接，协商 Deskflow 角色和证书指纹                                                                                                                                                                              |
| `sharing.rs`                                 | Deskflow 会话：解包运行时、生成配置、启动/监控/重启引擎、路由信箱                                                                                                                                                                 |
| `windows_service.rs`                         | Windows `LocalSystem` 守护服务（`ScreenSwitchInputService`）：多实例命名管道配合串行会话抢占、Minisign 签名自升级与 `service.sha256` 校验，复制活动控制台 `winlogon.exe` 令牌与 `TokenUIAccess` 启动 `deskflow-core.exe`          |
| `wake_manager.rs`                            | Windows / macOS Wake-on-LAN 网卡检测、已签名开关/MAC 缓存（对端默认 `false`）、Magic Packet 发送与就绪恢复监控                                                                                                                    |
| `peer_services.rs`、`peer_services/*`        | Noise 加密数据通道：剪贴板文本、统一按需图片/文件/文件夹分发、原生本地占位与按需落盘（macOS 本地 APFS 占位 + `NSFilePresenter` + 会话 `CGEventTap` 粘贴拦截重放 / Windows Cloud Files）与剪切回删、发送失败指数退避重试、诊断导出 |
| `permissions.rs`、`permissions/*`            | 辅助功能、输入监控、本地网络、防火墙检查与用户主动授权                                                                                                                                                                            |
| `shortcut.rs`                                | 全局快捷键注册；Deskflow 作为 Host 时让出快捷键                                                                                                                                                                                   |
| `display_wake.rs`、`system_wake.rs`          | 请求恢复显示输出；区分系统休眠/唤醒和显示输出熄屏/亮屏                                                                                                                                                                            |
| `physical_input.rs`、`commands/wake_sync.rs` | 采集本机键鼠活动时间；协调一次性唤醒同步与主动切换                                                                                                                                                                                |
| `diagnostics.rs`                             | 用户主动开启的 JSONL 诊断日志（有大小上限，不记录剪贴板内容）                                                                                                                                                                     |
| `tray/`                                      | 托盘菜单与 macOS 菜单栏面板                                                                                                                                                                                                       |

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
  B-->>A: Ready（端口、共享、防火墙、显示输出休眠状态）
  opt 对端报告显示输出休眠
    Note over A: 显示「正在唤醒显示器…」
  end
  A->>B: Wake（请求恢复对端的显示输出）
  B-->>A: WakeReady（系统接受请求）
  A->>B: Preview（两端显示切屏动画）
  A->>M: DDC 写入目标输入源
  A->>B: Applied（失败则 Cancel）
  A->>B: 控制连接：协商 Deskflow Host/Receiver
  Note over A,B: 画面所在端作为 Receiver，另一端作为 Host
```

- 发起端写入 DDC 成功后保存 `lastSwitch`（本机视角的 `Side` 与切换 ID）。对端收到本次已受理切换的签名 `Applied` 后保存相反的 `Side`；若共享控制连接先收到签名 `Prepare`，也可以确认同一次写入。键鼠会话和显示切换是两回事：仅切画面也会保存记录，释放会话不清除记录。
- `Ready` 的休眠状态来自对端操作系统的显示电源通知，不使用 DDC，也不代表整机休眠。当对端离线或未响应签名 `Ready` 时：若对端是已同步缓存开启 Wake-on-LAN 与可用 MAC 的设备（对端缓存默认 `false`），发起端立即显示「正在远程唤醒设备…」，发送 Magic Packet 并轮询至恢复就绪后再切屏；否则短时显示「正在连接对端设备…」后拒绝切换，保持原画面和路由不改变。Wake-on-LAN 开关在 Windows 与 macOS 设置页均默认开启，macOS 会在「权限与安全」引导开启「唤醒以供网络访问」。切回本机不依赖对端在线。
- 签名心跳 `Pong` 与系统休眠/Windows 关机前的 `Phase::Release` 会同步 `PeerWakeState`（开启状态与网卡 MAC），对端持久化缓存在 `cached_peer_wake` 并在新状态到来时覆盖更新，解绑时清空。
- `WakeReady` 表示操作系统接受了唤醒请求，不表示面板已经点亮；给显示输出留出稳定时间后才写入 DDC。只有主动切换和下述一次性唤醒同步的发起端可以写入 DDC。

#### 启动与唤醒同步

- 应用启动、系统唤醒后开启 30 秒的一次性窗口。正常显示熄屏后亮屏也可开启窗口；应用主动请求亮屏、正在为对端转发输入的 Host 普通亮屏不触发同步。同步要求窗口内的本机键鼠活动，也接受紧邻系统唤醒的触发输入。
- macOS 使用 IOHIDManager（需要 ScreenSwitch 的输入监控权限），Windows 使用 Raw Input 的设备事件。只在内存保留最近一次活动时间，不保存、不发送按键值或鼠标数据。不把 Deskflow 注入的事件当作本机 HID 活动，也不扫描或推断键鼠接线。
- 有本机活动的一端发出签名 `SyncProbe`；若两端同时竞争且仍能通信，主动切换优先于尚未写入的唤醒同步，同类请求按设备 ID 仲裁。同步发起端写入本机配置的输入源，即使上次记录已经是本机；成功后释放旧会话并用 `Synced` 通知受理该请求的对端。对端不在线时只能同步本机，不保证对端的记录同时更新。窗口消费或到期后，普通活动不再触发切屏。

### 4.3 键鼠共享

- 角色由**切换目标**决定，与键鼠插在哪台电脑无关：画面所在的电脑运行 Deskflow **Receiver**（client），它自己的键鼠照常工作；另一台运行 **Host**（server），把它的键鼠转发过来（`sharing::host_for_target`）。二者用 TLS 和互相校验的证书指纹连接。
- ScreenSwitch 通过私有“路由信箱”（`SCREENSWITCH_ROUTE_DIR/route`）让引擎把输入切到指定电脑，并等待 `route-result` 回执。
- Host 端持有会话（`desired_input`），由 `supervise_input_sharing` 守护：切换画面时保持引擎预热状态，轻微网络抖动先容忍断线窗口再按退避重连，只要对端仍应答签名心跳，失败只退避不放弃。
- Windows 授权安装 `ScreenSwitchInputService` 后，`sharing.rs` 通过命名管道请求服务端以活动控制台会话的 `winlogon.exe` 主令牌（`LocalSystem` + `TokenUIAccess`）启动 `deskflow-core.exe`，证书与私钥保存在受保护的 `%ProgramData%\ScreenSwitch` 管理员 ACL 目录，覆盖锁屏、登录界面与管理员窗口的输入注入；首次授权后，应用启动或校验权限时若检测到新的已签名 `ScreenSwitch.exe` / `runtime.tar.gz`，会通过 Minisign 公钥验签并由服务端在管理员受保护目录中验证哈希后完成静默自升级，无需再次 UAC 授权。
- 用户或唤醒同步切换、对端发来当前切换 ID 的 `Phase::Release`（休眠或熄屏）、本机休眠、关闭键鼠共享或解绑都会释放会话。连接也可因无障碍权限缺失、对端心跳超时（15 秒）或连续重连失败超过 2 分钟而终止。延迟到达的 `Release` 不会影响另一次切换的会话。
- Host 端的 Deskflow 在钩子层拦截切换快捷键和 `Ctrl+Alt+Shift+F12`，任何时候都能把画面和键鼠收回本机。
- 当 macOS 作为 Host 向 Windows 共享键鼠且开启「macOS 键位映射」时，通过 Deskflow 的 `computer_<remote>` 配置写入每台设备修饰键映射（默认 `Command -> Ctrl`、`Control -> Win`、`Option -> Alt`），并按需通过环境变量 `SCREENSWITCH_BACKSPACE_TO_DELETE` 将发往对端的 `Delete (⌫)` 改写为 `Delete`；该映射仅在转发到对端时生效，不影响 Host 本机按键与快捷键拦截。

### 4.4 DDC 只写不读

显示器对输入源（VCP `0x60`）的读回值普遍不可信：有的型号一直返回固定值，有的返回与当前画面无关的输入源（实测 U27G4 显示 DP 1 时读回 18，即 HDMI 2）。因此：

- 切换方向、键鼠会话的建立与释放、休眠唤醒处理**一律不读取** DDC 输入源，只依据应用记录的切换结果（`lastSwitch`）、签名通知和明确的系统事件。
- 读回只用于设置页的协议探测（判断 `input` / `input-alt` 哪种命令有应答），不解释读回的数值。
- 手动按显示器 OSD 切换输入源时程序无法感知，按切换快捷键即可让状态重新对齐。

### 4.5 剪贴板与文件

- 纯文本直接通过加密通道同步；macOS 端在对端确认接收非空剪切板更新后，在菜单栏图标上播放进度环转绿色对勾（✓）的提示动画。
- 截图/网页位图图片、普通文件与递归文件夹统一走清单（顶层条目、相对路径树、`Copy` / `Cut` 操作类型及不透明 `offer_id`）+ 按需拉取管道。接收端通过操作系统原生占位机制暴露真实路径（macOS 在 `$TMPDIR` 下本地 APFS 目录创建空占位树、为每个目录与叶文件节点注册 `NSFilePresenter` 并对非 Finder 应用安装会话 `CGEventTap` 拦截 `⌘V` 与右键「粘贴」菜单点击；Windows 通过 `cldapi.dll` Cloud Files 同步根创建脱水占位文件并在 `HWND_MESSAGE` 线程写入 `CF_HDROP`），使 Finder、剪贴板管理器（`Maccy`）与右键菜单探测在零网络传输下即可读取条目；当用户在 Finder 粘贴时由 `relinquishPresentedItemToReader:` 按需拉取并采用 `clonefile` / 原子重命名就地填充占位树，在微信/浏览器等非 Finder 应用触发粘贴时则先阻塞拦截输入、就地拉取并刷新 `NSPasteboard`（提升 `changeCount` 以失效已缓存的 `0B` 元数据，单图额外写入 `PNG` / `TIFF` + `public.file-url`）后再回放 `⌘V`（Windows 侧由 `CF_CALLBACK_TYPE_FETCH_DATA` 按需水合）；无文件源的网页/截图图片也可直接粘贴为文件夹中的 `.png` 文件。发送端遇到瞬时网络或唤醒失败时回滚已提交版本号并按退避自动重试，对端重新上线时立即补发。
- 当源端为剪切（如 Windows `Preferred DropEffect` 的 `DROPEFFECT_MOVE`）时，接收端将文件树完整落盘并校验后回传提交确认，源端仅在重新校验文件指纹与目录标识一致后删除对应源文件并自底向上移除空目录。
- 内容哈希与系统剪贴板序列号防回环，避免两端互相覆盖或回传临时暂存目录内容。

### 4.6 Deskflow 引擎补丁

`scripts/engine/prepare.mjs` 下载固定 revision 的 Deskflow 源码并校验哈希，`scripts/engine/patch.mjs` 对源码做精确替换（每处上下文必须唯一匹配，否则构建失败），并拷入 `native/deskflow/` 的头文件。补丁内容包括：路由信箱、主屏入口坐标映射、接收端可见区域与光标恢复、关闭引擎自带剪贴板、权限/防火墙探针、按环境变量改写远端退格键和传输心跳日志。补丁输入的哈希决定 `.engine-cache` 缓存键，并随发布附带完整对应源码。

## 5. 安全边界

- 局域网协议只信任配对时保存的公钥；所有切换请求与通知均通过接收端签发的短期随机令牌（nonce）与本机单调时钟防重放，不依赖双端系统时钟同步。
- 数据通道使用 Noise 加密，并对握手记录做设备签名。
- 诊断日志只在用户开启时记录，导出双端日志需要两端都开启。
- 发布包使用 Tauri 更新签名（minisign）校验，应用只从公开的 GitHub Releases 获取更新。
