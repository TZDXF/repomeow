<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Boxes, Cable, LoaderCircle, Search } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { listResourceMcpServers, listResourceSkills } from "@/lib/resource-library";
import type { ProjectResourceKind } from "@/lib/project-ai-resources";

interface LibraryResource {
  id: string;
  name: string;
  description: string;
}

const props = defineProps<{
    agentId: string;
    agentName: string;
    kind: ProjectResourceKind;
    existingResourceIds: string[];
    saving: boolean;
  }>(),
  open = defineModel<boolean>("open", { required: true }),
  emit = defineEmits<{ save: [resources: LibraryResource[]] }>(),
  { t } = useI18n(),
  resources = ref<LibraryResource[]>([]),
  selected = ref(new Set<string>()),
  query = ref(""),
  loading = ref(false),
  loadError = ref(""),
  existing = computed(() => new Set(props.existingResourceIds)),
  candidates = computed(() =>
    resources.value.filter((resource) => !existing.value.has(resource.id)),
  ),
  filtered = computed(() => {
    const q = query.value.trim().toLocaleLowerCase();
    return candidates.value.filter(
      (resource) =>
        !q || `${resource.name} ${resource.description}`.toLocaleLowerCase().includes(q),
    );
  });
let sequence = 0;
onBeforeUnmount(() => sequence++);

async function load() {
  const seq = ++sequence;
  loading.value = true;
  loadError.value = "";
  try {
    const next =
      props.kind === "skills"
        ? (await listResourceSkills()).skills
        : await listResourceMcpServers();
    if (seq === sequence) {
      resources.value = next
        .map(({ id, name, description }) => ({ id, name, description: description ?? "" }))
        .sort((a, b) => a.name.localeCompare(b.name));
    }
  } catch (error) {
    if (seq === sequence) {
      loadError.value = String(error);
    }
  } finally {
    if (seq === sequence) {
      loading.value = false;
    }
  }
}

watch(
  () => [open.value, props.agentId, props.kind] as const,
  ([isOpen]) => {
    sequence++;
    selected.value = new Set();
    query.value = "";
    resources.value = [];
    loadError.value = "";
    if (isOpen) {
      void load();
    }
  },
);

function toggle(id: string, checked: boolean) {
  const next = new Set(selected.value);
  if (checked) {
    next.add(id);
  } else {
    next.delete(id);
  }
  selected.value = next;
}
function close(value: boolean) {
  if (!props.saving) {
    open.value = value;
  }
}
function save() {
  emit(
    "save",
    resources.value.filter((resource) => selected.value.has(resource.id)),
  );
}
</script>

<template>
  <Dialog :open="open" @update:open="close">
    <DialogContent
      class="flex max-h-[80vh] flex-col sm:max-w-xl"
      @interact-outside="(event) => saving && event.preventDefault()"
      @escape-key-down="(event) => saving && event.preventDefault()"
    >
      <DialogHeader>
        <DialogTitle>
          {{
            t("settings.resources.agents.addTitle", {
              kind: t(`settings.resources.tabs.${kind}`),
              agent: agentName,
            })
          }}
        </DialogTitle>
        <DialogDescription>{{ t("settings.resources.agents.addDescription") }}</DialogDescription>
      </DialogHeader>

      <div class="relative">
        <Search class="absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
        <Input
          v-model="query"
          class="h-8 pl-8 text-xs"
          :placeholder="t('settings.resources.agents.search')"
          spellcheck="false"
        />
      </div>

      <div class="min-h-0 flex-1 space-y-1.5 overflow-y-auto pr-1">
        <p v-if="loading" class="py-8 text-center text-xs text-muted-foreground">
          {{ t("common.loading") }}
        </p>
        <p
          v-else-if="loadError"
          class="rounded-md border border-destructive/30 px-3 py-6 text-center text-xs text-destructive"
        >
          {{ loadError }}
        </p>
        <template v-else>
          <label
            v-for="resource in filtered"
            :key="resource.id"
            class="flex cursor-pointer items-start gap-3 rounded-lg border px-3 py-2.5 transition-colors hover:bg-accent/50"
            :class="selected.has(resource.id) ? 'border-primary/50 bg-primary/5' : ''"
          >
            <input
              type="checkbox"
              class="mt-0.5 size-4 shrink-0 accent-primary"
              :checked="selected.has(resource.id)"
              :disabled="saving"
              @change="toggle(resource.id, ($event.target as HTMLInputElement).checked)"
            />
            <Boxes v-if="kind === 'skills'" class="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <Cable v-else class="mt-0.5 size-4 shrink-0 text-muted-foreground" />
            <span class="min-w-0 flex-1">
              <span class="block truncate text-sm font-medium">{{ resource.name }}</span>
              <span
                v-if="resource.description"
                class="mt-0.5 line-clamp-2 block text-xs text-muted-foreground"
              >
                {{ resource.description }}
              </span>
            </span>
          </label>
          <p
            v-if="!filtered.length"
            class="rounded-md border border-dashed px-3 py-8 text-center text-xs text-muted-foreground"
          >
            {{
              t(
                query
                  ? "settings.resources.agents.noMatch"
                  : resources.length
                    ? "settings.resources.agents.allAdded"
                    : "settings.resources.agents.libraryEmpty",
              )
            }}
          </p>
        </template>
      </div>

      <DialogFooter>
        <Button variant="outline" :disabled="saving" @click="close(false)">{{
          t("common.cancel")
        }}</Button>
        <Button :disabled="!selected.size || saving" @click="save">
          <LoaderCircle v-if="saving" class="animate-spin" />
          {{ t("settings.resources.global.addCount", { count: selected.size }) }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
