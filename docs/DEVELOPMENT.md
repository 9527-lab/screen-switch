# 开发指南

本文面向第一次拉取仓库的开发者：从零准备环境、编译、调试和自检。架构见 [ARCHITECTURE.md](ARCHITECTURE.md)，发布见 [RELEASING.md](RELEASING.md)，协作约定见 [AGENTS.md](../AGENTS.md)。

## 1. 环境要求

| 组件         | 版本                                              | 用途                           |
| ------------ | ------------------------------------------------- | ------------------------------ |
| Rust         | stable（`rust-version` ≥ 1.77）                   | Tauri 后端                     |
| Node.js      | ≥ 22.13                                           | 前端与构建脚本                 |
| pnpm         | 11.8.0（`package.json` 的 `packageManager` 锁定） | 包管理；推荐 `corepack enable` |
| Qt           | **6.8.3**（macOS SDK / MSVC 2022 x64）            | 编译内置 Deskflow 引擎         |
| CMake、Ninja | 最新稳定版                                        | 编译 Deskflow                  |

### macOS（Apple Silicon 或 Intel，macOS 14+）

1. 安装 Xcode（含 Swift 6.2+），执行一次 `sudo xcode-select -s /Applications/Xcode.app/Contents/Developer`。
2. `brew install cmake ninja`（发布还需要 `gh minisign`）。
3. 用 Qt 在线安装器安装 **Qt 6.8.3 → macOS**，把其 `bin` 目录放到 `PATH` 最前面：

   ```sh
   export PATH="$HOME/Qt/6.8.3/macos/bin:$PATH"
   qmake -query QT_VERSION   # 必须输出 6.8.3
   ```

4. `rustup target add aarch64-apple-darwin x86_64-apple-darwin`

### Windows x64

1. 安装 Visual Studio 2022（“使用 C++ 的桌面开发”，含 MSVC 和 Windows SDK）、CMake、Ninja、[Strawberry Perl](https://strawberryperl.com/)。
2. 安装 **Qt 6.8.3 → MSVC 2022 64-bit**，设置 `SCREENSWITCH_QT_WIN` 为该 SDK 目录（例如 `C:\Qt\6.8.3\msvc2022_64`）。
3. `rustup target add x86_64-pc-windows-msvc`
4. 之后的命令都在 **x64 Native Tools / Developer PowerShell for VS 2022** 中执行。

可选环境变量：`SCREENSWITCH_PERL`（指定 `perl.exe`）、`SCREENSWITCH_JOM`（用 jom 并行编译 OpenSSL）。

## 2. 首次构建

```sh
corepack enable
pnpm install --frozen-lockfile

# macOS：准备双架构引擎和 DDC 辅助程序（首次约 10–20 分钟，之后走缓存）
pnpm prepare:engine:universal
pnpm pack:mac:universal

# Windows：
pnpm prepare:engine
pnpm pack:win
```

| 平台    | 产物                                                                                               |
| ------- | -------------------------------------------------------------------------------------------------- |
| macOS   | `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`                    |
| Windows | `src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis/ScreenSwitch_<version>_x64-setup.exe` |

验证 macOS 通用包：

```sh
lipo -archs src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app/Contents/MacOS/ScreenSwitch  # x86_64 arm64
codesign --verify --deep --strict src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app
```

### 什么时候需要重新准备引擎

`prepare:engine*` 产出 `src-tauri/resources/deskflow/`（Deskflow 运行时）与 `src-tauri/resources/native/`（DDC 辅助程序），按补丁内容哈希缓存在 `.engine-cache/`。以下文件变化后需要重新执行：

- `scripts/engine/**`、`scripts/lib/download.mjs`
- `native/deskflow/**`（注入 Deskflow 的头文件）
- Qt / OpenSSL / Deskflow 版本常量

只改 Rust、前端或 `native/macos/ddc`、`src-tauri/resources/vendor/m1ddc` 时无需重新准备：`pack:*` 与 `tauri dev` 会自动重编 DDC 辅助程序（`pnpm build:native`）。

## 3. macOS 代码签名（本地打包必需）

macOS 的辅助功能、输入监控和防火墙授权绑定在代码签名身份上。为了让每次重新打包、应用内更新后授权都不丢失，`pack:mac*` 要求一个**稳定**的签名身份，并用它同时签名 ScreenSwitch 和内置 Deskflow。

1. 准备证书（二选一）：
   - **Apple Development**（免费 Apple ID 即可）：Xcode → Settings → Accounts → 登录 → Manage Certificates → `+` → Apple Development。
   - **自签名证书**：钥匙串访问 → 证书助理 → 创建证书 → 类型选“代码签名”。
2. 查看证书指纹：`security find-identity -v -p codesigning`
3. 配置（任选其一，均不进入 Git）：

   ```sh
   git config --local screenswitch.macos-signing-identity <40 位指纹>
   # 或
   export APPLE_SIGNING_IDENTITY=<40 位指纹>
   ```

始终覆盖同一安装位置（如 `/Applications/ScreenSwitch.app`）的 App，授权会沿用。没有 Apple 公证的包从网络下载后首次打开需在“系统设置 → 隐私与安全性”中放行。

## 4. 日常开发

```sh
pnpm dev          # Tauri 开发模式（热更新前端；需已准备引擎）
pnpm check        # 提交前必跑：格式、类型、Node 测试、Rust 测试
pnpm format       # 一键格式化（Prettier + rustfmt）
```

| 命令                                              | 作用                                          |
| ------------------------------------------------- | --------------------------------------------- |
| `pnpm dev` / `pnpm dev:web`                       | 桌面开发模式 / 仅前端 Vite                    |
| `pnpm build:web` / `pnpm build:native`            | 构建前端 / 构建 DDC 辅助程序                  |
| `pnpm prepare:engine[:universal]`                 | 准备 Deskflow 引擎与原生资源                  |
| `pnpm pack:mac[:universal]` / `pnpm pack:win`     | 打包；可追加 `--features diagnostic` 打诊断版 |
| `pnpm typecheck` / `pnpm test` / `pnpm test:rust` | 类型检查 / Node 单测 / Rust 单测              |
| `pnpm format` / `pnpm format:check`               | 格式化 / 检查格式                             |
| `pnpm check`                                      | 上述检查全集                                  |
| `pnpm release`                                    | 发布，见 [RELEASING.md](RELEASING.md)         |

调试两台电脑的联动时，在两端 **设置 → 设备间共享** 打开诊断模式，复现问题后在同一页面导出本机或双端日志（JSONL，不含剪贴板内容）。

### 双机验证休眠与唤醒

1. 两端安装同一构建，接同一台显示器且配置不同输入源。在 Mac 的 **权限与安全** 中授予 ScreenSwitch 输入监控。正常共享时移动鼠标，确认只有切换快捷键或设备按钮会改变输入源。
2. 让一台电脑休眠，把蓝牙键鼠或 USB 切换器切到该机。在该机唤醒后的 30 秒内操作键鼠，确认屏幕只切回一次，且旧共享会话已释放。用自动唤醒或定时唤醒测试无本机活动时不抢屏。
3. 保持对端系统在线，只让显示输出熄屏，然后从当前电脑切过去。确认先显示「正在唤醒显示器…」，再进入切屏动画。再测试对端整机休眠或退出应用：应显示「等待对端响应…」，超时不改输入源；如果等待期间成功手动唤醒对端，则继续切换。

## 5. 常见问题

| 现象                                                   | 原因与处理                                                                                         |
| ------------------------------------------------------ | -------------------------------------------------------------------------------------------------- |
| `Pinned macOS core requires Qt 6.8.3, found 5.x`       | `PATH` 中有其他 `qmake`（常见于 conda、Homebrew Qt）。把 Qt 6.8.3 的 `bin` 放到 `PATH` 最前面。    |
| `ERR_PNPM_UNSUPPORTED_ENGINE` / pnpm 版本不符          | 全局 pnpm 太旧。执行 `corepack enable`，或用 `corepack pnpm <命令>`。                              |
| `Set APPLE_SIGNING_IDENTITY ...`                       | 未配置稳定签名身份，见第 3 节。                                                                    |
| `Prepare the engine first` / 缺少 `resources/deskflow` | 新检出或切换到引擎有变化的分支后，先执行 `pnpm prepare:engine[:universal]`。                       |
| `cargo test` 报资源路径不存在                          | 同上：Tauri 编译期会校验 `src-tauri/resources/` 下的打包资源。                                     |
| macOS 引擎链接时报 `-framework AGL`                    | 已由 `scripts/engine/build-macos.mjs` 生成桩库处理；若仍出现，删除 `.engine-cache/agl-stub` 重试。 |
| Windows 找不到 `windeployqt.exe`                       | `SCREENSWITCH_QT_WIN` 未指向 Qt 6.8.3 MSVC 2022 x64 目录。                                         |
| 键鼠共享不可用                                         | 检查 **权限与安全** 页面：macOS 需要辅助功能与输入监控，Windows 需要 Deskflow 防火墙放行。         |
