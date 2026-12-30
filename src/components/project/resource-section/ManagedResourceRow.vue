<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Icon } from "@iconify/vue";
import { Bot, LoaderCircle, Trash2, Wrench } from "@lucide/vue";
import { agentBrandIcon } from "@/lib/agent-icons";
import { Button } from "@/components/ui/button";
import type { ProjectAiTarget, ProjectResourceKind } from "@/lib/project-ai-resources";
import {
  agentRecordsOf,
  isRowAgentActive,
  rowAgentSelectable,
  unmanagedOwnerSource,
  type UnifiedResourceRow,
} from "@/lib/project-ai-rows";
import { visibleResourceAgents } from "@/composables/project-resources/use-project-resource-data";
import { repairableRecordsOf } from "@/composables/project-resources/use-resource-repair";

const props = defineProps<{
    row: UnifiedResourceRow;
    kind: ProjectResourceKind;
    targets: ProjectAiTarget[];
    hiddenAgents: string[];
    /** 分配/解除防重入锁:`${row.key}:${agent.id}` 命中时该 chip 转圈。 */
    toggling: string;
  }>(),
  emit = defineEmits<{
    preview: [];
    toggleAgent: [agent: ProjectAiTarget];
    repair: [];
    remove: [];
  }>(),
  { t } = useI18n(),
  visibleRecords = computed(() =>
    props.row.records.filter((r) => !props.hiddenAgents.includes(r.agentId)),
  ),
  agents = computed(() =>
    visibleResourceAgents(props.targets, props.kind, props.row.records, props.hiddenAgents),
  ),
  repairable = computed(() => repairableRecordsOf(visibleRecords.value)),
  titleTooltip = computed(() => [t("projectAi.preview"), ...props.row.sourcePaths].join("\n"));

function chipClass(agent: ProjectAiTarget) {
  const records = agentRecordsOf(props.row, agent.id);
  if (records.length) {
    return records.some((r) => r.status !== "configured")
      ? "border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400"
      : "border-primary/40 bg-primary/10 text-primary";
  }
  if (isRowAgentActive(props.row, agent.id, props.targets)) {
    return "border-primary/40 bg-primary/10 text-primary";
  }
  return rowAgentSelectable(props.row, agent, props.targets)
    ? "text-muted-foreground hover:bg-accent hover:text-foreground"
    : "cursor-not-allowed opacity-40";
}

function chipTitle(agent: ProjectAiTarget) {
  const records = agentRecordsOf(props.row, agent.id);
  if (records.length) {
    const paths = [...new Set(records.map((r) => r.path))].join(", "),
      states = [...new Set(records.map((r) => t(`projectAi.states.${r.status}`)))].join(" / ");
    return `${agent.name} · ${paths} · ${states}`;
  }
  for (const item of props.row.unmanagedItems) {
    const owned = unmanagedOwnerSource(item, agent.id, props.targets, props.kind);
    if (owned) {
      return `${agent.name} · ${owned}`;
    }
  }
  if (
    props.row.resources.length &&
    !props.row.resources.some((r) => r.supportedAgents.includes(agent.id))
  ) {
    return `${agent.name} · ${t("projectAi.unsupported")}`;
  }
  const local = props.row.localResources.find(
    (r) => !r.localSource?.stored && r.localSource?.originAgent === agent.id,
  );
  const localHint = local ? ` · ${t("projectAi.localChipHint")}` : "";
  return `${agent.name} · ${props.kind === "skills" ? agent.skillPath : agent.mcpPath}${localHint}`;
}
</script>

<template>
  <div class="flex flex-wrap items-center gap-2 px-3 py-2.5" :data-row-key="row.key">
    <button
      v-if="kind === 'skills' || row.records.length || row.unmanagedItems.length"
      class="min-w-0 flex-1 text-left hover:text-primary"
      :title="titleTooltip"
      @click="emit('preview')"
    >
      <p class="truncate text-xs font-medium">{{ row.name }}</p>
      <p v-if="row.description" class="mt-1 truncate text-xs text-muted-foreground">
        {{ row.description }}
      </p>
    </button>
    <div v-else class="min-w-0 flex-1">
      <p class="truncate text-xs font-medium">{{ row.name }}</p>
      <p v-if="row.description" class="mt-1 truncate text-xs text-muted-foreground">
        {{ row.description }}
      </p>
    </div>
    <div class="flex flex-wrap gap-1">
      <button
        v-for="agent in agents"
        :key="agent.id"
        class="flex size-6 items-center justify-center rounded border"
        :class="chipClass(agent)"
        :disabled="!!toggling || !rowAgentSelectable(row, agent, targets)"
        :title="chipTitle(agent)"
        :data-agent-id="agent.id"
        @click="emit('toggleAgent', agent)"
      >
        <LoaderCircle v-if="toggling === `${row.key}:${agent.id}`" class="size-3.5 animate-spin" />
        <Icon
          v-else-if="agentBrandIcon(agent.id)"
          :icon="agentBrandIcon(agent.id)!"
          class="size-3.5"
        />
        <Bot v-else class="size-3.5" />
      </button>
      <span v-if="!agents.length" class="text-[10px] text-muted-foreground">{{
        t("projectAi.noAgents")
      }}</span>
    </div>
    <Button
      v-if="repairable.length"
      variant="outline"
      size="sm"
      class="h-7 px-2 text-xs text-amber-600 hover:text-amber-600 dark:text-amber-400 dark:hover:text-amber-400"
      :title="t('projectAi.repairHint')"
      @click="emit('repair')"
      ><Wrench class="size-3.5" />{{ t("projectAi.repair") }}</Button
    >
    <Button
      variant="ghost"
      size="icon"
      class="size-7 text-destructive hover:text-destructive"
      :title="t('projectAi.remove')"
      :data-remove-row="row.key"
      @click="emit('remove')"
      ><Trash2 class="size-3.5"
    /></Button>
  </div>
</template>
