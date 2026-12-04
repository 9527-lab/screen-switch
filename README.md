# ScreenSwitch

**ScreenSwitch** is a minimal, tray-only desktop app that switches a single monitor between two computers using **DDC/CI**. It is designed for people who share one display between two machines (for example a desktop and a laptop) and want a fast, keyboard-driven way to flip the input without reaching for the monitor's OSD buttons.

> One display · two computers · one-click input switching.

---

## English

### Features

- 🖥️ **DDC/CI input switching** — switch a monitor's input source in software, no extra hardware or KVM needed.
- 🚀 **Silent, tray-only launch** — the app lives in the macOS menu bar / Windows system tray; the settings window opens only when you ask for it.
- ⌨️ **Global shortcut** — default `Command + Shift + Right Arrow` (macOS) / `Win + Shift + Right Arrow` (Windows); fully rebindable.
- 🪟 **Command-Tab style overlay** — paired computers show a departure animation before the switch and an arrival animation after the command succeeds.
- 🍎 **Apple Liquid Glass aesthetic** — native vibrancy / acrylic, light & dark themes, follow-system option.
- 🌐 **Bilingual UI** — Chinese (Simplified) and English, switchable in Settings → General.
- 🔄 **LAN pairing** — pairs two ScreenSwitch installations and shows the last switch target, not a monitor readback.
- 🍏 **Apple Silicon + Intel macOS** and **Windows** support.

### How it works

ScreenSwitch talks to the display's **DDC/CI** (Display Data Channel / Command Interface) protocol to read and write the *Input Select* VCP code. It bundles three small native helpers:

- `m1ddc` — Apple Silicon macOS (ARM64)
- `intel-ddc` — Intel macOS (x86_64)
- `monitor.ps1` — Windows DXVA2 PowerShell bridge

### Pair and switch

1. Run compatible versions of ScreenSwitch on both computers on the same local network. Open **Switch → LAN devices**, select the other computer, and confirm the same four-digit code on both sides. You can pair before choosing any input. Existing mutual bindings are retained when both computers upgrade, but the older LAN protocol cannot switch with this version.
2. On each computer, select the shared display and save **only the input this computer is connected to** (for example, DP 1 on the Mac, HDMI 1 on Windows). Choose **Custom…** to enter a decimal (`17`) or hexadecimal (`0x11`) code and an optional label.
3. Use **Quick Switch**, the tray, or the global shortcut. ScreenSwitch checks the paired computer and its saved input before issuing a monitor command. If either input is missing, the app identifies which computer to configure without switching the monitor. Saving an input does not require pairing again. An unavailable peer or conflicting inputs also block switching.

The LAN panel always shows the paired device, even if discovery no longer sees it. A green line means the paired app responded recently; a red one means it is offline. Click the paired device to unpair. If it is offline, the local change is saved and retried until the other app acknowledges it. Update both devices to the same version for presence and synchronized unpairing.

By default ScreenSwitch switches video only. The paired input-sharing preview uses a Mac as the physical keyboard/mouse host and a Windows PC as the receiver. Enable it in the ScreenSwitch tray menu on both devices; the switch is blocked unless input routing is acknowledged.

Discovery and notifications use IPv4 on the same LAN (UDP `48219`); allow ScreenSwitch under macOS **Privacy & Security → Local Network** and Windows firewall access on your **Private** network. Discovery is only advertised while the LAN panel is open. During the monitor's black-screen interval, an animation cannot be visible on that display. **Last switch target** is not a reading of the actual video input. Changes made on the monitor itself aren't detected.


### Tech stack

| Layer | Choice |
| --- | --- |
| Shell | Tauri 2 (Rust) |
| UI | React 19 + TypeScript + Vite |
| Native bridge | Rust → `m1ddc` / `intel-ddc` / `monitor.ps1` |
| Packaging | Tauri bundle (`.app` / `.msi` / `.exe`) |

### Supported platforms

- macOS 14+ on **Apple Silicon** (`arm64`) and **Intel** (`x86_64`)
- Windows (x64)

### Build

Prerequisites: [Rust](https://rustup.rs/), [Node.js ≥ 22.13](https://nodejs.org/) (recommended via [`n`](https://github.com/tj/n)), [pnpm](https://pnpm.io/), and the platform build tools (Xcode Command Line Tools on macOS). The bundled Deskflow engine is compiled from the pinned upstream source, so macOS builds additionally require **Qt 6.8.3** (`qmake` must resolve to the Qt 6.8.3 macOS build).

```bash
# 1. install frontend dependencies
pnpm install --frozen-lockfile

# 2. compile the Deskflow engine + native DDC helpers (macOS, universal)
pnpm prepare:engine:universal

# 3. build the universal (Apple Silicon + Intel) app bundle
pnpm pack:mac:universal
```

Per-architecture builds use `pnpm prepare:engine -- --arch arm64` (or `x64`) followed by `pnpm pack:mac`; on a Windows x64 host with the MSVC build tools, run `pnpm install --frozen-lockfile` and `pnpm pack:win`. This bundles the verified official Deskflow runtime and the local frontend; no Vite server is needed after installation. Use `pnpm tauri dev` only for development.

Development mode:

```bash
pnpm tauri dev
```

The release artifacts are written to `src-tauri/target/universal-apple-darwin/release/bundle/` (universal) or `src-tauri/target/release/bundle/` (single-arch).

### GitHub releases

When `.github/workflows/release.yml` is installed in the repository, push a new version tag matching `src-tauri/tauri.conf.json` (for example, `v0.1.0`) to run it. It builds the macOS universal ZIP and the Windows x64 NSIS installer, then publishes them with SHA-256 checksums and platform-matching Deskflow source archives. Manual runs build and upload Actions artifacts without publishing a release. Do not commit the binaries to the source tree.

The application downloads include the Deskflow runtime and license notices, not the large source archives. Keep the corresponding `*-deskflow-sources.tar.gz` available alongside each binary when redistributing it. macOS local/CI builds are ad-hoc signed, not notarized.

### Usage

1. Launch **ScreenSwitch**. It starts silently — no Dock icon, no window.
2. Click the menu bar / system tray icon to open settings (or use the tray's switch items directly).
3. Scan for your display and configure the two input sources.
4. Use the global shortcut or the tray menu to switch inputs.
5. In Settings → General you can change the language, and in Settings → Shortcut you can rebind the hotkey.

### Project structure

```
src/                 React 19 frontend (settings UI + switch overlay)
src-tauri/           Rust backend, Tauri config, DDC helpers
native/              Windows PowerShell DDC bridge source
scripts/             native build scripts
```

### Attribution

The DDC/CI approach is informed by the [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) project. The bundled native helpers are:

- [m1ddc](https://github.com/waydabber/m1ddc) (Apple Silicon)
- `intel-ddc` (Intel macOS; see `src-tauri/resources/vendor/intel-ddc/README.md`)

### License

MIT. See [LICENSE](./LICENSE).

---

## 中文

**ScreenSwitch** 是一款极简、托盘常驻的桌面应用，通过 **DDC/CI** 在一台显示器连接的两台电脑之间切换输入源。适合共用一块屏幕的台式机 / 笔记本用户，无需再伸手按显示器的实体按键。

> 同一显示器 · 两台电脑 · 一键切换输入源。

### 功能特性

- 🖥️ **DDC/CI 输入切换** — 纯软件切换显示器的输入源，无需额外硬件或 KVM。
- 🚀 **静默托盘启动** — 常驻 macOS 菜单栏 / Windows 系统托盘，设置窗口仅在需要时打开。
- ⌨️ **全局快捷键** — 默认 `Command + Shift + 右方向键`（macOS）/ `Win + Shift + 右方向键`（Windows），可自由重新录制。
- 🪟 **Command-Tab 风格切换动画** — 设备互绑后，切出前预告，切入后提示。
- 🍎 **苹果毛玻璃质感** — 原生 vibrancy / acrylic，浅色 / 深色 / 跟随系统三种主题。
- 🌐 **中英双语界面** — 设置 → 通用 中可切换简体中文 / English。
- 🔄 **局域网绑定** — 绑定两台运行 ScreenSwitch 的电脑，显示最近切换目标，不依赖显示器回读。
- 🍏 支持 **Apple Silicon / Intel macOS** 与 **Windows**。

### 工作原理

ScreenSwitch 通过显示器的 **DDC/CI**（Display Data Channel / Command Interface）协议读写 *Input Select* VCP 码。它内置了三个轻量原生桥：

- `m1ddc` — Apple Silicon macOS（ARM64）
- `intel-ddc` — Intel macOS（x86_64）
- `monitor.ps1` — Windows DXVA2 PowerShell 桥

### 绑定与切换

1. 在同一局域网内的两台电脑上运行兼容版本的 ScreenSwitch，打开 **切换 → 局域网设备**，选择对端设备，并在两端确认相同的四位配对码。可以先绑定，不必先设置信号源。两端升级后会保留已有的双向绑定；旧版局域网协议不能与新版互切。
2. 两台电脑分别选择共享的显示器，只保存**本机实际连接的输入端口**（例如 Mac 填 DP 1、Windows 填 HDMI 1）。选择「自定义…」可填写十进制（如 `17`）或十六进制（如 `0x11`）代码及可选名称。
3. 通过**快速切换**、托盘或全局快捷键切换。ScreenSwitch 会先检查绑定设备和两端保存的输入源。缺少信号源时会提示在哪台电脑配置，不会发送显示器切换指令；补好后不必重新绑定。对端不在线或端口冲突也不会切换。

局域网面板会一直显示已绑定设备，不依赖扫描结果。绿线表示对端最近有应答，红线表示离线。点击已绑定设备可解除绑定；对端离线时，本机会保存解除操作并持续重试，直到对端完成解除并确认。在线状态和同步解绑要求两端更新到同一版本。

默认仅切换画面。键鼠共享预览可从托盘开启：当前由 Mac 提供物理键鼠、Windows 接收，两端都必须开启；确认键鼠路由后才提交显示器输入切换。

发现和通知使用同一局域网的 IPv4（UDP `48219`），请允许 ScreenSwitch 访问 macOS **隐私与安全性 → 本地网络**，并允许它通过 Windows **专用网络**防火墙。仅在打开局域网设备面板时广播发现信息。显示器切换时的黑屏阶段看不到动画。**最近切换目标**不是实际画面状态；用显示器按键手动切换不会被应用检测到。


### 技术栈

| 层级 | 选型 |
| --- | --- |
| 外壳 | Tauri 2（Rust） |
| 界面 | React 19 + TypeScript + Vite |
| 原生桥 | Rust → `m1ddc` / `intel-ddc` / `monitor.ps1` |
| 打包 | Tauri bundle（`.app` / `.msi` / `.exe`） |

### 支持平台

- macOS 14+（**Apple Silicon** `arm64` 与 **Intel** `x86_64`）
- Windows（x64）

### 构建

前置依赖：[Rust](https://rustup.rs/)、[Node.js ≥ 22.13](https://nodejs.org/)（推荐使用 [`n`](https://github.com/tj/n) 管理）、[pnpm](https://pnpm.io/)，以及对应平台的构建工具（macOS 需要 Xcode Command Line Tools）。内置的 Deskflow 引擎从锁定版本的官方源码编译，因此 macOS 构建还需要 **Qt 6.8.3**（`qmake` 必须指向 Qt 6.8.3 的 macOS 构建）。

```bash
# 1. 安装前端依赖
pnpm install --frozen-lockfile

# 2. 编译 Deskflow 引擎和原生 DDC 桥（macOS，通用二进制）
pnpm prepare:engine:universal

# 3. 构建 Apple Silicon + Intel 通用应用包
pnpm pack:mac:universal
```

单架构构建使用 `pnpm prepare:engine -- --arch arm64`（或 `x64`），然后执行 `pnpm pack:mac`；Windows x64 打包需要在装有 MSVC 构建工具的 Windows 主机上先运行 `pnpm install --frozen-lockfile`，再运行 `pnpm pack:win`。安装包内置校验过的官方 Deskflow 运行时和前端页面，安装后不需要启动 Vite 服务。`pnpm tauri dev` 仅用于开发。

开发模式：

```bash
pnpm tauri dev
```

产物位于 `src-tauri/target/universal-apple-darwin/release/bundle/`（通用二进制）或 `src-tauri/target/release/bundle/`（单架构）。

### GitHub 发布

仓库启用 `.github/workflows/release.yml` 后，推送与 `src-tauri/tauri.conf.json` 匹配的新版本标签（如 `v0.1.0`）会触发发布流程。流程构建 macOS 通用 ZIP 和 Windows x64 NSIS 安装包，并将它们连同 SHA-256 校验值、各平台对应的 Deskflow 源码归档一起发布。手动运行只生成 Actions 构建产物，不发布 Release。不要把二进制提交到源码分支。

应用下载包只包含 Deskflow 运行时和许可证，不包含大型源码归档。再分发时请将相应的 `*-deskflow-sources.tar.gz` 放在二进制包旁边供下载。macOS 本地和 CI 产物使用临时签名，未通过 Apple 公证。

### 使用方式

1. 启动 **ScreenSwitch**，应用静默启动，不显示 Dock 图标与窗口。
2. 点击菜单栏 / 系统托盘图标打开设置（也可直接使用托盘里的切换项）。
3. 扫描显示器，并在各自电脑上只配置本机的输入源。选择「自定义…」即可填写十进制（如 `17`）或十六进制（如 `0x11`）输入源代码，以及可选的显示名称。
4. 使用全局快捷键或托盘菜单切换输入。
5. 在 设置 → 通用 中切换语言，在 设置 → 快捷键 中重新录制热键。

### 目录结构

```
src/                 React 19 前端（设置界面 + 切换动画）
src-tauri/           Rust 后端、Tauri 配置、DDC 原生桥
native/              Windows PowerShell DDC 桥源码
scripts/             原生构建脚本
```

### 致谢

DDC/CI 方案参考了 [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) 项目。内置的原生桥分别来自：

- [m1ddc](https://github.com/waydabber/m1ddc)（Apple Silicon）
- `intel-ddc`（Intel macOS，详见 `src-tauri/resources/vendor/intel-ddc/README.md`）

### 许可证

MIT。详见 [LICENSE](./LICENSE)。

### 双端诊断版

Windows x64：`pnpm pack:win:diagnostic`。macOS Universal：在同一 Git 提交上运行 `pnpm pack:mac:universal:diagnostic`（运行时准备步骤同上）。诊断版会在托盘显示「打开诊断日志」。日志为按 UTC 日期轮转的 `screenswitch.jsonl.*`；请从发生问题的两台电脑分别复制当天的文件。两端用同一个 `transition` ID 关联一次切换；`ddc_write_returned_ok` 表示写入命令返回成功，不代表屏幕读回确认。日志只存在本机，不记录键盘、剪贴板、私钥或引擎的原始输出。普通打包不启用此功能。

#### Mac → Windows 键鼠共享预览

1. 两端装同一提交的诊断版。Mac 端先执行 `pnpm prepare:engine:universal`，再执行 `pnpm pack:mac:universal:diagnostic`；旧的 universal 引擎没有路由确认接口，不能用于联测。
2. Mac 的键鼠作为测试输入。先配对，然后分别保存各自实际接入的显示器输入。即使启用共享，缺少任一输入源也可以保持绑定，切换时才提示。
3. 在两台电脑的 ScreenSwitch 托盘菜单勾选「键鼠共享预览（使用 Mac 上的键鼠）」。允许 macOS 的本地网络访问，并按系统提示为 ScreenSwitch 使用的 Deskflow Core 授予辅助功能、输入监控权限，重试切换。Mac 权限面板中若需手动添加 Deskflow，可在 Finder 中打开 ScreenSwitch 应用数据目录下 `input-engine` 内解包出的 `Deskflow.app`。若已运行其他 Deskflow Core，请先手动退出该 Core，避免两套程序同时捕获输入；ScreenSwitch 不会替你停止第三方 Deskflow。
4. 从 Mac 点选 Windows，黑屏恢复后验证鼠标与键盘；从 Windows 快速切换或托盘点回 Mac。测试时打开工作文档前请先用空白窗口验证，不转发剪贴板。需要仅切画面时，两端都取消勾选共享。若画面未跟随，可用显示器输入菜单手动切回 Mac；在 Mac 键盘按 Control+Option+Shift+F12 可请求仅收回键鼠，也可退出任一端 ScreenSwitch。

联测只需专用局域网：ScreenSwitch 发现 / 切换协商用 UDP/TCP `48219`，Deskflow 只接受配对签名交换的 TLS 指纹，流量走 TCP `48220`（Mac 监听）；不要在路由器上转发这些端口。任何连接失败都不要把防火墙整体关闭。
