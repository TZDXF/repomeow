import { createSharedComposable } from "@vueuse/core";
import { computed } from "vue";
import { toast } from "vue-sonner";
import { useProjectsStore } from "@/stores/projects";
import { useWorkbenchStore } from "@/stores/workbench";
import { useSettingsStore } from "@/stores/settings";
import { indexProjects } from "@/lib/project-search";
import { openProjectWith, openWithOptions } from "@/lib/open-with";
import type { Project } from "@/types";

// 首页与启动器同时挂载时复用同一份拼音及路径索引，输入变化不会触发重建。
export const useProjectSearch = createSharedComposable(() => {
  const projects = useProjectsStore(),
    bench = useWorkbenchStore(),
    settings = useSettingsStore(),
    all = computed(() => Array.from(projects.projectsById.values())),
    index = computed(() => indexProjects(all.value, bench.groups));
  async function openExternal(p: Project, kind: "default" | "terminal" | "explorer") {
    const id = kind === "default" ? settings.defaultOpenWith : kind,
      option = openWithOptions(settings.customOpenWith).find((item) => item.id === id);
    if (!option) {
      return;
    }
    try {
      await openProjectWith(option, p.path);
      bench.visit(p.id);
    } catch (e) {
      toast.error(String(e));
    }
  }
  return { all, index, openExternal };
});
