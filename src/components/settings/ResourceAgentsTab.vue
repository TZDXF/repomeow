<script setup lang="ts">
import { computed, onActivated, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Icon } from "@iconify/vue";
import {
  Bot,
  Boxes,
  Cable,
  GripVertical,
  Link2,
  LoaderCircle,
  Plus,
  RefreshCw,
  Trash2,
} from "@lucide/vue";
import { VueDraggable } from "vue-draggable-plus";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import Dialog from "@/components/common/ProjectDialog.vue";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import ResourceAgentLibraryDialog from "./ResourceAgentLibraryDialog.vue";
import { useSettingsStore } from "@/stores/settings";
import {
  listProjectAiTargets,
  type ProjectAiTarget,
  type ProjectResourceKind,
} from "@/lib/project-ai-resources";
import { agentBrandIcon } from "@/lib/agent-icons";
import { canImportLocalResource, sortResourceAgents } from "@/lib/resource-agents";
import type { GlobalResourceDeployment, GlobalResourceTarget } from "@/lib/global-ai-resources";
import { useGlobalResources } from "@/composables/use-global-resources";

interface AgentEntry {
  id: string;
  name: string;
  global: GlobalResourceTarget | null;
}

const { t } = useI18n(),
  settings = useSettingsStore(),
  skills = useGlobalResources("skills"),
  mcp = useGlobalResources("mcp"),
  pendingOverwrite = computed(() => skills.pendingOverwrite.value ?? mcp.pendingOverwrite.value),
  projectTargets = ref<ProjectAiTarget[]>([]),
  saving = ref(false),
  selectedAgentId = ref(""),
  pendingChange = ref<{
    kind: ProjectResourceKind;
    agent: GlobalResourceTarget;
    deployment: GlobalResourceDeployment;
  } | null>(null),
  pendingAdd = ref<{ kind: ProjectResourceKind; agent: GlobalResourceTarget } | null>(null),
  addDialogOpen = ref(false),
  targets = computed<AgentEntry[]>(() => {
    const globalTargets = skills.snapshot.value?.targets ?? mcp.snapshot.value?.targets ?? [];
    return sortResourceAgents(
      projectTargets.value.map((project) => ({
        id: project.id,
        name: project.name,
        global: globalTargets.find((target) => target.id === project.id) ?? null,
      })),
      settings.resourceAgentOrder,
    );
  }),
  orderedTargets = computed({
    get: () => targets.value,
    set: (value: AgentEntry[]) => {
      projectTargets.value = value.map((entry) => ({
        id: entry.id,
        name: entry.name,
        skillPath: projectTargets.value.find((target) => target.id === entry.id)?.skillPath ?? "",
        mcpPath: projectTargets.value.find((target) => target.id === entry.id)?.mcpPath ?? "",
      }));
      void saveOrder(value);
    },
  }),
  selectedAgent = computed(
    () => targets.value.find((target) => target.id === selectedAgentId.value) ?? null,
  ),
  loading = computed(
    () =>
      (skills.loading.value || mcp.loading.value) && !skills.snapshot.value && !mcp.snapshot.value,
  ),
  adding = computed(() => manager(pendingAdd.value?.kind ?? "skills").busy.value !== null);

onActivated(() => {
  void skills.load();
  void mcp.load();
});
onMounted(async () => {
  try {
    projectTargets.value = await listProjectAiTargets();
  } catch (error) {
    toast.error(String(error));
  }
});
watch(
  targets,
  (value) => {
    if (!value.some((target) => target.id === selectedAgentId.value)) {
      selectedAgentId.value = value[0]?.id ?? "";
    }
  },
  { immediate: true },
);

function manager(kind: ProjectResourceKind) {
  return kind === "skills" ? skills : mcp;
}
function resources(agentId: string, kind: ProjectResourceKind) {
  return (manager(kind).snapshot.value?.deployments ?? [])
    .filter((deployment) => deployment.agentId === agentId)
    .sort((a, b) => a.name.localeCompare(b.name));
}
function resourceCount(agentId: string, kind: ProjectResourceKind) {
  return resources(agentId, kind).length;
}
function needsRepair(deployment: GlobalResourceDeployment) {
  return (
    !deployment.local &&
    !deployment.linked &&
    !["configured", "missing", "sourceMissing"].includes(deployment.status)
  );
}
function requestChange(agent: GlobalResourceTarget, deployment: GlobalResourceDeployment) {
  if (deployment.local || needsRepair(deployment)) {
    pendingChange.value = { kind: deployment.kind, agent, deployment };
    return;
  }
  void applyToggle(deployment.kind, deployment.resourceId, deployment.name, agent);
}
async function applyToggle(
  kind: ProjectResourceKind,
  resourceId: string,
  resourceName: string,
  agent: GlobalResourceTarget,
  force = false,
) {
  await manager(kind).toggle(resourceId, resourceName, agent, force);
}
async function importLocalResource(deployment: GlobalResourceDeployment) {
  await manager(deployment.kind).importLocal(deployment);
}
async function confirmChange() {
  const pending = pendingChange.value;
  if (!pending) {
    return;
  }
  pendingChange.value = null;
  await applyToggle(
    pending.kind,
    pending.deployment.resourceId,
    pending.deployment.name,
    pending.agent,
    !pending.deployment.local || pending.deployment.status === "modified",
  );
}
function openAdd(agent: GlobalResourceTarget, kind: ProjectResourceKind) {
  pendingAdd.value = { agent, kind };
  addDialogOpen.value = true;
}
async function addResources(items: { id: string; name: string }[]) {
  const pending = pendingAdd.value;
  if (!pending) {
    return;
  }
  const applied = await manager(pending.kind).addToAgent(pending.agent, items);
  if (applied > 0) {
    addDialogOpen.value = false;
  }
}
async function saveOrder(value: AgentEntry[]) {
  try {
    await settings.setResourceAgentOrder(value.map((agent) => agent.id));
  } catch (error) {
    toast.error(String(error));
  }
}
async function toggleVisible(id: string, visible: boolean) {
  saving.value = true;
  try {
    const hidden = new Set(settings.hiddenResourceAgents);
    if (visible) {
      hidden.delete(id);
    } else {
      hidden.add(id);
    }
    await settings.setHiddenResourceAgents([...hidden]);
  } catch (error) {
    toast.error(String(error));
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <section>
    <p class="text-sm text-muted-foreground">{{ t("settings.resources.agents.description") }}</p>
    <p class="mt-1 text-xs text-muted-foreground">{{ t("settings.resources.agents.dragHint") }}</p>

    <div class="mt-4 grid items-start gap-4 lg:grid-cols-[240px_minmax(0,1fr)]">
      <ScrollArea class="max-h-80 pr-2 lg:h-[min(65vh,36rem)] lg:max-h-none">
        <VueDraggable
          v-model="orderedTargets"
          :animation="150"
          :force-fallback="true"
          handle=".drag-handle"
          class="flex flex-col gap-1.5"
        >
          <div
            v-for="agent in orderedTargets"
            :key="agent.id"
            class="flex items-center gap-1.5 rounded-lg border px-2 py-2 transition-colors"
            :class="
              selectedAgentId === agent.id ? 'border-primary/50 bg-primary/5' : 'hover:bg-accent/50'
            "
          >
            <GripVertical
              class="drag-handle -m-1 size-4 shrink-0 cursor-grab touch-none p-1 text-muted-foreground"
              :aria-label="t('settings.resources.agents.dragHandle', { name: agent.name })"
            />
            <button
              type="button"
              class="flex min-w-0 flex-1 items-center gap-2 text-left"
              @click="selectedAgentId = agent.id"
            >
              <span
                class="flex size-7 shrink-0 items-center justify-center rounded-md border bg-background"
              >
                <Icon
                  v-if="agentBrandIcon(agent.id)"
                  :icon="agentBrandIcon(agent.id)!"
                  class="size-4"
                />
                <Bot v-else class="size-4 text-muted-foreground" />
              </span>
              <span class="min-w-0 flex-1 truncate text-xs font-medium">{{ agent.name }}</span>
            </button>
            <Switch
              :model-value="!settings.hiddenResourceAgents.includes(agent.id)"
              :disabled="saving"
              :aria-label="agent.name"
              @click.stop
              @update:model-value="toggleVisible(agent.id, $event)"
            />
          </div>
        </VueDraggable>
      </ScrollArea>

      <div class="min-w-0 rounded-lg border p-4">
        <p v-if="loading" class="py-8 text-center text-xs text-muted-foreground">
          {{ t("common.loading") }}
        </p>
        <template v-else-if="selectedAgent">
          <header class="flex items-center gap-3 border-b pb-3">
            <div
              class="flex size-9 shrink-0 items-center justify-center rounded-md border bg-muted/40"
            >
              <Icon
                v-if="agentBrandIcon(selectedAgent.id)"
                :icon="agentBrandIcon(selectedAgent.id)!"
                class="size-5"
              />
              <Bot v-else class="size-5 text-muted-foreground" />
            </div>
            <div class="min-w-0 flex-1">
              <h3 class="truncate text-sm font-medium">{{ selectedAgent.name }}</h3>
              <p v-if="selectedAgent.global" class="mt-0.5 text-[10px] text-muted-foreground">
                {{
                  t("settings.resources.agents.resourceCount", {
                    skills: resourceCount(selectedAgent.id, "skills"),
                    mcp: resourceCount(selectedAgent.id, "mcp"),
                  })
                }}
              </p>
            </div>
            <Button
              variant="outline"
              size="icon"
              class="size-8 shrink-0"
              :title="t('common.refresh')"
              :disabled="skills.loading.value || mcp.loading.value"
              @click="
                skills.load();
                mcp.load();
              "
            >
              <RefreshCw
                class="size-3.5"
                :class="{ 'animate-spin': skills.loading.value || mcp.loading.value }"
              />
            </Button>
          </header>

          <p v-if="!selectedAgent.global" class="py-10 text-center text-xs text-muted-foreground">
            {{ t("settings.resources.agents.unsupported") }}
          </p>
          <template v-else>
            <div class="mt-3 space-y-4">
              <section v-for="kind in ['skills', 'mcp'] as const" :key="kind">
                <div class="flex items-center gap-1.5 border-b pb-2 text-xs font-medium">
                  <Boxes v-if="kind === 'skills'" class="size-3.5 text-muted-foreground" />
                  <Cable v-else class="size-3.5 text-muted-foreground" />
                  {{ t(`settings.resources.tabs.${kind}`) }}
                  <span class="text-[10px] font-normal text-muted-foreground">{{
                    resourceCount(selectedAgent.id, kind)
                  }}</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    class="ml-auto h-6 gap-1 px-2 text-[10px]"
                    :disabled="manager(kind).busy.value !== null || !manager(kind).snapshot.value"
                    :title="
                      t('settings.resources.agents.addTitle', {
                        kind: t(`settings.resources.tabs.${kind}`),
                        agent: selectedAgent.name,
                      })
                    "
                    @click="openAdd(selectedAgent.global!, kind)"
                  >
                    <Plus class="size-3" />
                    {{ t("settings.resources.global.add") }}
                  </Button>
                </div>
                <div v-if="resourceCount(selectedAgent.id, kind)" class="mt-1 divide-y">
                  <div
                    v-for="deployment in resources(selectedAgent.id, kind)"
                    :key="deployment.resourceId"
                    class="group flex items-center gap-2 py-2"
                  >
                    <div class="min-w-0 flex-1">
                      <p class="flex items-center gap-1 truncate text-xs" :title="deployment.name">
                        <span class="truncate">{{ deployment.name }}</span>
                        <Link2
                          v-if="deployment.linked"
                          class="size-3 shrink-0 text-muted-foreground"
                          :aria-label="t('settings.resources.agents.linked')"
                        />
                      </p>
                      <code
                        class="block truncate text-[9px] text-muted-foreground"
                        :title="deployment.path"
                        >{{ deployment.path }}</code
                      >
                    </div>
                    <Badge
                      variant="outline"
                      class="shrink-0 px-1.5 text-[9px]"
                      :class="
                        deployment.status === 'configured'
                          ? ''
                          : 'border-amber-500/40 text-amber-600 dark:text-amber-400'
                      "
                    >
                      {{
                        deployment.linked
                          ? t("settings.resources.agents.readOnly")
                          : t(`projectAi.states.${deployment.status}`)
                      }}
                    </Badge>
                    <Button
                      v-if="canImportLocalResource(deployment)"
                      variant="outline"
                      size="sm"
                      class="h-6 shrink-0 gap-1 px-2 text-[10px]"
                      :disabled="manager(kind).busy.value !== null"
                      :title="t('settings.resources.agents.addToManagementHint')"
                      @click="importLocalResource(deployment)"
                    >
                      <LoaderCircle
                        v-if="
                          manager(kind).busy.value ===
                          `${deployment.resourceId}:${deployment.agentId}`
                        "
                        class="size-3 animate-spin"
                      />
                      <Plus v-else class="size-3" />
                      {{ t("settings.resources.agents.addToManagement") }}
                    </Button>
                    <Button
                      v-if="deployment.linked && !deployment.local"
                      variant="outline"
                      size="sm"
                      class="h-6 shrink-0 px-2 text-[10px]"
                      :disabled="manager(kind).busy.value !== null"
                      :title="t('settings.resources.agents.detachHint')"
                      @click="requestChange(selectedAgent.global!, deployment)"
                    >
                      {{ t("settings.resources.agents.detach") }}
                    </Button>
                    <Button
                      v-else-if="!deployment.linked"
                      variant="ghost"
                      size="icon"
                      class="size-6 shrink-0"
                      :class="
                        needsRepair(deployment)
                          ? ''
                          : 'text-muted-foreground hover:text-destructive'
                      "
                      :disabled="
                        manager(kind).busy.value !== null ||
                        (deployment.local && deployment.status === 'conflict')
                      "
                      :title="
                        t(
                          needsRepair(deployment)
                            ? 'projectAi.repair'
                            : 'settings.resources.agents.remove',
                        )
                      "
                      @click="requestChange(selectedAgent.global!, deployment)"
                    >
                      <LoaderCircle
                        v-if="
                          manager(kind).busy.value ===
                          `${deployment.resourceId}:${selectedAgent.id}`
                        "
                        class="size-3 animate-spin"
                      />
                      <RefreshCw v-else-if="needsRepair(deployment)" class="size-3" />
                      <Trash2 v-else class="size-3" />
                    </Button>
                  </div>
                </div>
                <p v-else class="py-3 text-[10px] text-muted-foreground">
                  {{ t("settings.resources.agents.empty") }}
                </p>
              </section>
            </div>
            <footer class="mt-3 border-t pt-2 text-[10px] text-muted-foreground">
              <p class="truncate">
                {{ t("settings.resources.tabs.skills") }}: {{ selectedAgent.global.skillPath }}
              </p>
              <p class="truncate">
                {{ t("settings.resources.tabs.mcp") }}:
                {{ selectedAgent.global.mcpPath || t("projectAi.mcpNotIntegrated") }}
              </p>
            </footer>
          </template>
        </template>
      </div>
    </div>

    <ResourceAgentLibraryDialog
      v-model:open="addDialogOpen"
      :agent-id="pendingAdd?.agent.id ?? ''"
      :agent-name="pendingAdd?.agent.name ?? ''"
      :kind="pendingAdd?.kind ?? 'skills'"
      :existing-resource-ids="
        pendingAdd
          ? resources(pendingAdd.agent.id, pendingAdd.kind).map((item) => item.resourceId)
          : []
      "
      :saving="adding"
      @save="addResources"
    />
    <Dialog :open="!!pendingOverwrite" @update:open="!$event && pendingOverwrite?.decide(null)">
      <DialogContent v-if="pendingOverwrite" class="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{{ t("settings.resources.global.overwriteTitle") }}</DialogTitle>
          <DialogDescription>
            {{
              t("settings.resources.global.overwriteDescription", {
                name: pendingOverwrite.resourceName,
                agent: pendingOverwrite.agentName,
              })
            }}
          </DialogDescription>
        </DialogHeader>
        <ul class="max-h-48 space-y-2 overflow-auto text-sm">
          <li v-for="peer in pendingOverwrite.peers" :key="peer.id">
            {{ peer.name }}
            <code class="block break-all text-xs text-muted-foreground">~/{{ peer.path }}</code>
          </li>
        </ul>
        <DialogFooter>
          <Button @click="pendingOverwrite.decide(false)">
            {{ t("settings.resources.global.currentOnly") }}
          </Button>
          <Button variant="destructive" @click="pendingOverwrite.decide(true)">
            {{ t("settings.resources.global.overwriteOthers") }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
    <ConfirmDialog
      :open="!!pendingChange"
      :title="
        t(
          pendingChange?.deployment.local
            ? 'settings.resources.agents.remove'
            : 'settings.resources.global.repairTitle',
        )
      "
      :description="
        t(
          pendingChange?.deployment.local
            ? 'settings.resources.agents.removeLocal'
            : 'settings.resources.global.repairDescription',
          {
            name: pendingChange?.deployment.name,
            agent: pendingChange?.agent.name,
          },
        )
      "
      :confirm-text="
        t(
          pendingChange?.deployment.local
            ? 'settings.resources.agents.remove'
            : 'settings.resources.global.repairConfirm',
        )
      "
      destructive
      @update:open="pendingChange = null"
      @confirm="confirmChange"
    />
  </section>
</template>
