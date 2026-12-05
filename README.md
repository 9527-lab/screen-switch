# ScreenSwitch

**ScreenSwitch** is a minimal, tray-only desktop app that switches a single monitor between two computers using **DDC/CI**. It is designed for people who share one display between two machines (for example a desktop and a laptop) and want a fast, keyboard-driven way to flip the input without reaching for the monitor's OSD buttons.

> One display · two computers · one-click input switching.

---

## English

### Features

- 🖥️ **DDC/CI input switching** — switch a monitor's input source in software, no extra hardware or KVM needed.
- 🚀 **Silent, tray-only launch** — the app lives in the macOS menu bar / Windows system tray; the settings window opens only when you ask for it.
- ⌨️ **Global shortcut** — default `Command + Shift + Right Arrow` (macOS) / `Ctrl + Shift + Right Arrow` (Windows); fully rebindable.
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

1. Run compatible versions of ScreenSwitch on both computers on the same local network. Open **Switch → LAN devices**, select the other computer, and wait for the receiving computer to accept. No code is entered or compared; accept only requests from a device you recognize. You can pair before choosing any input. Existing mutual bindings are retained when both computers upgrade, but the older LAN protocol cannot switch with this version.
2. On each computer, select the shared display and save **only the input this computer is connected to** (for example, DP 1 on the Mac, HDMI 1 on Windows). Choose **Custom…** to enter a decimal (`17`) or hexadecimal (`0x11`) code and an optional label.
3. Click a device icon under **LAN Devices**, or use the tray or global shortcut. ScreenSwitch checks the paired computer and its saved input before issuing a monitor command. If either input is missing, the app identifies which computer to configure without switching the monitor. Saving an input does not require pairing again. An unavailable peer or conflicting inputs also block switching.

The LAN panel always shows the paired device, even if discovery no longer sees it. A green line means the paired app responded recently; a red one means it is offline. Use the separate **Unpair** button to unpair. If it is offline, the local change is saved and retried until the other app acknowledges it. Update both devices to the same version for presence and synchronized unpairing.

After a successful DDC write, the computer whose video is **not** selected forwards its physical keyboard and mouse through the bundled Deskflow engine. The selected computer’s own keyboard and mouse still work natively. If the engine cannot establish the route, video remains switched and ScreenSwitch reports that only local input is available. The keyboard/mouse and plain-text clipboard switches are independent and default to on; a change on either paired computer updates the other, including after it reconnects. Diagnostics still require consent on both computers.

**Clipboard files:** Update both paired devices and turn on **Clipboard sharing** under **Settings → Device sharing**. Copy regular files in Finder or Explorer, open the destination folder on the other device, and press **⌘V** or **Ctrl+V** there. Copy sends only a file-list manifest (name, size and opaque transfer ID); the paired encrypted connection streams file contents only when you paste. ScreenSwitch then puts native file references (macOS pasteboard file URLs or Windows `CF_HDROP`) on the clipboard, so Finder or Explorer handles the actual paste and any naming conflicts. If the download takes longer or focus changes, wait for the ready message and press Paste again. Only the Finder/Explorer keyboard shortcut starts a download in this version; menu Paste and folders are not supported. Up to 32 regular files and 20 GiB per paste. On macOS, give **ScreenSwitch** Accessibility and Input Monitoring permission to receive file pastes. For keyboard/mouse forwarding from a Mac, give the bundled **Deskflow.app** Accessibility permission separately.

**Permissions:** The sidebar shows permissions that aren’t enabled or couldn’t be verified. Select an item for authorization instructions. On macOS, the [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) panel opens next to System Settings. Drag the bundled Deskflow.app or ScreenSwitch.app from the panel into the Accessibility or Input Monitoring list and enable it. Ready items disappear from the sidebar; **Settings → Permissions & Security → View permissions** is always available. On macOS 15+, the first explicit Local Network check may show the system prompt. On Windows, select **Allow Private network access** and approve the Windows administrator prompt. It adds inbound rules for the selected executable and required ports, restricted to **Private** networks and the local subnet. ScreenSwitch discovery (UDP) and sharing (TCP) may ask separately. You can still open firewall settings manually if administrator or organization policy requires it. Firewall checks report what Windows can confirm about the apps’ ports; they don’t prove the other device can connect. When macOS asks to quit and reopen ScreenSwitch, the app returns to the permissions page and checks again. The first move from an ad-hoc build to a consistently signed build may require removing the old entries and authorizing the new apps once.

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

Prerequisites: [Rust](https://rustup.rs/), [Node.js ≥ 22.13](https://nodejs.org/) (recommended via [`n`](https://github.com/tj/n)), [pnpm](https://pnpm.io/), and the platform build tools (Xcode with Swift 6.2 or later on macOS, to build the pinned PermissionFlow dependency). The bundled Deskflow engine is compiled from the pinned upstream source, so macOS builds additionally require **Qt 6.8.3** (`qmake` must resolve to the Qt 6.8.3 macOS build).

```bash
# 1. install frontend dependencies
pnpm install --frozen-lockfile

# 2. compile the Deskflow engine + native DDC helpers (macOS, universal)
pnpm prepare:engine:universal

# 3. build the universal (Apple Silicon + Intel) app bundle
pnpm pack:mac:universal
```

Per-architecture builds use `pnpm prepare:engine -- --arch arm64` (or `x64`) followed by `pnpm pack:mac`; on Windows x64, open an x64 Visual Studio Developer PowerShell with MSVC, CMake, Ninja and Strawberry Perl available. Install the Qt **6.8.3 MSVC 2022 x64** SDK and set `$env:SCREENSWITCH_QT_WIN` to its directory. Run `pnpm install --frozen-lockfile` then `pnpm pack:win`. This builds the patched Deskflow core and bundles it and the local frontend; no Vite server is needed after installation. Use `pnpm tauri dev` only for development.

Development mode:

```bash
pnpm tauri dev
```

The release artifacts are written to `src-tauri/target/universal-apple-darwin/release/bundle/` (universal) or `src-tauri/target/release/bundle/` (single-arch).

When upgrading from a build with the old executable name, re-enable **Launch silently at login** (turn it off first if it still appears enabled), so the system uses the new `ScreenSwitch` path. On Windows, use **Permissions & Security** to allow private network access again if needed; firewall rules are tied to the executable path. The app data and pairing identity are unchanged.

### macOS signing and privacy permissions

macOS ties Accessibility and Input Monitoring grants to the app's code-signing requirement. Ad-hoc builds use a build-specific hash and are only for development. For stable local upgrades, use the same valid Apple Development signing identity for both ScreenSwitch and Deskflow. Run `security find-identity -v -p codesigning`, then configure this checkout once with `git config --local screenswitch.macos-signing-identity <certificate-fingerprint>`. `APPLE_SIGNING_IDENTITY` can override that choice. Keep upgrading the same installed `ScreenSwitch.app` instead of alternating between a development build and a release build. Deskflow now updates in place at a fixed application-data path; you may need to add it again when migrating from the old versioned path.

For public releases, import a **Developer ID Application** certificate and its private key into the build keychain. Set `APPLE_SIGNING_IDENTITY`, `APPLE_TEAM_ID`, `APPLE_ID` and `APPLE_PASSWORD` (an app-specific password supplied as a CI secret), then run `pnpm pack:mac:release`. The packager signs both apps, notarizes and staples Deskflow before archiving it, and validates the notarized ScreenSwitch bundle. GitHub tag builds using `pnpm pack:mac:universal` enforce the same checks; configure the workflow to import the key and pass the signing and notarization variables before tagging. Do not commit certificates, passwords or private keys. Keep the same signing team and bundle identifiers for subsequent public releases.

### GitHub releases

When `.github/workflows/release.yml` is installed in the repository, push a new version tag matching `src-tauri/tauri.conf.json` (for example, `v0.1.0`) to run it. It builds the macOS universal ZIP and the Windows x64 NSIS installer, then publishes them with SHA-256 checksums and platform-matching Deskflow source archives. Manual runs build and upload Actions artifacts without publishing a release. Do not commit the binaries to the source tree.

The application downloads include the Deskflow runtime and license notices, not the large source archives. Keep the corresponding `*-deskflow-sources.tar.gz` available alongside each binary when redistributing it.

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
- ⌨️ **全局快捷键** — 默认 `Command + Shift + 右方向键`（macOS）/ `Ctrl + Shift + 右方向键`（Windows），可自由重新录制。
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

1. 在同一局域网内的两台电脑上运行兼容版本的 ScreenSwitch，打开 **切换 → 局域网设备**，选择对端设备，等待对方点击「接受」，无需配对码。只接受自己认识的设备发来的请求。可以先绑定，不必先设置信号源。两端升级后会保留已有的双向绑定；旧版局域网协议不能与新版互切。
2. 两台电脑分别选择共享的显示器，只保存**本机实际连接的输入端口**（例如 Mac 填 DP 1、Windows 填 HDMI 1）。选择「自定义…」可填写十进制（如 `17`）或十六进制（如 `0x11`）代码及可选名称。
3. 点击**局域网设备**中的设备图标，或通过托盘、全局快捷键切换。ScreenSwitch 会先检查绑定设备和两端保存的输入源。缺少信号源时会提示在哪台电脑配置，不会发送显示器切换指令；补好后不必重新绑定。对端不在线或端口冲突也不会切换。

局域网面板会一直显示已绑定设备，不依赖扫描结果。绿线表示对端最近有应答，红线表示离线。点击独立的「解除绑定」按钮可解绑；对端离线时，本机会保存解除操作并持续重试，直到对端完成解除并确认。在线状态和同步解绑要求两端更新到同一版本。

DDC 写入成功后，由**没在显示画面的电脑**把物理键鼠通过内置 Deskflow 转发给当前画面的电脑。当前画面那台电脑自己的键鼠仍由系统直接处理。共享连接失败时保留画面切换结果，并提示使用当前画面那台电脑的键鼠。键鼠和纯文本剪切板开关相互独立、默认开启；配对后任一端改动都会同步到对端，对端离线时在重连后同步。诊断仍需两端分别开启。

**剪切板文件：** 两台已绑定设备都更新后，在「设置 → 设备间共享」开启「共享剪切板」。在 Finder 或资源管理器复制普通文件，到另一台设备打开目标文件夹，按 **⌘V** 或 **Ctrl+V**。复制时只发文件名、大小和不透明的传输 ID，粘贴时才通过配对加密连接传文件内容。下载完成后，ScreenSwitch 把原生文件引用（macOS 剪切板文件 URL 或 Windows `CF_HDROP`）写入系统剪切板，实际粘贴和重名处理交给 Finder 或资源管理器。如果下载较慢或焦点已切换，看到就绪提示后再按一次粘贴。本版只支持用 Finder／资源管理器的快捷键发起下载，不支持菜单粘贴或文件夹；每次最多 32 个普通文件、共 20 GiB。Mac 接收文件粘贴需要给 **ScreenSwitch** 开启「辅助功能」和「输入监控」；Mac 向外转发键鼠，则要另外给内置 **Deskflow.app** 开启「辅助功能」。

**权限与安全：** 左侧边栏只显示未开启或待确认的权限。点击项目进入授权引导。macOS 通过 [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) 打开原生拖拽浮窗，将内置的 Deskflow.app 或 ScreenSwitch.app 拖到「辅助功能」或「输入监控」列表后开启。已确认就绪的项目会从侧栏消失，仍可从「设置 → 权限与安全 → 查看权限」进入。macOS 15 及以上首次主动检查「本地网络」时可能出现系统提示。Windows 点击「允许专用网络访问」后，由 Windows 请求管理员确认，只给选中的程序和所需端口添加来自本地子网的「专用」网络入站规则。ScreenSwitch 的发现（UDP）与共享（TCP）可能分别确认。如果组织策略不允许，可打开防火墙设置检查；防火墙检查不能代替实际连通性验证。macOS 提示「退出并重新打开」时，ScreenSwitch 会在重开后返回权限页并复查。从临时签名迁移到固定签名时，可能需要移除旧条目并重新授权一次。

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

前置依赖：[Rust](https://rustup.rs/)、[Node.js ≥ 22.13](https://nodejs.org/)（推荐使用 [`n`](https://github.com/tj/n) 管理）、[pnpm](https://pnpm.io/)，以及对应平台的构建工具（macOS 需要带 Swift 6.2 或更高版本的 Xcode，用于构建固定版本的 PermissionFlow）。内置的 Deskflow 引擎从锁定版本的官方源码编译，因此 macOS 构建还需要 **Qt 6.8.3**（`qmake` 必须指向 Qt 6.8.3 的 macOS 构建）。

```bash
# 1. 安装前端依赖
pnpm install --frozen-lockfile

# 2. 编译 Deskflow 引擎和原生 DDC 桥（macOS，通用二进制）
pnpm prepare:engine:universal

# 3. 构建 Apple Silicon + Intel 通用应用包
pnpm pack:mac:universal
```

单架构构建使用 `pnpm prepare:engine -- --arch arm64`（或 `x64`），然后执行 `pnpm pack:mac`；在 Windows x64 上，打开 Visual Studio x64 开发者 PowerShell，确保可用 MSVC、CMake、Ninja 和 Strawberry Perl。安装 Qt **6.8.3 MSVC 2022 x64**，将 `$env:SCREENSWITCH_QT_WIN` 设为该 SDK 目录，再运行 `pnpm install --frozen-lockfile` 和 `pnpm pack:win`。安装包内置从锁定源码构建的 Deskflow Core 和前端页面，安装后不需要启动 Vite 服务。`pnpm tauri dev` 仅用于开发。

开发模式：

```bash
pnpm tauri dev
```

产物位于 `src-tauri/target/universal-apple-darwin/release/bundle/`（通用二进制）或 `src-tauri/target/release/bundle/`（单架构）。

从使用旧程序文件名的版本升级时，如果之前启用了「登录时静默自启动」，请重新开启（若仍显示开启，先关闭），让系统使用新的 `ScreenSwitch` 程序路径。Windows 防火墙规则按程序路径匹配；如果局域网功能受阻，可在「权限与安全」中重新允许专用网络访问。应用数据与配对身份不变。

### macOS 签名与权限

macOS 用代码签名要求识别获得辅助功能和输入监控授权的应用。临时签名依赖每次构建的哈希，只适合开发。若希望本地升级保留权限，请给 ScreenSwitch 和 Deskflow 持续使用同一 Apple Development 签名身份。运行 `security find-identity -v -p codesigning`，再通过 `git config --local screenswitch.macos-signing-identity <证书指纹>` 为当前项目配置一次；也可用环境变量 `APPLE_SIGNING_IDENTITY` 覆盖。升级时覆盖同一位置的 `ScreenSwitch.app`，不要混用开发版与正式版。Deskflow 现在会在应用数据目录中的固定位置原地更新；从旧版按归档哈希分目录的方式迁移时，可能需要重新添加一次。

公开发布需要将 **Developer ID Application** 证书及其私钥导入构建机的钥匙串。配置 `APPLE_SIGNING_IDENTITY`、`APPLE_TEAM_ID`、`APPLE_ID` 和 `APPLE_PASSWORD`（Apple 专用密码，应通过 CI Secrets 提供）后运行 `pnpm pack:mac:release`。打包器会签名两个应用，先公证并装订 Deskflow 再归档，最后验证 ScreenSwitch 的公证。GitHub 标签构建使用 `pnpm pack:mac:universal` 时也必须通过同样的检查；打标签前应在工作流配置证书导入和上述变量。不要提交证书、密码或私钥，后续发行版请保持相同的签名团队和 Bundle ID。

### GitHub 发布

仓库启用 `.github/workflows/release.yml` 后，推送与 `src-tauri/tauri.conf.json` 匹配的新版本标签（如 `v0.1.0`）会触发发布流程。流程构建 macOS 通用 ZIP 和 Windows x64 NSIS 安装包，并将它们连同 SHA-256 校验值、各平台对应的 Deskflow 源码归档一起发布。手动运行只生成 Actions 构建产物，不发布 Release。不要把二进制提交到源码分支。

应用下载包只包含 Deskflow 运行时和许可证，不包含大型源码归档。再分发时请将相应的 `*-deskflow-sources.tar.gz` 放在二进制包旁边供下载。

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

### 双端诊断与联测

从「设置 → 设备间共享」开启诊断模式（默认关闭，无需安装不同版本）。两端同时开启后，可点击「获取对端日志」，通过已配对设备的加密连接读取最近一段日志。按 UTC 日期轮转的本机日志名为 `screenswitch.jsonl.*`，最多保留七个日志文件。两端可用同一 `transition` ID 关联一次切换；`ddc_write_returned_ok` 仅表示写入返回成功，不代表读取确认。诊断不记录按键、剪切板内容、私钥或引擎原始输出。

1. 两端安装同一提交。已准备好与目标架构匹配的运行时后，可以直接用 `pnpm pack:mac --target aarch64-apple-darwin -- --locked`（Apple Silicon）或 `pnpm pack:mac:universal`（通用版）重新打包应用。只有首次构建、切换架构，或 Deskflow 源码版本／补丁／依赖变化时，才需重新准备运行时。先配对，再分别保存各自实际接入的显示器输入。
2. 打开侧栏的「权限与安全」，或从「设置 → 权限与安全 → 查看权限」进入。按引导允许本地网络访问，并给内置 `Deskflow.app` 开启辅助功能。如已运行其他 Deskflow Core，请先手动退出它。
3. 切到 Mac 后，分别用 Mac 和 Windows 的键鼠操作 Mac；切到 Windows 后，分别用 Windows 和 Mac 的键鼠操作 Windows。两台电脑都要分别作为切换的发起方。使用空白窗口和无敏感内容的测试文本验证。画面未跟随时，可以通过显示器输入菜单手动切回，也可在当前物理键盘上按 Control+Alt/Option+Shift+F12 请求收回键鼠。

本机网络使用 UDP/TCP `48219`（发现和切换协商）、TCP `48220`（Deskflow 双端证书认证）及 TCP `48221`（加密的诊断和剪切板）。只对可信专用局域网放行；不要在路由器转发端口或关闭整套防火墙。
