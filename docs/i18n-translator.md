# i18n Translator 子代理

> 本项目专用的国际化（i18n）翻译子代理，定义同步维护在 `.zcode/skills/i18n-translator/SKILL.md` 与 `.agents/skills/i18n-translator/SKILL.md`，由主代理按需通过 `Task` 工具调用。
>
> **状态**：`vue-i18n` 接入、词条库、入口注册与语言切换器均已落地；后续工作以漏翻审计与增量词条维护为主，不再重复搭建基础设施。

---

## 1. 智能体是什么

- **形态**：ZCode Skill（子代理），定义在 `.zcode/skills/i18n-translator/SKILL.md`（另有 `.agents` 下同步副本）。
- **触发方式**：由主代理在 `Task` 工具中以 `subagent_type: "i18n-translator"` 调用；**不**在输入框 `/` 菜单里暴露。
- **目标**：维护已落地的基于 `vue-i18n` 的多语言架构，保持 `zh-CN`（默认源语言）与 `en-US`（回退语言）词条对齐，清理残余硬编码中文或漏译，并在用户明确要求时评估新增语言。

## 2. 何时调用

| 场景 | 在主代理里说 |
| --- | --- |
| 想看残余硬编码中文清单 | "调用 i18n 子代理扫描 src 下剩余硬编码中文" |
| 新增功能需要配中英文案 | "让翻译子代理为这批组件文案补 zh-CN / en-US 词条" |
| 结构调整评审 | "让翻译子代理评审新增语言或命名空间调整的方案" |
| 回归审计 | "让翻译子代理审计 views 是否还有硬编码或漏译" |

## 3. 智能体能做什么

四种工作模式（见 SKILL.md 的 `mode` 字段）：

- `scan` —— 扫描残余硬编码中文，输出"建议键名 / 原文 / 行号"清单。
- `translate` —— 给定键名或原文，返回并（在授权落地时）写入 `zh-CN` + `en-US` 译文。
- `audit` —— 检查指定文件/目录是否仍有硬编码中文或漏译。
- `plan` —— 生成结构调整的最小 diff 草稿（如新增语言、改用 ICU），**不会自动落地**。

## 4. 智能体目前**不会**做的事

- 不会在没有明确授权的情况下自动 `pnpm add` 安装或升级依赖（`vue-i18n` 已在 `package.json` 中）。
- 不会在用户未显式授权本轮"可以落地"时自动改写 `.vue` / `.ts` 源码或词条文件。
- 不会翻译代码标识符、Git 提交、CHANGELOG、配置文件元信息。

任何落地动作都需用户在主代理里显式授权；改完词条需同步 `zh-CN.ts` 与 `en-US.ts`（`src/i18n/locales/locales.test.ts` 会校验两文件键对齐）。

## 5. 当前已落地的 i18n 架构与后续维护边界

以下基础设施**均已实现，不要当成待办重复建设**：

1. **依赖与入口**：`package.json` 已依赖 `vue-i18n`（`^11`）；`src/i18n/index.ts` 已实现 `createI18n`（`legacy: false`，默认 `zh-CN`、回退 `en-US`）与 `setI18nLocale()`，`src/main.ts` 已执行 `app.use(i18n)`。
2. **词条库**：`src/i18n/locales/zh-CN.ts` 与 `en-US.ts` 已按域/模块嵌套组织，由 `locales.test.ts` 校验键对齐。
3. **语言偏好持久化与切换**：`src/stores/settings.ts` 将 `language` 存入 `<数据根>/settings.json`，在 `init()` 与 `setLanguage()` 中调用 `setI18nLocale()`；「设置 → 通用」下的 `LanguageSettings.vue`（由 `GeneralSettings.vue` 挂载）已提供中英文切换。

后续增量工作只有：新增组件时沿用现有命名空间补词条、审计残余硬编码/漏译、维护占位符一致性；若确需新增 `ja-JP` 等语言或引入 ICU plural 等结构性调整，先让子代理出最小 diff 草稿并经用户确认。

## 6. 当前文案高发区（供后续 `scan` / `audit` 优先覆盖）

- `src/components/**/*.vue` —— 按钮、菜单项、对话框标题/描述/占位符/空状态与组件内 toast 文案。
- `src/views/*.vue`（如 `ProjectsHome.vue` / `ProjectDetail.vue` / `ProjectFiles.vue` / `Settings.vue`）—— 页面标题、Tab、空状态、统计文案。
- `src/components/git/`、`src/components/settings/`、`src/components/project/` —— Git 状态、设置项与项目卡片/介绍等高频界面文案。

注意：`src/stores/` 遵循「store 不抛 toast」准则（`src/stores/projects.ts` / `tags.ts` 中不含 toast 文案，业务错误向上抛出由 UI 组件层通过 `t(...)` 弹 toast）；工具函数中调用 `i18n.global.t(...)` 的用法见 `src/lib/format.ts`。

## 7. 修改/停用这个智能体

- 改能力：同时编辑 `.zcode/skills/i18n-translator/SKILL.md` 与 `.agents/skills/i18n-translator/SKILL.md`，保持两份副本一致。
- 临时停用：把 `SKILL.md` 的 `description` 字段置空，代理将不再自动匹配；或把该 skill 目录移动到 `.zcode/skills/.disabled/`。
- 升级为显式命令：把 SKILL.md 的 `description` 改为不含 trigger 关键词的简短描述，并在 `.zcode/commands/i18n-translate.md` 新建一个调用入口。
