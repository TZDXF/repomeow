import { beforeEach, describe, expect, it, vi } from "vitest";
import { createPinia, setActivePinia } from "pinia";
import { effectScope, nextTick, ref } from "vue";
import { cmd } from "@/lib/tauri";
import { watchProjectPageReactivation } from "@/composables/useProjectPageState";
import { useProjectAssetsStore } from "@/stores/project-assets";
import type { Project, ProjectAssets } from "@/types";

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));
const project = { id: 1, path: "C:/repos/project" } as Project;
function assets(name: string): ProjectAssets {
  return {
    package_scripts: [{ dir: ".", package_name: "project", scripts: [{ name, command: name }] }],
    compose_files: [],
    java_builds: [],
  };
}

describe("缓存项目卡片的数据校验", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setActivePinia(createPinia());
  });

  it("外部新增脚本后切回页面会重扫,同页多个卡片共享一次请求", async () => {
    vi.mocked(cmd).mockResolvedValueOnce(assets("old")).mockResolvedValueOnce(assets("added"));
    const store = useProjectAssetsStore(),
      active = ref(true),
      draft = ref("未提交的命令草稿"),
      scope = effectScope();
    scope.run(() => {
      // PackageScripts / DockerCompose / SpringBootCard 共用重新激活钩子。
      for (let i = 0; i < 3; i++) {
        watchProjectPageReactivation(active, () => store.refresh(project));
      }
    });
    await store.refresh(project);
    expect(store.assetsOf(project)?.package_scripts[0].scripts[0].name).toBe("old");
    expect(cmd).toHaveBeenCalledTimes(1);
    active.value = false;
    await nextTick();
    expect(cmd).toHaveBeenCalledTimes(1);
    active.value = true;
    await nextTick();
    await vi.waitFor(() => {
      expect(store.assetsOf(project)?.package_scripts[0].scripts[0].name).toBe("added");
    });
    expect(cmd).toHaveBeenCalledTimes(2);
    expect(draft.value).toBe("未提交的命令草稿");
    scope.stop();
  });

  it("重新校验失败时保留已加载的脚本", async () => {
    vi.mocked(cmd)
      .mockResolvedValueOnce(assets("existing"))
      .mockRejectedValueOnce(new Error("scan failed"));
    const store = useProjectAssetsStore();
    await store.refresh(project);
    await store.refresh(project);
    expect(store.assetsOf(project)?.package_scripts[0].scripts[0].name).toBe("existing");
  });

  it("等价路径共享扫描，同一项目的不同工作树独立缓存", async () => {
    const store = useProjectAssetsStore(),
      alias = { ...project, path: "C:\\repos\\project\\" },
      other = { ...project, path: "C:/repos/other" };
    vi.mocked(cmd).mockResolvedValueOnce(assets("main")).mockResolvedValueOnce(assets("other"));
    await Promise.all([project, alias, other].map((p) => store.refresh(p)));
    expect(cmd).toHaveBeenCalledTimes(2);
    expect(store.assetsOf(alias)).toEqual(assets("main"));
    expect(store.assetsOf(other)).toEqual(assets("other"));
  });

  it("失效前的迟到扫描不能覆盖新缓存", async () => {
    let finish!: (data: ProjectAssets) => void;
    vi.mocked(cmd)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finish = resolve;
          }),
      )
      .mockResolvedValueOnce(assets("fresh"));
    const store = useProjectAssetsStore(),
      old = store.refresh(project);
    store.invalidate();
    await store.refresh(project);
    finish(assets("old"));
    await old;
    expect(store.assetsOf(project)).toEqual(assets("fresh"));
    expect(cmd).toHaveBeenCalledTimes(2);
  });

  it("读取最旧资产后应淘汰次旧资产", async () => {
    const store = useProjectAssetsStore();
    vi.mocked(cmd).mockResolvedValue(assets("main"));
    for (let id = 1; id <= 16; id++) {
      await store.refresh({ ...project, id });
    }
    store.assetsOf(project);
    await store.refresh({ ...project, id: 17 });
    expect(store.assetsOf(project)).toBeDefined();
    expect(store.assetsOf({ ...project, id: 2 })).toBeUndefined();
  });
});
