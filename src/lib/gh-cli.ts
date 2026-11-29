import type { GhCliState, GhCliStatus, GitAccount } from "@/lib/accounts";

/** GitHub CLI 虚拟账号在后端的固定 id(DB 自增 id 从 1 开始,0 不与真实账号冲突) */
export const GH_CLI_ACCOUNT_ID = 0;

/** gh 状态对应的提示词条(null 表示无须提示,即 gh 完全可用) */
export interface GhStatusHint {
  /** 标题词条 key(短句,如「未安装 gh」) */
  titleKey: string;
  /** 排障词条 key(具体该做什么) */
  hintKey: string;
  /** 展示语气:warning 需用户操作,error 需排查 */
  tone: "warning" | "error";
}

/**
 * 把后端的 gh 状态映射成「标题 + 排障提示」词条。
 * 「未安装 / 未登录 / 调用失败」各自有独立文案 —— 任何情况下都不再以空列表代替原因。
 */
export function ghStatusHint(status: GhCliStatus | null | undefined): GhStatusHint | null {
  if (!status) {
    return {
      titleKey: "settings.accounts.ghUnknown",
      hintKey: "settings.accounts.ghUnknown",
      tone: "warning",
    };
  }
  const state: GhCliState = status.state;
  switch (state) {
    case "not_found":
      return {
        titleKey: "settings.accounts.ghNotInstalled",
        hintKey: "settings.accounts.ghNotInstalledHint",
        tone: "warning",
      };
    case "logged_out":
      return {
        titleKey: "errors.gh_cli_not_logged_in",
        hintKey: "settings.accounts.ghLoggedOutHint",
        tone: "warning",
      };
    case "failed":
      return {
        titleKey: "settings.accounts.ghFailedHint",
        hintKey: "settings.accounts.ghFailedHint",
        tone: "error",
      };
    default:
      return null;
  }
}

/** 失败态的补充技术细节(stderr 尾部 / 解析错误);可用或已给出友好文案时为空 */
export function ghStatusDetail(status: GhCliStatus | null | undefined): string {
  if (!status || status.state === "available") {
    return "";
  }
  const detail = status.errorMessage.trim();
  const ghPath = status.ghPath.trim();
  // 未安装时 errorMessage 就是候选路径说明,与 hint 重复,只保留路径信息
  if (status.state === "not_found") {
    return detail;
  }
  const parts: string[] = [];
  if (ghPath) {
    parts.push(`gh: ${ghPath}${status.version ? ` (${status.version})` : ""}`);
  }
  if (detail) {
    parts.push(detail);
  }
  return parts.join(" · ");
}

/**
 * 用探测状态合成「GitHub CLI」虚拟账号行(仅用于账号下拉展示与仓库加载)。
 * 不额外再跑一次 gh:login 已由状态探测拿到,仓库列表/克隆由后端按 accountId=0 自取凭据。
 */
export function ghCliAccountFromStatus(
  status: GhCliStatus | null | undefined,
  ghAccountId: number,
): GitAccount | null {
  if (!status || status.state !== "available" || !status.login.trim()) {
    return null;
  }
  return {
    id: ghAccountId,
    provider: "github",
    label: "GitHub CLI",
    baseUrl: "https://github.com",
    username: status.login.trim(),
    tokenPreview: status.tokenPreview,
    tokenInvalid: false,
    createdAt: 0,
    updatedAt: 0,
  };
}
