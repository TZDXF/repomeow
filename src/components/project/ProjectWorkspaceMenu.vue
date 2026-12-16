<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { ChevronDown, Layers, Plus, Settings2 } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { sortByOrder } from "@/lib/sidebar-order";
import { useWorkbenchStore, type Workspace } from "@/stores/workbench";
import WorkspaceEditor from "./WorkspaceEditor.vue";

const props = defineProps<{ projectId: number }>(),
  { t } = useI18n(),
  bench = useWorkbenchStore(),
  groups = computed(() => sortByOrder(bench.groups, bench.workspaceOrder, (g) => g.id)),
  current = computed(() => bench.groups.find((g) => g.ids.includes(props.projectId))),
  label = computed(() => current.value?.name ?? t("workbench.ungrouped")),
  editor = ref<{ group?: Workspace }>(),
  busy = ref(false);

async function assign(group?: Workspace) {
  if (busy.value || current.value?.id === group?.id) {
    return;
  }
  busy.value = true;
  try {
    await bench.assign([props.projectId], group);
  } catch (error) {
    toast.error(String(error));
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <DropdownMenu>
    <DropdownMenuTrigger as-child>
      <Button
        variant="outline"
        size="sm"
        class="max-w-56 gap-1.5"
        :disabled="busy"
        :title="t('workbench.membership', { name: label })"
        :aria-label="t('workbench.membership', { name: label })"
      >
        <Layers class="text-muted-foreground" />
        <span class="truncate">{{ label }}</span>
        <ChevronDown class="size-3 text-muted-foreground" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="start" class="w-60">
      <DropdownMenuLabel>{{ t("workbench.groups") }}</DropdownMenuLabel>
      <DropdownMenuRadioGroup :model-value="current?.id ?? ''" class="max-h-[36vh] overflow-y-auto">
        <DropdownMenuRadioItem value="" @select="assign()">{{
          t("workbench.ungrouped")
        }}</DropdownMenuRadioItem>
        <DropdownMenuRadioItem
          v-for="group in groups"
          :key="group.id"
          :value="group.id"
          @select="assign(group)"
        >
          <span class="truncate" :title="group.name">{{ group.name }}</span>
        </DropdownMenuRadioItem>
      </DropdownMenuRadioGroup>
      <DropdownMenuSeparator />
      <DropdownMenuItem @select="editor = {}"><Plus />{{ t("workbench.new") }}</DropdownMenuItem>
      <DropdownMenuItem v-if="current" @select="editor = { group: current }"
        ><Settings2 />{{ t("workbench.edit") }}</DropdownMenuItem
      >
    </DropdownMenuContent>
  </DropdownMenu>
  <WorkspaceEditor
    v-if="editor"
    :group="editor.group"
    :initial-project-id="projectId"
    @close="editor = undefined"
  />
</template>
