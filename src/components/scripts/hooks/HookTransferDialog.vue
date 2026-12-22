<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { ClipboardPaste, Copy, Download, Import, LoaderCircle, Upload } from "@lucide/vue";
import Dialog from "@/components/common/ProjectDialog.vue";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { NativeSelect } from "@/components/ui/native-select";
import { Textarea } from "@/components/ui/textarea";
import { HOOK_STAGES } from "@/lib/project-hooks";
import { cmd } from "@/lib/tauri";
import { copyToClipboard } from "@/lib/utils";
import type { CopyHooksResult, Project, ProjectHookStage } from "@/types";

const open = defineModel<boolean>("open", { required: true });
const props = defineProps<{ projectId: number; projectName: string }>();
const emit = defineEmits<{ transferred: [] }>();
const { t } = useI18n();

type TransferTab = "copy" | "export" | "import";
type TransferMode = "merge" | "replace";

const activeTab = ref<TransferTab>("copy"),
  sources = ref<Project[]>([]),
  loadingSources = ref(false),
  sourceKey = ref(""),
  stageScope = ref<ProjectHookStage | "all">("all"),
  copyMode = ref<TransferMode>("merge"),
  exportText = ref(""),
  loadingExport = ref(false),
  importText = ref(""),
  importMode = ref<TransferMode>("merge"),
  running = ref(false),
  copyResult = ref<CopyHooksResult | null>(null),
  importResult = ref<CopyHooksResult | null>(null);

const canCopy = computed(() => Boolean(sourceKey.value) && !running.value);

watch(activeTab, (tab) => {
  if (tab === "export" && open.value) {
    void loadExport();
  }
});

watch(
  open,
  (isOpen) => {
    if (isOpen) {
      void loadSources();
      if (activeTab.value === "export") {
        void loadExport();
      }
    }
  },
  { immediate: true },
);

async function loadSources() {
  loadingSources.value = true;
  try {
    const list = await cmd<Project[]>("list_projects", { query: null, tagIds: null });
    sources.value = list.filter((item) => item.id !== props.projectId && item.archived_at == null);
  } catch (e) {
    toast.error(String(e));
  } finally {
    loadingSources.value = false;
  }
}

async function runCopy() {
  const sourceId = Number(sourceKey.value);
  if (!Number.isFinite(sourceId) || sourceId <= 0 || running.value) {
    return;
  }
  running.value = true;
  try {
    const result = await cmd<CopyHooksResult>("copy_project_hooks_from", {
      sourceProjectId: sourceId,
      targetProjectId: props.projectId,
      stage: stageScope.value === "all" ? null : stageScope.value,
      replace: copyMode.value === "replace",
    });
    copyResult.value = result;
    toast.success(t("hooks.transfer.copyDone", { count: result.added }));
    emit("transferred");
  } catch (e) {
    toast.error(String(e));
  } finally {
    running.value = false;
  }
}

async function loadExport() {
  loadingExport.value = true;
  try {
    const raw = await cmd<string>("export_project_hooks", { projectId: props.projectId });
    try {
      exportText.value = JSON.stringify(JSON.parse(raw), null, 2);
    } catch {
      exportText.value = raw;
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    loadingExport.value = false;
  }
}

async function copyExport() {
  if (!exportText.value) {
    return;
  }
  try {
    await copyToClipboard(exportText.value);
    toast.success(t("hooks.transfer.exportCopied"));
  } catch {
    toast.error(t("hooks.copyFailed"));
  }
}

async function pasteImport() {
  try {
    const text = await navigator.clipboard.readText();
    importText.value = importText.value ? `${importText.value}\n${text}` : text;
  } catch {
    toast.error(t("hooks.transfer.pasteFailed"));
  }
}

async function runImport() {
  if (!importText.value.trim() || running.value) {
    toast.error(t("hooks.transfer.importEmpty"));
    return;
  }
  running.value = true;
  try {
    const result = await cmd<CopyHooksResult>("import_project_hooks", {
      projectId: props.projectId,
      json: importText.value,
      replace: importMode.value === "replace",
    });
    importResult.value = result;
    toast.success(
      t("hooks.transfer.importDone", {
        count: result.added,
        skipped: result.skipped_labels.length,
      }),
    );
    emit("transferred");
  } catch (e) {
    toast.error(String(e));
  } finally {
    running.value = false;
  }
}

const tabs: { key: TransferTab; icon: typeof Copy; labelKey: string }[] = [
  { key: "copy", icon: Copy, labelKey: "hooks.transfer.tabCopy" },
  { key: "export", icon: Download, labelKey: "hooks.transfer.tabExport" },
  { key: "import", icon: Import, labelKey: "hooks.transfer.tabImport" },
];
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent
      class="max-h-[90vh] overflow-hidden sm:max-w-[min(44rem,calc(100%-2rem))] flex flex-col"
    >
      <DialogHeader>
        <DialogTitle class="flex items-center gap-2">
          <Upload class="size-4 text-primary" />
          {{ t("hooks.transfer.title") }}
        </DialogTitle>
        <DialogDescription>{{
          t("hooks.transfer.description", { name: projectName })
        }}</DialogDescription>
      </DialogHeader>

      <div class="flex rounded-lg border bg-muted/30 p-1">
        <button
          v-for="tab in tabs"
          :key="tab.key"
          type="button"
          class="flex flex-1 items-center justify-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium transition-colors"
          :class="
            activeTab === tab.key
              ? 'bg-background shadow-xs'
              : 'text-muted-foreground hover:text-foreground'
          "
          @click="activeTab = tab.key"
        >
          <component :is="tab.icon" class="size-3.5" />
          {{ t(tab.labelKey) }}
        </button>
      </div>

      <ScrollArea class="min-h-0 flex-1">
        <!-- 跨项目复制 -->
        <div v-if="activeTab === 'copy'" class="space-y-4 pr-2">
          <p class="text-xs text-muted-foreground">{{ t("hooks.transfer.copyHint") }}</p>
          <div class="grid gap-3 sm:grid-cols-2">
            <label class="flex flex-col gap-1.5 text-xs font-medium sm:col-span-2">
              <span>{{ t("hooks.transfer.sourceProject") }}</span>
              <NativeSelect v-model="sourceKey" class="w-full" :disabled="loadingSources">
                <option value="">
                  {{ loadingSources ? t("hooks.loading") : t("hooks.transfer.selectSource") }}
                </option>
                <option v-for="item in sources" :key="item.id" :value="String(item.id)">
                  {{ item.name }} — {{ item.path }}
                </option>
              </NativeSelect>
            </label>
            <label class="flex flex-col gap-1.5 text-xs font-medium">
              <span>{{ t("hooks.transfer.stageScope") }}</span>
              <NativeSelect v-model="stageScope" class="w-full">
                <option value="all">{{ t("hooks.allStages") }}</option>
                <option v-for="stage in HOOK_STAGES" :key="stage" :value="stage">
                  {{ t(`hooks.stages.${stage}.title`) }}
                </option>
              </NativeSelect>
            </label>
            <label class="flex flex-col gap-1.5 text-xs font-medium">
              <span>{{ t("hooks.transfer.mode") }}</span>
              <NativeSelect v-model="copyMode" class="w-full">
                <option value="merge">{{ t("hooks.transfer.merge") }}</option>
                <option value="replace">{{ t("hooks.transfer.replace") }}</option>
              </NativeSelect>
            </label>
          </div>
          <p class="rounded-md bg-muted/40 px-3 py-2 text-[11px] text-muted-foreground">
            {{ t("hooks.transfer.modeHint") }}
          </p>
          <div class="flex justify-end">
            <Button :disabled="!canCopy" @click="runCopy">
              <LoaderCircle v-if="running" class="size-3.5 animate-spin" />
              <Copy v-else class="size-3.5" />
              {{ t("hooks.transfer.runCopy") }}
            </Button>
          </div>
          <div v-if="copyResult" class="space-y-2 rounded-lg border bg-muted/25 p-3 text-xs">
            <p class="font-medium">
              {{ t("hooks.transfer.resultAdded", { count: copyResult.added }) }}
            </p>
            <template v-if="copyResult.skipped_labels.length">
              <p class="text-muted-foreground">{{ t("hooks.transfer.skippedLabel") }}</p>
              <div class="flex flex-wrap gap-1.5">
                <span
                  v-for="name in copyResult.skipped_labels"
                  :key="name"
                  class="rounded bg-background px-2 py-0.5 text-[11px]"
                >
                  {{ name }}
                </span>
              </div>
            </template>
          </div>
        </div>

        <!-- 导出 -->
        <div v-else-if="activeTab === 'export'" class="space-y-3 pr-2">
          <div class="flex items-center justify-between gap-2">
            <p class="text-xs text-muted-foreground">{{ t("hooks.transfer.exportHint") }}</p>
            <Button
              size="sm"
              variant="outline"
              :disabled="!exportText || loadingExport"
              @click="copyExport"
            >
              <Copy class="size-3.5" />
              {{ t("hooks.transfer.copyJson") }}
            </Button>
          </div>
          <Textarea v-model="exportText" readonly rows="16" class="font-mono text-xs" />
        </div>

        <!-- 导入 -->
        <div v-else class="space-y-4 pr-2">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <p class="text-xs text-muted-foreground">{{ t("hooks.transfer.importHint") }}</p>
            <Button size="sm" variant="outline" @click="pasteImport">
              <ClipboardPaste class="size-3.5" />
              {{ t("hooks.transfer.pasteClipboard") }}
            </Button>
          </div>
          <Textarea
            v-model="importText"
            rows="12"
            class="font-mono text-xs"
            :placeholder="t('hooks.transfer.importPlaceholder')"
          />
          <label class="flex max-w-xs flex-col gap-1.5 text-xs font-medium">
            <span>{{ t("hooks.transfer.mode") }}</span>
            <NativeSelect v-model="importMode" class="w-full">
              <option value="merge">{{ t("hooks.transfer.merge") }}</option>
              <option value="replace">{{ t("hooks.transfer.replaceImport") }}</option>
            </NativeSelect>
          </label>
          <div class="flex justify-end">
            <Button :disabled="running || !importText.trim()" @click="runImport">
              <LoaderCircle v-if="running" class="size-3.5 animate-spin" />
              <Import v-else class="size-3.5" />
              {{ t("hooks.transfer.runImport") }}
            </Button>
          </div>
          <div v-if="importResult" class="space-y-2 rounded-lg border bg-muted/25 p-3 text-xs">
            <p class="font-medium">
              {{
                t("hooks.transfer.importDone", {
                  count: importResult.added,
                  skipped: importResult.skipped_labels.length,
                })
              }}
            </p>
            <div v-if="importResult.skipped_labels.length" class="flex flex-wrap gap-1.5">
              <span
                v-for="name in importResult.skipped_labels"
                :key="name"
                class="rounded bg-background px-2 py-0.5 text-[11px]"
              >
                {{ name }}
              </span>
            </div>
          </div>
        </div>
      </ScrollArea>
    </DialogContent>
  </Dialog>
</template>
