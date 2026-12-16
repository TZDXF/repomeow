import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Ref } from "vue";
import { cmd, onListen } from "@/lib/tauri";
import { debounce } from "@/lib/utils";
import { toForwardSlash } from "@/lib/path";
import { useLatestRequest } from "@/composables/useLatestRequest";
import type { GitProjectChangedPayload } from "@/types";
import type { GitChangeSet, GitFileState } from "@/lib/git-file-state";

export function useGitFiles(root: Readonly<Ref<string>>, active: Readonly<Ref<boolean>>) {
  const files = shallowRef<GitFileState[] | null>(null),
    operation = ref<GitChangeSet["operation"]>(null),
    byPath = computed(() => new Map(files.value?.map((file) => [file.path, file]))),
    request = useLatestRequest(),
    error = ref(""),
    loading = ref(false);
  let stopped = false,
    unlisten: (() => void) | undefined;
  async function refresh() {
    if (stopped || !root.value || !active.value) {
      return;
    }
    const current = request.begin();
    loading.value = true;
    try {
      const result = await cmd<GitChangeSet | null>("git_file_states", { path: root.value });
      if (current()) {
        files.value = result?.files ?? null;
        operation.value = result?.operation ?? null;
        error.value = "";
      }
    } catch (e) {
      if (current()) {
        files.value = [];
        operation.value = null;
        error.value = String(e);
      }
    } finally {
      if (current()) {
        loading.value = false;
      }
    }
  }
  const schedule = debounce(refresh, 450);
  watch(
    [root, active],
    ([path, visible], prev) => {
      schedule.cancel();
      request.invalidate();
      if (path !== prev?.[0]) {
        files.value = null;
        operation.value = null;
        error.value = "";
      }
      if (visible) {
        void refresh();
      }
    },
    { immediate: true },
  );
  onMounted(async () => {
    unlisten = await onListen<GitProjectChangedPayload>("git://project-changed", (payload) => {
      if (active.value && toForwardSlash(payload.path) === toForwardSlash(root.value)) {
        schedule();
      }
    });
    if (stopped) {
      unlisten();
    }
  });
  onBeforeUnmount(() => {
    stopped = true;
    request.invalidate();
    schedule.cancel();
    unlisten?.();
  });
  return { files, operation, byPath, refresh, schedule, error, loading };
}
