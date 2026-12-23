<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { ChevronRight, Copy } from "@lucide/vue";
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible";
import { copyToClipboard } from "@/lib/utils";

const { t } = useI18n(),
  open = ref(false);

const items = [
  { env: "REPOMEOW_HOOK_STAGE", descKey: "stage" },
  { env: "REPOMEOW_TRIGGER_SOURCE", descKey: "source" },
  { env: "REPOMEOW_PROJECT_PATH", descKey: "projectPath" },
  { env: "REPOMEOW_WORK_DIR", descKey: "workDir" },
  { env: "REPOMEOW_BRANCH", descKey: "branch" },
  { env: "REPOMEOW_OLD_HEAD", descKey: "oldHead" },
  { env: "REPOMEOW_NEW_HEAD", descKey: "newHead" },
  { env: "REPOMEOW_CHANGED_FILES", descKey: "changedFiles" },
  {
    env: "REPOMEOW_WIKI_UPDATED_PAGES",
    descKey: "wikiPages",
  },
] as const;

const examples = [
  { label: "Bash / zsh", value: '"$REPOMEOW_BRANCH"' },
  { label: "PowerShell", value: "$env:REPOMEOW_BRANCH" },
  { label: "CMD", value: "%REPOMEOW_BRANCH%" },
];
</script>

<template>
  <Collapsible v-model:open="open" class="rounded-md border bg-muted/20">
    <CollapsibleTrigger
      class="flex w-full cursor-pointer items-center gap-1.5 rounded-md px-2.5 py-1.5 text-left text-xs font-medium text-muted-foreground transition-colors hover:bg-accent/50 hover:text-foreground"
    >
      <ChevronRight class="size-3.5 shrink-0 transition-transform" :class="{ 'rotate-90': open }" />
      <span>{{ t("scripts.custom.hookEnv.title") }}</span>
    </CollapsibleTrigger>
    <CollapsibleContent class="px-2.5 pb-2.5">
      <p class="text-[11px] leading-relaxed text-muted-foreground">
        {{ t("scripts.custom.hookEnv.intro") }}
      </p>
      <div class="mt-2 max-h-56 divide-y overflow-y-auto rounded-md border bg-background/60">
        <div
          v-for="item in items"
          :key="item.env"
          class="flex items-start justify-between gap-3 px-2 py-1.5"
        >
          <div class="min-w-0 shrink-0">
            <button
              type="button"
              class="group inline-flex items-center gap-1 font-mono text-[11px] font-medium hover:text-primary"
              :title="t('scripts.custom.hookEnv.copyHint')"
              @click="copyToClipboard(item.env)"
            >
              <span class="break-all">{{ item.env }}</span>
              <Copy class="size-2.5 shrink-0 opacity-0 group-hover:opacity-100" />
            </button>
          </div>
          <span class="pt-0.5 text-right text-[11px] text-muted-foreground">
            {{ t(`scripts.custom.hookEnv.vars.${item.descKey}`) }}
          </span>
        </div>
      </div>
      <div class="mt-2 space-y-1">
        <p class="text-[11px] font-medium text-muted-foreground">
          {{ t("scripts.custom.hookEnv.examplesTitle") }}
        </p>
        <div class="flex flex-wrap gap-1.5">
          <button
            v-for="example in examples"
            :key="example.label"
            type="button"
            class="rounded border bg-background/70 px-1.5 py-1 text-left font-mono text-[10px] hover:border-primary/40 hover:bg-accent"
            :title="t('scripts.custom.hookEnv.copyHint')"
            @click="copyToClipboard(example.value)"
          >
            <span class="mr-1 font-sans text-muted-foreground">{{ example.label }}:</span
            >{{ example.value }}
          </button>
        </div>
      </div>
    </CollapsibleContent>
  </Collapsible>
</template>
