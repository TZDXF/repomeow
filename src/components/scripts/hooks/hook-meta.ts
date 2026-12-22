import type { Component } from "vue";
import {
  BookOpenText,
  CircleCheck,
  CircleMinus,
  CircleX,
  Clock3,
  Container,
  FileText,
  GitBranch,
  GitCommitHorizontal,
  GitFork,
  GitPullRequest,
  LoaderCircle,
  ShieldAlert,
  Sparkles,
  Terminal,
  TriangleAlert,
  Webhook,
} from "@lucide/vue";
import type { ProjectHookKind, ProjectHookRunStatus, ProjectHookStage } from "@/types";

export const STAGE_ICONS: Record<ProjectHookStage, Component> = {
  code_update: GitPullRequest,
  branch_switch: GitBranch,
  commit: GitCommitHorizontal,
  push: Terminal,
  worktree_create: GitFork,
  wiki_update: BookOpenText,
  report_after: FileText,
  before_pull: GitPullRequest,
  before_push: ShieldAlert,
  before_report: ShieldAlert,
};

export const KIND_ICONS: Record<ProjectHookKind, Component> = {
  packageScript: Terminal,
  customCommand: Terminal,
  inlineCommand: Terminal,
  dockerCompose: Container,
  webhook: Webhook,
  aiPrompt: Sparkles,
};

export const KIND_BADGE_CLASS: Record<ProjectHookKind, string> = {
  packageScript: "border-sky-500/30 bg-sky-500/10 text-sky-700 dark:text-sky-300",
  customCommand: "border-violet-500/30 bg-violet-500/10 text-violet-700 dark:text-violet-300",
  inlineCommand: "border-slate-500/30 bg-slate-500/10 text-slate-700 dark:text-slate-300",
  dockerCompose: "border-cyan-500/30 bg-cyan-500/10 text-cyan-700 dark:text-cyan-300",
  webhook: "border-orange-500/30 bg-orange-500/10 text-orange-700 dark:text-orange-300",
  aiPrompt: "border-fuchsia-500/30 bg-fuchsia-500/10 text-fuchsia-700 dark:text-fuchsia-300",
};

export interface RunStatusMeta {
  icon: Component;
  badgeClass: string;
  dotClass: string;
  spin?: boolean;
}

export const RUN_STATUS_META: Record<ProjectHookRunStatus, RunStatusMeta> = {
  queued: {
    icon: Clock3,
    badgeClass: "border-muted bg-muted text-muted-foreground",
    dotClass: "bg-muted-foreground/60",
  },
  running: {
    icon: LoaderCircle,
    badgeClass: "border-sky-500/30 bg-sky-500/10 text-sky-700 dark:text-sky-300",
    dotClass: "bg-sky-500 animate-pulse",
    spin: true,
  },
  succeeded: {
    icon: CircleCheck,
    badgeClass: "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-400",
    dotClass: "bg-emerald-500",
  },
  failed: {
    icon: CircleX,
    badgeClass: "border-destructive/30 bg-destructive/10 text-destructive",
    dotClass: "bg-destructive",
  },
  timeout: {
    icon: TriangleAlert,
    badgeClass: "border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-400",
    dotClass: "bg-amber-500",
  },
  skipped: {
    icon: CircleMinus,
    badgeClass: "border-muted bg-muted/60 text-muted-foreground",
    dotClass: "bg-muted-foreground/40",
  },
};
