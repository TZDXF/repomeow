<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Icon } from "@iconify/vue";
import { Bot, Check, LoaderCircle } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { agentBrandIcon } from "@/lib/agent-icons";
import type { GlobalResourceDeployment, GlobalResourceTarget } from "@/lib/global-ai-resources";
import type { ProjectResourceKind } from "@/lib/project-ai-resources";
import { visibleSortedResourceAgents } from "@/lib/resource-agents";

const props = defineProps<{
    kind: ProjectResourceKind;
    resourceName: string;
    targets: GlobalResourceTarget[];
    deployments: GlobalResourceDeployment[];
    hiddenAgents: string[];
    agentOrder: string[];
    saving: boolean;
  }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{ save: [agentIds: string[]] }>(),
  { t } = useI18n(),
  selected = ref(new Set<string>()),
  deployedIds = computed(() => new Set(props.deployments.map((item) => item.agentId))),
  visibleTargets = computed(() =>
    visibleSortedResourceAgents(props.targets, props.hiddenAgents, props.agentOrder),
  ),
  availableCount = computed(
    () => visibleTargets.value.filter((target) => !deployedIds.value.has(target.id)).length,
  );

watch(open, (value) => {
  if (value) {
    selected.value = new Set();
  }
});

function toggle(agentId: string, checked: boolean) {
  if (deployedIds.value.has(agentId)) {
    return;
  }
  const next = new Set(selected.value);
  if (checked) {
    next.add(agentId);
  } else {
    next.delete(agentId);
  }
  selected.value = next;
}
function close(value: boolean) {
  if (!props.saving) {
    open.value = value;
  }
}
</script>

<template>
  <Dialog :open="open" @update:open="close">
    <DialogContent
      class="flex max-h-[80vh] flex-col sm:max-w-lg"
      @interact-outside="(event) => saving && event.preventDefault()"
      @escape-key-down="(event) => saving && event.preventDefault()"
    >
      <DialogHeader>
        <DialogTitle>{{
          t("settings.resources.global.addTitle", { name: resourceName })
        }}</DialogTitle>
        <DialogDescription>
          {{ t("settings.resources.global.addDescription") }}
        </DialogDescription>
      </DialogHeader>

      <div class="min-h-0 space-y-2 overflow-y-auto pr-1">
        <label
          v-for="agent in visibleTargets"
          :key="agent.id"
          class="flex items-center gap-3 rounded-lg border px-3 py-2.5 transition-colors"
          :class="
            deployedIds.has(agent.id)
              ? 'border-primary/20 bg-primary/5'
              : selected.has(agent.id)
                ? 'border-primary/50 bg-primary/5'
                : 'hover:bg-accent/50'
          "
        >
          <input
            type="checkbox"
            class="size-4 shrink-0 accent-primary disabled:opacity-60"
            :checked="deployedIds.has(agent.id) || selected.has(agent.id)"
            :disabled="deployedIds.has(agent.id) || saving"
            @change="toggle(agent.id, ($event.target as HTMLInputElement).checked)"
          />
          <span
            class="flex size-8 shrink-0 items-center justify-center rounded-md border bg-background"
          >
            <Icon
              v-if="agentBrandIcon(agent.id)"
              :icon="agentBrandIcon(agent.id)!"
              class="size-4"
            />
            <Bot v-else class="size-4 text-muted-foreground" />
          </span>
          <span class="min-w-0 flex-1">
            <span class="flex items-center gap-2 text-sm font-medium">
              {{ agent.name }}
              <span
                v-if="deployedIds.has(agent.id)"
                class="flex items-center gap-1 text-[10px] font-normal text-primary"
              >
                <Check class="size-3" />
                {{ t("settings.resources.global.alreadyAdded") }}
              </span>
            </span>
            <code class="mt-0.5 block truncate text-[10px] font-normal text-muted-foreground">
              {{ kind === "skills" ? agent.skillPath : agent.mcpPath }}
            </code>
          </span>
        </label>
        <p
          v-if="!visibleTargets.length || !availableCount"
          class="rounded-md border border-dashed px-3 py-6 text-center text-xs text-muted-foreground"
        >
          {{
            t(visibleTargets.length ? "settings.resources.global.allAdded" : "projectAi.noAgents")
          }}
        </p>
      </div>

      <DialogFooter>
        <Button variant="outline" :disabled="saving" @click="close(false)">
          {{ t("common.cancel") }}
        </Button>
        <Button :disabled="!selected.size || saving" @click="emit('save', [...selected])">
          <LoaderCircle v-if="saving" class="animate-spin" />
          {{ t("settings.resources.global.addCount", { count: selected.size }) }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
