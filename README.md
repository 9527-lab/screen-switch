# ScreenSwitch

简体中文 · [English](README.en.md)

**一块屏，两台电脑，一套键鼠。不用额外买 KVM。**

Mac 写代码，Windows 跑游戏或测试？把它们接到同一台显示器，按 **Ctrl + Shift + →** 就能切换信号源。开启键鼠共享后，手不用离开原来的键盘和鼠标，继续操作屏幕上那台电脑。

[查看安装包](https://github.com/9527-lab/deskflow/releases) · [快速上手](#快速上手) · [从源码构建](#从源码构建)

<p align="center">
  <img src="docs/media/switch.gif" width="640" alt="屏幕切换演示：从左侧 MacBook 的 DP 1 切到右侧 Windows PC 的 HDMI 1，切入后目标打勾，设备顺序保持不变">
  <br><em>切出有提示，切入有确认；发起绑定的设备在两端动画中始终位于左侧。</em>
</p>

## 为什么用 ScreenSwitch？

| 想做什么 | ScreenSwitch 怎么做 |
| --- | --- |
| **不再伸手按显示器按钮** | 用快捷键、菜单栏／托盘或设备图标切换 DDC/CI 输入源。切的是显示器自己的信号源，不是远程桌面串流。 |
| **不记 IP，也不用输配对码** | 在同一局域网自动发现设备，点设备图标，对方接受即可绑定。 |
| **画面换了，手不用换** | 当前画面电脑的键鼠照常工作；另一台电脑的键鼠由内置 Deskflow 转发过来。 |
| **复制文件不等于开始传文件** | 文本跨机复制粘贴；文件在复制时只同步清单，粘贴时才传内容。 |

## 安装

从 [GitHub Releases](https://github.com/9527-lab/deskflow/releases) 查看对应版本：macOS 选通用版 App 归档，Windows 选 x64 安装包。若没有对应平台或包含下述功能的版本，请[从源码构建](#从源码构建)。两端请使用相同版本。

## 使用条件

- 两台电脑位于同一个可信局域网，并运行同一版本的 ScreenSwitch。应用需要绑定设备才能切换；只在一端安装时，不会判断当前显示的是哪台电脑，也不显示切换动画。
- macOS 14 或以上（Apple Silicon 或 Intel），或 Windows x64。
- 显示器及接入的端口支持通过 DDC/CI 切换输入源。如有相应选项，请先在显示器菜单中开启 DDC/CI。不同显示器、转接器和扩展坞的支持情况可能不同。

## 快速上手

1. 在两台电脑上启动 ScreenSwitch，从 macOS 菜单栏或 Windows 系统托盘打开窗口，进入**切换 → 局域网设备**，保持面板打开以便自动发现。
2. 点击要绑定的设备，等待对方接受。不需要配对码，请只接受认识的设备。绑定后，即使停止扫描，设备也会保留在面板上；状态线表示对端近期是否应答。
3. 在两台电脑上分别扫描并选择同一台显示器，只保存**本机实际连接的端口**，例如 Mac 选 DP 1、Windows 选 HDMI 1。选择**自定义…**可填写十进制（如 `17`）或十六进制（如 `0x11`）的输入源代码，以及可选的显示名称。DDC/CI 协议通常保持自动检测即可。
4. 点击局域网面板中的设备，也可通过托盘菜单或快捷键切换。默认快捷键为 macOS **⌃⇧→**、Windows **Ctrl+Shift+→**，可在**设置 → 快捷键**中重新录制。

切出动画在原画面的电脑显示，切入动画在目标电脑显示。显示器切换信号时的黑屏阶段本身无法显示动画。**最近切换目标**仅表示最后一次 DDC/CI 写入成功所指向的目标，不代表已读到显示器当前输入；用显示器实体按钮改输入不会被应用检测到。

<img src="docs/media/lan-discovery.webp" width="552" alt="局域网设备自动发现：左侧是本机 MacBook 和雷达波纹，右侧是发现的 Windows PC">

<details>
<summary>查看绑定后的完整切换界面</summary>

<img src="docs/media/lan-overview.webp" width="760" alt="绑定后的 ScreenSwitch 输入切换页：本机输入选择 DP 1，绿色连接线和在线状态标记已绑定的 Windows PC">

</details>

## 设备间共享

<img src="docs/media/sharing.webp" width="552" alt="设备间共享设置：键鼠共享和剪切板共享分别开启，诊断模式关闭">

*截图和动画由 ScreenSwitch 界面使用示例设备渲染。*

- **键鼠共享**：画面切换后，未显示画面的电脑通过内置 Deskflow 转发键鼠；当前画面电脑的本地键鼠仍由系统直接处理。若转发连接失败，已完成的画面切换不会回滚，可使用当前画面电脑自己的键鼠。需要尝试收回键鼠时，可在物理键盘上按 **Ctrl+Alt/Option+Shift+F12**。
- **macOS 滚动工具**：Deskflow 转发到另一台电脑的滚动不一定遵循 Mos 或 Scroll Reverser 等工具的设置；Mac 从对端收到的合成滚动事件也可能被这些工具区别处理。如果出现滚动冲突，可以关闭键鼠共享，保留剪切板共享。
- **剪切板共享**：支持文本和普通文件。在 Finder 或资源管理器复制文件，到另一台电脑的目标文件夹按 **⌘V** 或 **Ctrl+V**。复制只同步文件名、大小和传输 ID，粘贴时才通过配对后的加密连接下载文件内容，由 Finder 或资源管理器完成实际粘贴。如出现下载就绪提示，再按一次粘贴。暂不支持通过菜单触发下载，也不支持文件夹；单次最多 **32 个普通文件、共 20 GiB**。

键鼠共享和剪切板共享相互独立、默认开启；可在**设置 → 设备间共享**修改，改动会同步给已绑定的对端。诊断模式默认关闭，两端需各自开启后才能获取对端日志。

## 权限与排障

- 从左侧栏打开**权限与安全**，也可通过**设置 → 权限与安全 → 查看权限**进入。侧栏只显示仍需处理的权限。
- **macOS**：macOS 15 或以上如提示「本地网络」，请允许访问。使用对应权限项的引导，给内置 **Deskflow.app** 授予「辅助功能」权限以使用键鼠共享。接收文件粘贴需要给 **ScreenSwitch.app** 授予「辅助功能」和「输入监控」。将应用拖入系统设置后，权限真正生效时，引导浮窗会自动收起；如果系统设置仍在前台，会返回已打开的 ScreenSwitch 权限页。如果 macOS 要求「退出并重新打开」，请先完成系统提示；重开后会返回权限页。
- **Windows**：点击**允许专用网络访问**并确认系统管理员提示。放行规则仅针对所需的程序和端口，且只允许专用网络中的本地子网访问。发现和共享可能需要分别确认。
- **找不到对端**：确认两端的局域网面板都已打开、位于同一 IPv4 局域网，并检查上述权限。发现与切换协商使用 UDP/TCP `48219`，Deskflow 使用 TCP `48220`，加密剪切板和诊断使用 TCP `48221`。请勿将这些端口暴露到互联网，也无需关闭防火墙。
- **画面已切换但键鼠不通**：确认两端版本一致，关闭其他正在运行的 Deskflow 实例，检查两端的权限。可在两端的**设置 → 设备间共享**开启诊断并获取对端日志，用 `transition` ID 对照同一次切换。`ddc_write_returned_ok` 只表示写入成功返回，不代表显示器已确认输入；诊断不记录按键或剪切板内容。
- **从旧程序文件名的版本升级**：如果曾开启登录自启动，请重新开启一次以更新路径。Windows 可能还需要为新路径重新授权专用网络访问。应用设置与配对身份不变。

## 从源码构建

安装稳定版 [Rust](https://rustup.rs/)、[Node.js](https://nodejs.org/) 22.13 或以上、[pnpm](https://pnpm.io/) 11.8 或以上（仓库锁定了包管理器版本）。在项目根目录运行 `pnpm install --frozen-lockfile`。

### macOS

安装带 Swift 6.2 或以上版本的 Xcode、CMake、Ninja 和 Qt **6.8.3** macOS SDK。将 Qt SDK 的 `bin` 目录加入 `PATH`，确保 `qmake -query QT_VERSION` 返回 `6.8.3`。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm prepare:engine:universal  # 准备双架构的 Deskflow 和 DDC 辅助程序
pnpm pack:mac:universal
```

产物位于 `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`。仅修改应用代码时可复用已准备好的运行时；引擎源码、补丁、依赖或架构有变化时请重新准备。仅构建 Apple Silicon 版可运行 `pnpm prepare:engine -- --arch arm64`，再运行 `pnpm pack:mac --target aarch64-apple-darwin`。仅构建 Intel 版时分别使用 `x64` 和 `x86_64-apple-darwin`。

本地反复打包时，在仓库外设置 `APPLE_SIGNING_IDENTITY`，或通过 `git config --local screenswitch.macos-signing-identity <证书指纹>` 指定签名。沿用同一签名身份，并覆盖同一安装位置的 App；使用临时签名则可能每次重编都需要重新授权。公开分发时使用 Developer ID Application 证书，在仓库外配置 `APPLE_SIGNING_IDENTITY`、`APPLE_TEAM_ID`、`APPLE_ID` 和 `APPLE_PASSWORD`，再运行 `pnpm pack:mac:release` 完成签名与公证。

### Windows x64

打开装有 MSVC、CMake、Ninja 和 Strawberry Perl 的 x64 Visual Studio 开发者 PowerShell。安装 Qt **6.8.3 MSVC 2022 x64** SDK，将 `SCREENSWITCH_QT_WIN` 设为该 SDK 目录。

```powershell
rustup target add x86_64-pc-windows-msvc
pnpm pack:win
```

安装包位于 `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe`，已内置原生引擎和前端，无需启动开发服务器。

### 开发与发布

- 准备好原生运行时后，使用 `pnpm tauri dev` 启动开发版。可运行 `pnpm typecheck`、`pnpm test:input` 和 `cargo test --manifest-path src-tauri/Cargo.toml --locked` 执行检查。
- 不要将安装包、构建产物、签名密钥和本机配置提交到 Git。发布 macOS 应用归档或 Windows NSIS 安装包时，请一并提供校验和、许可证以及对应的 `*-deskflow-sources.tar.gz`。详见[随包源码声明](src-tauri/resources/SOURCES.txt)。若使用 GitHub Actions，请先配置好 macOS 签名与公证再发布。
- `src/` 为 React／TypeScript 界面，`src-tauri/` 为 Rust 后端及引擎补丁，`native/` 和 `scripts/` 包含平台辅助程序与构建脚本。

## 致谢

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — DDC/CI 输入切换方案参考。
- [Deskflow](https://github.com/deskflow/deskflow) — 内置的键鼠共享引擎，基于固定的上游版本和 ScreenSwitch 补丁构建。
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI 辅助程序。
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — [Intel macOS DDC 桥](src-tauri/resources/vendor/intel-ddc/README.md)的实现参考。
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — macOS 原生授权引导。
- [Mos](https://github.com/Caldis/Mos) 与 [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — macOS 滚动兼容性参考。
- [Tauri](https://github.com/tauri-apps/tauri)、[React](https://github.com/facebook/react) 与 [Vite](https://github.com/vitejs/vite) — 应用外壳、界面与前端构建工具。

ScreenSwitch 采用 [MIT 许可证](LICENSE)。随包组件保留各自的许可证，详见与构建产物一同分发的许可说明及对应源码。
