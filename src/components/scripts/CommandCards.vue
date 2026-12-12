<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useLocalStorage } from "@vueuse/core";
import { useI18n } from "vue-i18n";
import { VueDraggable } from "vue-draggable-plus";
import { Play, StarOff, Pencil, Terminal, MoreHorizontal } from "@lucide/vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import { toast } from "vue-sonner";
import { ContextMenu, ContextMenuTrigger, ContextMenuItem } from "@/components/ui/context-menu";
import { ContextMenuSeparator } from "reka-ui";
import {
  ContextMenuContent,
  DropdownMenuContent,
} from "@/components/common/project-floating-content";
import { DropdownMenu, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useTerminalStore } from "@/stores/terminal";
import { cardSessionId, cardIcon, orderCards } from "@/lib/command-cards";
import { COMMAND_ICONS, commandIcon } from "@/lib/command-icons";
import { usePinnedRunner } from "@/composables/usePinnedRunner";
import { usePinsStore } from "@/stores/pins";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type { Project, PinnedCommand } from "@/types";

interface Appearance {
  name?: string;
  description?: string;
  icon?: string;
}
const props = defineProps<{ project: Project }>(),
  { t } = useI18n(),
  pins = usePinsStore(),
  overview = useProjectOverviewStore(),
  emit = defineEmits<{ selectTerminal: [id: number] }>(),
  terminal = useTerminalStore(),
  { runPinned, runCompose } = usePinnedRunner(props, (id) => emit("selectTerminal", id)),
  projectId = props.project.id,
  order = useLocalStorage<number[]>(`repomeow.command-order.${projectId}`, []),
  styles = useLocalStorage<Record<number, Appearance>>(`repomeow.command-cards.${projectId}`, {}),
  favorites = computed(() => pins.pinsOf(projectId)),
  cards = computed({
    get() {
      return orderCards(favorites.value, order.value);
    },
    set(items: PinnedCommand[]) {
      order.value = items.map((p) => p.id);
    },
  }),
  editing = ref<PinnedCommand>(),
  draft = ref<Appearance>({}),
  opened = computed({
    get: () => !!editing.value,
    set(value: boolean) {
      if (!value) {
        editing.value = undefined;
      }
    },
  });

watch(
  favorites,
  (items) => {
    if (items.some((p) => p.kind === "customCommand")) {
      void overview.refresh(projectId);
    }
    if (editing.value && !items.some((p) => p.id === editing.value?.id)) {
      editing.value = undefined;
    }
  },
  { immediate: true },
);

function compose(p: PinnedCommand) {
  return p.kind === "composeService" || p.kind === "composeFile";
}
function defaults(p: PinnedCommand) {
  const known = p.kind === "packageScript" && ["dev", "start", "build"].includes(p.label),
    custom =
      p.kind === "customCommand"
        ? overview.cached(projectId)?.custom_commands.find((c) => String(c.id) === p.target_key)
        : undefined,
    context = p.kind === "composeService" ? p.target_key.split("\n")[0] : p.cwd,
    description = custom?.description || t(known ? `pins.${p.label}Desc` : `pins.${p.kind}`);
  return {
    name: known ? t(`pins.${p.label}`) : p.label,
    description: context && context !== "." ? `${description} · ${context}` : description,
    icon: cardIcon(p),
  };
}
const appearances = computed(
  () => new Map(favorites.value.map((p) => [p.id, { ...defaults(p), ...styles.value[p.id] }])),
);
function selectExisting(pin: PinnedCommand) {
  const id = cardSessionId(props.project, pin, terminal.sessions);
  if (id !== undefined) {
    emit("selectTerminal", id);
  }
}
function run(pin: PinnedCommand) {
  return compose(pin) ? runCompose(pin, "up -d") : runPinned(pin);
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
  draft.value = { ...appearances.value.get(p.id) };
}
function save() {
  const p = editing.value;
  if (!p) {
    return;
  }
  const base = defaults(p),
    override: Appearance = {};
  for (const key of ["name", "description", "icon"] as const) {
    const value = draft.value[key]?.trim();
    if (value && value !== base[key]) {
      override[key] = value;
    }
  }
  styles.value[p.id] = override;
  opened.value = false;
}
</script>
<template>
  <div class="px-6 pb-3">
    <VueDraggable
      v-if="cards.length"
      v-model="cards"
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
              class="group flex h-full min-w-0 cursor-grab items-center rounded-lg border bg-card text-card-foreground transition-colors hover:border-primary/40 hover:bg-accent/30"
            >
              <button
                type="button"
                class="flex cursor-grab active:cursor-grabbing min-h-17 min-w-0 flex-1 select-none items-center gap-2.5 self-stretch rounded-lg py-2 pl-3 pr-1 text-left"
                :title="t('pins.run', { name: appearances.get(pin.id)?.name })"
                :aria-label="t('pins.run', { name: appearances.get(pin.id)?.name })"
                @click="selectExisting(pin)"
                @dblclick="run(pin)"
                @keydown.enter.prevent="!$event.repeat && run(pin)"
              >
                <span
                  class="flex size-8 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary"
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
              <div class="flex shrink-0 flex-col items-center pr-1 text-muted-foreground">
                <Button
                  variant="ghost"
                  size="icon"
                  class="card-action size-7 opacity-0 pointer-events-none transition-opacity group-hover:opacity-100 group-hover:pointer-events-auto focus-visible:opacity-100 focus-visible:pointer-events-auto"
                  :title="t('pins.edit')"
                  :aria-label="t('pins.edit')"
                  @click="edit(pin)"
                  ><Pencil class="size-3.5"
                /></Button>
                <template v-if="compose(pin)">
                  <DropdownMenu
                    ><DropdownMenuTrigger as-child
                      ><Button
                        variant="ghost"
                        size="icon"
                        class="card-action size-7"
                        :title="t('docker.more')"
                        ><MoreHorizontal class="size-4" /></Button></DropdownMenuTrigger
                    ><DropdownMenuContent align="end">
                      <DropdownMenuItem @select="runCompose(pin, 'build')">{{
                        t("docker.build")
                      }}</DropdownMenuItem>
                      <DropdownMenuItem @select="runCompose(pin, 'up -d --build')">{{
                        t("docker.buildUp")
                      }}</DropdownMenuItem>
                      <DropdownMenuItem @select="runCompose(pin, 'restart')">{{
                        t("docker.restart")
                      }}</DropdownMenuItem>
                      <DropdownMenuItem
                        class="text-destructive"
                        @select="runCompose(pin, pin.kind === 'composeFile' ? 'down' : 'stop')"
                        >{{
                          t(pin.kind === "composeFile" ? "docker.down" : "docker.stop")
                        }}</DropdownMenuItem
                      >
                    </DropdownMenuContent></DropdownMenu
                  >
                </template>
              </div>
            </div>
          </ContextMenuTrigger>
          <ContextMenuContent class="w-44">
            <ContextMenuItem @select="run(pin)"
              ><Play class="size-4 text-emerald-600" />{{ t("scripts.item.run") }}</ContextMenuItem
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
    </VueDraggable>
    <Dialog v-model:open="opened"
      ><DialogContent
        ><DialogHeader
          ><DialogTitle>{{ t("pins.edit") }}</DialogTitle></DialogHeader
        >
        <label class="grid gap-2 text-sm"
          >{{ t("scripts.custom.nameLabel") }}<Input v-model="draft.name"
        /></label>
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
          ><Button :disabled="!draft.name?.trim()" @click="save">{{
            t("common.save")
          }}</Button></DialogFooter
        >
      </DialogContent></Dialog
    >
  </div>
</template>
