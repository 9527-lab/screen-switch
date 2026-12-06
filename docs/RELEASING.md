# 发布流程

ScreenSwitch 只通过 GitHub Releases 分发，应用内更新读取 `src-tauri/tauri.conf.json` 中 `plugins.updater.endpoints[0]` 指向的 `latest.json`。macOS 与 Windows 需在各自系统上本机构建，同一版本两端都上传并验签后才会正式公开。

## 1. 一次性准备

| 项目                 | 说明                                                                                                               |
| -------------------- | ------------------------------------------------------------------------------------------------------------------ |
| 构建环境             | 按 [DEVELOPMENT.md](DEVELOPMENT.md) 准备，能成功执行 `pnpm pack:mac:universal` / `pnpm pack:win`                   |
| GitHub CLI           | `gh auth login`（或注入有 Contents 写权限的 `GH_TOKEN`），并能向 `origin` 推送标签                                 |
| Minisign CLI         | 用于校验更新签名（macOS：`brew install minisign`；Windows：下载官方发行版加入 `PATH`）                             |
| 更新签名私钥         | 与 `plugins.updater.pubkey` 配对的 Tauri 私钥，**两台发布机使用同一份**                                            |
| macOS 签名身份       | 稳定的代码签名证书，见 DEVELOPMENT.md 第 3 节                                                                      |
| Windows 证书（可选） | `SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT`=Authenticode 证书 40 位指纹；不配置时 SmartScreen 可能提示未知发布者 |

### 更新签名私钥

私钥只生成一次，丢失后已安装版本无法再验证新版本。已有私钥时直接复用，**不要重新生成或使用 `--force`**。首次建立发布通道时：

```sh
umask 077 && mkdir -p "$HOME/.screenswitch-updater"
pnpm tauri signer generate --write-keys "$HOME/.screenswitch-updater/ScreenSwitch.key"
```

把生成的 `.pub` 文件**内容**写入 `plugins.updater.pubkey` 并提交；私钥和密码不得进入仓库。发布脚本按以下顺序读取私钥：

1. 环境变量 `TAURI_SIGNING_PRIVATE_KEY`（仓库外私钥文件的绝对路径，或私钥 Base64 内容）与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；
2. 默认位置 `~/.screenswitch-updater/ScreenSwitch.key` 与同目录 `password` 文件（macOS 需 `chmod 600`）。

请把私钥和密码分别加密备份到两处受控存储。

## 2. 发布一个版本

版本号格式 `MAJOR.MINOR.PATCH`，标签为 `vMAJOR.MINOR.PATCH`，必须高于所有已发布版本。

1. 在 `master` 上合入要发布的改动，更新 [CHANGELOG.md](../CHANGELOG.md)，确保 `pnpm check` 通过、工作区干净。
2. 把本版说明写到仓库外的文件（例如 `/tmp/notes-v1.2.0.md`），内容与 CHANGELOG 对应条目一致。
3. 在第一台机器（以 macOS 为例）执行：

   ```sh
   pnpm release macos 1.2.0 --notes-file /tmp/notes-v1.2.0.md
   git push origin master
   ```

   脚本会：同步 `package.json`、`tauri.conf.json`、`Cargo.toml`、`Cargo.lock` 的版本并提交 `Release v1.2.0` → 准备引擎并打包 → 用 `lipo`、`codesign`、`minisign` 校验 → 推送标签 → 创建草稿 Release 并上传本平台资产与 `latest.json`。脚本只推送标签，`master` 需手动推送。

4. 在 Windows 上切到同一标签执行：

   ```powershell
   git fetch origin --tags
   git switch --detach v1.2.0
   pnpm install --frozen-lockfile
   pnpm release windows 1.2.0
   ```

   两个平台的资产都通过验签后，脚本合并 `latest.json` 并把 Release 标记为正式的 Latest。

两台机器不要同时执行。也可以先发 Windows，再在 macOS 上切到标签执行。

## 3. 中断与手动恢复

| 场景                       | 处理                                                                                                                     |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| 上传中断                   | 在原标签上重跑对应平台的 `pnpm release <platform> <version>`                                                             |
| 两端资产已上传，清单未生成 | 在原标签上执行 `pnpm release finalize <version>`（无需私钥、不重编）                                                     |
| 只想本地构建并验签         | `pnpm release <platform> <version> --build-only`，产物在 `release/v<version>/<platform>/`，无需登录 GitHub               |
| 原标签的发布脚本有缺陷     | 用修复后的源码执行 `pnpm release finalize <version> --source-dir <原标签的干净检出目录>`，或把 `finalize` 换成平台名补建 |
| 需要 Apple 公证            | macOS 追加 `--notarize`，并设置 `APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID` 与 Developer ID 签名身份                   |

已公开的标签和资产不会被覆盖；问题版本请发布更高的版本修复。

## 4. Release 资产

以 `v1.2.0` 为例：

```text
latest.json
ScreenSwitch-1.2.0-macos-universal.zip                     # 手动安装
ScreenSwitch-1.2.0-macos-universal.app.tar.gz              # 应用内更新归档
ScreenSwitch-1.2.0-macos-universal.app.tar.gz.sig
ScreenSwitch-1.2.0-macos-universal-deskflow-sources.tar.gz # 引擎对应源码与补丁
ScreenSwitch-1.2.0-macos-universal-SHA256SUMS.txt
ScreenSwitch-1.2.0-windows-x64-setup.exe                   # 手动安装与应用内更新共用
ScreenSwitch-1.2.0-windows-x64-setup.exe.sig
ScreenSwitch-1.2.0-windows-x64-deskflow-sources.tar.gz
ScreenSwitch-1.2.0-windows-x64-SHA256SUMS.txt
```

`latest.json` 中 `darwin-aarch64` 与 `darwin-x86_64` 指向同一个通用归档，`signature` 是 `.sig` 文件的完整内容。仓库必须公开，草稿和私有仓库的资产无法被应用匿名下载。

## 5. 发布后验收

1. 未登录状态下访问 `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`，确认版本和三个平台地址正确。
2. 在 Apple Silicon、Intel Mac 与 Windows 上从旧版本打开 **关于 → 软件更新**，验证检查、下载、安装重启后版本号与设置保留。
3. 签名错误时检查：内置公钥与私钥是否配对、资产是否被替换、`latest.json` 版本是否与签名一致。不要关闭验签或手改 URL。
