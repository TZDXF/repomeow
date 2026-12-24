import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { joinPath } from "@/lib/path";
import { resolveJavaHome } from "@/lib/jdk";
import { useSettingsStore } from "@/stores/settings";
import { useTerminalStore } from "@/stores/terminal";
import type { PinnedCommand, Project } from "@/types";
import { PIN_SESSION_KIND, composeCommand, type ComposeAction } from "@/lib/command-cards";

export type { ComposeAction } from "@/lib/command-cards";

/** 托盘、详情页与工作空间共用相同的命令解析和终端会话。 */
export function useProjectCommandRunner() {
  const settings = useSettingsStore(),
    terminal = useTerminalStore();
  return async (project: Project, p: PinnedCommand, action?: ComposeAction) => {
    if (action) {
      await terminal.run(project, composeCommand(p, action), { kind: "docker", label: p.label });
    } else if (p.kind === "composeAction") {
      // 命令库里的 Compose 动作是完整命令快照,直接执行,不在外部再切回默认动作。
      await terminal.run(project, p.command, { kind: "docker", label: p.label });
    } else {
      // 相对路径在运行时拼接，移动目录后仍有效。Spring Boot 命令按项目注入 JAVA_HOME。
      await terminal.run(project, p.command, {
        cwd: p.cwd ? joinPath(project.path, p.cwd) : undefined,
        javaHome: p.kind === "javaBuild" ? resolveJavaHome(settings, project.id) : undefined,
        kind: PIN_SESSION_KIND[p.kind],
        label: p.label,
      });
    }
    return terminal.activeId;
  };
}
export function usePinnedRunner(props: { project: Project }, onStarted?: (id: number) => void) {
  const { t } = useI18n(),
    start = useProjectCommandRunner();
  async function run(p: PinnedCommand, action?: ComposeAction) {
    try {
      const id = await start(props.project, p, action);
      if (id !== null) {
        onStarted?.(id);
      }
      toast.success(t("pins.started", { name: p.label }));
    } catch (e) {
      toast.error(String(e));
    }
  }
  return {
    runPinned: (p: PinnedCommand) => run(p),
    runCompose: (p: PinnedCommand, action: ComposeAction) => run(p, action),
  };
}
