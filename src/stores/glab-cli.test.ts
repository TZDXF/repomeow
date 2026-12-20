import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { listGlabCliAccounts, type GitAccount } from "@/lib/accounts";
import { useGlabCliStore } from "./glab-cli";

vi.mock("@/lib/accounts", () => ({ listGlabCliAccounts: vi.fn() }));
const probe = vi.mocked(listGlabCliAccounts);
const rows: GitAccount[] = [
  {
    id: -1,
    provider: "gitlab",
    label: "GitLab CLI · gitlab.com",
    baseUrl: "https://gitlab.com",
    username: "alice",
    tokenPreview: "",
    tokenInvalid: false,
    createdAt: 0,
    updatedAt: 0,
  },
];

describe("GitLab CLI 账号", () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    probe.mockReset();
  });
  it("并发和短期重复读取共用探测，手动刷新后移除已退出账号", async () => {
    const store = useGlabCliStore();
    probe.mockResolvedValueOnce(rows).mockRejectedValueOnce("logged out");
    await Promise.all([store.ensure(), store.ensure()]);
    await store.ensure();
    expect(probe).toHaveBeenCalledTimes(1);
    expect(store.accounts).toEqual(rows);
    await store.ensure(true);
    expect(store.error).toBe("logged out");
    expect(store.accounts).toEqual([]);
    expect(store.loading).toBe(false);
  });
  it("关闭集成后丢弃进行中的探测结果", async () => {
    const store = useGlabCliStore();
    probe.mockResolvedValueOnce(rows);
    const pending = store.ensure();
    store.reset();
    await pending;
    expect(store.accounts).toEqual([]);
    expect(store.loading).toBe(false);
  });
});
