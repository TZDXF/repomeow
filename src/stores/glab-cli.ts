import { defineStore } from "pinia";
import { ref, shallowRef } from "vue";
import { listGlabCliAccounts, type GitAccount } from "@/lib/accounts";

export const useGlabCliStore = defineStore("glab-cli", () => {
  const accounts = shallowRef<GitAccount[]>([]);
  const error = ref("");
  const loading = ref(false);
  let fetchedAt = 0;
  let inFlight: Promise<void> | undefined;

  function ensure(force = false): Promise<void> {
    if (inFlight) {
      return inFlight;
    }
    if (!force && fetchedAt && Date.now() - fetchedAt < 60_000) {
      return Promise.resolve();
    }
    loading.value = true;
    const task = listGlabCliAccounts()
      .then((rows) => {
        if (task !== inFlight) {
          return;
        }
        accounts.value = rows;
        error.value = "";
        fetchedAt = Date.now();
      })
      .catch((e: unknown) => {
        if (task !== inFlight) {
          return;
        }
        accounts.value = [];
        error.value = String(e);
        fetchedAt = 0;
      })
      .finally(() => {
        if (task !== inFlight) {
          return;
        }
        loading.value = false;
        inFlight = undefined;
      });
    inFlight = task;
    return task;
  }

  function reset() {
    inFlight = undefined;
    loading.value = false;
    accounts.value = [];
    error.value = "";
    fetchedAt = 0;
  }
  return { accounts, error, loading, ensure, reset };
});
