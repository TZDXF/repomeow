<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Button } from "@/components/ui/button";
import { cmd } from "@/lib/tauri";
import { baseName } from "@/lib/path";
import Dialog from "@/components/common/ProjectDialog.vue";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Switch } from "@/components/ui/switch";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

const props = defineProps<{ projectPath: string }>(),
  { t } = useI18n();
/** 导出选项对话框的待处理目标;null 表示关闭 */
const exportRequest = ref<{
    file: string;
    /** 空字符串 = 导出该文件全部服务 */
    service: string;
    kind: "container" | "image";
  } | null>(null),
  exportMerge = ref(false),
  exportCompress = ref(false);

/** 打开导出选项弹窗(每次打开重置选项) */
function openExportOptions(file: string, service: string, kind: "container" | "image") {
  exportMerge.value = false;
  exportCompress.value = false;
  exportRequest.value = { file, service, kind };
}

/** 确认导出选项后:按合并与否选单文件/目录,压缩追加 .gz 后缀,然后调后端执行 */
async function confirmExport() {
  const req = exportRequest.value;
  if (!req) {
    return;
  }
  // 单服务导出没有「合并」语义,合并开关仅批量导出时展示,单服务恒为 false
  const merge = !req.service && exportMerge.value,
    compress = exportCompress.value;
  exportRequest.value = null;
  const ext = compress ? "tar.gz" : "tar",
    title = t(req.kind === "container" ? "docker.exportContainer" : "docker.exportImage");
  try {
    let dest: string | null;
    if (req.service) {
      // 单服务:选择导出文件路径
      dest = await save({
        title,
        defaultPath: `${req.service}-${req.kind}.${ext}`,
        filters: [{ name: "Tar", extensions: [ext] }],
      });
    } else if (merge) {
      // 合并导出:选择合并后的单文件路径(如 docker-compose-images.tar.gz)
      const stem = baseName(req.file).replace(/\.[^.]*$/, ""),
        group = req.kind === "image" ? "images" : "containers";
      dest = await save({
        title,
        defaultPath: `${stem}-${group}.${ext}`,
        filters: [{ name: "Tar", extensions: [ext] }],
      });
    } else {
      // 不合并:选目录,后端逐服务生成 <service>-<kind>.tar(.gz)
      dest = await open({ directory: true, title });
    }
    if (!dest) {
      return;
    }
    await cmd("compose_export", {
      path: props.projectPath,
      file: req.file,
      service: req.service,
      kind: req.kind,
      dest,
      merge,
      compress,
    });
    toast.success(t("docker.exported", { path: dest }));
  } catch (e) {
    toast.error(String(e));
  }
}

defineExpose({ openExportOptions });
</script>

<template>
  <!-- 导出选项:批量导出可选合并为单文件;压缩时产物为 .tar.gz -->
  <Dialog :open="!!exportRequest" @update:open="!$event && (exportRequest = null)">
    <DialogContent v-if="exportRequest">
      <DialogHeader>
        <DialogTitle>{{ t("docker.exportOptions") }}</DialogTitle>
        <DialogDescription>
          {{ exportRequest.service || baseName(exportRequest.file) }}
        </DialogDescription>
      </DialogHeader>
      <div class="flex flex-col gap-4">
        <div v-if="!exportRequest.service" class="flex items-center justify-between gap-4">
          <label for="docker-export-merge" class="text-sm">{{ t("docker.exportMerge") }}</label>
          <Switch id="docker-export-merge" v-model="exportMerge" />
        </div>
        <div class="flex items-center justify-between gap-4">
          <label for="docker-export-compress" class="text-sm">{{
            t("docker.exportCompress")
          }}</label>
          <Switch id="docker-export-compress" v-model="exportCompress" />
        </div>
      </div>
      <DialogFooter>
        <Button variant="outline" @click="exportRequest = null">{{ t("common.cancel") }}</Button>
        <Button @click="confirmExport">{{ t("common.confirm") }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
