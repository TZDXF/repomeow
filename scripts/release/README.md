# 本地 release 流水线(备用)

> **自 v0.1.9 起,默认发版流程走 GitHub Actions CI**——推送 `v*` tag 后,`.github/workflows/release.yml` 用 `tauri-action` 在 CI 上构建、签名、上传并创建 draft Release,本机不需要打包、也不需要私钥。详细流程见 `.zcode/skills/release-tagger/SKILL.md`。
>
> 本脚本是上述 CI 流程的**本地等价物**,保留下来仅用于:
> - CI runner 临时不可用时,在本机出包
> - 排查签名(`pubkey` 交叉校验)或 updater 行为
> - 单独重签 / 重新生成 `latest.json`
>
> **不纳入默认发版流程**——主流程已不再调用 `pnpm release:all` / `pnpm release:build` / `pnpm release:sign` / `pnpm release:latest` / `pnpm release:local`。仅 `pnpm release:check` 仍被主流程用于版本号一致性自检。

## 前置条件

- Node:仅单独运行纯版本号一致性检查的 `pnpm release:check` 时,Node 18+ 即可(脚本只用原生 `node:fs` 等模块,无外部 npm 依赖);但 `build` / `sign` / `all` / `local` 会调用 `pnpm install`、`pnpm build:desktop`(Vite 8 + vue-tsc + Tauri)或 `@tauri-apps/cli`,须满足项目 `package.json` `engines` 的 **Node `^20.19.0 || >=22.12.0`**(CI 用 Node 22)。涉及安装或构建的命令还依赖 pnpm 11
- pnpm 11+(项目根 `package.json` 的 `packageManager` 已锁版本,通过 `corepack pnpm` 调度)
- **私钥在 `~/.tauri/` 下**(脚本会自动找到唯一的 `*.key` 文件);如果那里有多个,需要用 `--key` 指定
- 可选:`gh` CLI 已登录(本脚本**不**上传,见下方"上传")

## 私钥如何被发现

脚本默认**不**硬编码私钥文件名,而是按下面顺序解析:

1. **`--key <path>`**:直接用你给的路径,并交叉校验同目录下的 `<path>.pub` 与 `src-tauri/tauri.conf.json#plugins.updater.pubkey` 一致
2. **自动发现**:`~/.tauri/` 下扫描:
   - 唯一 1 个 `*.key` → 用它
   - 0 个 → 报错,提示用 `--key`
   - 2 个以上 → 报错,列出全部让你选
3. 自动发现时,如果同名 `*.key.pub` 与 `tauri.conf.json` 的 `pubkey` 不一致 → **直接报错并打印两边原文**,防止你用错私钥签了一个装不上 updater 的包

成功路径会打印:

```
✓ discovered key: C:\Users\TZDXF\.tauri\project-manger.key (matches tauri.conf.json pubkey)
```

## 快速开始

```sh
# 完整流程:check → build → sign → latest(会重新 install 和 build:desktop)
pnpm release:all

# 已经构建过,只想重签 + 重写 latest.json(跳过 install 与 build:desktop)
pnpm release:local

# 已经构建过,只想重签安装包但不重写 latest.json(同样跳过构建):
node scripts/release/release.mjs sign --skip-build
```

## 子命令

| 命令 | 作用 |
| --- | --- |
| `pnpm release:check` | 校验 `tauri.conf.json` / `package.json` / `Cargo.toml` 三处版本号一致 |
| `pnpm release:build` | `check` → `build`:跑 `pnpm install --frozen-lockfile` + `pnpm build:desktop` 生成 NSIS 安装包(构建时经环境变量把私钥交给 Tauri 内联生成 updater 产物) |
| `pnpm release:sign`  | 对应 `release.mjs sign`:串行执行 `check` → `build` → `sign`,**默认会先重新 install + `build:desktop` 完整构建**,再用私钥签名并确认 `.sig` 文件已生成(**不会重写 `latest.json`**)。若只想对已有安装包重签而不重建,用 `node scripts/release/release.mjs sign --skip-build`(或 `pnpm release:sign -- --skip-build`)。公钥交叉校验发生在签名前,比较的是私钥同名 `.key.pub` 与 `tauri.conf.json` 的 `pubkey`,**不解析 `.sig` 内的 pubkey** |
| `pnpm release:latest`| 读取已有安装包与 `.sig` 文件内容 + `tauri.conf.json` 的版本号写 `latest.json`(URL 取 `github` remote 或 `--repo`,notes 取最近一条提交标题;本步不做 pubkey 校验) |
| `pnpm release:all`   | 默认入口,串行执行 check → build(跳过则需已存在安装包) → sign → latest |
| `pnpm release:local`  | 等价于 `node scripts/release/release.mjs all --skip-build`:`--skip-build` 让 `cmdBuild` 只检查目标 NSIS 安装包已存在(不存在则报错退出),随后执行重签 `sign` + 重写 `latest.json` |

## 产物位置

`src-tauri/target/release/bundle/nsis/`(均在 gitignore 内):

- `RepoMeow_<ver>_x64-setup.exe` — NSIS 安装包
- `RepoMeow_<ver>_x64-setup.exe.sig` — 签名
- `latest.json` — updater 元数据

## 重要:Tauri 2.11.4 signer 的一个静默 bug

当你用 **没有密码** 的私钥时,如果 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 这个环境变量**未定义**(完全没设置),`tauri signer sign` 会:

1. 打印一行 `Signing without password.`
2. **退出码 0**,**没有任何错误信息**
3. **不写出 .sig 文件**

`cmdSign` 里强制把环境变量设为空串 `""`,绕开这个 bug。

`release.yml` 的 CI 里也做了同样处理(见 "Pin empty updater signing password" step)。

## 上传(本脚本不做)

`release:all` 完成后,产物在 `src-tauri/target/release/bundle/nsis/`。上传仍走手工:

```sh
gh release create v0.1.0 \
  --repo TZDXF/repomeow \
  --title "v0.1.0" \
  --notes "..." \
  --draft \
  src-tauri/target/release/bundle/nsis/RepoMeow_0.1.0_x64-setup.exe \
  src-tauri/target/release/bundle/nsis/RepoMeow_0.1.0_x64-setup.exe.sig \
  src-tauri/target/release/bundle/nsis/latest.json
```

后续打 tag / 触发 CI 见 `.zcode/skills/release-tagger/SKILL.md`。

## 与 CI 的关系

`.github/workflows/release.yml` 的 `release` 矩阵 job(Windows NSIS / macOS dmg arm64+x64 / Linux deb+AppImage)通过 `tauri-apps/tauri-action@v0` 在 CI 里跑 `build → sign → release create` 同一套事。**自 v0.1.9 起,CI 已成为默认主流程**——本脚本是其**本地等价物**(仅覆盖 Windows NSIS 一路),仅在 CI 不可用或排查时使用。两个流程产物期望一致(都签同一把私钥,pubkey 都来自 `tauri.conf.json`)。

## 故障排查

| 现象 | 原因 |
| --- | --- |
| `signer exited with code 1` + `Invalid symbol 32` | 私钥文件被加过换行 / 多余空白,让 `base64 -d` 解不开。原始私钥是**单行 base64** |
| 打印了 `Signing without password.` 但没 .sig | Tauri signer bug;检查 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 是否真的传到了子进程 |
| `Public key mismatch: ...` | `~/.tauri/*.key.pub` 与 `tauri.conf.json` 的 `pubkey` 不一致(私钥与配置错配)。要么把 tauri.conf.json 的 pubkey 改成跟 `.pub` 一样,要么用 `--key` 指向真正对应的私钥 |
| `No .key file found in ~/.tauri` | 没私钥;`cargo tauri signer generate` 生成一对,把 `.key` + `.key.pub` 放到 `~/.tauri/` 下,并把 `.pub` 内容(去掉换行后单行 base64)写进 `tauri.conf.json` 的 `plugins.updater.pubkey` |
| `Multiple .key files in ~/.tauri` | 目录里有多个私钥;用 `--key <path>` 指定 |
| `Cannot read github remote` | 没配 `github` remote;用 `--repo owner/name` 覆盖,或 `git remote add github git@github.com:TZDXF/repomeow.git` |
| `installer not found` | `--skip-build` 跳过了构建但产物不在;先跑 `pnpm release:build` |
## 同步 CI Release 更新说明

CI 初次生成的 `latest.json.notes` 是下载占位提示。编辑 GitHub Release 正文不会自动更新它，而客户端弹窗读取的正是该字段。
每次完成正文编辑后、将 draft 转正前执行（需要已登录且有 Release 写权限的 `gh`，无需私钥）：

```bash
node scripts/release/sync-notes.mjs v0.2.6
# 可选第二参数 owner/repo；默认 TZDXF/repomeow
node --test scripts/release/sync-notes.test.mjs
```

脚本校验版本并拒绝空正文/占位提示，只替换 `notes`，不改变安装包签名、下载 URL 或发布日期；原元数据备份路径会输出到终端。上传后重新下载校验，失败时停止发布并检查远端资产。它也可用于修复已发布版本的说明，无需发布新版本。相同内容再次执行不会上传。

## 面向用户的 macOS 安装提示

`macos-install-note.md` 是面向用户的 macOS 安装说明片段，**发布时把它追加到 Release 正文与 `latest.json.notes` 末尾**，避免每次手写；写好后照常跑 `sync-notes.mjs`。

## macOS Developer ID 签名与公证

正式 Release 的 macOS 两个 job 都要求 Apple Developer Program 账号，并完成以下流程：

1. Tauri 从 `APPLE_CERTIFICATE` 导入 Developer ID 证书到一次性钥匙串，以 `APPLE_SIGNING_IDENTITY=Developer ID Application` 覆盖 `tauri.conf.json` 中仅供本地构建的 ad-hoc 身份。
2. Tauri 以强化运行时签名 `.app`，提交 Apple 公证并装订票据；updater 的 `.app.tar.gz` 与 `.sig` 仍按原流程生成。
3. `notarize-macos.sh` 检查 Developer ID authority、强化运行时、嵌套代码签名、`.app` 票据和 Gatekeeper 评估；随后单独公证 `.dmg`、装订并再次验证。
4. workflow 用带公证票据的 `.dmg` 覆盖同一 draft Release 中 Tauri Action 刚上传的原资产。若任何签名、公证或验证失败，该 macOS job 失败，不得发布未公证安装包。

在 GitHub **Settings → Environments → `update` → Environment secrets** 配置：

| Secret | 内容 |
| --- | --- |
| `APPLE_CERTIFICATE` | 导出的 **Developer ID Application** `.p12`（必须包含私钥）的 Base64 全文；macOS 可用 `base64 -i certificate.p12 \| pbcopy` 复制 |
| `APPLE_CERTIFICATE_PASSWORD` | 导出 `.p12` 时设置的密码 |
| `APPLE_ID` | Apple Developer 账号邮箱 |
| `APPLE_PASSWORD` | 在 [Apple 账号](https://account.apple.com/) 创建的** App 专用密码**，不是账号登录密码 |
| `APPLE_TEAM_ID` | Apple Developer 账号 Membership 页面中的 10 位 Team ID |

证书有效期、私钥导出权限与 App 专用密码由账号持有者管理。不要把 `.p12`、密码或 Base64 内容写入仓库、日志或 Release 正文。更换证书或公证凭据只需更新 Environment secrets，不需要改版本号；已有 Release 不会因此被重新签名。

本地复现时，先在钥匙串中安装 Developer ID 证书，再设置 `APPLE_SIGNING_IDENTITY='Developer ID Application: …'` 与 `APPLE_ID` / `APPLE_PASSWORD` / `APPLE_TEAM_ID`，运行 `pnpm tauri build --bundles dmg app`（Tauri 在此步公证 `.app`），最后运行 `bash scripts/release/notarize-macos.sh src-tauri/target/release/bundle` 公证 DMG。该脚本会真正向 Apple 提交公证，不是离线测试。只检查脚本语法可运行 `bash -n scripts/release/notarize-macos.sh`。
