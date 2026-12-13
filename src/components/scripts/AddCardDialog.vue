<script setup lang="ts">
/**
 * 「增加」卡片弹窗:左新建自定义命令(建完直接加入简化视图),右列出项目里的完整命令,
 * 逐条加/移出简化视图。数据复用项目资产与详情页首屏聚合两个共享 store,
 * 打开时各刷新一次(与「全部」视图的各卡片共用去重),隐藏项不参与挑选。
 *
 * 右侧按来源分组(自定义命令 / 包脚本 / Docker Compose / Spring Boot),各组可折叠;
 * 包脚本按 package.json、compose 按文件沿用「全部」视图的树形层级。
 */
import { computed, ref, watch, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import {
  Ban,
  ChevronRight,
  Container,
  FileCode,
  Folder,
  Leaf,
  Package,
  TerminalSquare,
} from "@lucide/vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import { Button } from "@/components/ui/button";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import CommandEditor from "@/components/scripts/CommandEditor.vue";
import PinPickRow from "@/components/scripts/PinPickRow.vue";
import PinStar from "@/components/scripts/PinStar.vue";
import { COMMAND_ICONS } from "@/lib/command-icons";
import { packageScriptCommand } from "@/lib/package-manager";
import { cmd } from "@/lib/tauri";
import { usePinsStore, type PinInput } from "@/stores/pins";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type { CustomCommand, HiddenKind, Project, ProjectOverview } from "@/types";

/** 一条可选命令:字段与各卡片的标记入参保持一致,保证同一条命令在两处标记的是同一个键 */
interface Row extends PinInput {
  /** v-for key(种类 + targetKey) */
  id: string;
  /** 行尾补充说明(构建工具等) */
  hint?: string;
}
/** 树形层级的一层:package.json 分组 / compose 文件;没有标题表示直接列命令 */
interface Group {
  key: string;
  title?: string;
  /** 标题行是否可折叠(单分组/单文件时与「全部」视图一致,只做静态标题) */
  collapsible?: boolean;
  icon?: Component;
  /** 分组自身可标记的命令(compose 文件:整份文件) */
  row?: Row;
  rows: Row[];
}
interface Section {
  key: "custom" | "package" | "compose" | "java";
  title: string;
  groups: Group[];
  /** 可标记的命令条数 */
  count: number;
}

const SECTION_ICONS: Record<Section["key"], Component> = {
  custom: TerminalSquare,
  package: Package,
  compose: Container,
  java: Leaf,
};

const props = defineProps<{ project: Project }>(),
  open = defineModel<boolean>("open", { required: true }),
  { t } = useI18n(),
  pins = usePinsStore(),
  assetsStore = useProjectAssetsStore(),
  overviewStore = useProjectOverviewStore(),
  overview = ref<ProjectOverview>({ hidden_items: [], custom_commands: [] }),
  loading = ref(false),
  /** 分组/分层的展开状态,默认全部展开 */
  openStates = ref<Record<string, boolean>>({}),
  formName = ref(""),
  formCommand = ref(""),
  formDescription = ref(""),
  formIcon = ref(""),
  submitting = ref(false);

function isOpen(key: string) {
  return openStates.value[key] ?? true;
}
function setOpen(key: string, value: boolean) {
  openStates.value[key] = value;
}
/** 包脚本分组标题:多分组时显示目录名(根目录用本地化文案),单分组不显示标题 */
function groupTitle(dir: string, multi: boolean) {
  if (!multi) {
    return undefined;
  }
  return dir === "." ? t("scripts.package.rootDir") : dir;
}

async function load() {
  loading.value = true;
  try {
    const [, data] = await Promise.all([
      assetsStore.refresh(props.project),
      overviewStore.refresh(props.project.id),
    ]);
    overview.value = data;
  } finally {
    loading.value = false;
  }
}
watch(open, (value) => {
  if (value) {
    void pins.ensureLoaded();
    void load();
  }
});

const assets = computed(() => assetsStore.assetsOf(props.project)),
  hiddenKeys = computed(
    () => new Set(overview.value.hidden_items.map((i) => `${i.kind}\n${i.targetKey}`)),
  ),
  hidden = (kind: HiddenKind, key: string) => hiddenKeys.value.has(`${kind}\n${key}`),
  /** 完整命令列表,按来源分组;已隐藏的分组/单条命令不参与挑选 */
  sections = computed<Section[]>(() => {
    const list: Section[] = [],
      custom: Row[] = overview.value.custom_commands.map((c) => ({
        id: `customCommand:${c.id}`,
        kind: "customCommand",
        targetKey: String(c.id),
        label: c.name,
        command: c.command,
      }));
    if (custom.length) {
      list.push({
        key: "custom",
        title: t("scripts.custom.title"),
        groups: [{ key: "custom", rows: custom }],
        count: custom.length,
      });
    }

    const scriptGroups = (assets.value?.package_scripts ?? [])
      .flatMap((g) =>
        hidden("packageFile", g.dir)
          ? []
          : [
              {
                dir: g.dir,
                rows: g.scripts
                  .filter((s) => !hidden("packageScript", `${g.dir}\n${s.name}`))
                  .map((s): Row => ({
                    id: `packageScript:${g.dir}\n${s.name}`,
                    kind: "packageScript",
                    targetKey: `${g.dir}\n${s.name}`,
                    label: s.name,
                    command: packageScriptCommand(g, s),
                    // 存相对目录而非绝对路径:项目迁移目录后标记仍可用(与 PackageScripts 卡片一致)
                    cwd: g.dir === "." ? undefined : g.dir,
                  })),
              },
            ],
      )
      .filter((g) => g.rows.length);
    if (scriptGroups.length) {
      // 多分组时才显示可折叠的分组头,单分组直接列命令(与「全部」视图一致)
      const multi = scriptGroups.length > 1;
      list.push({
        key: "package",
        title: t("scripts.package.title"),
        groups: scriptGroups.map(({ dir, rows }) => ({
          key: `package:${dir}`,
          title: groupTitle(dir, multi),
          collapsible: multi,
          icon: Folder,
          rows,
        })),
        count: scriptGroups.reduce((sum, g) => sum + g.rows.length, 0),
      });
    }

    const composeFiles = (assets.value?.compose_files ?? []).filter(
        (f) => !hidden("composeFile", f.path),
      ),
      composeGroups: Group[] = composeFiles.map((f) => {
        // compose 标记存的 command 为基础前缀,动作在执行时拼接(与 DockerCompose 卡片一致)
        const base = `docker compose -f "${f.path}"`;
        return {
          key: `compose:${f.path}`,
          title: f.path,
          // 单文件时标题不可折叠(与「全部」视图一致)
          collapsible: composeFiles.length > 1,
          icon: FileCode,
          row: {
            id: `composeFile:${f.path}`,
            kind: "composeFile",
            targetKey: f.path,
            label: f.path,
            command: base,
          },
          rows: f.services.map((s): Row => ({
            id: `composeService:${f.path}\n${s.name}`,
            kind: "composeService",
            targetKey: `${f.path}\n${s.name}`,
            label: s.name,
            command: base,
          })),
        };
      });
    if (composeGroups.length) {
      list.push({
        key: "compose",
        title: t("docker.title"),
        groups: composeGroups,
        count: composeGroups.reduce((sum, g) => sum + g.rows.length + 1, 0),
      });
    }

    const java: Row[] = (assets.value?.java_builds ?? [])
      .filter((g) => !hidden("javaBuild", `${g.dir}\n${g.tool}`))
      .map((g) => ({
        id: `javaBuild:${g.dir}\n${g.tool}`,
        kind: "javaBuild",
        targetKey: `${g.dir}\n${g.tool}`,
        label: g.dir === "." ? "Spring Boot" : `Spring Boot (${g.dir})`,
        command: g.run_command,
        cwd: g.run_dir === "." ? undefined : g.run_dir,
        hint: g.tool,
      }));
    if (java.length) {
      list.push({
        key: "java",
        title: t("java.title"),
        groups: [{ key: "java", rows: java }],
        count: java.length,
      });
    }
    return list;
  });

function pinned(row: Row) {
  return pins.isPinned(props.project.id, row.kind, row.targetKey);
}
async function toggle(row: Row) {
  try {
    await pins.setPinned(
      props.project.id,
      {
        kind: row.kind,
        targetKey: row.targetKey,
        label: row.label,
        command: row.command,
        cwd: row.cwd,
      },
      !pinned(row),
    );
  } catch (error) {
    toast.error(String(error));
  }
}

/** 新建自定义命令并直接加入简化视图,免得建完还要在右侧列表里再点一次 */
async function create() {
  if (!formName.value.trim() || !formCommand.value.trim() || submitting.value) {
    return;
  }
  submitting.value = true;
  try {
    const created = await cmd<CustomCommand>("create_custom_command", {
      projectId: props.project.id,
      name: formName.value.trim(),
      command: formCommand.value.trim(),
      description: formDescription.value.trim(),
      icon: formIcon.value,
    });
    await pins.setPinned(
      props.project.id,
      {
        kind: "customCommand",
        targetKey: String(created.id),
        label: created.name,
        command: created.command,
      },
      true,
    );
    toast.success(t("scripts.custom.created"));
    formName.value = "";
    formCommand.value = "";
    formDescription.value = "";
    formIcon.value = "";
    await load();
  } catch (error) {
    toast.error(String(error));
  } finally {
    submitting.value = false;
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <!-- 基类 sm:max-w-sm 在 ≥sm 层叠会盖掉普通 max-w-*,宽度必须用 sm: 变体覆盖 -->
    <DialogContent class="sm:max-w-[min(60rem,calc(100%-2rem))]">
      <DialogHeader>
        <DialogTitle>{{ t("pins.addDialogTitle") }}</DialogTitle>
      </DialogHeader>
      <div class="grid min-w-0 gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.25fr)]">
        <!-- 左:新建命令 -->
        <form class="flex min-w-0 flex-col gap-3" @submit.prevent="create">
          <h3 class="text-sm font-semibold">{{ t("scripts.custom.dialogNew") }}</h3>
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
                  formIcon === ''
                    ? 'border-primary bg-accent text-foreground'
                    : 'border-transparent'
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
          <Button
            type="submit"
            class="mt-auto self-start"
            :disabled="!formName.trim() || !formCommand.trim() || submitting"
          >
            {{ submitting ? t("common.saving") : t("common.create") }}
          </Button>
        </form>

        <!-- 右:完整命令列表,逐条加/移出简化视图 -->
        <div class="flex min-w-0 flex-col gap-2 lg:border-l lg:pl-4">
          <h3 class="text-sm font-semibold">{{ t("pins.allCommands") }}</h3>
          <ScrollArea class="h-[26rem]">
            <p v-if="loading" class="px-2 text-sm text-muted-foreground">
              {{ t("common.loading") }}
            </p>
            <p v-else-if="!sections.length" class="px-2 text-sm text-muted-foreground">
              {{ t("pins.allCommandsEmpty") }}
            </p>
            <!-- 来源分组:自定义命令 / 包脚本 / Docker Compose / Spring Boot,均可折叠 -->
            <Collapsible
              v-for="section in sections"
              :key="section.key"
              v-slot="{ open: sectionOpen }"
              :open="isOpen(section.key)"
              @update:open="setOpen(section.key, $event)"
            >
              <CollapsibleTrigger
                class="flex min-h-9 w-full items-center gap-2 rounded-md px-2 py-1 text-left hover:bg-accent"
              >
                <ChevronRight
                  class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
                  :class="{ 'rotate-90': sectionOpen }"
                />
                <component :is="SECTION_ICONS[section.key]" class="h-4 w-4 shrink-0" />
                <span class="min-w-0 flex-1 truncate text-sm font-medium">{{ section.title }}</span>
                <span class="shrink-0 text-xs text-muted-foreground">{{ section.count }}</span>
              </CollapsibleTrigger>
              <CollapsibleContent>
                <template v-for="group in section.groups" :key="group.key">
                  <!-- 可折叠的分组头:package.json 目录 / compose 文件 -->
                  <Collapsible
                    v-if="group.collapsible"
                    v-slot="{ open: groupOpen }"
                    :open="isOpen(group.key)"
                    @update:open="setOpen(group.key, $event)"
                  >
                    <div
                      class="flex min-h-8 items-center gap-2 rounded-md px-2 py-1 hover:bg-accent"
                    >
                      <CollapsibleTrigger class="flex min-w-0 flex-1 items-center gap-2 text-left">
                        <ChevronRight
                          class="h-3.5 w-3.5 shrink-0 text-muted-foreground transition-transform"
                          :class="{ 'rotate-90': groupOpen }"
                        />
                        <component
                          :is="group.icon"
                          class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                        />
                        <span
                          class="min-w-0 flex-1 truncate font-mono text-xs"
                          :title="group.title"
                          >{{ group.title }}</span
                        >
                      </CollapsibleTrigger>
                      <PinStar
                        v-if="group.row"
                        :pinned="pinned(group.row)"
                        @toggle="toggle(group.row)"
                      />
                    </div>
                    <CollapsibleContent>
                      <div class="flex flex-col pl-6">
                        <PinPickRow
                          v-for="row in group.rows"
                          :key="row.id"
                          :label="row.label"
                          :command="row.command"
                          :hint="row.hint"
                          :pinned="pinned(row)"
                          @toggle="toggle(row)"
                        />
                      </div>
                    </CollapsibleContent>
                  </Collapsible>
                  <!-- 不可折叠的静态分组头(单分组 / 单文件),或直接列命令 -->
                  <template v-else>
                    <div
                      v-if="group.title"
                      class="flex min-h-8 items-center gap-2 rounded-md px-2 py-1"
                    >
                      <component
                        :is="group.icon"
                        class="h-3.5 w-3.5 shrink-0 text-muted-foreground"
                      />
                      <span
                        class="min-w-0 flex-1 truncate font-mono text-xs"
                        :title="group.title"
                        >{{ group.title }}</span
                      >
                      <PinStar
                        v-if="group.row"
                        :pinned="pinned(group.row)"
                        @toggle="toggle(group.row)"
                      />
                    </div>
                    <div class="flex flex-col" :class="{ 'pl-6': group.title }">
                      <PinPickRow
                        v-for="row in group.rows"
                        :key="row.id"
                        :label="row.label"
                        :command="row.command"
                        :hint="row.hint"
                        :pinned="pinned(row)"
                        @toggle="toggle(row)"
                      />
                    </div>
                  </template>
                </template>
              </CollapsibleContent>
            </Collapsible>
          </ScrollArea>
        </div>
      </div>
    </DialogContent>
  </Dialog>
</template>
