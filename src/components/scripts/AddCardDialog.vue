<script setup lang="ts">
/**
 * 「增加」卡片弹窗:左新建自定义命令(建完直接加入简化视图),右列出项目里的完整命令,
 * 逐条加/移出简化视图。数据复用项目资产与详情页首屏聚合两个共享 store,
 * 打开时各刷新一次(与「全部」视图的各卡片共用去重),隐藏项不参与挑选。
 *
 * 右侧按来源分组(自定义命令 / 包脚本 / Docker Compose / Spring Boot),各组可折叠;
 * 包脚本按 package.json、compose 按文件沿用「全部」视图的树形层级。
 */
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Ban } from "@lucide/vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import { Button } from "@/components/ui/button";
import { DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import CommandEditor from "@/components/scripts/CommandEditor.vue";
import CommandHookEnvHint from "@/components/scripts/CommandHookEnvHint.vue";
import {
  buildCommandSourceSections,
  type CommandSourceRow,
  type CommandSourceSection,
} from "@/lib/command-source-tree";
import PinStar from "@/components/scripts/PinStar.vue";
import CommandSourceTree from "@/components/scripts/CommandSourceTree.vue";
import { COMMAND_ICONS } from "@/lib/command-icons";
import { cmd } from "@/lib/tauri";
import { usePinsStore } from "@/stores/pins";
import { useProjectAssetsStore } from "@/stores/project-assets";
import { useProjectOverviewStore } from "@/stores/project-overview";
import type { CustomCommand, Project, ProjectOverview } from "@/types";

type Row = CommandSourceRow;

const props = defineProps<{ project: Project }>(),
  open = defineModel<boolean>("open", { required: true }),
  { t } = useI18n(),
  pins = usePinsStore(),
  assetsStore = useProjectAssetsStore(),
  overviewStore = useProjectOverviewStore(),
  overview = ref<ProjectOverview>({ hidden_items: [], custom_commands: [] }),
  loading = ref(false),
  formName = ref(""),
  formCommand = ref(""),
  formDescription = ref(""),
  formIcon = ref(""),
  submitting = ref(false);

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
  sections = computed<CommandSourceSection[]>(() =>
    buildCommandSourceSections({
      customCommands: overview.value.custom_commands,
      packageGroups: assets.value?.package_scripts ?? [],
      composeFiles: assets.value?.compose_files ?? [],
      javaBuilds: assets.value?.java_builds ?? [],
      hiddenItems: overview.value.hidden_items,
      labels: {
        custom: t("scripts.custom.title"),
        package: t("scripts.package.title"),
        compose: t("docker.title"),
        java: t("java.title"),
        rootDir: t("scripts.package.rootDir"),
        composeActions: {
          up: t("docker.up"),
          buildUp: t("docker.buildUp"),
          build: t("docker.build"),
          restart: t("docker.restart"),
          pull: t("docker.pull"),
          stop: t("docker.stop"),
          down: t("docker.down"),
        },
        javaActions: {
          "java.clean": t("java.clean"),
          "java.package": t("java.package"),
          "java.install": t("java.install"),
          "java.test": t("java.test"),
          "java.build": t("java.build"),
        },
      },
    }),
  );

function pinned(row: Row) {
  return pins.isPinned(props.project.id, row.kind, row.targetKey);
}
/** 命令库里的每条命令都带完整 command 快照,标记后简化视图/托盘直接执行它。 */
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
          <CommandSourceTree
            :sections="sections"
            :loading="loading"
            :empty-text="t('pins.allCommandsEmpty')"
          >
            <template #row-action="{ row }">
              <PinStar :pinned="pinned(row)" @toggle="toggle(row)" />
            </template>
          </CommandSourceTree>
        </div>
      </div>
    </DialogContent>
  </Dialog>
</template>
