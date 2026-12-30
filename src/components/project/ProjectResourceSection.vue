<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { LoaderCircle, Package, Plug, Plus, Trash2 } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useSettingsStore } from "@/stores/settings";
import { onCliDataChanged } from "@/lib/cli-sync";
import { type ProjectAiTarget, type ProjectResourceKind } from "@/lib/project-ai-resources";
import { previewTargetOf, type UnifiedResourceRow } from "@/lib/project-ai-rows";
import { joinPath } from "@/lib/path";
import { sortResourceAgents } from "@/lib/resource-agents";
import type { ProjectAiAssets } from "@/types";
import { useProjectResourceData } from "@/composables/project-resources/use-project-resource-data";
import { useResourceActions } from "@/composables/project-resources/use-resource-actions";
import { useResourceRepair } from "@/composables/project-resources/use-resource-repair";
import ManagedResourceRow from "./resource-section/ManagedResourceRow.vue";
import RepairDialog from "./resource-section/RepairDialog.vue";
import ProjectResourceAddDialog from "./ProjectResourceAddDialog.vue";

const props = defineProps<{
    projectPath: string;
    kind: ProjectResourceKind;
    targets: ProjectAiTarget[];
    assets: ProjectAiAssets | null;
    revision: number;
    /** 技能预览页的返回路径(项目详情页路由) */
    from: string;
  }>(),
  emit = defineEmits<{ preview: [path: string]; changed: [] }>(),
  { t } = useI18n(),
  router = useRouter(),
  settings = useSettingsStore(),
  // ── 数据层 / 动作层 / 修复层(实现见 composables/project-resources/*) ──
  { data, loading, error, activeFilter, rows, filteredRows, filters, groupCount, records } =
    useProjectResourceData({
      projectPath: () => props.projectPath,
      kind: () => props.kind,
      revision: () => props.revision,
      targets: () => props.targets,
      assets: () => props.assets,
    }),
  { removeTargets, removing, toggling, toggleAgent, confirmRemove } = useResourceActions({
    projectPath: () => props.projectPath,
    kind: () => props.kind,
    targets: () => props.targets,
    data,
    records,
    changed,
  }),
  { repairResource, repairing, repairRecords, repairAgentName, applyUpdate, repairRecord } =
    useResourceRepair({
      projectPath: () => props.projectPath,
      kind: () => props.kind,
      targets: () => props.targets,
      data,
      records: recordsForRepairKey,
      changed,
    }),
  addOpen = ref(false),
  orderedTargets = computed(() => sortResourceAgents(props.targets, settings.resourceAgentOrder));
watch(
  () => [props.projectPath, props.kind],
  () => {
    addOpen.value = false;
  },
);

function visibleRecordsForRow(row: UnifiedResourceRow) {
  return row.records.filter((record) => !settings.hiddenResourceAgents.includes(record.agentId));
}

/** 修复面板按合并行 key 收集全部异常部署;applyUpdate 内部再按记录所属 resourceId 定位来源。 */
function recordsForRepairKey(keyOrId: string) {
  const row = rows.value.find((r) => r.key === keyOrId);
  if (row) {
    return visibleRecordsForRow(row);
  }
  return records(keyOrId).filter(
    (record) => !settings.hiddenResourceAgents.includes(record.agentId),
  );
}

function openRepair(row: UnifiedResourceRow) {
  repairResource.value = {
    ...row.primary,
    id: row.key,
    name: row.name,
    description: row.description,
  };
}

/** 变更后不自行刷新:通知父组件先重扫 assets,再由 revision 驱动本区静默刷新,避免数据错位导致的闪烁。 */
function changed() {
  emit("changed");
}

// CLI 项目部署写声明 project-ai + resource,资源库改名也会改变可选资源名称。
// 复用父组件「先重扫 assets 再递增 revision」链路,本组件不直接覆盖正在进行的操作状态。
onCliDataChanged(["project-ai", "resource"], () => {
  changed();
});

/** 技能预览页需要绝对目录:部署记录与资产扫描给出的都是项目相对路径,这里拼上项目根 */
function absoluteSkillDir(dir: string): string {
  // 已是绝对路径(盘符/UNC/POSIX 根)时原样返回,防御未来来源变化
  if (/^(?:[A-Za-z]:[\\/]|\\\\|\/)/.test(dir)) {
    return dir;
  }
  return joinPath(props.projectPath, dir);
}
function previewRow(row: UnifiedResourceRow) {
  const target = previewTargetOf(row);
  if (!target) {
    return;
  }
  if (target.type === "localSkill") {
    void router.push({
      name: "resource-skill",
      params: { id: "local" },
      query: { dir: absoluteSkillDir(target.dir), from: props.from },
    });
    return;
  }
  if (target.type === "library") {
    void router.push({
      name: "resource-skill",
      params: { id: target.id },
      query: { from: props.from },
    });
    return;
  }
  emit("preview", target.path);
}
</script>

<template>
  <section class="min-w-0 space-y-3">
    <div class="flex flex-wrap items-center gap-2 border-b pb-3">
      <h3 class="mr-auto flex items-center gap-2 text-sm font-medium">
        <Package v-if="kind === 'skills'" class="size-4" /><Plug v-else class="size-4" />{{
          kind === "skills" ? "Skills" : "MCP"
        }}<span class="text-xs text-muted-foreground">{{ rows.length }}</span
        ><LoaderCircle v-if="loading" class="size-3 animate-spin" />
      </h3>
      <Button variant="outline" size="sm" class="h-7 px-2 text-xs" @click="addOpen = true"
        ><Plus class="size-3.5" />{{ t("projectAi.add") }}</Button
      >
    </div>
    <p class="text-xs text-muted-foreground">{{ t("projectAi.sectionHint") }}</p>
    <div v-if="filters.length" class="flex flex-wrap gap-1.5">
      <button
        class="rounded-full border px-2.5 py-1 text-xs"
        :class="
          !activeFilter
            ? 'border-primary/40 bg-primary/10 text-primary'
            : 'text-muted-foreground hover:bg-accent hover:text-foreground'
        "
        @click="activeFilter = ''"
      >
        {{ t("projectAi.filterAll") }}
        <span class="text-muted-foreground">({{ rows.length }})</span>
      </button>
      <button
        v-for="group in filters"
        :key="group.id"
        class="rounded-full border px-2.5 py-1 text-xs"
        :class="
          activeFilter === group.id
            ? 'border-primary/40 bg-primary/10 text-primary'
            : 'text-muted-foreground hover:bg-accent hover:text-foreground'
        "
        @click="activeFilter = group.id"
      >
        {{ group.name }}
        <span class="text-muted-foreground">({{ groupCount(group) }})</span>
      </button>
      <Button
        variant="outline"
        size="sm"
        class="ml-auto h-7 px-2 text-xs text-destructive hover:text-destructive"
        :class="{ invisible: !activeFilter || !filteredRows.length }"
        :disabled="!activeFilter || !filteredRows.length"
        :tabindex="activeFilter && filteredRows.length ? 0 : -1"
        @click="removeTargets = [...filteredRows]"
        ><Trash2 class="size-3.5" />{{
          t("projectAi.removeSelected", { count: filteredRows.length })
        }}</Button
      >
    </div>
    <p v-if="error" role="alert" class="text-xs text-destructive">{{ error }}</p>
    <p v-if="data?.sourceError" role="alert" class="text-xs text-amber-600 dark:text-amber-400">
      {{ t(`errors.${data.sourceError}`) }} · {{ t("projectAi.sourceUnavailableHint") }}
    </p>
    <p
      v-if="!loading && !error && !rows.length"
      class="rounded-md border border-dashed p-5 text-center text-xs text-muted-foreground"
    >
      {{ t("projectAi.projectEmpty") }}
    </p>
    <p
      v-else-if="activeFilter && !filteredRows.length"
      class="rounded-md border border-dashed p-5 text-center text-xs text-muted-foreground"
    >
      {{ t("projectAi.noResults") }}
    </p>
    <div v-if="filteredRows.length" class="divide-y rounded-md border">
      <ManagedResourceRow
        v-for="row in filteredRows"
        :key="row.key"
        :row="row"
        :kind="kind"
        :targets="orderedTargets"
        :hidden-agents="settings.hiddenResourceAgents"
        :toggling="toggling"
        @preview="previewRow(row)"
        @toggle-agent="(agent) => toggleAgent(row, agent)"
        @repair="openRepair(row)"
        @remove="removeTargets = [row]"
      />
    </div>
    <ProjectResourceAddDialog
      v-model:open="addOpen"
      :project-path="projectPath"
      :kind="kind"
      @changed="changed"
    />
    <Dialog
      :open="!!removeTargets.length"
      @update:open="
        (value) => {
          if (!removing && !value) removeTargets = [];
        }
      "
    >
      <DialogContent class="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>{{
            removeTargets.length > 1
              ? t("projectAi.removeSelectedTitle")
              : t("projectAi.removeTitle")
          }}</DialogTitle>
          <DialogDescription>{{
            removeTargets.length > 1
              ? t("projectAi.removeSelectedHint", { count: removeTargets.length })
              : removeTargets[0]?.resources.length
                ? t("projectAi.removeHint", { name: removeTargets[0]?.name })
                : t("projectAi.unmanagedRemoveHint", { name: removeTargets[0]?.name })
          }}</DialogDescription>
        </DialogHeader>
        <DialogFooter>
          <Button variant="ghost" :disabled="removing" @click="removeTargets = []">{{
            t("common.cancel")
          }}</Button>
          <Button variant="destructive" :disabled="removing" @click="confirmRemove"
            ><LoaderCircle v-if="removing" class="size-4 animate-spin" />{{
              t("projectAi.remove")
            }}</Button
          >
        </DialogFooter>
      </DialogContent>
    </Dialog>
    <RepairDialog
      :resource="repairResource"
      :records="repairRecords"
      :repairing="repairing"
      :agent-name="repairAgentName"
      @close="repairResource = null"
      @apply-update="applyUpdate"
      @repair="repairRecord"
    />
  </section>
</template>
