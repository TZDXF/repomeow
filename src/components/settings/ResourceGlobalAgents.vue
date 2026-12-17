<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Icon } from "@iconify/vue";
import { Bot, LoaderCircle } from "@lucide/vue";
import { agentBrandIcon } from "@/lib/agent-icons";
import type { ProjectResourceKind } from "@/lib/project-ai-resources";
import type { GlobalResourceDeployment, GlobalResourceTarget } from "@/lib/global-ai-resources";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";

const props = defineProps<{
    kind: ProjectResourceKind;
    resourceId: string;
    resourceName: string;
    targets: GlobalResourceTarget[];
    deployments: GlobalResourceDeployment[];
    hiddenAgents: string[];
    busy: string | null;
  }>(),
  emit = defineEmits<{ toggle: [agent: GlobalResourceTarget, force: boolean] }>(),
  { t } = useI18n(),
  pending = ref<GlobalResourceTarget | null>(null),
  records = computed(() =>
    props.deployments.filter((item) => item.resourceId === props.resourceId),
  ),
  visible = computed(() =>
    props.targets.filter(
      (target) =>
        !props.hiddenAgents.includes(target.id) ||
        records.value.some((item) => item.agentId === target.id),
    ),
  );
function record(agentId: string) {
  return records.value.find((item) => item.agentId === agentId);
}
function select(agent: GlobalResourceTarget) {
  const state = record(agent.id)?.status;
  if (state && state !== "configured" && state !== "missing" && state !== "sourceMissing") {
    pending.value = agent;
  } else {
    emit("toggle", agent, false);
  }
}
function confirm() {
  if (pending.value) {
    emit("toggle", pending.value, true);
  }
  pending.value = null;
}
</script>

<template>
  <div class="mt-2 flex flex-wrap items-center gap-1.5 border-t pt-2" @click.stop>
    <span class="mr-0.5 text-[10px] text-muted-foreground">{{
      t("settings.resources.global.label")
    }}</span>
    <button
      v-for="agent in visible"
      :key="agent.id"
      type="button"
      class="flex h-6 items-center gap-1 rounded border px-1.5 text-[10px] transition-colors"
      :class="
        record(agent.id)
          ? record(agent.id)?.status === 'configured'
            ? 'border-primary/40 bg-primary/10 text-primary'
            : 'border-amber-500/40 bg-amber-500/10 text-amber-600 dark:text-amber-400'
          : 'text-muted-foreground hover:bg-accent hover:text-foreground'
      "
      :disabled="busy !== null"
      :title="`${agent.name} · ${kind === 'skills' ? agent.skillPath : agent.mcpPath}${record(agent.id) ? ` · ${t(`projectAi.states.${record(agent.id)!.status}`)}` : ''}`"
      :aria-label="t('settings.resources.global.toggle', { name: resourceName, agent: agent.name })"
      :aria-pressed="!!record(agent.id)"
      @click="select(agent)"
    >
      <LoaderCircle v-if="busy === `${resourceId}:${agent.id}`" class="size-3 animate-spin" />
      <Icon v-else-if="agentBrandIcon(agent.id)" :icon="agentBrandIcon(agent.id)!" class="size-3" />
      <Bot v-else class="size-3" />
      {{ agent.name }}
    </button>
  </div>
  <ConfirmDialog
    :open="!!pending"
    :title="t('settings.resources.global.repairTitle')"
    :description="
      t('settings.resources.global.repairDescription', { name: resourceName, agent: pending?.name })
    "
    :confirm-text="t('settings.resources.global.repairConfirm')"
    destructive
    @update:open="pending = null"
    @confirm="confirm"
  />
</template>
