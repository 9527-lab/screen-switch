<p align="center">
  <img src="src-tauri/icons/icon.png" width="112" alt="ScreenSwitch">
</p>

<h1 align="center">ScreenSwitch</h1>

<p align="center"><strong>一台显示器，两台电脑。一键切换画面，共享键鼠和剪贴板。</strong></p>

<p align="center">简体中文 · <a href="README.en.md">English</a></p>

Mac 写代码，Windows 跑游戏或测试？把它们接到同一台显示器，按 **Ctrl + Shift + →** 就能切换信号源。开启键鼠共享后，手不用离开原来的键盘和鼠标，继续操作屏幕上那台电脑。

[查看安装包](https://github.com/9527-lab/screen-switch/releases) · [快速上手](#快速上手) · [从源码构建](#从源码构建) · [更新日志](CHANGELOG.md)

<img src="assets/readme/zh/switch.gif" width="100%" alt="屏幕切换演示：高亮从左侧 MacBook 移到右侧 Windows PC">

## 为什么用 ScreenSwitch？

- **一键换画面**：按快捷键或点击设备图标，不用伸手按显示器按钮。
- **自动找到附近设备**：点选设备，对方接受就能绑定，不用填 IP 或配对码。
- **键鼠跟着画面走**：切到另一台电脑，手头的键盘和鼠标不用换。
- **文字和文件都能跨电脑粘贴**：大文件在你粘贴时才开始传输。

## 菜单栏快捷切换

在 Mac 上，不用打开主窗口就能换画面。点开菜单栏里的 ScreenSwitch，两台电脑的名称和输入源一目了然，选中想用的那台即可切换。想临时停用切换快捷键，拨一下顶部的开关；需要调整设置时，点底部的齿轮就能进去。

<img src="assets/readme/zh/macos-tray.webp" width="100%" alt="ScreenSwitch macOS 菜单栏面板，显示两个输入源、快捷键开关、设置和退出按钮">

## 安装

从 [GitHub Releases](https://github.com/9527-lab/screen-switch/releases) 查看对应版本：macOS 选通用版 App 归档，Windows 选 x64 安装包。若没有适用的安装包，请[从源码构建](#从源码构建)。

macOS：解压后把 `ScreenSwitch.app` 移到「应用程序」。首次打开若因未公证而被拦截，请先确认是从上述官方仓库下载的，再到 **系统设置 → 隐私与安全性** 点击 **仍要打开**。无需关闭系统安全检查。

## 使用条件

- 两台电脑连到同一台显示器，并在同一个可信局域网运行相同版本的 ScreenSwitch。
- 支持 macOS 14 及以上（Apple Silicon 或 Intel）和 Windows x64。
- **显示器需要支持 DDC/CI 输入切换**：ScreenSwitch 通过 DDC/CI（VESA 显示控制标准）切换显示器输入源。大多数带 DP / HDMI 输入的中端及以上显示器都支持。

### 如何判断显示器是否支持 DDC/CI

1. **看显示器菜单**：打开显示器自带的 OSD 菜单，在「设置 / 系统 / 其他」里找 `DDC/CI` 选项。能找到就说明支持，请把它设为「开 / 启用」。
2. **查说明书或官网**：在说明书、包装盒或官网规格页里搜 `DDC/CI`。
3. **在线查型号**：在 [DisplaySpecifications](https://www.displayspecifications.com/) 搜索你的显示器型号，规格页的 Feature 一栏通常会标注 DDC/CI 支持情况。

## 快速上手

1. 两台电脑都打开 ScreenSwitch 的 **切换 → 局域网设备**。
2. 点击发现的设备，请对方接受绑定。
3. 两端选择同一台显示器，各自保存**本机接的端口**。例如 Mac 选 DP 1，Windows 选 HDMI 1。也可以选**自定义…**添加自己的输入源和名称。
4. 按 **Ctrl + Shift + →** 或点击设备图标切换。屏幕上的动画会标出要切到哪台电脑。

<img src="assets/readme/zh/lan-discovery.gif" width="100%" alt="局域网发现动图：MacBook 周围的雷达波纹不断扩散，随后出现 Windows PC">

绑定后，已连接的两台电脑一目了然。

<img src="assets/readme/zh/lan-overview.webp" width="100%" alt="绑定后的 ScreenSwitch 输入切换页：本机输入选择 DP 1，绿色连接线和在线状态标记已绑定的 Windows PC">

## 设备间共享

<img src="assets/readme/zh/sharing.webp" width="100%" alt="设备间共享设置：键鼠共享、macOS 鼠标滚轮反向和剪切板共享开启，显示文件粘贴进度提示，诊断模式关闭">

- **键鼠共享**：画面切到哪台电脑，就用手头的键盘和鼠标操作哪台。
- **剪切板共享**：在一台电脑上复制文字、网页/聊天框图片或本地文件，到另一台电脑按 **⌘V** 或 **Ctrl+V** 即可粘贴到聊天框、文档或文件夹。大文件只在粘贴时传输，接收端会显示进度并在完成后自动粘贴。
- 两项功能都可以在 **设置 → 设备间共享** 独立打开或关闭，设置会同步给已绑定的设备。
- **Mac 鼠标滚轮：**开启键鼠共享后，可在「设置 → 设备间共享」修改默认开启的滚轮反向。它会在 Mac 与 Windows 双向共享键鼠时同步反转接收端滚轮，兼容 macOS 自然滚动与 Scroll Reverser 等工具。

## 软件更新

在侧栏打开 **关于 → 软件更新**，查看当前版本、检查更新并选择何时安装。

<img src="assets/readme/zh/about.webp" width="100%" alt="ScreenSwitch 关于页面和软件更新信息">

## 权限

在侧栏打开 **权限与安全**，按引导完成待授权项目。macOS 授权完成后，引导会自动收起；若系统要求重新打开应用，会回到权限页。

macOS 开启系统防火墙时，可在 **权限与安全** 中放行 ScreenSwitch 和内置 Deskflow。防火墙关闭时无需授权；如果系统开启了「阻止所有传入连接」，请先检查该设置。

Windows 上，切屏前在 **权限与安全 → Deskflow 防火墙** 点击 **授权**。内置 Deskflow 会短暂监听，尝试让 Windows 弹出 **允许访问**；此时不会切屏，也不会启动键鼠共享会话。是否弹窗由 Windows 决定；关闭后可能不会再弹。若未检测到授权，点击 **打开 Windows 防火墙设置**，在系统的「允许应用通过防火墙」里为内置 Deskflow 勾选当前使用的网络类型。如果列表中没有 Deskflow，可浏览到 `%APPDATA%\com.screenswitch.desktop\input-engine\runtime-windows\runtime\deskflow-core.exe`。无需更改网络类型，正常升级也会保留已授权的程序路径。

## 从源码构建

安装稳定版 [Rust](https://rustup.rs/)、[Node.js](https://nodejs.org/) 22.13 或以上、[pnpm](https://pnpm.io/) 11.8 或以上（仓库锁定了包管理器版本）。在项目根目录运行 `pnpm install --frozen-lockfile`。

在 macOS 和 Windows 上，引擎准备步骤会下载并校验固定版本的 Deskflow 源码，对构建目录中的副本自动应用 [`scripts/patch-engine.mjs`](scripts/patch-engine.mjs)，再编译随 ScreenSwitch 打包的引擎。无需安装 Deskflow、手动应用补丁或修改其他应用。

### macOS

安装带 Swift 6.2 或以上版本的 Xcode、CMake、Ninja 和 Qt **6.8.3** macOS SDK。将 Qt SDK 的 `bin` 目录加入 `PATH`，确保 `qmake -query QT_VERSION` 返回 `6.8.3`。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
pnpm prepare:engine:universal  # 准备双架构的 Deskflow 和 DDC 辅助程序
pnpm pack:mac:universal
```

产物位于 `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`。仅修改应用代码时可复用已准备好的运行时。首次构建，或拉取含有引擎源码、补丁、依赖或架构变更的分支后，请先运行 `pnpm prepare:engine:universal`；仅运行 `pnpm pack:mac:universal` 不会重编引擎。仅构建 Apple Silicon 版可运行 `pnpm prepare:engine -- --arch arm64`，再运行 `pnpm pack:mac --target aarch64-apple-darwin`。仅构建 Intel 版时分别使用 `x64` 和 `x86_64-apple-darwin`。

本地打包必须使用稳定的 macOS 代码签名身份：在仓库外设置 `APPLE_SIGNING_IDENTITY`，或通过 `git config --local screenswitch.macos-signing-identity <证书指纹>` 指定 Keychain 中已有的证书。脚本会让 ScreenSwitch 和内置 Deskflow 使用同一身份；缺少稳定身份时会停止打包。请始终覆盖同一安装位置的 App，后续应用内更新会沿用签名，辅助功能、输入监控和防火墙授权不会因普通升级再次丢失。若从旧的临时签名版本首次迁移，系统仍会要求最后一次重新授权；从稳定签名版本开始，后续更新会保留授权。发布包不做 Apple 公证时，首次从网络下载仍可能需要手动放行；这不影响应用独立验证 GitHub Releases 的更新包签名。

### Windows x64

打开装有 MSVC、CMake、Ninja 和 Strawberry Perl 的 x64 Visual Studio 开发者 PowerShell。安装 Qt **6.8.3 MSVC 2022 x64** SDK，将 `SCREENSWITCH_QT_WIN` 设为该 SDK 目录。

```powershell
rustup target add x86_64-pc-windows-msvc
pnpm pack:win
```

`pnpm pack:win` 已包含引擎准备步骤，无需单独运行。

安装包位于 `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe`，已内置原生引擎和前端，无需启动开发服务器。

### 开发

- 准备好原生运行时后，使用 `pnpm tauri dev` 启动开发版。可运行 `pnpm typecheck`、`pnpm test:input` 和 `cargo test --manifest-path src-tauri/Cargo.toml --locked` 执行检查。
- 不要将安装包、构建产物、签名密钥和本机配置提交到 Git。打包的依赖及对应源码见[随包源码声明](src-tauri/resources/SOURCES.txt)。
- `src/` 为 React／TypeScript 界面，`src-tauri/` 为 Rust 后端及引擎补丁，`native/` 和 `scripts/` 包含平台辅助程序与构建脚本。

## 致谢

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — DDC/CI 输入切换方案参考。
- [Deskflow](https://github.com/deskflow/deskflow) — 内置的键鼠共享引擎，基于固定的上游版本和 ScreenSwitch 补丁构建。
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI 辅助程序。
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — [Intel macOS DDC 桥](src-tauri/resources/vendor/intel-ddc/README.md)的实现参考。
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — macOS 原生授权引导。
- [Mos](https://github.com/Caldis/Mos) 与 [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — macOS 滚动行为参考。
- [Tauri](https://github.com/tauri-apps/tauri)、[React](https://github.com/facebook/react) 与 [Vite](https://github.com/vitejs/vite) — 应用外壳、界面与前端构建工具。

ScreenSwitch 采用 [MIT 许可证](LICENSE)。随包组件保留各自的许可证，详见与构建产物一同分发的许可说明及对应源码。
