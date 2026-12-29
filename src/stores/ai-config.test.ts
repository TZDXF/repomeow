import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { effectScope } from "vue";
import { isAiConfigConflict, type AiConfigFile, type AiProvider } from "@/lib/ai-config";
import { useAiConfigStore } from "./ai-config";

const mocks = vi.hoisted(() => ({
  getAiConfig: vi.fn(),
  saveAiConfig: vi.fn(),
}));

vi.mock("@/lib/ai-config", async (importOriginal) => {
  const actual = (await importOriginal()) as Record<string, unknown>;
  return { ...actual, getAiConfig: mocks.getAiConfig, saveAiConfig: mocks.saveAiConfig };
});

vi.mock("@/lib/cli-sync", () => ({ onCliDataChanged: vi.fn() }));

function provider(baseUrl: string): AiProvider {
  return {
    name: "demo",
    baseUrl,
    apiKey: "sk-demo",
    api: "openai-completions",
    models: [
      {
        id: "m1",
        name: "m1",
        reasoning: false,
        input: ["text"],
        contextWindow: 4096,
        maxTokens: 1024,
      },
    ],
  };
}

function configWith(ids: string[]): AiConfigFile {
  return {
    version: 1,
    providers: Object.fromEntries(ids.map((id) => [id, provider(`https://example.com/${id}/v1`)])),
    defaultModel: { providerId: ids[0] ?? "a", modelId: "m1" },
    chat: { providerId: null, modelId: null, thinking: "medium" },
  };
}

describe("ai-config store 乐观锁并发保存", () => {
  beforeEach(() => {
    mocks.getAiConfig.mockReset();
    mocks.saveAiConfig.mockReset();
    setActivePinia(createPinia());
  });

  it("加载时保存 configHash；外部(CLI)加新 provider 导致 hash 冲突时不覆盖对方，并回读最新配置", async () => {
    const base = configWith(["a"]);
    const withExternal = configWith(["a", "external"]);
    let diskHash = "sha256:h1";
    let diskConfig = base;

    mocks.getAiConfig.mockImplementation(async () => ({
      ...structuredClone(diskConfig),
      configHash: diskHash,
    }));
    mocks.saveAiConfig.mockImplementation(
      async (_next: AiConfigFile, expectedHash?: string | null) => {
        expect(expectedHash).toBe("sha256:h1");
        // 模拟后端 ai_config_save 的 CAS:外部已写入 provider external(hash 变 h2)
        diskConfig = withExternal;
        diskHash = "sha256:h2";
        const conflict = Object.assign(new Error("AI 配置已被外部修改"), {
          code: "ai_config_conflict",
        });
        throw conflict;
      },
    );

    const scope = effectScope();
    const store = scope.run(useAiConfigStore)!;
    await store.reload();
    expect(store.config?.providers.a).toBeDefined();

    const localNext = configWith(["a", "mine"]);
    let caught: unknown;
    await store.save(localNext).catch((error) => {
      caught = error;
    });
    expect(isAiConfigConflict(caught)).toBe(true);
    expect(mocks.saveAiConfig).toHaveBeenCalledTimes(1);
    // 对方新加的 provider 没有被覆盖,store 已回读到外部版本
    expect(store.config?.providers.external).toBeDefined();
    expect(store.config?.providers.mine).toBeUndefined();

    // 下一次保存使用最新 hash(h2),不会拿旧 h1 无限重试
    mocks.saveAiConfig.mockResolvedValueOnce("sha256:h3");
    await store.save({ ...store.config! });
    expect(mocks.saveAiConfig).toHaveBeenLastCalledWith(expect.anything(), "sha256:h2");
    scope.stop();
  });

  it("isAiConfigConflict 识别 WrappedCommandError 的 code 字段", () => {
    expect(isAiConfigConflict({ code: "ai_config_conflict" })).toBe(true);
    expect(isAiConfigConflict(Object.assign(new Error("x"), { code: "ai_config_conflict" }))).toBe(
      true,
    );
    expect(isAiConfigConflict(new Error("other"))).toBe(false);
    expect(isAiConfigConflict(null)).toBe(false);
  });
});
