import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// node 环境无 WebView DOM(仓库统一约定),以模板/逻辑源码断言钉住「编辑态禁换类型与中继 provider」规则。
const source = readFileSync(new URL("./NotifyChannelDialog.vue", import.meta.url), "utf8");

describe("NotifyChannelDialog 编辑态禁止原地改 kind / provider", () => {
  it("isEdit 由 editing 非空决定，编辑时 kind Select 禁用且 changeKind 拒绝执行", () => {
    expect(source).toContain("isEdit = computed(() => props.editing !== null)");
    expect(source).toContain('<Select :model-value="form.kind" :disabled="isEdit"');
    expect(source).toMatch(
      /function changeKind\(value: unknown\) \{\s*if \(props\.editing\) \{\s*return;\s*\}/,
    );
  });

  it("编辑态中继 provider 下拉禁用，新建态仍可正常切换", () => {
    expect(source).toContain(`:disabled="isEdit && field.key === 'provider'"`);
  });
});
