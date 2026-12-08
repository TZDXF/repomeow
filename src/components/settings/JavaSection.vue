<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type { AcceptableValue } from "reka-ui";
import { Check, Coffee, Download, FolderOpen, Plus, ScanSearch, Trash2 } from "@lucide/vue";
import ConfirmDialog from "@/components/common/ConfirmDialog.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { javaMajorVersion } from "@/lib/jdk";
import { shouldWarnRosettaJdk } from "@/lib/sysinfo";
import { cmd } from "@/lib/tauri";
import { jdkVendorsFor, useJdkInstallStore } from "@/stores/jdk-install";
import { isMacOS } from "@/lib/platform";
import { useSettingsStore } from "@/stores/settings";
import type { JdkCandidate, JdkConfig, JdkVendor, RemoteJdkRelease, SystemInfo } from "@/types";

const { t } = useI18n(),
  store = useSettingsStore(),
  /** 行徽标与路径展示跟随默认 JDK(项目未单独选择时生效的那个) */
  defaultJdk = computed(() => store.jdkList.find((j) => j.id === store.defaultJdkId)),
  /**
   * 当前平台可用的安装源。macOS 上把 OpenJDK RI 标为不可用并禁用选中 ——
   * 后端在那些平台直接 Err,列表里置灰比「选了才报错」诚实。
   */
  installVendors = computed(() => jdkVendorsFor(isMacOS())),
  /**
   * 「当前在 Rosetta 下」的提示:只在确证被翻译时出现。
   *
   * 后端按**运行期架构**选包,Rosetta 下仍然是 x86_64(架构必须匹配运行环境),
   * 所以这里不是「换个包」而是一句后果说明——不提示的话用户只会觉得 JDK 慢。
   * 系统信息仅 macOS 拉取;取不到(非 macOS / 失败)时 `rosettaJdkWarning` 恒 false。
   */
  systemInfo = ref<SystemInfo | null>(null),
  rosettaJdkWarning = computed(() => shouldWarnRosettaJdk(systemInfo.value, isMacOS())),
  detecting = ref(false),
  dialogOpen = ref(false),
  formPath = ref(""),
  formName = ref(""),
  formVersion = ref(""),
  formError = ref(""),
  nameTouched = ref(false),
  checking = ref(false),
  submitting = ref(false);

/** 路径去重 key:Windows 路径大小写不敏感 */
function pathKey(path: string): string {
  return path.toLowerCase();
}

async function detect() {
  if (detecting.value) {
    return;
  }
  detecting.value = true;
  try {
    const candidates = await cmd<JdkCandidate[]>("detect_jdks"),
      // 探测结果先按路径去重,入库去重(addJdks 内按大小写不敏感路径再过滤一次)
      seen = new Set<string>(),
      jdks: JdkConfig[] = [];
    for (const c of candidates) {
      if (seen.has(pathKey(c.path))) {
        continue;
      }
      seen.add(pathKey(c.path));
      jdks.push({
        id: crypto.randomUUID(),
        name: `Java ${javaMajorVersion(c.version)}`,
        path: c.path,
      });
    }
    const added = await store.addJdks(jdks);
    if (added) {
      toast.success(t("settings.devEnv.detected", { count: added }));
    } else {
      toast.info(t("settings.devEnv.noneDetected"));
    }
  } catch (e) {
    toast.error(String(e));
  } finally {
    detecting.value = false;
  }
}

function openCreate() {
  formPath.value = "";
  formName.value = "";
  formVersion.value = "";
  formError.value = "";
  nameTouched.value = false;
  dialogOpen.value = true;
}

async function pickFolder() {
  const selected = await openDialog({ directory: true, multiple: false });
  if (typeof selected === "string") {
    formPath.value = selected;
    await validatePath();
  }
}

/** 选定目录后立即校验并取版本,版本就绪且用户未改过名称时预填默认名 */
async function validatePath() {
  formVersion.value = "";
  formError.value = "";
  const path = formPath.value.trim();
  if (!path) {
    return;
  }
  checking.value = true;
  try {
    const version = await cmd<string>("check_jdk", { path });
    formVersion.value = version;
    if (!nameTouched.value) {
      formName.value = `Java ${javaMajorVersion(version)}`;
    }
  } catch (e) {
    formError.value = String(e);
  } finally {
    checking.value = false;
  }
}

async function submit() {
  const path = formPath.value.trim(),
    name = formName.value.trim();
  if (!path || !name || !formVersion.value || submitting.value) {
    return;
  }
  if (store.jdkList.some((j) => pathKey(j.path) === pathKey(path))) {
    formError.value = t("settings.devEnv.duplicatePath");
    return;
  }
  submitting.value = true;
  try {
    await store.saveJdk({ id: crypto.randomUUID(), name, path });
    dialogOpen.value = false;
    toast.success(t("settings.devEnv.added"));
  } catch (e) {
    toast.error(String(e));
  } finally {
    submitting.value = false;
  }
}

/** 待确认删除的 JDK,ConfirmDialog 确认后执行 */
const pendingRemove = ref<JdkConfig | null>(null),
  removeConfirmOpen = computed({
    get: () => pendingRemove.value !== null,
    set: (v) => {
      if (!v) {
        pendingRemove.value = null;
      }
    },
  });

function remove(jdk: JdkConfig) {
  pendingRemove.value = jdk;
}

async function confirmRemove() {
  const jdk = pendingRemove.value;
  if (!jdk) {
    return;
  }
  await store.removeJdk(jdk.id);
}

// ---- 在线安装(任务状态在 jdk-install store,支持后台继续) ──────────────────

const installStore = useJdkInstallStore(),
  installOpen = ref(false),
  installVendor = ref<JdkVendor>("adoptium"),
  /** Select 的 v-model 用字符串,安装时转回数字 */
  installMajor = ref(""),
  releases = ref<RemoteJdkRelease[]>([]),
  loadingReleases = ref(false);

/** 安装结束(成功或失败)自动收起对话框;期间可随时关闭,任务在后台继续 */
watch(
  () => installStore.installing,
  (now, was) => {
    if (was && !now && installOpen.value) {
      installOpen.value = false;
    }
  },
);

/**
 * 拉一次系统信息判定 Rosetta(仅 macOS)。失败即静默:提示是加分项,
 * 拿不到就不提示,绝不让安装对话框因此报错。
 */
onMounted(async () => {
  if (!isMacOS()) {
    return;
  }
  try {
    systemInfo.value = await cmd<SystemInfo>("get_system_info");
  } catch {
    systemInfo.value = null;
  }
});

function fmtMB(bytes: number): string {
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

async function openInstall() {
  installOpen.value = true;
  // 后台任务进行中时只回看进度,不重置表单
  if (installStore.installing) {
    return;
  }
  installVendor.value = "adoptium";
  installMajor.value = "";
  releases.value = [];
  await loadReleases();
}

async function loadReleases() {
  loadingReleases.value = true;
  try {
    releases.value = await cmd<RemoteJdkRelease[]>("list_remote_jdks", {
      vendor: installVendor.value,
    });
    // 默认选 17(Spring Boot 3.x 的基线),没有则退首个
    const preferred = releases.value.find((r) => r.major === 17) ?? releases.value[0];
    installMajor.value = preferred ? String(preferred.major) : "";
  } catch (e) {
    toast.error(e instanceof Error ? e.message : String(e));
  } finally {
    loadingReleases.value = false;
  }
}

async function onVendorChange(value: AcceptableValue) {
  if (typeof value !== "string" || value === installVendor.value) {
    return;
  }
  installVendor.value = value as JdkVendor;
  installMajor.value = "";
  releases.value = [];
  await loadReleases();
}

/** 启动安装:任务交给全局 store,完成/失败经全局 toast 通知,不阻塞对话框关闭 */
function startInstall() {
  const major = Number(installMajor.value);
  if (!major) {
    return;
  }
  void installStore.start(installVendor.value, major);
}
</script>

<template>
  <div>
    <div class="mb-2 mt-5 flex items-center gap-2 text-sm font-medium text-muted-foreground">
      <Coffee class="h-4 w-4" />
      {{ t("settings.devEnv.tools.groups.java") }}
    </div>
    <div class="rounded-lg border" :class="!defaultJdk && 'border-dashed'">
      <div class="flex items-center gap-3 px-3 py-2.5">
        <span
          class="w-24 shrink-0 font-mono text-sm font-medium"
          :class="!defaultJdk && 'text-muted-foreground'"
        >
          java
        </span>
        <Badge
          variant="secondary"
          class="font-mono"
          :class="!defaultJdk && 'text-muted-foreground'"
          :title="!defaultJdk ? t('settings.devEnv.tools.jdkNoDefault') : undefined"
        >
          {{ defaultJdk?.name ?? t("settings.devEnv.tools.jdkNone") }}
        </Badge>
        <span class="min-w-0 flex-1"></span>
        <div class="flex shrink-0 gap-1.5">
          <Button size="sm" variant="outline" :disabled="detecting" @click="detect">
            <ScanSearch class="h-4 w-4" />
            {{ detecting ? t("settings.devEnv.detecting") : t("settings.devEnv.detect") }}
          </Button>
          <Button size="sm" variant="outline" @click="openInstall">
            <Download class="h-4 w-4" />
            {{
              installStore.installing
                ? t("settings.devEnv.installing") +
                  (installStore.downloadPct !== null ? ` ${installStore.downloadPct}%` : "")
                : t("settings.devEnv.installOnline")
            }}
          </Button>
          <Button size="sm" variant="outline" @click="openCreate">
            <Plus class="h-4 w-4" />
            {{ t("settings.devEnv.add") }}
          </Button>
        </div>
      </div>
      <!-- JDK 列表:登记的多个 JDK,默认项高亮,行内设默认/删除 -->
      <div class="border-t px-3 py-2">
        <span class="text-xs text-muted-foreground">{{ t("settings.devEnv.tools.jdkLabel") }}</span>
        <div v-if="store.jdkList.length" class="mt-1.5 flex flex-col gap-1">
          <div
            v-for="jdk in store.jdkList"
            :key="jdk.id"
            class="flex items-center gap-2 rounded-md border px-2 py-1"
            :class="store.defaultJdkId === jdk.id ? 'border-primary bg-primary/5' : 'border-border'"
          >
            <Check v-if="store.defaultJdkId === jdk.id" class="h-3.5 w-3.5 shrink-0 text-primary" />
            <span class="text-xs font-medium">{{ jdk.name }}</span>
            <span
              class="min-w-0 flex-1 truncate font-mono text-[11px] text-muted-foreground"
              :title="jdk.path"
            >
              {{ jdk.path }}
            </span>
            <Button
              v-if="store.defaultJdkId !== jdk.id"
              size="sm"
              variant="ghost"
              class="h-6 px-2 text-xs"
              :title="t('settings.devEnv.setDefault')"
              @click="store.setDefaultJdk(jdk.id)"
            >
              {{ t("settings.devEnv.tools.setDefault") }}
            </Button>
            <Button size="icon-sm" variant="ghost" :title="t('common.delete')" @click="remove(jdk)">
              <Trash2 class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <p v-else class="mt-1.5 text-xs text-muted-foreground">
          {{ t("settings.devEnv.empty") }}
        </p>
      </div>
    </div>
  </div>

  <Dialog v-model:open="dialogOpen">
    <DialogContent class="sm:max-w-[min(34rem,calc(100%-2rem))]">
      <DialogHeader>
        <DialogTitle>{{ t("settings.devEnv.dialogTitle") }}</DialogTitle>
      </DialogHeader>
      <form class="flex flex-col gap-3" @submit.prevent="submit">
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("settings.devEnv.pathLabel") }}</label>
          <div class="flex gap-2">
            <Input
              v-model="formPath"
              :placeholder="t('settings.devEnv.pathPlaceholder')"
              @change="validatePath"
            />
            <Button type="button" variant="outline" @click="pickFolder">
              <FolderOpen class="h-4 w-4" />
            </Button>
          </div>
          <p v-if="formVersion" class="text-xs text-primary">
            {{ t("settings.devEnv.versionOk", { version: formVersion }) }}
          </p>
          <p v-else-if="formError" class="text-xs text-destructive">{{ formError }}</p>
          <p v-else class="text-xs text-muted-foreground">
            {{ t("settings.devEnv.pathHint") }}
          </p>
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("settings.devEnv.nameLabel") }}</label>
          <Input
            v-model="formName"
            :placeholder="t('settings.devEnv.namePlaceholder')"
            @input="nameTouched = true"
          />
        </div>
        <DialogFooter>
          <Button
            type="submit"
            :disabled="!formPath.trim() || !formName.trim() || !formVersion || submitting"
          >
            {{ submitting ? t("common.saving") : t("common.save") }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>

  <Dialog v-model:open="installOpen">
    <DialogContent class="sm:max-w-[min(30rem,calc(100%-2rem))]">
      <DialogHeader>
        <DialogTitle>{{ t("settings.devEnv.installTitle") }}</DialogTitle>
      </DialogHeader>
      <div class="flex flex-col gap-3">
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("settings.devEnv.vendorLabel") }}</label>
          <Select :model-value="installVendor" @update:model-value="onVendorChange">
            <SelectTrigger>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem
                  v-for="v in installVendors"
                  :key="v.value"
                  :value="v.value"
                  :disabled="!v.available"
                >
                  {{ v.label }}
                  <span v-if="!v.available" class="text-muted-foreground">
                    {{ t("settings.devEnv.vendorUnavailable") }}
                  </span>
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
        <div class="flex flex-col gap-1.5">
          <label class="text-sm font-medium">{{ t("settings.devEnv.versionLabel") }}</label>
          <Select v-model="installMajor" :disabled="loadingReleases || !releases.length">
            <SelectTrigger>
              <SelectValue
                :placeholder="
                  loadingReleases
                    ? t('settings.devEnv.versionLoading')
                    : t('settings.devEnv.versionEmpty')
                "
              />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem v-for="r in releases" :key="r.major" :value="String(r.major)">
                  Java {{ r.major }}({{ r.version }})
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
        <p class="text-xs text-muted-foreground">
          {{ t("settings.devEnv.installTargetHint") }}
        </p>
        <!-- Rosetta 提示:后端按运行期架构选包,翻译下拿到的仍是 x86_64 版 -->
        <p v-if="rosettaJdkWarning" class="text-xs text-amber-600 dark:text-amber-500">
          {{ t("settings.devEnv.rosettaJdkHint") }}
        </p>
        <div v-if="installStore.installing && installStore.progress" class="flex flex-col gap-1.5">
          <div class="flex justify-between text-xs text-muted-foreground">
            <span>
              {{
                installStore.progress.stage === "download"
                  ? t("settings.devEnv.downloading")
                  : t("settings.devEnv.extracting")
              }}
            </span>
            <span v-if="installStore.progress.stage === 'download' && installStore.progress.total">
              {{ fmtMB(installStore.progress.received) }} / {{ fmtMB(installStore.progress.total) }}
            </span>
          </div>
          <div class="h-1.5 overflow-hidden rounded-full bg-muted">
            <div
              class="h-full rounded-full bg-primary transition-all"
              :class="installStore.downloadPct === null && 'animate-pulse'"
              :style="{ width: `${installStore.downloadPct ?? 100}%` }"
            />
          </div>
          <p class="text-xs text-muted-foreground">
            {{ t("settings.devEnv.backgroundHint") }}
          </p>
        </div>
        <DialogFooter>
          <Button
            type="button"
            :disabled="!installMajor || loadingReleases || installStore.installing"
            @click="startInstall"
          >
            {{
              installStore.installing
                ? t("settings.devEnv.installing")
                : t("settings.devEnv.installBtn")
            }}
          </Button>
        </DialogFooter>
      </div>
    </DialogContent>
  </Dialog>
  <ConfirmDialog
    v-model:open="removeConfirmOpen"
    :title="t('common.delete')"
    :description="t('settings.devEnv.deleteConfirm', { name: pendingRemove?.name })"
    :confirm-text="t('common.delete')"
    destructive
    @confirm="confirmRemove"
  />
</template>
