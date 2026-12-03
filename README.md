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
- 🔄 **Opt-in LAN pairing** — binds computers to the two input ports and shows the last switch target, not a monitor readback.
- 🍏 **Apple Silicon + Intel macOS** and **Windows** support.

### How it works

ScreenSwitch talks to the display's **DDC/CI** (Display Data Channel / Command Interface) protocol to read and write the *Input Select* VCP code. It bundles three small native helpers:

- `m1ddc` — Apple Silicon macOS (ARM64)
- `intel-ddc` — Intel macOS (x86_64)
- `monitor.ps1` — Windows DXVA2 PowerShell bridge

On first run, scan for your monitor, choose the two input sources, and save. Choose **Custom…** to enter a decimal (`17`) or hexadecimal (`0x11`) input code and an optional display label. Then switch with the tray icon or global shortcut.

### Optional: pair the two computers

1. Install this version on both computers on the same local network. On each computer, select the shared monitor and save its **Local input** and **Other input**. For example, if the Mac is on DP 1 and the Windows PC on HDMI 1, save **DP 1 → HDMI 1** on the Mac and **HDMI 1 → DP 1** on Windows (local → other).
2. Open **Switch → LAN devices** on both computers. The device icons appear automatically under each computer’s system username. Click the other computer’s icon on either side. Compare the four digits shown on both screens, then confirm on both; the binding is saved on both computers. Unpair any old, one-sided binding before using this flow.
3. Use the app to switch. Only when the two apps confirm matching bindings does the departing computer preview the switch and the receiving computer show an animation after a successful DDC write. With only one installation, a missing or mismatched binding, or an offline peer, the app still attempts the DDC switch without animations or a new device status.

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
- 🔄 **可选局域网绑定** — 将设备与输入口关联，显示最近切换目标，不依赖显示器回读。
- 🍏 支持 **Apple Silicon / Intel macOS** 与 **Windows**。

### 工作原理

ScreenSwitch 通过显示器的 **DDC/CI**（Display Data Channel / Command Interface）协议读写 *Input Select* VCP 码。它内置了三个轻量原生桥：

- `m1ddc` — Apple Silicon macOS（ARM64）
- `intel-ddc` — Intel macOS（x86_64）
- `monitor.ps1` — Windows DXVA2 PowerShell 桥

首次使用时扫描显示器，选择两个输入源（例如台式机用 `DP 1`、笔记本用 `HDMI 1`），保存后即可通过托盘图标或全局快捷键切换。

### 可选：绑定两台电脑

1. 在同一局域网的两台电脑上安装此版本，分别选择共享的显示器并保存**本机输入源**和**对端输入源**。例如 Mac 接 DP 1、Windows 接 HDMI 1：Mac 保存 **DP 1 → HDMI 1**，Windows 保存 **HDMI 1 → DP 1**（本机 → 对端）。
2. 在两台电脑上打开 **切换 → 局域网设备**。应用会自动扫描，并在设备图标下显示系统用户名。在任意一端点对方的设备图标，核对两边出现的 4 位数字；一致时在两台电脑上都点确认，应用会分别保存绑定。如果有旧版留下的单边绑定，请先解除。
3. 通过应用切换时，只有双方确认互绑且输入口匹配，离开端才会在切换前预告，进入端才会在 DDC 写入成功后显示动画。单机、未互绑、端口不匹配或对端离线时，仍会尝试发送 DDC 切换指令，但不播动画、不显示本次切换的设备状态。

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
3. 扫描显示器并配置两个输入源。选择「自定义…」即可填写十进制（如 `17`）或十六进制（如 `0x11`）输入源代码，以及可选的显示名称。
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
