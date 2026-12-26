import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  canImportLocalResource,
  sortResourceAgents,
  visibleSortedResourceAgents,
} from "@/lib/resource-agents";

// 显隐开关只控制资源列表/标签的显隐,不得再拦截右侧所选 Agent 的资源查看与管理。
// node 环境不挂载 WebView,按仓库既有约定对 SFC 模板/脚本边界做源码钉住,并覆盖纯展示过滤函数。
const source = readFileSync(new URL("./ResourceAgentsTab.vue", import.meta.url), "utf8");

function detailPanelTemplate(): string {
  const start = source.indexOf(`<div class="min-w-0 rounded-lg border p-4">`);
  expect(start).toBeGreaterThan(-1);
  return source.slice(start, source.indexOf("</section>", start));
}

describe("资源管理 Agent 显隐开关边界", () => {
  it("左侧 Agent 列表不按 hiddenResourceAgents 过滤,关闭显隐后仍可选中查看", () => {
    expect(source).toMatch(
      /targets = computed<AgentEntry\[\]>\(\(\) => \{[\s\S]*?sortResourceAgents\(/,
    );
    const targetsBlock = source.slice(
      source.indexOf("targets = computed<AgentEntry[]>"),
      source.indexOf("orderedTargets = computed"),
    );
    expect(targetsBlock).not.toContain("hiddenResourceAgents");

    const agents = [{ id: "claude" }, { id: "codex" }];
    expect(sortResourceAgents(agents, []).map((a) => a.id)).toEqual(["claude", "codex"]);
  });

  it("右侧资源详情不再按显隐开关拦截,开启与关闭显隐均可查看资源", () => {
    expect(source).not.toContain("selectedEnabled");
    expect(source).not.toContain("settings.resources.agents.disabled");

    const panel = detailPanelTemplate();
    expect(panel).not.toContain("hiddenResourceAgents");
    // 资源区仅保留原有「未接入用户级资源管理」判断,与显隐无关
    expect(panel).toContain(`v-if="!selectedAgent.global"`);
    expect(panel).toContain(`settings.resources.agents.unsupported`);
    expect(panel).toContain("resources(selectedAgent.id, kind)");
  });

  it("显隐开关本身仍读写 hiddenResourceAgents,只影响展示过滤函数", () => {
    expect(source).toContain(':model-value="!settings.hiddenResourceAgents.includes(agent.id)"');
    expect(source).toMatch(
      /async function toggleVisible\(id: string, visible: boolean\)[\s\S]*?settings\.setHiddenResourceAgents\(\[\.\.\.hidden\]\)/,
    );

    const agents = [{ id: "claude" }, { id: "codex" }];
    // 开启显隐(hiddenAgents 为空):展示全部
    expect(visibleSortedResourceAgents(agents, [], []).map((a) => a.id)).toEqual([
      "claude",
      "codex",
    ]);
    // 关闭显隐(hiddenAgents 含 claude):列表/标签过滤 claude
    expect(visibleSortedResourceAgents(agents, ["claude"], []).map((a) => a.id)).toEqual(["codex"]);
  });
});

describe("Agent 工具页本机资源「添加到管理」", () => {
  it("仅本机未挂库(local)记录满足展示条件,已纳管记录不展示", () => {
    expect(canImportLocalResource({ local: true })).toBe(true);
    expect(canImportLocalResource({ local: false })).toBe(false);
  });

  it("按钮绑定禁用态、加载反馈与纳管处理函数,复用 useGlobalResources.importLocal", () => {
    const buttonStart = source.indexOf('v-if="canImportLocalResource(deployment)"');
    expect(buttonStart).toBeGreaterThan(-1);
    const buttonBlock = source.slice(buttonStart, source.indexOf("</Button>", buttonStart));

    expect(buttonBlock).toContain(':disabled="manager(kind).busy.value !== null"');
    expect(buttonBlock).toContain("deployment.resourceId");
    expect(buttonBlock).toContain("deployment.agentId");
    expect(buttonBlock).toContain("settings.resources.agents.addToManagement");
    expect(buttonBlock).toContain('@click="importLocalResource(deployment)"');
    expect(source).toMatch(
      /async function importLocalResource\(deployment: GlobalResourceDeployment\)\s*\{\s*await manager\(deployment\.kind\)\.importLocal\(deployment\);/,
    );
  });
});
