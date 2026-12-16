<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Button } from "@/components/ui/button";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { cmd } from "@/lib/tauri";

const props = defineProps<{ root: string; operation: "merge" | "rebase"; conflicts: number }>(),
  emit = defineEmits<{ changed: []; show: [] }>(),
  { t } = useI18n(),
  action = ref<"resume" | "abort">("resume"),
  confirm = ref(false),
  busy = ref(false);
function ask(next: "resume" | "abort") {
  action.value = next;
  confirm.value = true;
}
async function run() {
  if (busy.value) {
    return;
  }
  busy.value = true;
  try {
    await cmd(
      action.value === "abort" ? `git_${props.operation}_abort` : "git_integration_continue",
      { path: props.root, operation: props.operation },
    );
    toast.success(t("gitFiles.done", { action: t(`gitFiles.${action.value}`) }));
  } catch (e) {
    toast.error(String(e));
  } finally {
    busy.value = false;
    // 继续变基可能停在下一个冲突，即使 Git 返回非零也要更新列表。
    emit("changed");
  }
}
</script>
<template>
  <div class="flex flex-wrap items-center gap-2 border-b bg-amber-500/10 px-4 py-1.5 text-xs">
    <strong>{{ t(`gitFiles.${operation}`) }}</strong>
    <Button variant="link" size="xs" class="mr-auto" @click="emit('show')">{{
      conflicts ? t("gitFiles.conflicts", { count: conflicts }) : t("gitFiles.changes")
    }}</Button>
    <Button variant="outline" size="xs" :disabled="busy" @click="ask('abort')">{{
      t("gitFiles.abort")
    }}</Button>
    <Button size="xs" :disabled="busy || !!conflicts" @click="ask('resume')">{{
      t("gitFiles.resume")
    }}</Button>
    <ConfirmDialog
      v-model:open="confirm"
      :title="t(`gitFiles.${action}`)"
      :description="t(`gitFiles.${action}Hint`)"
      :destructive="action === 'abort'"
      @confirm="run"
    />
  </div>
</template>
