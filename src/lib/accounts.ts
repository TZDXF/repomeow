import { cmd } from "@/lib/tauri";

/** 代码托管平台 */
export type Provider = "github" | "gitee" | "gitlab";

/** 已绑定的平台账号(token 不回传,只有脱敏预览) */
export interface GitAccount {
  id: number;
  provider: Provider;
  label: string;
  baseUrl: string;
  username: string;
  tokenPreview: string;
  /** 拉取仓库遇到 401 时由后端置 true,设置页据此显示「Token 已失效」标记 */
  tokenInvalid: boolean;
  createdAt: number;
  updatedAt: number;
}

/** 平台账号下的远程仓库(后端已把各平台字段归一化) */
export interface RemoteRepo {
  repoId: string;
  /** 所属组织/用户名(namespace) */
  owner: string;
  name: string;
  fullName: string;
  description: string;
  htmlUrl: string;
  httpCloneUrl: string;
  sshCloneUrl: string;
  defaultBranch: string;
  isPrivate: boolean;
  updatedAt: string;
}

export function listGitAccounts(): Promise<GitAccount[]> {
  return cmd<GitAccount[]>("list_git_accounts");
}

export function addGitAccount(input: {
  provider: Provider;
  label: string;
  baseUrl?: string;
  token: string;
}): Promise<GitAccount> {
  return cmd<GitAccount>("add_git_account", {
    provider: input.provider,
    label: input.label,
    baseUrl: input.baseUrl ?? null,
    token: input.token,
  });
}

/** token 传空字符串/省略表示保留原 token */
export function updateGitAccount(input: {
  id: number;
  label: string;
  baseUrl?: string;
  token?: string;
}): Promise<GitAccount> {
  return cmd<GitAccount>("update_git_account", {
    id: input.id,
    label: input.label,
    baseUrl: input.baseUrl ?? null,
    token: input.token?.trim() ? input.token : null,
  });
}

export function removeGitAccount(id: number): Promise<void> {
  return cmd("remove_git_account", { id });
}

/** 一次拉取账号下全部仓库(后端循环分页,上限 1000 条) */
export function listAccountRepos(accountId: number): Promise<RemoteRepo[]> {
  return cmd<RemoteRepo[]>("list_account_repos", { accountId });
}

/**
 * GitHub CLI(gh)探测状态。后端把「未找到 gh / 未登录 / 调用失败 / 探测超时」
 * 分别映射成 state,前端据此渲染可读状态,不再把四者统一显示为空列表,
 * 也不把一次慢返回(超时)报成「未检测到 gh / gh 调用失败」。
 */
export type GhCliState = "available" | "not_found" | "logged_out" | "failed" | "timeout";

export interface GhCliStatus {
  state: GhCliState;
  /** 实际使用的 gh 绝对路径(未找到时为空) */
  ghPath: string;
  /** `gh --version` 首行 */
  version: string;
  /** `gh api user` 的 login */
  login: string;
  /** `gh api user` 的 name(可能为空) */
  name: string;
  /** 当前登录账号所属组织 */
  organizations: string[];
  /** 组织列表单独拉取失败的原因(不影响 state=available) */
  organizationsError: string;
  /** token 脱敏预览(末四位) */
  tokenPreview: string;
  /** 失败时的错误码,成功为空 */
  errorCode: string;
  /** 失败时的技术细节(stderr 尾部),不含 token */
  errorMessage: string;
  /** 本次结果来自缓存 / 上次成功结果(未在本轮成功执行 gh) */
  cached: boolean;
  /** 最近一次探测超时或失败,已沿用上次成功状态 */
  stale: boolean;
  /** stale=true 时最近一次探测失败的原因(超时 / 调用失败细节) */
  staleReason: string;
  /** 结果对应的真实探测时间(epoch 毫秒;缓存命中保留首次探测时间) */
  probedAtMs: number;
}

/**
 * 探测 gh 完整状态(路径/版本/登录账号/组织)。
 * 后端有会话内缓存(与「添加项目 → 账号仓库」共用),`force` 供手动「重新探测」绕过 TTL;
 * 探测命令本身失败(如 blocking 任务 panic)会抛错,由调用方保留上一份结果。
 */
export function getGhCliStatus(force = false): Promise<GhCliStatus> {
  return cmd<GhCliStatus>("get_gh_cli_status", { force });
}

/** 所有未归档项目的 origin 地址,用于「已添加」匹配 */
export function listProjectRemoteUrls(): Promise<string[]> {
  return cmd<string[]>("list_project_remote_urls");
}

/**
 * 把 git remote URL 归一化为 "host/owner/repo" 小写形式,用于跨协议匹配。
 * 支持 https://host/owner/repo(.git)、http、git@host:owner/repo.git、ssh://git@host/owner/repo
 */
export function normalizeRemoteUrl(raw: string): string {
  let s = raw.trim();
  if (!s) {
    return "";
  }
  // ssh://git@host[:port]/owner/repo
  s = s.replace(/^ssh:\/\/git@/, "https://");
  // git@host:owner/repo.git (scp-like)
  const scp = s.match(/^git@(?<host>[^:/]+):(?<path>.+)$/);
  if (scp) {
    s = `https://${scp.groups!.host}/${scp.groups!.path}`;
  }
  // 去掉协议与可能的 userinfo
  s = s.replace(/^https?:\/\//, "");
  s = s.replace(/^[^@/]+@/, "");
  // 去掉端口、末尾 .git 与多余斜杠
  s = s.replace(/^(?<host>[^/:]+):\d+\//, "$<host>/");
  s = s.replace(/[\\/]+$/, "").replace(/\.git$/i, "");
  return s.toLowerCase();
}

/** glab 已认证的实例，每个实例对应一个仅在当前进程有效的负数账号 ID。 */
export function listGlabCliAccounts() {
  return cmd<GitAccount[]>("list_glab_cli_accounts");
}
