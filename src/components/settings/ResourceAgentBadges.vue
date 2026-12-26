<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Icon } from "@iconify/vue";
import { Bot, Plus } from "@lucide/vue";
import { agentBrandIcon } from "@/lib/agent-icons";
import type { GlobalResourceDeployment, GlobalResourceTarget } from "@/lib/global-ai-resources";
import { visibleSortedResourceAgents } from "@/lib/resource-agents";

const props = defineProps<{
    resourceId: string;
    resourceName: string;
    targets: GlobalResourceTarget[];
    deployments: GlobalResourceDeployment[];
    hiddenAgents: string[];
    agentOrder: string[];
    busy: string | null;
  }>(),
  emit = defineEmits<{ add: [] }>(),
  { t } = useI18n(),
  records = computed(() =>
    props.deployments.filter((item) => item.resourceId === props.resourceId),
  ),
  visibleTargets = computed(() =>
    visibleSortedResourceAgents(props.targets, props.hiddenAgents, props.agentOrder),
  ),
  agents = computed(() =>
    records.value.flatMap((deployment) => {
      const agent = visibleTargets.value.find((target) => target.id === deployment.agentId);
      return agent ? [{ agent, deployment }] : [];
    }),
  );
</script>

<template>
  <div class="mt-2 flex flex-wrap items-center gap-1.5 border-t pt-2" @click.stop>
    <span v-if="agents.length" class="mr-0.5 text-[10px] text-muted-foreground">
      {{ t("settings.resources.global.presentIn") }}
    </span>
    <span
      v-for="{ agent, deployment } in agents"
      :key="agent.id"
      class="flex h-6 items-center gap-1 rounded border px-1.5 text-[10px]"
      :class="
        deployment.status === 'configured'
          ? 'border-primary/30 bg-primary/5 text-primary'
          : 'border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400'
      "
      :title="`${agent.name} · ${deployment.linked ? t('settings.resources.agents.readOnly') : t(`projectAi.states.${deployment.status}`)}`"
    >
      <Icon v-if="agentBrandIcon(agent.id)" :icon="agentBrandIcon(agent.id)!" class="size-3" />
      <Bot v-else class="size-3" />
      {{ agent.name }}
    </span>
    <button
      type="button"
      class="flex h-6 items-center gap-1 rounded border border-dashed px-1.5 text-[10px] text-muted-foreground transition-colors hover:border-primary/40 hover:bg-primary/5 hover:text-primary disabled:pointer-events-none disabled:opacity-50"
      :disabled="busy !== null || !visibleTargets.length"
      :title="t('settings.resources.global.addTitle', { name: resourceName })"
      :aria-label="t('settings.resources.global.addTitle', { name: resourceName })"
      @click="emit('add')"
    >
      <Plus class="size-3" />
      {{ t("settings.resources.global.add") }}
    </button>
  </div>
</template>
