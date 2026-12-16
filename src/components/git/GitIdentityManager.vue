<script setup lang="ts">
import Dialog from "@/components/common/ProjectDialog.vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { toast } from "vue-sonner";
import { Loader2, RefreshCw, RotateCcw, Save, ShieldCheck, UserRound } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useLatestRequest } from "@/composables/useLatestRequest";
import { cmd } from "@/lib/tauri";
import type { Project } from "@/types";

type IdentityKey = "name" | "email";

interface GitIdentityValue {
  value: string;
  scope: string;
  origin: string;
}

interface GitIdentityField {
  effective: GitIdentityValue | null;
  local: string | null;
  inherited: GitIdentityValue | null;
}

interface GitIdentity {
  name: GitIdentityField;
  email: GitIdentityField;
}

const props = defineProps<{ project: Project }>(),
  open = defineModel<boolean>("open", { required: true }),
  { t } = useI18n(),
  identity = ref<GitIdentity | null>(null),
  form = ref<Record<IdentityKey, string>>({ name: "", email: "" }),
  dirty = ref<Record<IdentityKey, boolean>>({ name: false, email: false }),
  loading = ref(false),
  saving = ref(false),
  removing = ref<IdentityKey | "">(""),
  loadError = ref(""),
  request = useLatestRequest(),
  fieldKeys: IdentityKey[] = ["name", "email"],
  busy = computed(() => loading.value || saving.value || !!removing.value),
  canSave = computed(
    () =>
      !busy.value &&
      (dirty.value.name || dirty.value.email) &&
      (!dirty.value.name || !!form.value.name.trim()) &&
      (!dirty.value.email || !!form.value.email.trim()),
  );

function applyIdentity(value: GitIdentity, resetAll = false) {
  identity.value = value;
  for (const key of fieldKeys) {
    if (resetAll) {
      dirty.value[key] = false;
    }
    if (!dirty.value[key]) {
      form.value[key] = value[key].effective?.value ?? "";
    }
  }
}

async function load() {
  const path = props.project.path,
    current = request.begin();
  loading.value = true;
  loadError.value = "";
  try {
    const value = await cmd<GitIdentity>("get_git_identity", { path });
    if (current() && path === props.project.path) {
      applyIdentity(value, true);
    }
  } catch (error) {
    if (current() && path === props.project.path) {
      loadError.value = String(error);
    }
  } finally {
    if (current()) {
      loading.value = false;
    }
  }
}

watch(open, (value) => {
  if (value) {
    void load();
  } else {
    request.invalidate();
    removing.value = "";
  }
});
watch(
  () => props.project.path,
  () => {
    if (open.value) {
      void load();
    }
  },
);

function sourceLabel(value: GitIdentityValue | null) {
  if (!value) {
    return t("git.identity.notConfigured");
  }
  const knownScopes = ["system", "global", "local", "worktree", "command"],
    scope = knownScopes.includes(value.scope)
      ? t(`git.identity.scopes.${value.scope}`)
      : value.scope;
  return value.origin ? `${scope} · ${value.origin}` : scope;
}

async function save() {
  if (!canSave.value) {
    return;
  }
  const submitted = { ...dirty.value };
  saving.value = true;
  try {
    const value = await cmd<GitIdentity>("set_git_identity", {
      path: props.project.path,
      name: submitted.name ? form.value.name.trim() : null,
      email: submitted.email ? form.value.email.trim() : null,
    });
    dirty.value.name = submitted.name ? false : dirty.value.name;
    dirty.value.email = submitted.email ? false : dirty.value.email;
    applyIdentity(value);
    toast.success(t("git.identity.saved"));
  } catch (error) {
    toast.error(String(error));
  } finally {
    saving.value = false;
  }
}

async function removeOverride(key: IdentityKey) {
  if (busy.value || !identity.value || identity.value[key].local === null) {
    return;
  }
  removing.value = key;
  try {
    const value = await cmd<GitIdentity>("unset_git_identity", {
      path: props.project.path,
      name: key === "name",
      email: key === "email",
    });
    dirty.value[key] = false;
    applyIdentity(value);
    toast.success(t(`git.identity.removed.${key}`));
  } catch (error) {
    toast.error(String(error));
  } finally {
    removing.value = "";
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="gap-0 overflow-hidden p-0 sm:max-w-xl">
      <DialogHeader class="border-b px-5 py-4 pr-14">
        <div class="flex items-center justify-between gap-3">
          <div>
            <DialogTitle>{{ t("git.identity.title") }}</DialogTitle>
            <DialogDescription class="mt-1">{{ t("git.identity.description") }}</DialogDescription>
          </div>
          <Button
            variant="outline"
            size="icon-sm"
            :title="t('common.refresh')"
            :aria-label="t('common.refresh')"
            :disabled="loading || busy"
            @click="load"
          >
            <RefreshCw class="h-3.5 w-3.5" :class="loading && 'animate-spin'" />
          </Button>
        </div>
      </DialogHeader>

      <div class="max-h-[min(70vh,38rem)] overflow-y-auto p-5">
        <div
          class="mb-4 flex items-start gap-2 rounded-lg border bg-muted/25 p-3 text-xs text-muted-foreground"
        >
          <ShieldCheck class="mt-0.5 h-4 w-4 shrink-0 text-emerald-600" />
          <span>{{ t("git.identity.localOnly") }}</span>
        </div>

        <div
          v-if="loading && !identity"
          class="flex h-40 items-center justify-center text-sm text-muted-foreground"
        >
          <Loader2 class="mr-2 h-4 w-4 animate-spin" />
          {{ t("common.loading") }}
        </div>
        <div
          v-else-if="loadError"
          class="rounded-lg border border-destructive/40 bg-destructive/5 p-4 text-sm"
        >
          <p class="font-medium text-destructive">{{ t("git.identity.loadFailed") }}</p>
          <p class="mt-1 break-all text-xs text-muted-foreground">{{ loadError }}</p>
          <Button class="mt-3" variant="outline" size="sm" @click="load">
            <RefreshCw class="h-3.5 w-3.5" />
            {{ t("common.retry") }}
          </Button>
        </div>
        <form v-else-if="identity" class="space-y-4" @submit.prevent="save">
          <section v-for="key in fieldKeys" :key="key" class="rounded-lg border p-4">
            <div class="flex items-center justify-between gap-3">
              <label
                class="flex items-center gap-1.5 text-sm font-medium"
                :for="`git-identity-${key}`"
              >
                <UserRound v-if="key === 'name'" class="h-4 w-4 text-muted-foreground" />
                <span v-else class="w-4 text-center text-muted-foreground">@</span>
                {{ t(`git.identity.fields.${key}`) }}
              </label>
              <span
                class="rounded-full px-2 py-0.5 text-[11px]"
                :class="
                  identity[key].local !== null
                    ? 'bg-amber-500/10 text-amber-700 dark:text-amber-400'
                    : 'bg-muted text-muted-foreground'
                "
              >
                {{
                  t(
                    identity[key].local !== null
                      ? "git.identity.localOverride"
                      : "git.identity.inherited",
                  )
                }}
              </span>
            </div>

            <Input
              :id="`git-identity-${key}`"
              v-model="form[key]"
              class="mt-3"
              :placeholder="t(`git.identity.placeholders.${key}`)"
              :disabled="busy"
              :spellcheck="false"
              @input="dirty[key] = true"
            />
            <p class="mt-2 break-all text-xs text-muted-foreground">
              <span class="font-medium">{{ t("git.identity.effectiveSource") }}:</span>
              {{ sourceLabel(identity[key].effective) }}
            </p>
            <div
              v-if="identity[key].local !== null"
              class="mt-3 flex items-start justify-between gap-3 rounded-md bg-muted/35 p-2.5"
            >
              <p class="min-w-0 break-all text-xs text-muted-foreground">
                <template v-if="identity[key].inherited">
                  {{ t("git.identity.restoreHint", { value: identity[key].inherited?.value }) }}
                  <br />{{ sourceLabel(identity[key].inherited) }}
                </template>
                <template v-else>{{ t("git.identity.restoreUnset") }}</template>
              </p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                class="shrink-0"
                :disabled="busy"
                @click="removeOverride(key)"
              >
                <Loader2 v-if="removing === key" class="h-3.5 w-3.5 animate-spin" />
                <RotateCcw v-else class="h-3.5 w-3.5" />
                {{ t("git.identity.removeOverride") }}
              </Button>
            </div>
          </section>
        </form>
      </div>

      <DialogFooter class="border-t px-5 py-3">
        <Button variant="outline" :disabled="busy" @click="open = false">
          {{ t("common.close") }}
        </Button>
        <Button :disabled="!canSave" @click="save">
          <Loader2 v-if="saving" class="h-3.5 w-3.5 animate-spin" />
          <Save v-else class="h-3.5 w-3.5" />
          {{ t(saving ? "common.saving" : "git.identity.saveLocal") }}
        </Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
