import { beforeEach, describe, expect, it, vi } from "vitest";
import { computed, effectScope, nextTick, ref } from "vue";
import { cmd } from "@/lib/tauri";
import type { ProjectFileEntry } from "@/types";
import { useLazyProjectFiles } from "@/composables/files/useLazyProjectFiles";

// ── 任务描述 ─────────────────────────────────────────────────────────────────
// 覆盖 files://tree-changed 的增量刷新口径:重列结果与缓存结构签名相同时不得改动任何
// 状态(内容变化不重建文件树 = 不闪烁);结构真变了才替换该层;重列期间旧缓存保持可见。

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

const cmdMock = vi.mocked(cmd);

function entry(path: string, isDir = false, ignored = false): ProjectFileEntry {
  return { path, isDir, ignored };
}

/** list_project_files 的目录快照:按 dir(根为 "")返回固定内容 */
let listing: Map<string, ProjectFileEntry[]>;

beforeEach(() => {
  listing = new Map();
  cmdMock.mockReset();
  cmdMock.mockImplementation(async (name, args) => {
    if (name !== "list_project_files") {
      throw new Error(`unexpected command: ${name}`);
    }
    return listing.get((args?.dir as string | null) ?? "") ?? [];
  });
});

/** 让在途的 list_project_files / 预取全部落地 */
async function flush() {
  for (let i = 0; i < 8; i++) {
    await Promise.resolve();
    await nextTick();
  }
}

function useListing(entries: Record<string, ProjectFileEntry[]>) {
  listing = new Map(Object.entries(entries));
}

async function setup(entries: Record<string, ProjectFileEntry[]>) {
  useListing(entries);
  const rootPath = computed(() => "root"),
    selected = ref<string | null>(null),
    scope = effectScope(),
    files = scope.run(() => useLazyProjectFiles({ rootPath, selected }))!;
  await flush();
  return { files, rootPath, selected, stop: () => scope.stop() };
}

describe("useLazyProjectFiles 增量刷新", () => {
  it("结构未变:重列后不重建文件树(visibleRows 引用不变)", async () => {
    const view = await setup({
      "": [entry("src", true), entry("README.md")],
      src: [entry("src/lib", true), entry("src/main.ts")],
    });
    const before = view.files.visibleRows.value,
      callsBefore = cmdMock.mock.calls.length;

    view.files.refreshDirs(new Set([""]));

    expect(cmdMock.mock.calls.length).toBeGreaterThan(callsBefore); // 确实重列过
    await flush();
    expect(view.files.visibleRows.value).toBe(before); // 但状态一个字都没动
    view.stop();
  });

  it("结构真变了才更新:新增目录出现在树里", async () => {
    const view = await setup({
      "": [entry("src", true), entry("README.md")],
      src: [],
    });
    useListing({
      "": [entry("docs", true), entry("src", true), entry("README.md")],
      src: [],
      docs: [entry("docs/guide.md")],
    });
    view.files.refreshDirs(new Set([""]));
    await flush();
    expect(view.files.visibleRows.value.map((row) => row.fullPath)).toEqual([
      "docs",
      "src",
      "README.md",
    ]);
    view.stop();
  });

  it("上层重列不动未变化的子树缓存(展开的深层目录不掉行)", async () => {
    const view = await setup({
      "": [entry("src", true)],
      src: [entry("src/lib", true), entry("src/main.ts")],
      "src/lib": [entry("src/lib/deep.ts")],
    });
    view.files.toggleFolder("src");
    await flush();
    view.files.toggleFolder("src/lib");
    await flush();
    const before = view.files.visibleRows.value;
    expect(before.map((row) => `${row.depth}:${row.fullPath}`)).toEqual([
      "0:src",
      "1:src/lib",
      "2:src/lib/deep.ts",
      "1:src/main.ts",
    ]);

    view.files.refreshDirs(new Set(["src"]));
    await flush();
    expect(view.files.visibleRows.value).toBe(before);
    view.stop();
  });

  it("目录被删除:该层原地收敛,子树缓存一并清掉", async () => {
    const view = await setup({
      "": [entry("docs", true), entry("README.md")],
      docs: [entry("docs/img", true)],
      "docs/img": [entry("docs/img/logo.png")],
    });
    view.files.toggleFolder("docs");
    await flush();
    view.files.toggleFolder("docs/img");
    await flush();

    useListing({ "": [entry("README.md")] });
    view.files.refreshDirs(new Set([""]));
    await flush();
    expect(view.files.visibleRows.value.map((row) => row.fullPath)).toEqual(["README.md"]);
    view.stop();
  });

  it("重列失败保留现有缓存,不清空文件树", async () => {
    const view = await setup({
      "": [entry("src", true), entry("README.md")],
      src: [entry("src/main.ts")],
    });
    const before = view.files.visibleRows.value;
    cmdMock.mockRejectedValueOnce(new Error("boom"));
    view.files.refreshDirs(new Set([""]));
    await flush();
    expect(view.files.visibleRows.value).toBe(before);
    expect(view.files.listError.value).toBe(false);
    view.stop();
  });
});
