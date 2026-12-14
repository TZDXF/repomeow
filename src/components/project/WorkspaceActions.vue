<script setup lang="ts">
import { computed, ref, defineAsyncComponent } from "vue";
import { useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { usePinsStore } from "@/stores/pins";
import { useTabsStore } from "@/stores/tabs";
import { useProjectCommandRunner } from "@/composables/usePinnedRunner";
import { composeCommand } from "@/lib/command-cards";
import type { Project } from "@/types";

const DailyReportDialog = defineAsyncComponent(
    () => import("@/components/report/DailyReportDialog.vue"),
  ),
  props = defineProps<{ projects: Project[] }>(),
  emit = defineEmits<{ close: [] }>(),
  { t } = useI18n(),
  router = useRouter(),
  tabs = useTabsStore(),
  pins = usePinsStore(),
  start = useProjectCommandRunner(),
  report = ref(false),
  busy = ref(false),
  chosen = ref<number[]>([]),
  commands = computed(() =>
    props.projects
      .filter((p) => p.path_exists)
      .flatMap((project) =>
        pins.pinsOf(project.id).map((pin) => {
          const compose = pin.kind === "composeService" || pin.kind === "composeFile";
          return {
            project,
            pin,
            compose,
            text: compose ? composeCommand(pin, "up -d") : pin.command,
          };
        }),
      ),
  );
function openTabs() {
  tabs.openProjects(props.projects.map((p) => p.id));
  const first = props.projects[0];
  if (first) {
    void router.push(tabs.getProjectPath(first.id));
  }
  emit("close");
}
async function execute() {
  busy.value = true;
  const selected = commands.value.filter((c) => chosen.value.includes(c.pin.id));
  try {
    for (const c of selected) {
      await start(c.project, c.pin, c.compose ? "up -d" : undefined);
      chosen.value = chosen.value.filter((id) => id !== c.pin.id);
    }
    toast.success(t("workbench.started", { count: selected.length }));
    emit("close");
  } catch (e) {
    toast.error(String(e));
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <DailyReportDialog
    v-if="report"
    :open="report"
    :initial-project-ids="projects.map((p) => p.id)"
    @update:open="!$event && emit('close')"
  />
  <Dialog v-else :open="true" @update:open="!$event && !busy && emit('close')">
    <DialogContent class="sm:max-w-lg">
      <DialogTitle>{{ t("workbench.batch") }} · {{ projects.length }}</DialogTitle>
      <DialogDescription class="line-clamp-3 break-all">{{
        projects.map((p) => p.name).join(" · ")
      }}</DialogDescription>
      <div class="flex flex-wrap gap-2">
        <Button variant="outline" :disabled="busy" @click="openTabs">{{
          t("workbench.openTabs")
        }}</Button
        ><Button variant="outline" :disabled="busy" @click="report = true">{{
          t("report.title")
        }}</Button>
      </div>
      <template v-if="commands.length"
        ><h3 class="font-medium">{{ t("workbench.commands") }}</h3>
        <ScrollArea class="max-h-[38vh]"
          ><label
            v-for="c in commands"
            :key="c.pin.id"
            class="flex items-center gap-2 rounded px-2 py-1.5 hover:bg-accent"
            ><input v-model="chosen" type="checkbox" :disabled="busy" :value="c.pin.id" /><span
              class="min-w-0"
              >{{ c.project.name }} · {{ c.pin.label
              }}<code class="block text-xs break-all whitespace-pre-wrap text-muted-foreground">{{
                c.text
              }}</code></span
            ></label
          ></ScrollArea
        >
        <Button :disabled="busy || !chosen.length" @click="execute"
          >{{ t("workbench.run") }} ({{ chosen.length }})</Button
        ></template
      >
    </DialogContent></Dialog
  >
</template>
