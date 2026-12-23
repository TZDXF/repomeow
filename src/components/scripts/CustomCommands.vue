<script setup lang="ts">
import { onCliDataChanged } from "@/lib/cli-sync";
import { onProjectPageReactivated } from "@/composables/useProjectPageState";
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Ban, Copy, Pencil, Play, Plus, Star, TerminalSquare, Trash2 } from "@lucide/vue";
import type { UnlistenFn } from "@tauri-apps/api/event";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { Button } from "@/components/ui/button";
import { Card, CardAction, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { ContextMenuItem } from "@/components/ui/context-menu";
import { ContextMenuSeparator } from "reka-ui";
import { DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import CommandEditor from "@/components/scripts/CommandEditor.vue";
import CommandHookEnvHint from "@/components/scripts/CommandHookEnvHint.vue";
import ScriptItem from "@/components/scripts/ScriptItem.vue";
import { COMMAND_ICONS } from "@/lib/command-icons";
import { cmd, onListen } from "@/lib/tauri";
import { copyToClipboard } from "@/lib/utils";
import { usePinsStore } from "@/stores/pins";
import { useTerminalStore } from "@/stores/terminal";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type { CustomCommand, Project } from "@/types";

const { t } = useI18n(),
  props = defineProps<{ project: Project }>(),
  pinsStore = usePinsStore(),
  terminalStore = useTerminalStore(),
  overviewStore = useProjectOverviewStore(),
  commands = ref<CustomCommand[]>([]),
  dialogOpen = ref(false),
  editingId = ref<number | null>(null),
  formName = ref(""),
  formCommand = ref(""),
  formDescription = ref(""),
  formIcon = ref(""),
  submitting = ref(false);

async function load() {
  // 聚合 store 与 PackageScripts / DockerCompose 共享一次 get_project_overview IPC,
  // 内部已做失败兜底(返回空数据),失败时卡片按无命令显示
  const overview = await overviewStore.refresh(props.project.id);
  commands.value = overview.custom_commands;
}

watch(() => props.project.id, load, { immediate: true });
onProjectPageReactivated(load);
pinsStore.ensureLoaded();

// 问答的 add_custom_command 工具与本组件的增删改都会广播该事件,收到即重载列表,
// 保证问答里新建的命令不用离开页面就能在卡片中出现
let unlistenCommandsChanged: UnlistenFn | undefined;
onMounted(async () => {
  unlistenCommandsChanged = await onListen("projects://custom-commands-changed", () => {
    void load();
  });
});
onUnmounted(() => {
  unlistenCommandsChanged?.();
});

function openCreate() {
  editingId.value = null;
  formName.value = "";
  formCommand.value = "";
  formDescription.value = "";
  formIcon.value = "";
  dialogOpen.value = true;
}

function openEdit(c: CustomCommand) {
  editingId.value = c.id;
  formName.value = c.name;
  formCommand.value = c.command;
  formDescription.value = c.description;
  formIcon.value = c.icon;
  dialogOpen.value = true;
}

async function submit() {
  if (!formName.value.trim() || !formCommand.value.trim() || submitting.value) {
    return;
  }
  submitting.value = true;
  try {
    const args = {
      name: formName.value.trim(),
      command: formCommand.value.trim(),
      description: formDescription.value.trim(),
      icon: formIcon.value,
    };
    if (editingId.value == null) {
      await cmd("create_custom_command", { projectId: props.project.id, ...args });
      toast.success(t("scripts.custom.created"));
    } else {
      await cmd("update_custom_command", { id: editingId.value, ...args });
      toast.success(t("scripts.custom.updated"));
    }
    dialogOpen.value = false;
    await load();
  } catch (e) {
    toast.error(String(e));
  } finally {
    submitting.value = false;
  }
}

/** 待确认删除的自定义命令,ConfirmDialog 确认后执行 */
const pendingRemove = ref<CustomCommand | null>(null),
  removeConfirmOpen = computed({
    get: () => pendingRemove.value !== null,
    set: (v) => {
      if (!v) {
        pendingRemove.value = null;
      }
    },
  });

function remove(c: CustomCommand) {
  pendingRemove.value = c;
}

async function confirmRemove() {
  const c = pendingRemove.value;
  if (!c) {
    return;
  }
  try {
    await cmd("delete_custom_command", { id: c.id });
    await load();
    toast.success(t("scripts.custom.deleted"));
  } catch (e) {
    toast.error(String(e));
  }
}

async function run(c: CustomCommand) {
  try {
    await terminalStore.run(props.project, c.command, { kind: "custom", label: c.name });
    toast.success(t("scripts.custom.started", { name: c.name }));
  } catch (e) {
    toast.error(String(e));
  }
}

/** 切换自定义命令的「常用命令」标记(target_key 为命令 id,后端会在编辑/删除时同步) */
async function togglePin(c: CustomCommand) {
  const key = String(c.id),
    pinned = pinsStore.isPinned(props.project.id, "customCommand", key);
  try {
    await pinsStore.setPinned(
      props.project.id,
      { kind: "customCommand", targetKey: key, label: c.name, command: c.command },
      !pinned,
    );
  } catch (e) {
    toast.error(String(e));
  }
}

onCliDataChanged(["script"], load);
</script>

<template>
  <Card>
    <CardHeader class="pb-3">
      <CardTitle class="flex items-center gap-2 text-sm font-semibold">
        <TerminalSquare class="h-4 w-4" />
        {{ t("scripts.custom.title") }}
      </CardTitle>
      <CardAction>
        <Button size="sm" variant="outline" @click="openCreate">
          <Plus class="h-4 w-4" />
          {{ t("scripts.custom.new") }}
        </Button>
      </CardAction>
    </CardHeader>
    <CardContent>
      <p v-if="!commands.length" class="text-sm text-muted-foreground">
        {{ t("scripts.custom.empty") }}
      </p>
      <ScrollArea v-else class="max-h-[420px]">
        <div class="flex flex-col">
          <ScriptItem
            v-for="c in commands"
            :key="c.id"
            :name="c.name"
            :command="c.command"
            :description="c.description"
            :icon="c.icon"
            editable
            pinnable
            :pinned="pinsStore.isPinned(project.id, 'customCommand', String(c.id))"
            @run="run(c)"
            @edit="openEdit(c)"
            @delete="remove(c)"
            @toggle-pin="togglePin(c)"
          >
            <template #menu>
              <ContextMenuItem class="gap-2 text-xs" @select="run(c)">
                <Play class="h-3.5 w-3.5 text-emerald-600" />
                {{ t("scripts.item.run") }}
              </ContextMenuItem>
              <ContextMenuItem class="gap-2 text-xs" @select="copyToClipboard(c.command)">
                <Copy class="h-3.5 w-3.5" />
                {{ t("scripts.item.copy") }}
              </ContextMenuItem>
              <ContextMenuItem class="gap-2 text-xs" @select="togglePin(c)">
                <Star
                  class="h-3.5 w-3.5"
                  :class="{
                    'fill-yellow-400 text-yellow-500': pinsStore.isPinned(
                      project.id,
                      'customCommand',
                      String(c.id),
                    ),
                  }"
                />
                {{
                  pinsStore.isPinned(project.id, "customCommand", String(c.id))
                    ? t("pins.unpin")
                    : t("pins.pin")
                }}
              </ContextMenuItem>
              <ContextMenuSeparator />
              <ContextMenuItem class="gap-2 text-xs" @select="openEdit(c)">
                <Pencil class="h-3.5 w-3.5" />
                {{ t("scripts.item.edit") }}
              </ContextMenuItem>
              <ContextMenuItem class="gap-2 text-xs" variant="destructive" @select="remove(c)">
                <Trash2 class="h-3.5 w-3.5" />
                {{ t("scripts.item.delete") }}
              </ContextMenuItem>
            </template>
          </ScriptItem>
        </div>
      </ScrollArea>
    </CardContent>
  </Card>

  <Dialog v-model:open="dialogOpen">
    <!-- 基类 sm:max-w-sm 在 ≥sm 层叠会盖掉普通 max-w-*,宽度必须用 sm: 变体覆盖(同 DailyReportDialog) -->
    <DialogContent class="sm:max-w-[min(34rem,calc(100%-2rem))]">
      <DialogHeader>
        <DialogTitle>{{
          editingId == null ? t("scripts.custom.dialogNew") : t("scripts.custom.dialogEdit")
        }}</DialogTitle>
      </DialogHeader>
      <!-- field-sizing:content 的 textarea intrinsic 宽度会撑开 grid 轨道,form 作为 grid item 必须 min-w-0 截断(实测无它则长命令溢出弹窗) -->
      <form class="flex min-w-0 flex-col gap-3" @submit.prevent="submit">
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("scripts.custom.nameLabel") }}</label>
          <Input v-model="formName" :placeholder="t('scripts.custom.namePlaceholder')" />
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("scripts.custom.commandLabel") }}</label>
          <CommandEditor
            v-model="formCommand"
            :placeholder="t('scripts.custom.commandPlaceholder')"
          />
          <CommandHookEnvHint />
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("scripts.custom.descriptionLabel") }}</label>
          <Input
            v-model="formDescription"
            :placeholder="t('scripts.custom.descriptionPlaceholder')"
          />
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("scripts.custom.iconLabel") }}</label>
          <div class="grid grid-cols-8 gap-1">
            <button
              type="button"
              class="flex h-8 w-8 items-center justify-center rounded-md border text-muted-foreground transition-colors hover:bg-accent"
              :class="
                formIcon === '' ? 'border-primary bg-accent text-foreground' : 'border-transparent'
              "
              :title="t('scripts.custom.noIcon')"
              @click="formIcon = ''"
            >
              <Ban class="h-4 w-4" />
            </button>
            <button
              v-for="i in COMMAND_ICONS"
              :key="i.name"
              type="button"
              class="flex h-8 w-8 items-center justify-center rounded-md border text-muted-foreground transition-colors hover:bg-accent"
              :class="
                formIcon === i.name
                  ? 'border-primary bg-accent text-foreground'
                  : 'border-transparent'
              "
              :title="i.name"
              @click="formIcon = i.name"
            >
              <component :is="i.component" class="h-4 w-4" />
            </button>
          </div>
        </div>
        <DialogFooter>
          <Button type="submit" :disabled="!formName.trim() || !formCommand.trim() || submitting">
            {{ submitting ? t("common.saving") : t("common.save") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
  <ConfirmDialog
    v-model:open="removeConfirmOpen"
    :title="t('common.delete')"
    :description="t('scripts.custom.deleteConfirm', { name: pendingRemove?.name })"
    :confirm-text="t('common.delete')"
    destructive
    @confirm="confirmRemove"
  />
</template>
