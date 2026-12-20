<script setup lang="ts">
import { RefreshCw } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { useGlabCliStore } from "@/stores/glab-cli";

const { t } = useI18n();
const store = useGlabCliStore();
</script>

<template>
  <div class="flex items-center justify-between gap-2 rounded-lg border px-3 py-2.5 text-sm">
    <div class="min-w-0 break-all">
      <p v-if="store.loading" class="text-muted-foreground">{{ t("common.loading") }}</p>
      <p v-else-if="store.error" role="alert" class="text-amber-600">{{ store.error }}</p>
      <p v-for="account in store.accounts" :key="account.id">
        {{ account.baseUrl }} · @{{ account.username }}
      </p>
    </div>
    <Button variant="ghost" size="sm" :disabled="store.loading" @click="store.ensure(true)">
      <RefreshCw class="h-3 w-3" :class="store.loading && 'animate-spin'" />
      {{ t("settings.accounts.ghRefresh") }}
    </Button>
  </div>
</template>
