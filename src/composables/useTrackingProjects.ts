import { onMounted, ref } from "vue";
import { toast } from "vue-sonner";
import { cmd } from "@/lib/tauri";
import type { TrackingChange } from "@/lib/tracking";
import { useProjectsStore } from "@/stores/projects";
import type { Project } from "@/types";

export function useTrackingProjects() {
  // 首页的 store.projects 可能已按标签或关键字裁剪，设置页必须独立加载。
  const projects = ref<Project[]>([]),
    loading = ref(true),
    saving = ref(false),
    store = useProjectsStore();
  onMounted(async () => {
    try {
      projects.value = await cmd<Project[]>("list_projects", { query: null, tagIds: null });
    } catch (error) {
      toast.error(error instanceof Error ? error.message : String(error));
    } finally {
      loading.value = false;
    }
  });
  const setters = {
    auto_pull: store.setAutoPull,
    wiki_auto_update: store.setWikiAutoUpdate,
    notify_git_update: store.setNotifyGitUpdate,
    notify_wiki_update: store.setNotifyWikiUpdate,
  };
  async function save(changes: TrackingChange[]) {
    if (saving.value) {
      return false;
    }
    saving.value = true;
    try {
      // 每次成功后同步本页快照，部分失败时可在原弹窗重试剩余差异。
      for (const { project, field, enabled } of changes) {
        if (field === "favorite") {
          project.favorited_at = await store.setFavorite(project.id, enabled);
          continue;
        }
        await setters[field](project.id, enabled);
        project[field] = enabled;
      }
      return true;
    } catch (error) {
      toast.error(error instanceof Error ? error.message : String(error));
      return false;
    } finally {
      saving.value = false;
    }
  }
  return { projects, loading, saving, save };
}
