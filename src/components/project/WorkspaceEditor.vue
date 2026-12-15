<script setup lang="ts">
import { ref, computed } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { useProjectsStore } from "@/stores/projects";
import { copyFilters, useWorkbenchStore, type Workspace } from "@/stores/workbench";

const { t } = useI18n(),
  bench = useWorkbenchStore(),
  store = useProjectsStore(),
  props = defineProps<{ group?: Workspace; saveFilter?: boolean }>(),
  emit = defineEmits<{ close: [] }>(),
  name = ref(props.group?.name ?? ""),
  query = ref(""),
  ids = ref([...(props.group?.ids ?? [])]),
  deleting = ref(false),
  busy = ref(false),
  visible = computed(() =>
    store.projects.filter((p) =>
      `${p.name} ${p.path}`.toLowerCase().includes(query.value.trim().toLowerCase()),
    ),
  ),
  duplicate = computed(() =>
    (props.saveFilter ? bench.saved : bench.groups).some(
      (g) => g !== props.group && g.name === name.value.trim(),
    ),
  );
async function submit() {
  if (!name.value.trim() || duplicate.value || busy.value) {
    return;
  }
  if (props.saveFilter) {
    bench.saved.push({
      name: name.value.trim(),
      filters: copyFilters(bench.filters),
    });
    emit("close");
    return;
  }
  busy.value = true;
  try {
    // 创建时不带 id，由后端生成；编辑时把选中的完整成员列表交给后端（同时从其它组移出）。
    await bench.saveWorkspace({
      id: props.group?.id ?? null,
      name: name.value.trim(),
      projectIds: ids.value,
    });
    emit("close");
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = false;
  }
}
async function remove() {
  if (!deleting.value) {
    deleting.value = true;
    return;
  }
  if (busy.value || !props.group) {
    return;
  }
  busy.value = true;
  try {
    await bench.deleteWorkspace(props.group.id);
    emit("close");
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <Dialog :open="true" @update:open="!$event && emit('close')"
    ><DialogContent class="sm:max-w-md">
      <DialogTitle>{{
        t(saveFilter ? "workbench.save" : group ? "workbench.edit" : "workbench.new")
      }}</DialogTitle>
      <DialogDescription>{{
        t(saveFilter ? "workbench.saveHint" : "workbench.groupHint")
      }}</DialogDescription>
      <Input
        v-model="name"
        :placeholder="t('workbench.name')"
        @keydown.enter.prevent="!$event.isComposing && submit()"
      />
      <p v-if="duplicate" class="text-xs text-destructive">{{ t("workbench.duplicate") }}</p>
      <template v-if="!saveFilter"
        ><Input v-model="query" :placeholder="t('projects.home.searchPlaceholder')" />
        <div class="flex justify-between text-xs">
          <button @click="ids = [...new Set([...ids, ...visible.map((p) => p.id)])]">
            {{ t("workbench.selectAll") }} ({{ visible.length }})</button
          ><button @click="ids = []">{{ t("workbench.clear") }} ({{ ids.length }})</button>
        </div>
        <ScrollArea class="max-h-[38vh]"
          ><label
            v-for="p in visible"
            :key="p.id"
            class="flex items-center gap-2 rounded px-2 py-1 hover:bg-accent"
            ><input v-model="ids" type="checkbox" :value="p.id" /><span class="truncate"
              >{{ p.name }} <small class="text-muted-foreground">{{ p.path }}</small></span
            ></label
          ></ScrollArea
        ></template
      >
      <div class="flex justify-end gap-2">
        <Button
          v-if="group"
          variant="destructive"
          class="mr-auto"
          :disabled="busy"
          @click="remove"
          >{{ t(deleting ? "workbench.confirmDelete" : "workbench.remove") }}</Button
        ><Button variant="outline" :disabled="busy" @click="emit('close')">{{
          t("common.cancel")
        }}</Button
        ><Button :disabled="busy || !name.trim() || duplicate" @click="submit">{{
          t("common.save")
        }}</Button>
      </div>
    </DialogContent></Dialog
  >
</template>
