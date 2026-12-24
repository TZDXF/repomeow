<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Check, Loader2, Plus, X } from "@lucide/vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import ScrollArea from "@/components/common/ScrollArea.vue";
import { parseAuthorInput, authorLabel, isSameAuthor } from "@/components/report/author-spec";
import type { GitAuthor, ReportAuthorCandidate } from "@/types";

/** 「指定作者」多选:候选来自后端(所选项目在时间范围内实际提交过的作者),
 *  同时允许手动补一条后端没列出的身份(姓名 <邮箱> / 邮箱 / 姓名)。
 *  纯受控组件:选中集合由父级持有,这里只负责选择与解析。 */
const props = withDefaults(
    defineProps<{
      /** 后端候选列表 */
      candidates: ReportAuthorCandidate[];
      /** 候选加载中 */
      loading?: boolean;
      /** 候选项上限(超出只展示提交数最多的前 N 位) */
      limit?: number;
    }>(),
    { loading: false, limit: 50 },
  ),
  authors = defineModel<GitAuthor[]>({ required: true }),
  { t } = useI18n(),
  search = ref(""),
  manual = ref("");

/** 已选身份(用于候选列表打勾、以及候选缺失时仍展示为已选) */
const selected = computed(() => authors.value),
  visibleCandidates = computed(() => {
    const keyword = search.value.trim().toLowerCase(),
      matched = props.candidates.filter(
        (candidate) =>
          !keyword ||
          candidate.name.toLowerCase().includes(keyword) ||
          candidate.email.toLowerCase().includes(keyword),
      );
    return matched.slice(0, props.limit);
  }),
  /** 已选但不在候选里的身份(手动添加或换过时间范围):单独展示,避免看起来丢了。
   *  判等必须与 `toggle`/`remove` 同口径(`isSameAuthor`),否则仅大小写或
   *  「姓名 <邮箱>」与「邮箱」两种写法不同时,同一个人的身份会同时出现在
   *  候选区(未打勾)与已选区,视觉上重复。 */
  extraSelected = computed(() =>
    selected.value.filter(
      (author) => !props.candidates.some((candidate) => isSameAuthor(author, candidate)),
    ),
  );

function toggle(candidate: ReportAuthorCandidate) {
  const exists = selected.value.some((author) =>
    isSameAuthor(author, { name: candidate.name, email: candidate.email }),
  );
  authors.value = exists
    ? selected.value.filter(
        (author) => !isSameAuthor(author, { name: candidate.name, email: candidate.email }),
      )
    : [...selected.value, { name: candidate.name, email: candidate.email }];
}

function remove(author: GitAuthor) {
  authors.value = selected.value.filter((item) => !isSameAuthor(item, author));
}

function addManual() {
  const parsed = parseAuthorInput(manual.value);
  if (!parsed) {
    return;
  }
  if (!selected.value.some((author) => isSameAuthor(author, parsed))) {
    authors.value = [...selected.value, parsed];
  }
  manual.value = "";
}
</script>

<template>
  <div class="flex flex-col gap-2">
    <div class="flex flex-wrap items-center gap-1.5">
      <span
        v-for="author in selected"
        :key="authorLabel(author)"
        class="flex items-center gap-1 rounded-full border bg-muted px-2 py-0.5 text-[11px]"
      >
        <span class="max-w-48 truncate" :title="authorLabel(author)">{{
          author.name || author.email
        }}</span>
        <button
          type="button"
          class="text-muted-foreground hover:text-foreground"
          @click="remove(author)"
        >
          <X class="h-2.5 w-2.5" />
        </button>
      </span>
      <span v-if="!selected.length" class="text-[11px] text-muted-foreground">
        {{ t("report.authorNoneSelected") }}
      </span>
    </div>

    <p v-if="extraSelected.length" class="text-[11px] text-muted-foreground">
      {{ t("report.authorManualHint") }}
    </p>

    <div class="flex items-center gap-1.5">
      <Input
        v-model="search"
        class="h-7 min-w-0 flex-1 text-xs"
        :placeholder="t('report.authorSearch')"
      />
      <Loader2
        v-if="loading"
        class="h-3.5 w-3.5 shrink-0 animate-spin text-muted-foreground"
        :aria-label="t('report.authorLoading')"
      />
    </div>

    <div class="rounded-md border">
      <!-- 已有列表时刷新只显示角标 spinner,不卸载 ScrollArea,保留滚动位置与 DOM 节点。 -->
      <ScrollArea v-if="visibleCandidates.length" class="max-h-40">
        <button
          v-for="candidate in visibleCandidates"
          :key="authorLabel(candidate)"
          type="button"
          class="flex w-full items-center gap-2 px-2 py-1.5 text-left text-xs hover:bg-accent/50"
          @click="toggle(candidate)"
        >
          <span
            class="flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border"
            :class="
              selected.some((author) => isSameAuthor(author, candidate))
                ? 'border-primary bg-primary text-primary-foreground'
                : 'border-input'
            "
          >
            <Check
              v-if="selected.some((author) => isSameAuthor(author, candidate))"
              class="h-2.5 w-2.5"
            />
          </span>
          <span class="min-w-0 flex-1 truncate">
            {{ candidate.name || candidate.email }}
            <span v-if="candidate.name && candidate.email" class="text-muted-foreground">
              &lt;{{ candidate.email }}&gt;
            </span>
          </span>
          <span class="shrink-0 text-[11px] text-muted-foreground">
            {{ t("report.commitCount", { count: candidate.commitCount }) }}
          </span>
        </button>
      </ScrollArea>
      <div
        v-else-if="loading"
        class="flex items-center gap-1.5 px-2 py-2 text-[11px] text-muted-foreground"
      >
        <Loader2 class="h-3 w-3 animate-spin" />
        {{ t("report.authorLoading") }}
      </div>
      <p v-else class="px-2 py-2 text-[11px] text-muted-foreground">
        {{ t("report.authorEmpty") }}
      </p>
    </div>

    <div class="flex items-center gap-1.5">
      <Input
        v-model="manual"
        class="h-7 text-xs"
        :placeholder="t('report.authorAddPlaceholder')"
        @keyup.enter="addManual"
      />
      <Button
        variant="outline"
        size="sm"
        class="h-7 gap-1 px-2 text-xs"
        :disabled="!parseAuthorInput(manual)"
        @click="addManual"
      >
        <Plus class="h-3 w-3" />
        {{ t("report.authorAdd") }}
      </Button>
    </div>
    <p class="text-[11px] text-muted-foreground">{{ t("report.authorPickerHint") }}</p>
  </div>
</template>
