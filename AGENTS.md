# ScreenSwitch 协作约定

本文件约束所有贡献者与 AI 助手。与其他文档冲突时以本文件为准；修改目录、脚本或流程时同步更新本文件。

开始工作前先读：[README.md](README.md)、[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)、[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。本机专属的路径和凭据位置记录在 `docs/local/`（若存在，不入库）。

## 1. 每次改动的交付流程

1. 运行 `pnpm check`（格式、TypeScript、Node 测试、Rust 测试），必须全部通过。
2. 改动 `#[cfg(windows)]` 代码时，需在 Windows 上编译验证（或在 macOS 上做 `x86_64-pc-windows-msvc` 交叉 `cargo check`）；无法验证时在汇报中明确说明。
3. 在 macOS 交付机上执行 `pnpm pack:mac:universal`。引擎相关文件（`scripts/engine/**`、`scripts/lib/download.mjs`、`native/deskflow/**`）有变化，或 `src-tauri/resources/deskflow/` 缺失时，先执行 `pnpm prepare:engine:universal`；否则复用已准备的资源。
4. 验证交付包 `src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app`：存在、`lipo -archs` 同时包含 `arm64` 和 `x86_64`、`codesign --verify --deep --strict` 通过。在独立 worktree 构建时，刷新用于测试的那个检出中的同一路径。构建失败或产物过期必须明确汇报。
5. 涉及休眠、唤醒或硬件键鼠识别时，按 [开发指南](docs/DEVELOPMENT.md#双机验证休眠与唤醒) 做双机验证；无法实测时在汇报中注明。
6. 本地构建不代表提交、推送或发布。只有用户明确要求时才 commit / push / release；发布只能用 `pnpm release`，流程见 [docs/RELEASING.md](docs/RELEASING.md)。

## 2. 目录与命名

| 位置                          | 内容                                                                          | 命名                                                                                    |
| ----------------------------- | ----------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| `src/`                        | React 界面                                                                    | 组件 `PascalCase.tsx`（`components/`），hooks `useXxx.ts`，服务 `services/camelCase.ts` |
| `src-tauri/src/`              | Rust 后端                                                                     | `snake_case.rs`；子模块用 `foo.rs` + `foo/`；模块默认私有，只有 `desktop` 为 `pub`      |
| `native/`                     | 自研原生源码（DDC 辅助程序、授权引导、注入 Deskflow 的头文件）                | 按平台/组件分目录                                                                       |
| `src-tauri/resources/vendor/` | 第三方源码与许可证                                                            | 保留上游命名，附 `LICENSE` 和来源说明                                                   |
| `scripts/<领域>/<动作>.mjs`   | 构建与发布脚本，领域只有 `engine`、`native`、`pack`、`release`、`lib`、`test` | 动作用动词或名词短语，如 `prepare.mjs`、`build-macos.mjs`                               |
| `tests/`                      | Node 单元测试                                                                 | `<被测模块>.test.mjs`                                                                   |
| `docs/`                       | 通用文档                                                                      | `DEVELOPMENT.md`、`ARCHITECTURE.md`、`RELEASING.md`；本机专属内容放 `docs/local/`       |

脚本规则：

- 入口脚本在文件头注释说明用途与用法；公共逻辑放 `scripts/lib/`，且模块无副作用。
- 仓库路径一律用 `scripts/lib/project.mjs` 的 `fromRoot()`，不手写 `../`；嵌套调用 pnpm 用 `runPnpm()`。
- `package.json` 脚本命名为 `<动作>[:<目标>]`，现有集合：`dev`、`build:*`、`prepare:engine[:universal]`、`pack:mac[:universal]`、`pack:win`、`release`、`typecheck`、`test`、`test:rust`、`format[:check]`、`check`。变体用参数表达（如 `pnpm pack:win --features diagnostic`），不新增同义或 `xxx:diagnostic` 一类脚本。

## 3. 代码风格

- 格式完全交给工具：Prettier（`.prettierrc.json`）与 rustfmt。提交前执行 `pnpm format`，不手动调整格式。
- 语言：标识符、代码注释、提交信息用英文；用户可见文案在 `src/services/i18n.tsx` 中同时维护中英文，Rust 返回给界面的错误优先使用 i18n key。
- 注释说明“为什么”和约束，只描述当前行为。禁止历史叙述（如“之前/旧版/改成了/legacy/previously/v0.1.x 修复”）；变更历史只存在于 git log 与 CHANGELOG。
- 不留死代码：未使用的模块、函数、注释掉的代码一律删除；`allow(dead_code)` 只允许以平台条件形式出现（如 `#[cfg_attr(not(windows), allow(dead_code))]`）。macOS 与 Windows 目标的 `cargo check` 都必须零警告。
- 不写跨版本兼容分支：配对的两台电脑必须运行同一版本，局域网协议变化时直接修改，不保留旧消息格式。例外：本机持久化数据（设置、配对、设备身份）必须能被新版本读取，新增字段用 `#[serde(default)]`，不能因升级丢失用户配置。
- DDC 只写不读：不得用显示器输入源读回值做任何切换、会话或唤醒决策（读回值普遍不可信，见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) 4.4 节）；状态只来自两端确认的切换记录和明确事件。
- 平台差异用 `#[cfg(target_os = "...")]` / `#[cfg(windows)]` 隔离在最小范围内。
- 新增依赖要有明确理由，锁定版本并提交 `Cargo.lock` / `pnpm-lock.yaml`。

## 4. Deskflow 引擎

- 不修改上游源码树本身；所有改动通过 `scripts/engine/patch.mjs`（每处上下文必须唯一匹配）和 `native/deskflow/` 的头文件完成。
- 能在 ScreenSwitch 层（Rust 逻辑或 Deskflow 配置项）解决的问题不加引擎补丁。
- 修改补丁后必须重新执行 `pnpm prepare:engine:universal` 并完成第 1 节的验证。

## 5. 文档

- 用户可见行为变化：同步更新 `README.md`（中文）与 `README.en.md`（英文，结构一致），发布时更新 `CHANGELOG.md`。
- 构建、目录、脚本或流程变化：同步更新 `docs/DEVELOPMENT.md`、`docs/ARCHITECTURE.md` 与本文件。
- 文档描述“现在是什么、怎么做”，不记录改动过程；不提交一次性的总结、报告、笔记类文件。
- 通用文档不得出现个人路径、证书指纹、账号等本机信息；这些只写在 `docs/local/`。
- Markdown 加粗时，中文全角标点放在 `**` 外面：写 `**键鼠共享**：说明`，不要写 `**键鼠共享：**说明`（GitHub 不会渲染后者）。

## 6. Git

- `master` 是发布分支；开发分支命名 `dev/<topic>`。版本标签 `vX.Y.Z` 只由 `pnpm release` 创建，绝不移动或覆盖。
- 提交信息用英文祈使句，首行不超过 72 个字符，一个提交只做一件事。
- 禁止提交：证书、私钥、密码、个人路径、`docs/local/`、构建产物（`target/`、`dist/`、`release/`、`.engine-cache/`、`src-tauri/resources/deskflow/`、`src-tauri/resources/native/`）。
