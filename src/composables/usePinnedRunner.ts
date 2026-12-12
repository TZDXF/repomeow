import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { joinPath } from "@/lib/path";
import { resolveJavaHome } from "@/lib/jdk";
import { useSettingsStore } from "@/stores/settings";
import { useTerminalStore } from "@/stores/terminal";
import type { PinnedCommand, Project } from "@/types";
import { PIN_SESSION_KIND, composeCommand, type ComposeAction } from "@/lib/command-cards";

export type { ComposeAction } from "@/lib/command-cards";
export function usePinnedRunner(props: { project: Project }, onStarted?: (id: number) => void) {
  const { t } = useI18n(),
    settingsStore = useSettingsStore(),
    terminalStore = useTerminalStore();

  /** npm/自定义/javaBuild 命令:点行首 Play 按钮执行存好的命令(与详情页一致) */
  async function runPinned(p: PinnedCommand) {
    try {
      // cwd 存的是相对项目根的目录(monorepo 子包),执行时用当前 project.path 拼接,迁移目录后仍可用
      const cwd = p.cwd ? joinPath(props.project.path, p.cwd) : undefined,
        // Spring Boot 标记命令注入项目选择的 JAVA_HOME(与详情页卡片同一解析逻辑)
        javaHome =
          p.kind === "javaBuild" ? resolveJavaHome(settingsStore, props.project.id) : undefined;
      await terminalStore.run(props.project, p.command, {
        cwd,
        javaHome,
        kind: PIN_SESSION_KIND[p.kind],
        label: p.label,
      });
      if (terminalStore.activeId !== null) {
        onStarted?.(terminalStore.activeId);
      }
      toast.success(t("pins.started", { name: p.label }));
    } catch (e) {
      toast.error(String(e));
    }
  }

  /** compose 条目执行指定动作(command 为基础前缀,在此拼接动作与服务名) */
  async function runCompose(p: PinnedCommand, action: ComposeAction) {
    const command = composeCommand(p, action);
    try {
      await terminalStore.run(props.project, command, { kind: "docker", label: p.label });
      if (terminalStore.activeId !== null) {
        onStarted?.(terminalStore.activeId);
      }
      toast.success(t("pins.started", { name: p.label }));
    } catch (e) {
      toast.error(String(e));
    }
  }
  return { runPinned, runCompose };
}
