# 应用更新与本地发布

ScreenSwitch 启动后会检查更新，也可以在 **设置 → 软件更新** 手动检查。发现新版本后，先点**下载更新**，再点**立即安装并重启**。不会在后台自动替换正在运行的应用。macOS 在安装后由 Tauri 重启；Windows 由 NSIS 安装程序接手并重新启动应用，过程中原进程会退出。

GitHub Releases 是唯一分发渠道，不需要 GitHub Actions、服务器或第三方更新服务。`src-tauri/tauri.conf.json` 的 `plugins.updater.endpoints[0]` 是应用和发布脚本共用的仓库配置。当前为 [9527-lab/screen-switch 的更新清单](https://github.com/9527-lab/screen-switch/releases/latest/download/latest.json)。迁移仓库时，修改这个 URL 并同步修改 Git 的 `origin`。旧版应用内置旧地址，如更换更新地址，需要规划旧版迁移。

**必须可以匿名下载。** 私有仓库的 `gh auth login` 只授权发布者，不会授权用户的应用。本脚本拒绝向私有仓库发布；不要把 PAT 写进 URL、应用或清单。如果必须私有分发，需要另行设计客户端认证，本项目未接入该流程。

## 1. 更新签名密钥：只生成一次

本项目的公钥是官方 Tauri signer 生成的 `.pub` 文件的完整单行内容，配置在 `plugins.updater.pubkey`。如果已经有与该公钥配对的私钥，直接复用，**不要重新生成或使用 `--force`**。以下命令适用于首次设置独立的发布通道：

```sh
umask 077
mkdir -p "$HOME/.screenswitch-updater"
chmod 700 "$HOME/.screenswitch-updater"
pnpm tauri signer generate --write-keys "$HOME/.screenswitch-updater/ScreenSwitch.key"
```

按提示设置强密码。Windows 同样可以用 `pnpm tauri signer generate --write-keys "$HOME\.screenswitch-updater\ScreenSwitch.key"`，但发布同一个应用时，应从安全备份导入 **同一份** Mac/Windows 私钥，不要各生成一份。把公钥文件的内容而不是路径粘贴到 `tauri.conf.json`，提交公钥，**不提交私钥和密码**。

发布时，优先让密码管理器把这两个环境变量注入当前进程：

| 环境变量 | 用途 |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | 仓库外私钥文件的绝对路径（推荐），也支持 Tauri 私钥的完整 Base64 文本 |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 私钥密码 |

macOS 可以只设置私钥路径：`export TAURI_SIGNING_PRIVATE_KEY="$HOME/.screenswitch-updater/ScreenSwitch.key"`，再由密码管理器注入密码。PowerShell 使用 `$env:TAURI_SIGNING_PRIVATE_KEY = "$HOME\.screenswitch-updater\ScreenSwitch.key"`。脚本也支持在两个变量都不设置时，从 `$HOME/.screenswitch-updater/ScreenSwitch.key` 和同目录 `password` 读取；macOS 文件须仅当前用户可读写，Windows 请限制 NTFS ACL。建议把密码迁移到密码管理器，使用环境变量加载，不在仓库、聊天、Shell 历史或构建日志中记录它。

更新签名不是系统代码签名。Tauri 用密钥验证更新包内容和签名时绑定的版本号；Developer ID / Authenticode 用于操作系统验证发布者身份。任何正式分发版都不应关闭更新验签或 `requireSignedVersion`。

### 备份与恢复

- 将私钥文件加密备份到两处独立、受控的存储，密码分开备份；记录公钥和对应项目。至少做一次恢复演练：新机器从备份恢复，设置好权限和环境变量，执行本地构建，确认生成的包可用原有公钥验证。
- 丢失私钥或密码时，已安装的旧版不会信任新公钥。不要直接覆盖后假定所有人能更新；必须规划公钥迁移或提供受信任的手动安装版。怀疑私钥泄露时停止发布并按同样流程迁移，检查已发布资产。

## 2. 发布前准备

- 两台机器使用相同的源码提交、Node.js 22.13+、pnpm 和可构建本项目的 Rust 工具链。Windows 使用原生 x64、Visual Studio C++ Build Tools、Windows SDK；Mac 安装 Xcode Command Line Tools 和 `aarch64-apple-darwin`、`x86_64-apple-darwin` Rust 目标。其余构建依赖见 [README](../README.md#从源码构建)。
- 安装 [GitHub CLI](https://cli.github.com/) 和 [Minisign CLI](https://github.com/jedisct1/minisign/releases) 并加入 `PATH`（Mac 可用 `brew install gh minisign`）。运行 `gh auth login` 或为 `gh` 注入有 Contents 写权限的 `GH_TOKEN`，并确认 Git 能向 `origin` 推送标签。Minisign 只用于发布脚本额外校验，终端用户不需要安装。
- Mac 公开版需要钥匙串中的 **Developer ID Application** 证书，以及 `APPLE_SIGNING_IDENTITY`、`APPLE_ID`、`APPLE_PASSWORD`（App 专用密码）、`APPLE_TEAM_ID`。脚本分别签名、公证并验证内置 Deskflow 和外层 ScreenSwitch。不能用临时签名的测试包替代。
- Windows 推荐安装 Authenticode 证书，设置 `SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT`（40 位十六进制 SHA-1 指纹，仅用来定位证书）。脚本对 NSIS 输出使用 SHA-256 和时间戳，并验证签名。如果不配置，安装包仍有 Tauri 更新签名，但 Windows 可能显示未知发布者或 SmartScreen 警告。

## 3. 发布同一个版本

版本为 `MAJOR.MINOR.PATCH`，Git 标签为 `vMAJOR.MINOR.PATCH`。从干净、准备公开的发布分支运行，不要在两台机器上同时执行。可以先构建任一平台；以下以 Mac 先构建为例：

```sh
./scripts/release-macos.sh 1.2.0 --notes-file /absolute/path/to/release-notes.md
```

首次执行会同步 `package.json`、Tauri 配置、`Cargo.toml` 和 `Cargo.lock` 的应用版本并创建本地版本提交。原生构建和签名通过之后才推送版本标签，并创建或复用同名 **草稿** Release。只推送该标签，不推送分支。若输入的版本已是当前版本，不会额外创建空提交；此前已公开的标签不能重发或覆盖。省略日志路径时通过 GitHub 生成日志。请将自动生成的版本提交按团队流程合入发布分支，以便后续版本接续。

在 Windows 获取同一标签后运行：

```powershell
git fetch origin --tags
git switch --detach v1.2.0
.\scripts\release-windows.ps1 -Version 1.2.0
```

Windows 先构建时同理，Mac 再切到该标签运行。两端使用相同的更新私钥，但各自在本机编译。脚本只为已完整上传且验签成功的平台写入清单；缺少任一平台时保持草稿，不改变用户看到的 latest。所有平台齐备后提交同一份 `latest.json` 并将 Release 标记为正式的 latest。重复执行仅允许修复草稿，不能覆盖公开文件。

### 手动上传或恢复中断发布

若想在 GitHub 网页手动上传，在源码中先把四处版本号同步到目标版本并提交，然后推送同名标签。在该标签上分别使用 `./scripts/release-macos.sh 1.2.0 --build-only`、`.\scripts\release-windows.ps1 -Version 1.2.0 -BuildOnly`。这两个命令仅在本地生成并验签，可不登录 GitHub；产物在 `release/v1.2.0/<平台>/`。在 GitHub 创建绑定现有标签的草稿，手动上传两组产物后，在该标签上运行 `pnpm release:updater finalize 1.2.0`。它会从草稿重新下载并验证实际签名，再生成、上传清单及发布，无需重编，也无需私钥。不要提前用网页发布尚无完整清单的草稿。

上传中断时可在原标签上重新运行对应的平台脚本。若两组资产已上传、但在发清单前中断，可以直接用 `finalize`。若构建失败时版本提交已创建，修正本机环境后在该提交重试，不需要移动标签。推送或发布后的网络错误应先看 GitHub 页面状态，再决定是否重跑。

## 4. Release 文件与清单

以 `v1.2.0` 为例，最终 Release 包含：

```text
latest.json
ScreenSwitch-1.2.0-macos-universal.zip                   # 手动安装
ScreenSwitch-1.2.0-macos-universal.app.tar.gz            # Tauri 更新归档
ScreenSwitch-1.2.0-macos-universal.app.tar.gz.sig
ScreenSwitch-1.2.0-macos-universal-deskflow-sources.tar.gz
ScreenSwitch-1.2.0-macos-universal-SHA256SUMS.txt
ScreenSwitch-1.2.0-windows-x64-setup.exe                  # 手动安装与 Tauri 更新共用 NSIS 安装包
ScreenSwitch-1.2.0-windows-x64-setup.exe.sig
ScreenSwitch-1.2.0-windows-x64-deskflow-sources.tar.gz
ScreenSwitch-1.2.0-windows-x64-SHA256SUMS.txt
```

`latest.json` 使用官方静态格式：`version` 不含 `v`，`notes` 来自草稿说明，`pub_date` 为生成清单时的 UTC 时间，`platforms` 中 `darwin-aarch64` 和 `darwin-x86_64` 指向同一个通用更新归档，`windows-x86_64` 指向当前版本的 NSIS 安装包。URL 使用 GitHub 返回的真实资产地址；`signature` 是对应 `.sig` 文件的完整内容，**不是签名 URL**。脚本核对 Release 资产状态，下载实际的包及签名，用对应公钥验证，再回读已上传的清单。

## 5. 验收与排查

1. 首次接入时，已经安装的不含 Updater 的旧版需要手动安装一次。为端到端验收，需要两个带 Updater 且同公钥、同更新地址的版本（可使用单独的公开测试仓库和独立测试密钥）。先安装较低版本，再用两个平台发布较高版本。
2. 确认未登录也可访问 `releases/latest/download/latest.json` 及其中三个目标的 URL，检查标签和日志。分别在 Apple Silicon、Intel Mac 和 Windows x64 打开设置，检查自动/手动发现、下载进度、下载完成、安装重启，以及重启后的版本号和原有配置。Mac 应从可更新的安装位置运行（一般是 `/Applications` 或 `~/Applications`），而不是只读镜像。
3. 在测试通道模拟断网和篡改下载文件，确认页面可重试、错误不会进入待安装状态。签名错误先检查当前版本内置的公钥、私钥是否成对、文件是否上传后被替换，是否使用了完整 `.sig` 文本，以及 `latest.json` 版本是否与已签的版本完全一致。不要手改 URL 或关闭验签；修复草稿，若已公开则发布更高版本。
4. `404` 先检查仓库公开状态、是否存在正式的 latest（草稿不可匿名访问）以及 `latest.json` 的文件名。Mac 安装失败检查目标目录写权限或公证；Windows 检查安装程序、系统安全提示和目录权限。官方 Updater 负责安装，失败时查看详细错误；少数文件系统故障可能需要按错误提示找到旧应用副本，再用已验签安装包恢复。
5. 本机日常测试仍用 `pnpm pack:mac:universal` 或 `pnpm pack:win`，不需要更新私钥，也不生成可发布的更新产物。若只想在配置好更新密钥的 Mac 上检查 Tauri 更新归档与 `.sig`，可执行 `pnpm pack:mac:universal --updater`；这不是正式公证版。
