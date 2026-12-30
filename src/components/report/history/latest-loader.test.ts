import { describe, expect, it, vi } from "vitest";
import { createLatestLoader } from "./latest-loader";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("createLatestLoader", () => {
  it("deduplicates concurrent identical keys into one fetch and applies once", async () => {
    const d = deferred<string>();
    const fetcher = vi.fn(() => d.promise);
    const loader = createLatestLoader<string, { q: string }>(fetcher),
      apply1 = vi.fn(),
      apply2 = vi.fn(),
      settled1 = vi.fn(),
      settled2 = vi.fn();

    const p1 = loader.load({ q: "a" }, { apply: apply1, onSettled: settled1 }),
      p2 = loader.load({ q: "a" }, { apply: apply2, onSettled: settled2 });

    expect(fetcher).toHaveBeenCalledTimes(1);
    d.resolve("result-a");
    await Promise.all([p1, p2]);

    expect(apply1).not.toHaveBeenCalled();
    expect(apply2).toHaveBeenCalledTimes(1);
    expect(apply2).toHaveBeenCalledWith("result-a");
    expect(settled1).not.toHaveBeenCalled();
    expect(settled2).toHaveBeenCalledTimes(1);
  });

  it("keeps only the newest key's result and settled callback", async () => {
    const a = deferred<string>(),
      b = deferred<string>(),
      fetcher = vi.fn((key: string) => (key === "a" ? a.promise : b.promise)),
      loader = createLatestLoader<string>(fetcher),
      applyA = vi.fn(),
      settledA = vi.fn(),
      applyB = vi.fn(),
      settledB = vi.fn();

    const pA = loader.load("a", { apply: applyA, onSettled: settledA }),
      pB = loader.load("b", { apply: applyB, onSettled: settledB });

    expect(fetcher).toHaveBeenCalledTimes(2);
    // 后发请求先完成,先发慢请求后到:先发响应与 finally 都不得覆盖/清状态
    b.resolve("new");
    await pB;
    a.resolve("old");
    await pA;

    expect(applyA).not.toHaveBeenCalled();
    expect(settledA).not.toHaveBeenCalled();
    expect(applyB).toHaveBeenCalledTimes(1);
    expect(settledB).toHaveBeenCalledTimes(1);
    expect(applyB).toHaveBeenCalledWith("new");
  });

  it("ignores stale errors and allows fresh retry after failure", async () => {
    const first = deferred<string>(),
      fetcher = vi
        .fn()
        .mockImplementationOnce(() => first.promise)
        .mockImplementationOnce(() => Promise.resolve("ok")),
      loader = createLatestLoader<string>(fetcher),
      onErrorStale = vi.fn(),
      applyNew = vi.fn();

    const p1 = loader.load("same", { apply: vi.fn(), onError: onErrorStale }),
      p2 = loader.load("other", { apply: applyNew });

    first.reject(new Error("stale failure"));
    await Promise.all([p1, p2]);
    expect(onErrorStale).not.toHaveBeenCalled();
    expect(applyNew).toHaveBeenCalledWith("ok");

    // 前次失败请求结束后不在 inFlight 残留,后续同 key 调用会重新发起
    const retryFetcher = vi
        .fn()
        .mockRejectedValueOnce(new Error("x"))
        .mockResolvedValueOnce("retry"),
      retryLoader = createLatestLoader<string>(retryFetcher),
      onError = vi.fn(),
      retryApply = vi.fn();

    await retryLoader.load("k", { apply: vi.fn(), onError });
    expect(onError).toHaveBeenCalledTimes(1);
    await retryLoader.load("k", { apply: retryApply });
    expect(retryFetcher).toHaveBeenCalledTimes(2);
    expect(retryApply).toHaveBeenCalledWith("retry");
  });

  it("suppresses callbacks after dispose", async () => {
    const d = deferred<string>(),
      loader = createLatestLoader<string>(() => d.promise),
      apply = vi.fn(),
      onSettled = vi.fn();

    const p = loader.load("k", { apply, onSettled });
    loader.dispose();
    d.resolve("late");
    await p;
    await loader.load("k", { apply });

    expect(apply).not.toHaveBeenCalled();
    expect(onSettled).not.toHaveBeenCalled();
  });
});
