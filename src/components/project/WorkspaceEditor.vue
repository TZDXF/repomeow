<script setup lang="ts">
import { ref, computed } from "vue";
import { useI18n } from "vue-i18n";
import { Layers, Search, X, Bookmark } from "@lucide/vue";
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
  props = defineProps<{ group?: Workspace; initialProjectId?: number; saveFilter?: boolean }>(),
  emit = defineEmits<{ close: [] }>(),
  name = ref(props.group?.name ?? ""),
  query = ref(""),
  ids = ref(
    new Set(props.group?.ids ?? (props.initialProjectId == null ? [] : [props.initialProjectId])),
  ),
  deleting = ref(false),
  busy = ref(false),
  source = computed(() => {
    const names = new Map<number, string>();
    for (const group of bench.groups) {
      if (group.id !== props.group?.id) {
        for (const id of group.ids) {
          names.set(id, group.name);
        }
      }
    }
    return names;
  }),
  selected = computed(() => store.projects.filter((p) => ids.value.has(p.id))),
  transfers = computed(() => selected.value.filter((p) => source.value.has(p.id)).length),
  visible = computed(() => {
    const keyword = query.value.trim().toLowerCase();
    return store.projects.filter((p) => `${p.name} ${p.path}`.toLowerCase().includes(keyword));
  }),
  duplicate = computed(() =>
    (props.saveFilter ? bench.saved : bench.groups).some(
      (g) => (!("id" in g) || g.id !== props.group?.id) && g.name === name.value.trim(),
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
      projectIds: [...ids.value],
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
function selectMatches() {
  for (const project of visible.value) {
    ids.value.add(project.id);
  }
}
function clearSelection() {
  // 保留未列出的归档项目的归属。
  for (const project of selected.value) {
    ids.value.delete(project.id);
  }
}
</script>
<template>
  <Dialog :open="true" @update:open="!$event && !busy && emit('close')">
    <DialogContent
      class="flex max-h-[calc(100vh-2rem)] flex-col gap-0 overflow-hidden p-0"
      :class="saveFilter ? 'sm:max-w-md' : 'sm:max-w-xl'"
      :show-close-button="!busy"
    >
      <header class="flex items-center gap-3 border-b px-5 py-4 pr-12">
        <span
          class="flex size-10 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary"
        >
          <component :is="saveFilter ? Bookmark : Layers" class="size-5" />
        </span>
        <div>
          <DialogTitle>{{
            t(saveFilter ? "workbench.save" : group ? "workbench.edit" : "workbench.new")
          }}</DialogTitle>
          <DialogDescription class="mt-1 text-xs">{{
            t(saveFilter ? "workbench.saveHint" : "workbench.groupHint")
          }}</DialogDescription>
        </div>
      </header>
      <div class="flex min-h-0 flex-col gap-4 px-5 py-4">
        <div class="space-y-1.5">
          <label for="workspace-name" class="font-medium">{{
            t(saveFilter ? "workbench.filterName" : "workbench.workspaceName")
          }}</label>
          <Input
            id="workspace-name"
            v-model="name"
            :disabled="busy"
            :aria-invalid="duplicate"
            :placeholder="t('workbench.name')"
            @keydown.enter.prevent="!$event.isComposing && submit()"
          />
          <p v-if="duplicate" role="alert" class="text-xs text-destructive">
            {{ t("workbench.duplicate") }}
          </p>
        </div>
        <section v-if="!saveFilter" class="flex min-h-0 flex-col gap-2">
          <div class="flex flex-wrap items-center gap-2">
            <h3 class="font-medium">{{ t("workbench.members") }}</h3>
            <span class="text-xs text-muted-foreground tabular-nums">{{
              t("workbench.selectedCount", { count: selected.length })
            }}</span>
            <button
              class="ml-auto text-xs text-primary hover:underline disabled:opacity-50"
              :disabled="busy || !visible.length"
              @click="selectMatches"
            >
              {{ t("workbench.selectAll") }} ({{ visible.length }})
            </button>
            <button
              class="text-xs text-muted-foreground hover:underline disabled:opacity-50"
              :disabled="busy || !selected.length"
              @click="clearSelection"
            >
              {{ t("workbench.clear") }}
            </button>
          </div>
          <div class="relative">
            <Search class="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              v-model="query"
              class="px-9"
              :placeholder="t('workbench.searchMembers')"
              :aria-label="t('workbench.searchMembers')"
            />
            <Button
              v-if="query"
              variant="ghost"
              size="icon-sm"
              class="absolute top-1/2 right-1 -translate-y-1/2"
              :aria-label="t('workbench.clearSearch')"
              @click="query = ''"
              ><X
            /></Button>
          </div>
          <ScrollArea class="min-h-0 h-[min(36vh,340px)] rounded-lg border">
            <label
              v-for="p in visible"
              :key="p.id"
              class="flex cursor-pointer items-center gap-3 border-b px-3 py-2 last:border-0 hover:bg-accent/60 has-checked:bg-primary/5"
            >
              <input
                v-model="ids"
                type="checkbox"
                :disabled="busy"
                :value="p.id"
                class="size-4 shrink-0 accent-primary"
              />
              <span class="min-w-0 flex-1">
                <span class="block truncate font-medium" :title="p.name">{{ p.name }}</span>
                <span
                  class="block truncate font-mono text-xs text-muted-foreground"
                  :title="p.path"
                  >{{ p.path }}</span
                >
              </span>
              <span
                v-if="source.has(p.id)"
                class="max-w-[35%] truncate rounded bg-muted px-2 py-1 text-xs text-muted-foreground"
                :title="source.get(p.id)"
                >{{ source.get(p.id) }}</span
              >
            </label>
            <p v-if="!visible.length" class="px-3 py-10 text-center text-muted-foreground">
              {{ t(store.projects.length ? "workbench.noMatches" : "workbench.noProjects") }}
            </p>
          </ScrollArea>
          <p v-if="transfers" role="status" class="text-xs text-amber-700 dark:text-amber-400">
            {{ t("workbench.transferHint", { count: transfers }) }}
          </p>
        </section>
      </div>
      <footer class="flex flex-wrap items-center justify-end gap-2 border-t bg-muted/20 px-5 py-4">
        <Button
          v-if="group"
          variant="destructive"
          class="mr-auto"
          :disabled="busy"
          @click="remove"
          >{{ t(deleting ? "workbench.confirmDelete" : "workbench.remove") }}</Button
        >
        <Button variant="outline" :disabled="busy" @click="emit('close')">{{
          t("common.cancel")
        }}</Button>
        <Button :disabled="busy || !name.trim() || duplicate" @click="submit">{{
          t(group || saveFilter ? "common.save" : "common.create")
        }}</Button>
      </footer>
    </DialogContent>
  </Dialog>
</template>
