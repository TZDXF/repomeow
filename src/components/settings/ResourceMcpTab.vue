<script setup lang="ts">
import { computed, onActivated, ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { onCliDataChanged } from "@/lib/cli-sync";
import { Copy, Pencil, Plus, Trash2 } from "@lucide/vue";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { DropdownMenuContent } from "@/components/common/project-floating-content";
import {
  deleteResourceMcpServer,
  listResourceMcpServers,
  type ResourceMcpServer,
} from "@/lib/resource-library";
import ResourceMcpEditDialog from "./ResourceMcpEditDialog.vue";
import ResourceAgentBadges from "./ResourceAgentBadges.vue";
import ResourceAgentAssignDialog from "./ResourceAgentAssignDialog.vue";
import { useGlobalResources } from "@/composables/use-global-resources";
import { useSettingsStore } from "@/stores/settings";
import { copyToClipboard } from "@/lib/utils";
import {
  formatResourceMcpForCopy,
  ResourceMcpFormatError,
  type ResourceMcpCopyFormat,
} from "@/lib/resource-mcp-format";

const { t } = useI18n(),
  settings = useSettingsStore(),
  global = useGlobalResources("mcp"),
  loading = ref(true),
  servers = ref<ResourceMcpServer[]>([]),
  editDialogOpen = ref(false),
  /** null = 新建;非 null = 编辑该服务器 */
  editingServer = ref<ResourceMcpServer | null>(null),
  assigningServer = ref<ResourceMcpServer | null>(null),
  assignDialogOpen = ref(false),
  openCopyMenuId = ref<string | null>(null),
  pendingDelete = ref<ResourceMcpServer | null>(null),
  deleteConfirmOpen = computed({
    get: () => pendingDelete.value !== null,
    set: (v) => {
      if (!v) {
        pendingDelete.value = null;
      }
    },
  });

function endpointSummary(server: ResourceMcpServer): string {
  if (server.transport === "stdio") {
    return [server.command ?? "", ...(server.args ?? [])].filter(Boolean).join(" ");
  }
  return server.url ?? "";
}

async function load() {
  loading.value = true;
  try {
    servers.value = await listResourceMcpServers();
  } catch (e) {
    toast.error(String(e));
  } finally {
    loading.value = false;
  }
}

// 与 Skills / Agent 工具页一致,切回标签时同步资源库与全局部署状态。
onActivated(() => {
  void load();
  void global.load();
});
// CLI 新建/更新/删除 MCP 后刷新列表,编辑对话框内部草稿不受列表重读覆盖。
onCliDataChanged(["resource"], load);

function openCreate() {
  editingServer.value = null;
  editDialogOpen.value = true;
}

function openEdit(server: ResourceMcpServer) {
  editingServer.value = server;
  editDialogOpen.value = true;
}

function askDelete(server: ResourceMcpServer) {
  pendingDelete.value = server;
}

function openAssign(server: ResourceMcpServer) {
  assigningServer.value = server;
  assignDialogOpen.value = true;
}

function setCopyMenuOpen(serverId: string, open: boolean) {
  openCopyMenuId.value = open ? serverId : null;
}

async function copyServerConfig(server: ResourceMcpServer, format: ResourceMcpCopyFormat) {
  try {
    await copyToClipboard(formatResourceMcpForCopy(server, format));
  } catch (e) {
    if (e instanceof ResourceMcpFormatError) {
      toast.error(t(`settings.resources.mcp.copy.${e.code}`));
    } else {
      toast.error(String(e));
    }
  }
}

async function assignAgents(agentIds: string[]) {
  const server = assigningServer.value;
  if (!server || !global.snapshot.value) {
    return;
  }
  const agents = global.snapshot.value.targets.filter((target) => agentIds.includes(target.id));
  if (await global.add(server.id, server.name, agents)) {
    assignDialogOpen.value = false;
  }
}

async function confirmDelete() {
  const server = pendingDelete.value;
  if (!server) {
    return;
  }
  try {
    if (!(await global.remove(server.id, server.name))) {
      return;
    }
    await deleteResourceMcpServer(server.id);
    servers.value = servers.value.filter((s) => s.id !== server.id);
    toast.success(t("settings.resources.mcp.deleted"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    pendingDelete.value = null;
  }
}
</script>

<template>
  <section>
    <div class="flex items-center justify-between gap-2">
      <p class="text-sm text-muted-foreground">
        {{ t("settings.resources.mcp.description") }}
      </p>
      <div class="flex shrink-0 items-center gap-2">
        <Button size="sm" class="h-8 gap-1.5" @click="openCreate">
          <Plus class="h-3.5 w-3.5" />
          {{ t("settings.resources.mcp.create") }}
        </Button>
      </div>
    </div>

    <p v-if="loading" class="mt-6 text-center text-xs text-muted-foreground">
      {{ t("common.loading") }}
    </p>
    <div v-else-if="servers.length" class="mt-4 flex flex-col gap-2">
      <div v-for="server in servers" :key="server.id" class="group rounded-lg border px-3 py-2.5">
        <div class="flex items-center gap-3">
          <div class="min-w-0 flex-1">
            <div class="flex min-w-0 items-center gap-2">
              <p class="truncate text-sm font-medium">{{ server.name }}</p>
              <Badge variant="outline" class="shrink-0 text-[10px]">
                {{ t(`settings.resources.mcp.transports.${server.transport}`) }}
              </Badge>
            </div>
            <p v-if="server.description" class="mt-0.5 truncate text-xs text-muted-foreground">
              {{ server.description }}
            </p>
            <code class="mt-0.5 block truncate text-[11px] text-muted-foreground">
              {{ endpointSummary(server) }}
            </code>
          </div>

          <span
            class="flex shrink-0 items-center transition-opacity focus-within:opacity-100"
            :class="
              openCopyMenuId === server.id ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'
            "
          >
            <DropdownMenu
              :open="openCopyMenuId === server.id"
              @update:open="setCopyMenuOpen(server.id, $event)"
            >
              <DropdownMenuTrigger as-child>
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-7 w-7"
                  :title="t('settings.resources.mcp.copy.menu')"
                  :aria-label="t('settings.resources.mcp.copy.menu')"
                >
                  <Copy class="h-3.5 w-3.5" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end" class="w-48">
                <DropdownMenuItem
                  class="cursor-pointer text-xs"
                  @click="copyServerConfig(server, 'codex')"
                >
                  {{ t("settings.resources.mcp.copy.codex") }}
                </DropdownMenuItem>
                <DropdownMenuItem
                  class="cursor-pointer text-xs"
                  @click="copyServerConfig(server, 'json')"
                >
                  {{ t("settings.resources.mcp.copy.json") }}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7"
              :title="t('common.edit')"
              @click="openEdit(server)"
            >
              <Pencil class="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="ghost"
              size="icon"
              class="h-7 w-7 text-destructive"
              :title="t('common.delete')"
              @click="askDelete(server)"
            >
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </span>
        </div>
        <ResourceAgentBadges
          :resource-id="server.id"
          :resource-name="server.name"
          :targets="global.snapshot.value?.targets ?? []"
          :deployments="global.snapshot.value?.deployments ?? []"
          :hidden-agents="settings.hiddenResourceAgents"
          :agent-order="settings.resourceAgentOrder"
          :busy="global.busy.value"
          @add="openAssign(server)"
        />
      </div>
    </div>
    <p
      v-else
      class="mt-6 rounded-md border border-dashed px-3 py-8 text-center text-xs text-muted-foreground"
    >
      {{ t("settings.resources.mcp.empty") }}
    </p>

    <ResourceMcpEditDialog v-model:open="editDialogOpen" :server="editingServer" @saved="load" />
    <ResourceAgentAssignDialog
      v-model:open="assignDialogOpen"
      kind="mcp"
      :resource-name="assigningServer?.name ?? ''"
      :targets="global.snapshot.value?.targets ?? []"
      :deployments="
        global.snapshot.value?.deployments.filter(
          (item) => item.resourceId === assigningServer?.id,
        ) ?? []
      "
      :hidden-agents="settings.hiddenResourceAgents"
      :agent-order="settings.resourceAgentOrder"
      :saving="global.busy.value !== null"
      @save="assignAgents"
    />
    <ConfirmDialog
      v-model:open="deleteConfirmOpen"
      :title="t('common.delete')"
      :description="t('settings.resources.mcp.deleteConfirm', { name: pendingDelete?.name })"
      :confirm-text="t('common.delete')"
      destructive
      @confirm="confirmDelete"
    >
      <ul class="max-h-48 overflow-auto text-xs text-muted-foreground">
        <li v-for="label in global.removalSummary(pendingDelete?.id)" :key="label">{{ label }}</li>
      </ul>
    </ConfirmDialog>
  </section>
</template>
