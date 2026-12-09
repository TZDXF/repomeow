import { ref, shallowRef } from "vue";
import { defineStore } from "pinia";
import { getGhCliStatus, type GhCliStatus } from "@/lib/accounts";

/**
 * gh 探测状态的前端唯一数据源。
 *
 * 「添加项目 → 账号仓库」与「设置 → 账号绑定」都从这里读,不再各自调
 * `get_gh_cli_status`:同一次会话里重新打开弹窗 / 重新进设置页只读结果,
 * 既不会重复拉起 gh 进程,也不会在加载期先渲染一个「尚未探测 / 未检测到」的误导态。
 * 后端的会话内缓存是权威来源(`cached`/`stale` 标记由后端给出),本 store 只做
 * 「同一份结果多处共用 + 并发去重」。
 */

/** 前端缓存有效期:窗口内连 IPC 都不发;过期后仍交给后端缓存判定(通常不跑 gh) */
const REUSE_WINDOW_MS = 60_000;

export const useGhCliStore = defineStore("gh-cli", () => {
  /** 最近一次探测/缓存结果(唯一数据源;null = 尚未拿到任何结果) */
  const status = shallowRef<GhCliStatus | null>(null),
    /** 是否有探测正在进行(只用于加载态,绝不能据此渲染「未检测到 gh」) */
    loading = ref(false),
    /** 探测命令本身失败(后端 panic 等);与状态里的 failed/timeout 区分 */
    error = ref(""),
    /** 结果在前端落地的时间(用于 REUSE_WINDOW_MS 判断,后端时间戳见 probedAtMs) */
    fetchedAt = ref(0);

  /** 进行中的探测:并发调用共用同一个 promise,避免两处同时拉起探测 */
  let inFlight: Promise<GhCliStatus | null> | null = null;

  async function probe(force: boolean): Promise<GhCliStatus | null> {
    if (inFlight) {
      return inFlight;
    }
    loading.value = true;
    error.value = "";
    const task: Promise<GhCliStatus | null> = getGhCliStatus(force)
      .then((next) => {
        status.value = next;
        fetchedAt.value = Date.now();
        return next;
      })
      .catch((e: unknown) => {
        // 失败不清空已有结果:显示上次成功结果比显示「未检测到 gh」更接近事实
        error.value = String(e);
        return null;
      })
      .finally(() => {
        loading.value = false;
        inFlight = null;
      });
    inFlight = task;
    return task;
  }

  /**
   * 读取 gh 状态。窗口内有结果时直接返回(不发 IPC);
   * `force` 为手动「重新探测」,绕过 TTL(后端同样走单飞,不会堆积进程)。
   */
  function ensure(force = false): Promise<GhCliStatus | null> {
    if (!force && status.value && !inFlight && Date.now() - fetchedAt.value < REUSE_WINDOW_MS) {
      return Promise.resolve(status.value);
    }
    return probe(force);
  }

  /**
   * 手动刷新入口（设置页 / 弹窗的「重新探测」）。
   * 已有探测在进行时**不能**退化成它的结果：先等它结束，再排队发一次 force，
   * 否则用户点「重新探测」拿到的可能仍是旧请求的非 force 结果。
   */
  async function refresh(): Promise<GhCliStatus | null> {
    if (inFlight) {
      await inFlight;
    }
    return probe(true);
  }

  /** 关闭 gh 集成时清空:再次启用时重新按后端缓存判定 */
  function reset() {
    status.value = null;
    error.value = "";
    fetchedAt.value = 0;
  }

  return { status, loading, error, fetchedAt, ensure, refresh, reset };
});
