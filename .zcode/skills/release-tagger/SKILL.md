---
name: release-tagger
description: 在此仓库（vibe-cook/repomeow，旧 TZDXF/repomeow 会重定向，Tauri 2 + Vue 3）发布新版本。版本变更经 release 分支 PR 到 main、CI 全绿后以 merge commit 合入，再从固定的已验收 origin/main SHA 推送 `v*` tag，由 GitHub Actions 完成四平台打包、签名和 draft 暂存；验证更新说明、updater notes 与资产后转为正式 Release。用户要求发版、指定新版本、准备发版、cut a release 或 CI 打包时使用，本机不需要打包或私钥。
---

# CI 打包发布工作流

自 v0.1.9 起，发布流程全部由 **GitHub Actions** 完成：推送 `v*` tag 触发 `.github/workflows/release.yml`，以**四 job 矩阵**（Windows NSIS / macOS arm64+x64 dmg / Linux deb+AppImage）在对应平台 runner 上用 [`tauri-apps/tauri-action`](https://github.com/tauri-apps/tauri-action) 构建、用 `update` Environment 下的 `TAURI_SIGNING_PRIVATE_KEY` 签名、上传各平台安装包 / updater `.sig` / `latest.json`，并创建 **draft Release** 作为构建暂存。本机负责在 release 分支完成版本 bump 与本地验证，开 PR 到 `main` 并在 CI 全绿后以 merge commit 合入，从固定的已验收 `origin/main` 提交打 tag，以及 CI 完成后写入版本更新说明、验证资产并自动转为正式 Release，**不需要 `~/.tauri/` 私钥，不需要跑 `pnpm release:all`**。

旧的本地打包脚本 `scripts/release/release.mjs`（`pnpm release:all` 等）保留为可选项：仅在 CI 暂时不可用、本地需要复现构建、或排查签名问题时手动调用，**不纳入默认发版流程**。

## 前置条件

- Node `^20.19.0 || >=22.12.0`、pnpm 11（`package.json` `engines` 与 `packageManager` `pnpm@11.10.0`；本流程第 3 步 `pnpm build` 与 Vite 8 必须满足该 Node 范围。只有单独运行纯版本号检查的 `pnpm release:check` 时 Node 18+ 即可）
- `gh` CLI 已登录 `TZDXF` 账号（用于查看历史发布、写入版本更新说明及验证；本机不再 `gh release create`）
- 仓库 GitHub `update` Environment 已配置 `TAURI_SIGNING_PRIVATE_KEY`，以及 macOS 发布所需的 `APPLE_CERTIFICATE` / `APPLE_CERTIFICATE_PASSWORD` / `APPLE_ID` / `APPLE_PASSWORD` / `APPLE_TEAM_ID`（含义与获取方式见 `scripts/release/README.md`；本机不需私钥）
- `git push` 可达 `github.com/vibe-cook/repomeow`（旧 `github.com/TZDXF/repomeow` 仍重定向兼容；remotes `github` 或 `origin`，CI workflow 监听 `push: tags: v*`）
- 当前远端**没有 `dev` 分支**，`main` 未配置 branch protection；合并门禁靠流程自律：**严禁直推 `main`、严禁 force push、严禁 `--admin` 绕过检查、严禁 squash/rebase 合并发布 PR**

## 何时调用

- 用户说"发版"、"发布新版本"、"准备发版"、"CI 打包"、"cut a release"
- 用户给出形如"发 0.2.0"、"v0.2.0"的具体版本号时，若与仓库当前 `version` 不一致，先 bump（见第 1 步）再继续——用户明确说"发布新版 X.Y.Z"即视为授权 bump

## 何时不调用

- 用户只想 bump 版本号、不真的发版 → 不调用
- 用户只想查看现有 tag → 不调用

## 工作流（按顺序执行，每步失败立即中止）

### 1. 确认 main 基线，读出版本号并按需 bump

遵循仓库 `AGENTS.md` 的分支约定。先确认工作区干净、刷新远端；发布分支从最新 `origin/main`（或本地已整合待发布改动且待随本次 PR 一并合入的 `main`）切出，命名为 `codex/release-X.Y.Z`，在该分支修改版本文件，不在 `main` 上直接提交或推送版本变更。已有对应的发布分支或 PR 时复用，不重复创建。

```bash
if git remote get-url github >/dev/null 2>&1; then
  REMOTE_NAME=github
else
  REMOTE_NAME=origin
fi
REMOTE=$(git remote get-url "$REMOTE_NAME")
```

期望 `REMOTE` 含 `github.com/vibe-cook/repomeow` 或 `github.com/TZDXF/repomeow`，否则中止并提示"仓库远程异常，请确认 github remote 配置"。下文 `gh` 与 `sync-notes.mjs` 命令显式使用 `vibe-cook/repomeow`。

```bash
git fetch "$REMOTE_NAME"
```

在上述发布分支上读取版本号：

```bash
VERSION=$(grep -m1 '"version"' src-tauri/tauri.conf.json | sed -E 's/.*"version":\s*"([^"]+)".*/\1/')
```

若用户要求的版本号 ≠ `$VERSION`，同步修改四处：

- `src-tauri/tauri.conf.json` 的 `"version"`
- `package.json` 的 `"version"`
- `src-tauri/Cargo.toml` 的 `version = "..."`
- `src-tauri/Cargo.lock` 中 `name = "repomeow"` 紧随的 `version`（改完 Cargo.toml 后跑任意 cargo 命令也会自动更新）

改完将 `VERSION` 更新为目标版本，用 `pnpm release:check` 校验三处一致（脚本来自 `scripts/release/release.mjs`，仅做版本号三处一致性检查，本流程默认使用，不触发构建）。若版本已一致，不制造空 bump 提交；仍需在第 5–6 步确认该版本对应的整合、独立验证和推广已完成。

### 2. 工作区状态

```bash
git status --short
```

若 `git status` 非空（未提交改动或 untracked 文件）：
- 默认行为：**中止**并提示"工作区有未提交改动，请先 commit"
- 如果改动只有版本号 bump 相关文件，允许在上述发布分支代提交，提交信息沿用历史风格：`🔖 chore(release): bump 版本号至 X.Y.Z`，且必须明确告诉用户你做了什么；提交后仍须走第 5 步的发布 PR 与 CI 检查流程

### 3. 构建验证

```bash
pnpm lint      # --max-warnings=0，0 error 且 0 warning 才通过
pnpm build     # 含 vue-tsc --noEmit 类型检查与首屏入口体积预算
```

任何一条失败 → 中止，把输出原样贴回给用户。其余本地检查按 `AGENTS.md` 和实际差异执行（Rust 严格 clippy 门禁为 `src-tauri/` 下 `cargo clippy --locked --all-targets -- -D warnings`）；这两条不能替代 CI 门禁。`quality.yml` 会在目标为 `main` / `dev` 的 PR 及两分支 push 上运行：前端 job（`Frontend quality`，`ubuntu-latest`）跑 lint、格式、单测、构建；rust job（`Rust tests`，`windows-latest`）先跑严格 clippy 再跑 `cargo test --locked`、release 构建及 `test:cli` / PowerShell 回归；独立的 `macOS tests` job 对 **push 与同源 PR** 使用 self-hosted `[self-hosted, macOS, ARM64, mac-local]` runner，对 **fork PR** 使用托管 `macos-15` runner，内容为前端 lint/format/单测/构建 + 串行 `cargo test --locked`（带 7 个 `--skip`）+ 构建 debug `repomeow-cli` 并执行 `scripts/test-cli.mjs` CLI 回归。macOS 本地也可复跑同一严格 clippy，引用结果须注明目标平台。仅推送发布 tag 不会触发 `quality.yml`。

### 4. 编写版本更新说明

在推送前，比较上一发布版本的 tag 与本次待发布提交，结合 `git log <上一版本tag>..HEAD` 和实际 diff 整理中文更新说明；首次发布则根据当前已实现的功能编写。不要仅按提交前缀机械摘抄，也不要把历史版本已发布的功能算作本次新增。

内容规则：

- **只写用户可感知的功能新增、功能优化与问题修复**，说明变化及用户收益；按需使用「新增功能」「功能优化」「问题修复」分组，没有内容的分组省略。
- **不提及依赖或工具链版本升级、开发用 skills/代理规则变更、CI/构建/发布流程调整、测试/格式化/内部重构、版本号 bump 等内部维护事项**。即使本次主要是这些变更，也不要用它们凑更新说明。
- 混合提交只提取其中的功能变化；若内部调整确实解决了用户问题，只描述经代码确认的问题修复，不描述内部实现或依赖版本。
- 合并同一功能的零散提交，使用简洁中文，不直接粘贴提交列表、文件路径或提交哈希；不得编造未实现或未经证实的功能与效果。
- 若没有符合条件的功能变化，仅写「本版本暂无面向用户的功能更新。」。

将正文以 UTF-8 写入仓库外的临时 Markdown 文件，并将绝对路径记为 `NOTES_FILE`，不要为临时说明引入未提交文件。写完功能内容后**必须**把 `scripts/release/macos-install-note.md` 的内容原样追加到正文末尾；它是仓库内受版本管理的片段，直接用 `cat` 拼进去，不要在临时文件里手写一份。第 8 步必须将它写入 GitHub Release，不能只在最终回复中展示。

### 5. 发布分支 PR 到 main，CI 全绿后 merge commit 合入

在发布分支提交并推送版本 bump（及其它已复核的发布前文档改动）：

```bash
git add package.json src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json
git commit -m "🔖 chore(release): bump 版本号至 $VERSION"
git push -u "$REMOTE_NAME" HEAD
```

创建或复用 **base 为 `main`** 的 PR（标题惯例 `🔖 chore(release): 发布 v$VERSION`），轮询等待全部 `quality.yml` checks（`Frontend quality`、`Rust tests`、`macOS tests`）通过。若 CI 失败，在发布分支修复、本地复验后重新 push 并等新 checks 全绿；绝不合并未全绿的 PR。

全部通过后记录 `VERIFIED_HEAD=$(gh pr view <PR> --repo vibe-cook/repomeow --json headRefOid -q .headRefOid)`，用 **merge commit** 合入（保留 ancestry）：

```bash
gh pr merge <PR> --repo vibe-cook/repomeow --merge
```

**禁止**直推 `main`、squash/rebase 合并、`--admin` 绕过检查或 force push。若 merge 因网络异常返回失败，先查 `gh pr view --json state,mergedAt` 确认实际状态，不盲目重复合并。

### 6. 固定 RELEASE_SHA 并推送 `v*` tag 触发 CI

合并后重新 fetch，把远端 `main` 固定为 `RELEASE_SHA`。验证已验证 PR head 是其祖先且 tree 完全一致，任一命令失败均中止，不能以当前分支 HEAD 或未经复核的新提交替代：

```bash
git fetch "$REMOTE_NAME"
RELEASE_SHA=$(git rev-parse "$REMOTE_NAME/main")
git merge-base --is-ancestor "$VERIFIED_HEAD" "$RELEASE_SHA"
git diff --exit-code "$VERIFIED_HEAD" "$RELEASE_SHA" --
```

从 `RELEASE_SHA` 的树中核对四处版本文件均与 `VERSION` 一致，而不是读取当前工作区的版本号。本地及远端 tag 已存在时中止，不覆盖已有 tag；然后显式指定已验证提交：

```bash
git tag -a "v$VERSION" "$RELEASE_SHA" -m "Release v$VERSION"
git push "$REMOTE_NAME" "refs/tags/v$VERSION"
```

- 若 tag 已存在 → 中止并用 `git tag -l "v*"` 列出
- **推送 tag 后 CI 会自动启动**：触发 `.github/workflows/release.yml` 的 `release` 矩阵——Windows(NSIS)/ macOS arm64+x64(dmg)/ Linux(deb+AppImage)四路并行，各自拉取、打包、签名、上传资产到同一个 draft Release
- 本流程不调用 `pnpm release:all`、不调用 `gh release create`——这些事 CI 全做了
- `release.yml` 另支持在 Actions 手动 `workflow_dispatch`：布尔输入 `macos_only` 默认 `false`（构建全部四目标）；设为 `true` 时通过步骤级 `if` 跳过非 macOS 平台的 Build and publish 步骤，只向既有 draft Release 重建并覆盖 macOS（arm64/x64）产物

### 7. 等待 CI 完成

先从 `gh api 'repos/vibe-cook/repomeow/actions/workflows/release.yml/runs?event=push&per_page=10'` 按 `head_sha == RELEASE_SHA` 且 `head_branch == v$VERSION` 找到本次 tag 的 run ID，再轮询监控（每 30–60s 打印一次 run 与 4 个 job 的 status/conclusion，避免长时间无输出的静默阻塞命令）：

```bash
gh run view <run-id> --repo vibe-cook/repomeow --json status,conclusion,jobs
```

注意 macOS 两路使用 self-hosted `mac-local` runner，单机可能串行排队，每个 job 还含 release 编译与 Apple 公证，整个 workflow 跑 45–90 分钟属正常情况。

CI 步骤概要（详见 `.github/workflows/release.yml`，`windows-latest`、两个 `macos-15`、一个 `ubuntu-22.04` 矩阵 job 并行执行同一模板）：

1. checkout + 装 pnpm 11.10.0 + 装 Node 22
2. 设置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""`（规避 Tauri 2.11.4 signer 静默 bug）
3. 装 Rust stable + 对应 target + cache（按 target 区分缓存键）；Linux job 额外装 WebKitGTK 4.1 / libayatana-appindicator 等 Tauri 系统依赖
4. `pnpm install --frozen-lockfile`（安装前端依赖,发布构建前不再需要额外下载二进制）
5. `tauri-action@v0` 用 `secrets.TAURI_SIGNING_PRIVATE_KEY` 签名、按 job 顺序合并生成 `latest.json`、上传各平台产物、创建 **draft** Release。macOS 额外使用 Developer ID 证书签名并由 Tauri 公证 `.app`，再由 `notarize-macos.sh` 验证、公证 `.dmg` 并覆盖 draft 中的 DMG。产物名：`RepoMeow_<ver>_x64-setup.exe`、`RepoMeow_<ver>_aarch64.dmg` / `RepoMeow_<ver>_x64.dmg`、`RepoMeow_<ver>_aarch64.app.tar.gz(.sig)` / `RepoMeow_<ver>_x64.app.tar.gz(.sig)`、`repomeow_<ver>_amd64.deb`、`RepoMeow_<ver>_amd64.AppImage(.sig)`

耗时主要在 Rust release 编译与公证排队。`fail-fast: false`，任一平台失败其余平台继续；先拉失败 job 日志诊断。若是 macOS 公证/网络抖动且 draft Release 已由其它 job 创建，可在确认 draft 存在后用 `gh workflow run release.yml --repo vibe-cook/repomeow --ref v$VERSION -f macos_only=true` 只重建 macOS 两路到既有 draft；若是代码跨平台编译失败，**不要删 tag 重推**，停止发布并汇报。

### 8. 写入版本更新说明、验证并正式发布

当前 workflow 的 `releaseBody` 只是下载提示，因此必须在 CI 成功完成后，用第 4 步准备的说明替换该占位正文，避免在 CI 运行期间写入而被覆盖。不使用未经筛选的自动生成提交日志作为更新说明。

```bash
gh release edit "v$VERSION" --repo vibe-cook/repomeow --notes-file "$NOTES_FILE"
gh release view "v$VERSION" --repo vibe-cook/repomeow --json body
# 第二参数显式传仓库（脚本默认值仍是旧 org TZDXF/repomeow）
node scripts/release/sync-notes.mjs "v$VERSION" vibe-cook/repomeow
```

核对远端 `body` 与准备的说明一致，且仅包含符合上述规则的内容。写入失败或正文不符时中止并报告，不得宣称发布流程完成；修复说明即可，不要因此重推 tag 或重跑构建。先在 draft 暂存状态验证资产：

```bash
gh release view "v$VERSION" --repo vibe-cook/repomeow --json isDraft,isPrerelease,assets
```

此阶段期望：

- `isDraft: true`（仅表示 CI 构建暂存尚未结束，不是最终交付状态）
- `assets` 至少含四平台安装包与签名：`RepoMeow_<ver>_x64-setup.exe`、`RepoMeow_<ver>_aarch64.dmg`、`RepoMeow_<ver>_x64.dmg`、`repomeow_<ver>_amd64.deb`、`RepoMeow_<ver>_amd64.AppImage`，以及各 updater `.sig` 与 `latest.json`（`latest.json` 的 `platforms` 应同时含 `windows-x86_64`、`darwin-aarch64`、`darwin-x86_64`、`linux-x86_64` 四项）
- `isPrerelease: false`

任何一项不符都先排查 CI 日志，不要发布不完整的 Release。

客户端更新弹窗读取的是资产 `latest.json.notes`，不是 Release 正文。每次编辑正文后都必须运行上述同步脚本；脚本校验版本、拒绝占位说明、备份原文件，只替换 notes 并重新下载校验，保留签名、下载地址和发布日期。同步失败时停止发布并报告，不得转正或宣称完成；不需要重签安装包或重跑构建。

确认正文、updater notes、资产与平台清单全部符合后，**直接转为正式 Release，不留 draft**：

```bash
gh release edit "v$VERSION" --repo vibe-cook/repomeow --draft=false
gh release view "v$VERSION" --repo vibe-cook/repomeow --json isDraft,isPrerelease,assets
```

最终必须为 `isDraft: false`、`isPrerelease: false`，且资产仍完整。发布命令失败或最终仍为 draft 时，中止并报告实际状态，不得宣称发布流程完成。

### 9. 发布验证（必做）

```bash
gh api repos/vibe-cook/repomeow/releases/latest --jq '.tag_name'
curl -sL https://github.com/vibe-cook/repomeow/releases/latest/download/latest.json | jq .version
```

第一个命令应返回 `v$VERSION`，第二个命令应返回 `$VERSION`，确认 `releases/latest` 与 updater 端点均已指向本次正式版本。若结果不符，检查 Release 状态、updater 资产与远端缓存，报告实际结果，不得宣称验证通过。

完成后告诉用户：CI 已完成四平台构建，更新说明与 updater notes 已写入，Release 已正式发布；旧版应用下次启动时若启用 updater，可自动检测到 `v$VERSION`。

## 失败模式速查

| 现象 | 原因 | 处置 |
|---|---|---|
| `github` remote 不存在 | 该机器只配置了其它 remote 名 | 按第 1 步回退 `origin`；两者都不可用或 URL 不符才中止，用 `git remote -v` 检查 |
| `pnpm build` 失败 | TS 错误或前端构建错误 | 中止，把 build 输出原样贴回给用户 |
| tag 已存在 | 之前发过或本地残留 | 中止并附 `git tag -l "v*"` 输出 |
| 三处版本号不一致 | 用户或脚本只改了其一 | 中止并指出每个文件的当前值，等用户修齐再跑 |
| 工作区脏 | 还有未提交改动 | 默认中止；若是 bump 文件可代 commit 后继续，告知细节 |
| CI 报 "A public key has been found, but no private key" | 仓库 `update` Environment 缺 `TAURI_SIGNING_PRIVATE_KEY` | 中止；让用户去 GitHub Settings → Environments → update 配置密钥 |
| CI 报 "Signing without password." 但没 .sig | Tauri 2.11.4 signer 静默 bug | 已通过强制 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""` 规避；如再现，检查 `.github/workflows/release.yml` 第 37–40 步是否被改掉 |
| CI 报 "Public key mismatch" | `tauri.conf.json` 里的 pubkey 与新 `TAURI_SIGNING_PRIVATE_KEY` 不匹配 | 中止；让用户确认密钥来源一致。已推送的 tag 不删除、不强推覆盖，由负责人决定后续处理 |
| macOS 在 Validate Apple signing credentials 失败 | `update` Environment 缺少 Apple 证书或公证 secret | 按 `scripts/release/README.md` 配齐 5 项；不得绕过校验发布未公证包 |
| macOS 报 certificate does not match / 找不到签名身份 | `.p12` 不是 Developer ID Application、未含私钥，或证书已失效 | 重新导出有效 Developer ID 证书与私钥并更新 Base64 secret |
| notarytool 返回 Invalid / Gatekeeper 评估失败 | 公证详情中有具体签名或恶意组件检查问题 | 用脚本输出的 submission id 查询 notarytool log，修复后重新构建；不要上传未通过产物 |
| CI run 失败 / `assets` 缺文件 | CI 编译/上传失败 | 中止；贴 CI 日志给用户。不删 tag 重推；代码修复需另起版本号，macOS 公证/网络问题可在 draft 存在时用 `macos_only=true` 恢复 |
| draft 已存在但本机没 tag | 之前发过又删了本地 tag | 中止；`gh release view vX.Y.Z` 看状态，必要时 `gh release delete` |

## 旧流程：本地打包（仅在 CI 不可用或排查时使用）

`scripts/release/release.mjs` 仍提供以下命令，**默认发版流程不调用它们**：

| 命令 | 用途 |
|---|---|
| `pnpm release:check` | 仅校验 `tauri.conf.json` / `package.json` / `Cargo.toml` 三处版本号一致——主流程仍用 |
| `pnpm release:build` | `check` → `build`：先 `check`，再 `pnpm install --frozen-lockfile` + `pnpm build:desktop` 跑出 NSIS installer（需满足 Node engines：^20.19.0 或 >=22.12.0） |
| `pnpm release:sign` | 对应 `release.mjs sign`：依次跑 `check` → `build` → `sign`，**默认先重新 install + build 再签名**并确认 `.sig` 生成，不重写 `latest.json`；校验的是私钥同名 `.key.pub` 与 `tauri.conf.json` 的 `pubkey` 一致，不解析 `.sig` 内 pubkey。已有产物只想重签时加 `--skip-build`（`node scripts/release/release.mjs sign --skip-build` 或 `pnpm release:sign -- --skip-build`） |
| `pnpm release:latest` | 按已有安装包与 `.sig` 文件内容写 `latest.json`（需 `.sig` 与安装包已存在） |
| `pnpm release:all` | `check` → `build` → `sign` → `latest` 串行（`--skip-build` 可跳过重装与重编） |
| `pnpm release:local` | 等价于 `node scripts/release/release.mjs all --skip-build`：`--skip-build` 只跳过 `pnpm install` 与 `pnpm build:desktop` 并检查已有 NSIS 安装包存在，随后对已有安装包重签并重写 `latest.json` |

使用场景示例：

- **CI runner 临时不可用** → 用 `pnpm release:all` 在本机出包，再用 `gh release upload vX.Y.Z <assets>` 上传到 draft Release
- **签名不匹配排查 / 只重签已有包** → 在本机用 `node scripts/release/release.mjs sign --skip-build`（不触发重建；`pnpm release:local` 则同时重写 `latest.json`）验证 `~/.tauri/*.key.pub`（或 `--key <path>` 对应的 `<path>.pub`）与 `tauri.conf.json` 一致性，脚本只确认 `.sig` 生成而不解析 `.sig` 内容
- **本地手测 updater** → 用 `pnpm release:latest` 生成测试用 `latest.json`

详见 `scripts/release/README.md`。
