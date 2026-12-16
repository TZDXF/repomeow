<script setup lang="ts">
import { ref, watch } from "vue";
import DiffViewer from "@/components/git/DiffViewer.vue";
import { useGitDiffLoader } from "@/composables/git/useGitDiffLoader";
import { cmd } from "@/lib/tauri";
import type { GitFileState, GitLayer } from "@/lib/git-file-state";

const props = defineProps<{ root: string; file: GitFileState; layer: GitLayer }>(),
  ignoreWs = ref<"none" | "eol" | "change" | "all">("none"),
  { diff, loading, error, load } = useGitDiffLoader({ keepPrevious: false });
watch(
  () => [props.root, props.file, props.layer, ignoreWs.value],
  () => {
    void load(() =>
      cmd("git_layer_diff", {
        path: props.root,
        filePath: props.file.path,
        oldPath: props.file.old_path,
        staged: props.layer === "index",
        ignoreWs: ignoreWs.value,
      }),
    );
  },
  { immediate: true },
);
</script>
<template>
  <DiffViewer
    v-model:ignore-ws="ignoreWs"
    :diff="diff"
    :file-path="file.path"
    :loading="loading"
    :error="error"
    :split-applicable="!['A', 'D', '?'].includes(file[layer] ?? '')"
    :can-open-ide="false"
  />
</template>
