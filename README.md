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

在 Mac 上，不用打开主窗口就能换画面。点开菜单栏里的 ScreenSwitch，两台电脑的名称和输入源一目了然，选中想用的那台即可切换。顶部的开关只控制本机的切换快捷键，开关状态会保留到下次启动。需要调整设置时，点底部的齿轮即可打开设置。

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
3. 两端选择同一台显示器，各自保存**本机接的端口**。例如 Mac 选 DP 1，Windows 选 HDMI 1。也可以选 <strong>自定义…</strong> 添加自己的输入源和名称。
4. 按 **Ctrl + Shift + →** 或点击设备图标切换。屏幕上的动画会标出要切到哪台电脑。

<img src="assets/readme/zh/lan-discovery.gif" width="100%" alt="局域网发现动图：MacBook 周围的雷达波纹不断扩散，随后出现 Windows PC">

绑定后，已连接的两台电脑一目了然。

<img src="assets/readme/zh/lan-overview.webp" width="100%" alt="绑定后的 ScreenSwitch 输入切换页：本机输入选择 DP 1，绿色连接线和在线状态标记已绑定的 Windows PC">

## 启动和唤醒

- **唤醒时画面跟着键鼠**：两端完成配对和输入源设置后，在 ScreenSwitch 启动或系统唤醒后的 30 秒内，移动鼠标或按键。收到本机键鼠活动的电脑会尝试切回自己的输入源一次。如果你把蓝牙键鼠或 USB 切换器切到了另一台电脑，依据的是实际收到操作的系统，不是原来的键鼠共享角色。macOS 需在 **权限与安全** 中允许 ScreenSwitch 的 **输入监控**。
- **平时不自动跟随**：这次同步会结束旧的键鼠共享会话。此后仍按快捷键或点击设备主动切换；普通键鼠活动和 Deskflow 转发的输入不会触发切屏。切换方向按保存的切换记录判断，不读取显示器报告的输入源。
- **切向休眠设备**：如果对端在线且系统报告显示输出已休眠，会先显示「正在唤醒显示器…」，再播放切屏动画；如果对端处于彻底休眠或离线状态且已在 **设置 → 远程唤醒 (Wake-on-LAN)** 开启（Windows 与 macOS 均默认开启），发起端根据已同步缓存的开关状态和网卡地址先显示「正在远程唤醒设备…」，发送 Wake-on-LAN Magic Packet 并验证对端恢复与 Deskflow 就绪后再切换画面，唤醒失败则保持当前画面与键鼠路由不变；若对端未同步可用的唤醒能力，会短时显示「正在连接对端设备…」后明确提示无法切换。该功能需主板/网卡支持网络唤醒，macOS 需在系统设置开启「唤醒以供网络访问」。

## 设备间共享

<img src="assets/readme/zh/sharing.webp" width="100%" alt="设备间共享设置：键鼠共享、macOS 鼠标滚轮反向和剪切板共享开启，显示文件粘贴进度提示，诊断模式关闭">

- **键鼠共享**：画面切到哪台电脑，就用手头的键盘和鼠标操作哪台。
- **剪切板共享**：在一台电脑上复制或剪切文字、网页/截图图片、本地文件或整个文件夹，到另一台电脑通过右键「粘贴」或按 **⌘V** / **Ctrl+V** 即可粘贴。网页与截图图片支持直接粘贴进聊天框、文档或文件夹；图片、文件与文件夹均在触发粘贴时才按需传输，剪切的源文件在对端完成粘贴后自动删除；macOS 端完成一次剪切板共享并收到对端接收确认时，会在菜单栏托盘播放绿勾完成动画。
- 两项功能都可以在 **设置 → 设备间共享** 独立打开或关闭，设置会同步给已绑定的设备。
- **Mac 鼠标滚轮**：开启键鼠共享后，可在「设置 → 设备间共享」修改默认开启的鼠标滚轮反向。它会在 Mac 与 Windows 双向共享键鼠时反转鼠标滚轮方向，不影响触控板滚动。
- **Mac 键位映射**：开启键鼠共享后，可在 macOS 端「设置 → 设备间共享」修改默认开启的按键映射。当 Mac 向 Windows 共享键鼠时，默认将 `Command(⌘)` 映射为 `Ctrl`、`Control(⌃)` 映射为 `Win`、`Option(⌥)` 映射为 `Alt`，并支持在映射表中自定义各修饰键及 `Delete(⌫)`（`Backspace` / `Delete`），不影响 Mac 本机输入。

## 软件更新

打开软件面板时会自动检查一次新版本，有可用更新时会在侧栏 **关于** 菜单项显示红点提醒；也可随时进入 **关于 → 软件更新** 查看当前版本与更新说明并安装。

<img src="assets/readme/zh/about.webp" width="100%" alt="ScreenSwitch 关于页面和软件更新信息">

## 权限

在侧栏打开 **权限与安全**，按引导完成待授权项目。macOS 上会引导允许 ScreenSwitch 辅助功能、内置 Deskflow 辅助功能以及 ScreenSwitch 的 **输入监控**；开启远程唤醒时还会检查 **唤醒以供网络访问**，并可直接跳转到系统电池/能源选项设置；授权完成后引导会自动收起，若系统要求重新打开应用，会回到权限页。

macOS 开启系统防火墙时，可在 **权限与安全** 中放行 ScreenSwitch 和内置 Deskflow。防火墙关闭时无需授权；如果系统开启了「阻止所有传入连接」，请先检查该设置。

Windows 上，切屏前请在 **权限与安全** 完成两项授权：

- **Deskflow 防火墙**：点击 **授权**，让内置 Deskflow 短暂监听以弹出 **允许访问**（未弹窗时可通过「打开 Windows 防火墙设置」手动放行 `%APPDATA%\com.screenswitch.desktop\input-engine\runtime-windows\runtime\deskflow-core.exe`）。
- **登录界面与高权限控制服务**：点击 **授权** 安装受保护的 Windows 服务（`ScreenSwitchInputService`），用于以系统辅助功能令牌运行内置 Deskflow，使 macOS / 对端键鼠共享在 Windows 锁屏、用户登录界面、UAC 弹窗及管理员窗口中继续保持控制与稳定连接；首次授权后，后续已签名版本更新时会自动校验并升级该服务，无需重复授权。

## 从源码构建

需要 Rust stable、Node.js 22.13+、pnpm 11.8+（推荐 `corepack enable`），以及对应平台的原生工具链（macOS：Xcode（Swift 6.2+）、CMake、Ninja、Qt 6.8.3；Windows：Visual Studio 2022 C++、CMake、Ninja、Strawberry Perl、Qt 6.8.3 MSVC 2022 x64）。完整的环境准备、签名配置与常见问题见 [开发指南](docs/DEVELOPMENT.md)。

```sh
pnpm install --frozen-lockfile

# macOS（通用版）
pnpm prepare:engine:universal   # 首次或引擎相关文件变更后执行
pnpm pack:mac:universal         # 产物：src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app

# Windows x64（在 x64 Visual Studio 开发者 PowerShell 中）
pnpm prepare:engine
pnpm pack:win                   # 产物：src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe
```

引擎准备会下载并校验固定版本的 Deskflow 源码，自动应用 [`scripts/engine/patch.mjs`](scripts/engine/patch.mjs) 后编译随 App 打包的引擎，无需另行安装 Deskflow。

- 架构说明：[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- 发布流程：[docs/RELEASING.md](docs/RELEASING.md)
- 贡献约定（人与 AI 共用）：[AGENTS.md](AGENTS.md)

## 致谢

- [deskflow-ddc](https://github.com/Fantasy1316/deskflow-ddc) — DDC/CI 输入切换方案参考。
- [Deskflow](https://github.com/deskflow/deskflow) — 内置的键鼠共享引擎，基于固定的上游版本和 ScreenSwitch 补丁构建。
- [m1ddc](https://github.com/waydabber/m1ddc) — Apple Silicon DDC/CI 辅助程序。
- [MonitorControl](https://github.com/MonitorControl/MonitorControl) — [Intel macOS DDC 桥](src-tauri/resources/vendor/intel-ddc/README.md)的实现参考。
- [PermissionFlow](https://github.com/jaywcjlove/PermissionFlow) — macOS 原生授权引导。
- [Mos](https://github.com/Caldis/Mos) 与 [Scroll Reverser](https://github.com/pilotmoon/Scroll-Reverser) — macOS 滚动行为参考。
- [Tauri](https://github.com/tauri-apps/tauri)、[React](https://github.com/facebook/react) 与 [Vite](https://github.com/vitejs/vite) — 应用外壳、界面与前端构建工具。

ScreenSwitch 采用 [MIT 许可证](LICENSE)。随包组件保留各自的许可证，详见与构建产物一同分发的许可说明及对应源码。
