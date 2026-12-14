<script setup lang="ts">
import { ref, computed } from "vue";
import { useI18n } from "vue-i18n";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { useProjectsStore } from "@/stores/projects";
import { copyFilters, useWorkbenchStore, emptyFilters, type Workspace } from "@/stores/workbench";

const { t } = useI18n(),
  bench = useWorkbenchStore(),
  store = useProjectsStore(),
  props = defineProps<{ group?: Workspace; saveFilter?: boolean }>(),
  emit = defineEmits<{ close: [] }>(),
  name = ref(props.group?.name ?? ""),
  query = ref(""),
  ids = ref([...(props.group?.ids ?? [])]),
  deleting = ref(false),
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
function submit() {
  if (!name.value.trim() || duplicate.value) {
    return;
  }
  if (props.saveFilter) {
    bench.saved.push({
      name: name.value.trim(),
      filters: copyFilters(bench.filters),
    });
  } else {
    const group = props.group ?? { id: crypto.randomUUID(), name: "", ids: [] };
    group.name = name.value.trim();
    group.ids = [];
    bench.assign(ids.value, group);
    if (!props.group) {
      bench.groups.push(group);
    }
  }
  emit("close");
}
function remove() {
  if (!deleting.value) {
    deleting.value = true;
    return;
  }
  bench.groups = bench.groups.filter((g) => g !== props.group);
  bench.saved = bench.saved.filter((s) => s.filters.scope !== props.group?.id);
  if (bench.filters.scope === props.group?.id) {
    bench.filters = emptyFilters();
  }
  emit("close");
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
        <Button v-if="group" variant="destructive" class="mr-auto" @click="remove">{{
          t(deleting ? "workbench.confirmDelete" : "workbench.remove")
        }}</Button
        ><Button variant="outline" @click="emit('close')">{{ t("common.cancel") }}</Button
        ><Button :disabled="!name.trim() || duplicate" @click="submit">{{
          t("common.save")
        }}</Button>
      </div>
    </DialogContent></Dialog
  >
</template>
