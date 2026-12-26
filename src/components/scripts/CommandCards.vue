<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { VueDraggable } from "vue-draggable-plus";
import { Copy, Play, Plus, StarOff, Pencil, Terminal, Hammer, RotateCw, Square } from "@lucide/vue";
import CommandEditor from "@/components/scripts/CommandEditor.vue";
import { cmd } from "@/lib/tauri";
import { copyToClipboard } from "@/lib/utils";
import { useProjectOverviewStore } from "@/stores/project-overview";
import Dialog from "@/components/common/ProjectDialog.vue";
import AddCardDialog from "@/components/scripts/AddCardDialog.vue";
import { toast } from "vue-sonner";
import { ContextMenu, ContextMenuTrigger, ContextMenuItem } from "@/components/ui/context-menu";
import { ContextMenuSeparator } from "reka-ui";
import { ContextMenuContent } from "@/components/common/project-floating-content";
import { DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useTerminalStore } from "@/stores/terminal";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { onProjectPageReactivated } from "@/composables/useProjectPageState";
import { onCliDataChanged, PROJECT_ASSET_CHANGED_DOMAINS } from "@/lib/cli-sync";
import ComposePortList from "@/components/project/ComposePortList.vue";
import { composePortsForPin } from "@/lib/docker-ports";
import { cardSessionId, cardIcon, orderCards, composeCommand } from "@/lib/command-cards";
import { COMMAND_ICONS, commandIcon } from "@/lib/command-icons";
import { usePinnedRunner } from "@/composables/usePinnedRunner";
import { usePinsStore } from "@/stores/pins";
import type { ComposePort, Project, PinnedCommand } from "@/types";

interface Appearance {
  name?: string;
  description?: string;
  icon?: string;
}
const props = defineProps<{ project: Project }>(),
  { t } = useI18n(),
  pins = usePinsStore(),
  overview = useProjectOverviewStore(),
  assetsStore = useProjectAssetsStore(),
  emit = defineEmits<{ selectTerminal: [id: number] }>(),
  terminal = useTerminalStore(),
  { runPinned, runCompose } = usePinnedRunner(props, (id) => emit("selectTerminal", id)),
  projectId = props.project.id,
  pendingOrder = ref<number[]>(),
  favorites = computed(() => pins.pinsOf(projectId)),
  cards = computed({
    get() {
      return pendingOrder.value ? orderCards(favorites.value, pendingOrder.value) : favorites.value;
    },
    set(items: PinnedCommand[]) {
      void reorder(items.map((p) => p.id));
    },
  }),
  editing = ref<PinnedCommand>(),
  draftCommand = ref(""),
  saving = ref(false),
  canSave = computed(
    () =>
      !saving.value &&
      !!draft.value.name?.trim() &&
      (editing.value?.kind !== "customCommand" || !!draftCommand.value.trim()),
  ),
  draft = ref<Appearance>({}),
  addOpen = ref(false),
  opened = computed({
    get: () => !!editing.value,
    set(value: boolean) {
      if (!value) {
        editing.value = undefined;
      }
    },
  });

async function reorder(ids: number[]) {
  pendingOrder.value = ids;
  try {
    await pins.changeCard(projectId, { action: "reorder", ids });
  } catch (error) {
    toast.error(String(error));
  } finally {
    pendingOrder.value = undefined;
  }
}
watch(favorites, (items) => {
  if (editing.value && !items.some((p) => p.id === editing.value?.id)) {
    editing.value = undefined;
  }
});

function compose(p: PinnedCommand) {
  return p.kind === "composeService" || p.kind === "composeFile";
}
const composeFiles = computed(() => assetsStore.assetsOf(props.project)?.compose_files ?? []),
  cardPortsMap = computed(
    () => new Map(cards.value.map((p) => [p.id, composePortsForPin(p, composeFiles.value)])),
  ),
  hasComposeCards = computed(() => favorites.value.some(compose));

function cardPorts(p: PinnedCommand): ComposePort[] {
  return cardPortsMap.value.get(p.id) ?? [];
}

// 简化视图下 PackageScripts / DockerCompose 卡片未挂载,compose 端口数据需在此主动拉取;
// assetsStore.refresh 内部合并进行中请求并保留旧数据,切回页面时再校验一次外部端口改动。
watch(
  () => [props.project.path, hasComposeCards.value] as const,
  ([, has]) => {
    if (has) {
      void assetsStore.refresh(props.project);
    }
  },
  { immediate: true },
);
onProjectPageReactivated(() => {
  if (hasComposeCards.value) {
    return assetsStore.refresh(props.project);
  }
});
// 与 App.vue 的 assetsStore 失效域严格对齐(App.vue 先注册先执行),同步重扫以保持端口最新;
// script 域(Hook/自定义命令)不影响磁盘扫描资产,既不触发目录重扫也不会清空缓存。
onCliDataChanged(PROJECT_ASSET_CHANGED_DOMAINS, () => {
  if (hasComposeCards.value) {
    return assetsStore.refresh(props.project);
  }
});
function defaults(p: PinnedCommand) {
  const known = p.kind === "packageScript" && ["dev", "start", "build"].includes(p.label),
    context = p.kind === "composeService" ? p.target_key.split("\n")[0] : p.cwd,
    description = p.description || t(known ? `pins.${p.label}Desc` : `pins.${p.kind}`);
  return {
    name: known ? t(`pins.${p.label}`) : p.label,
    description: context && context !== "." ? `${description} · ${context}` : description,
    icon: cardIcon(p),
  };
}
const appearances = computed(
  () =>
    new Map(
      favorites.value.map((p) => {
        const base = defaults(p);
        return [
          p.id,
          {
            name: p.card_name ?? base.name,
            description: p.card_description ?? base.description,
            icon: p.card_icon ?? base.icon,
          },
        ];
      }),
    ),
);
function selectExisting(pin: PinnedCommand) {
  const id = cardSessionId(props.project, pin, terminal.sessions);
  if (id !== undefined) {
    emit("selectTerminal", id);
  }
}
/** 启动按钮:compose 走 up -d,其余执行标记时存下的命令 */
function start(pin: PinnedCommand) {
  return compose(pin) ? runCompose(pin, "up -d") : runPinned(pin);
}
/** 构建并启动(仅 compose 卡片有该按钮) */
function buildUp(pin: PinnedCommand) {
  return runCompose(pin, "up -d --build");
}
/** 双击/回车:普通卡片运行命令,compose 卡片构建并启动 */
function run(pin: PinnedCommand) {
  return compose(pin) ? buildUp(pin) : runPinned(pin);
}
async function unpin(pin: PinnedCommand) {
  try {
    await pins.setPinned(
      pin.project_id,
      { kind: pin.kind, targetKey: pin.target_key, label: pin.label, command: pin.command },
      false,
    );
  } catch (error) {
    toast.error(String(error));
  }
}
function edit(p: PinnedCommand) {
  editing.value = p;
  draftCommand.value = p.command;
  draft.value = { ...appearances.value.get(p.id) };
}
async function save() {
  const p = editing.value;
  if (!p || !canSave.value) {
    return;
  }
  const base = defaults(p),
    overrides = { name: "", description: "", icon: "" };
  for (const key of ["name", "description", "icon"] as const) {
    const value = draft.value[key]?.trim();
    if (value && value !== base[key]) {
      overrides[key] = value;
    }
  }
  saving.value = true;
  try {
    const command = draftCommand.value.trim();
    if (p.kind === "customCommand" && command !== p.command) {
      // 卡片外观可能覆盖了原始名称、描述和图标，保存命令时保留源记录的字段。
      const { custom_commands } = await overview.refresh(projectId);
      const source = custom_commands.find((item) => String(item.id) === p.target_key);
      if (!source) {
        toast.error(t("errors.command_not_found"));
        return;
      }
      await cmd("update_custom_command", {
        id: source.id,
        name: source.name,
        description: source.description,
        icon: source.icon,
        command,
      });
    }
    if (
      overrides.name !== (p.card_name ?? "") ||
      overrides.description !== (p.card_description ?? "") ||
      overrides.icon !== (p.card_icon ?? "")
    ) {
      await pins.changeCard(
        projectId,
        Object.values(overrides).some(Boolean)
          ? { action: "update", id: p.id, ...overrides }
          : { action: "reset", id: p.id },
      );
    }
    if (editing.value === p) {
      opened.value = false;
    }
  } catch (error) {
    toast.error(String(error));
  } finally {
    saving.value = false;
  }
}
</script>
<template>
  <div class="px-6 pb-3">
    <!-- draggable="article":只有常用命令卡片参与拖拽与排序计数,末尾的「增加」卡片不可拖动、
         始终排在最后一张卡片之后(同一网格内,行满才换行) -->
    <VueDraggable
      v-model="cards"
      draggable="article"
      :disabled="!!pendingOrder"
      :animation="160"
      :force-fallback="true"
      :fallback-tolerance="5"
      filter=".card-action"
      :prevent-on-filter="false"
      ghost-class="opacity-40"
      class="grid grid-cols-[repeat(auto-fill,minmax(min(100%,15rem),1fr))] gap-2.5"
    >
      <article v-for="pin in cards" :key="pin.id" class="min-w-0 touch-none">
        <ContextMenu>
          <ContextMenuTrigger as-child>
            <div
              class="group flex h-full min-w-0 flex-col rounded-lg border bg-card text-card-foreground transition-colors hover:border-primary/40 hover:bg-accent/30"
            >
              <div class="flex min-w-0 flex-1 items-center">
                <button
                  type="button"
                  class="flex cursor-default min-h-17 min-w-0 flex-1 select-none items-center gap-2.5 self-stretch rounded-lg py-2 pl-3 pr-1 text-left"
                  :aria-label="
                    t(compose(pin) ? 'pins.runBuildUp' : 'pins.run', {
                      name: appearances.get(pin.id)?.name,
                    })
                  "
                  @click="selectExisting(pin)"
                  @dblclick="run(pin)"
                  @keydown.enter.prevent="!$event.repeat && run(pin)"
                >
                  <span
                    class="flex size-8 shrink-0 cursor-grab items-center justify-center rounded-lg bg-primary/10 text-primary active:cursor-grabbing"
                    ><component
                      :is="commandIcon(appearances.get(pin.id)?.icon ?? '') ?? Terminal"
                      class="size-4"
                  /></span>
                  <span class="min-w-0 flex-1"
                    ><span class="block truncate text-sm font-semibold">{{
                      appearances.get(pin.id)?.name
                    }}</span
                    ><span
                      class="mt-0.5 line-clamp-2 break-words text-xs leading-4 text-muted-foreground"
                      >{{ appearances.get(pin.id)?.description }}</span
                    ></span
                  >
                </button>
                <!-- 操作区横向排列:编辑仅悬停显示(占位不变,不会挤动常显按钮),
                   启动/构建并启动常显;compose 卡片不再提供三点菜单 -->
                <div class="flex shrink-0 items-center gap-0.5 pr-1 text-muted-foreground">
                  <Button
                    variant="ghost"
                    size="icon"
                    class="card-action size-7 opacity-0 pointer-events-none transition-opacity group-hover:opacity-100 group-hover:pointer-events-auto focus-visible:opacity-100 focus-visible:pointer-events-auto"
                    :aria-label="t('pins.edit')"
                    @click="edit(pin)"
                    ><Pencil class="size-3.5"
                  /></Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    class="card-action size-7 text-emerald-600"
                    :aria-label="compose(pin) ? t('docker.up') : t('scripts.item.run')"
                    @click="start(pin)"
                    ><Play class="size-3.5"
                  /></Button>
                  <Button
                    v-if="compose(pin)"
                    variant="ghost"
                    size="icon"
                    class="card-action size-7 text-emerald-600"
                    :aria-label="t('docker.buildUp')"
                    @click="buildUp(pin)"
                    ><Hammer class="size-3.5"
                  /></Button>
                </div>
              </div>
              <ComposePortList
                v-if="cardPorts(pin).length"
                :ports="cardPorts(pin)"
                class="px-3 pb-2"
              />
            </div>
          </ContextMenuTrigger>
          <ContextMenuContent class="w-44">
            <ContextMenuItem @select="start(pin)"
              ><Play class="size-4 text-emerald-600" />{{ t("scripts.item.run") }}</ContextMenuItem
            >
            <!-- 三点菜单移除后,compose 的其余动作并入右键菜单,避免功能丢失 -->
            <template v-if="compose(pin)">
              <ContextMenuItem @select="buildUp(pin)"
                ><Hammer class="size-4 text-emerald-600" />{{
                  t("docker.buildUp")
                }}</ContextMenuItem
              >
              <ContextMenuItem @select="runCompose(pin, 'build')"
                ><Hammer class="size-4 text-sky-600" />{{ t("docker.build") }}</ContextMenuItem
              >
              <ContextMenuItem @select="runCompose(pin, 'restart')"
                ><RotateCw class="size-4 text-amber-600" />{{
                  t("docker.restart")
                }}</ContextMenuItem
              >
              <ContextMenuItem
                @select="runCompose(pin, pin.kind === 'composeFile' ? 'down' : 'stop')"
                ><Square class="size-4 text-red-600" />{{
                  t(pin.kind === "composeFile" ? "docker.down" : "docker.stop")
                }}</ContextMenuItem
              >
            </template>
            <ContextMenuItem
              @select="copyToClipboard(compose(pin) ? composeCommand(pin, 'up -d') : pin.command)"
              ><Copy class="size-4" />{{ t("scripts.item.copy") }}</ContextMenuItem
            >
            <ContextMenuItem @select="edit(pin)"
              ><Pencil class="size-4" />{{ t("pins.edit") }}</ContextMenuItem
            >
            <ContextMenuSeparator class="-mx-1 my-1 h-px bg-border" />
            <ContextMenuItem @select="unpin(pin)"
              ><StarOff class="size-4" />{{ t("pins.unmark") }}</ContextMenuItem
            >
          </ContextMenuContent>
        </ContextMenu>
      </article>
      <!-- 末尾的「增加」卡片:新建命令,或从完整命令列表里挑选加入简化视图 -->
      <button
        type="button"
        class="flex min-h-17 items-center justify-center gap-2 rounded-lg border border-dashed text-sm text-muted-foreground transition-colors hover:border-primary/40 hover:bg-accent/30 hover:text-foreground"
        :title="t('pins.addCardHint')"
        @click="addOpen = true"
      >
        <Plus class="size-4" />
        {{ t("pins.addCard") }}
      </button>
    </VueDraggable>
    <Dialog v-model:open="opened"
      ><DialogContent class="max-h-[90vh] overflow-y-auto"
        ><DialogHeader
          ><DialogTitle>{{ t("pins.edit") }}</DialogTitle></DialogHeader
        >
        <label class="grid gap-2 text-sm"
          >{{ t("scripts.custom.nameLabel") }}<Input v-model="draft.name"
        /></label>
        <div v-if="editing?.kind === 'customCommand'" class="grid min-w-0 gap-2 text-sm">
          {{ t("scripts.custom.commandLabel") }}
          <CommandEditor
            v-model="draftCommand"
            :placeholder="t('scripts.custom.commandPlaceholder')"
          />
        </div>
        <label class="grid gap-2 text-sm"
          >{{ t("scripts.custom.descriptionLabel") }}<Input v-model="draft.description"
        /></label>
        <div class="text-sm">{{ t("scripts.custom.iconLabel") }}</div>
        <div class="flex flex-wrap gap-1">
          <button
            v-for="icon in COMMAND_ICONS"
            :key="icon.name"
            class="flex size-9 items-center justify-center rounded-lg hover:bg-accent"
            :class="
              draft.icon === icon.name
                ? 'bg-primary/10 text-primary ring-1 ring-primary'
                : 'text-muted-foreground'
            "
            :aria-pressed="draft.icon === icon.name"
            :aria-label="icon.name"
            @click="draft.icon = icon.name"
          >
            <component :is="icon.component" class="size-4" />
          </button>
        </div>
        <DialogFooter
          ><Button
            variant="ghost"
            class="mr-auto"
            @click="editing && (draft = defaults(editing))"
            >{{ t("pins.reset") }}</Button
          ><Button variant="outline" @click="opened = false">{{ t("common.cancel") }}</Button
          ><Button :disabled="!canSave" @click="save">{{ t("common.save") }}</Button></DialogFooter
        >
      </DialogContent></Dialog
    >
    <AddCardDialog v-model:open="addOpen" :project="project" />
  </div>
</template>
