import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import { parse, compileScript, compileTemplate } from "vue/compiler-sfc";
import ts from "typescript";
import type { Component } from "vue";

const nodeRequire = createRequire(import.meta.url);

/**
 * Vitest node 环境默认把 SFC 编译成 SSR render 函数,无法交给客户端自定义渲染器挂载点击。
 * 这里从源码以客户端模式编译单个 SFC 并用显式 stubs 求值(与 CommandCards.test.ts 同一做法)。
 */
export function loadClientSfc(
  url: URL,
  stubs: Record<string, unknown>,
  id = "client-sfc-test",
): Component {
  const filename = fileURLToPath(url),
    source = readFileSync(url, "utf8"),
    { descriptor } = parse(source, { filename }),
    script = compileScript(descriptor, { id }),
    template = compileTemplate({
      source: descriptor.template!.content,
      filename,
      id,
      compilerOptions: { bindingMetadata: script.bindings },
    }),
    scriptCode = script.content.replace(/export default /, "const __script = "),
    combined = `${scriptCode}\n${template.code}\n__script.render = render;\nexport default __script;`,
    js = ts.transpileModule(combined, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
    }).outputText;
  const mod: { exports: Record<string, unknown> } = { exports: {} };
  runInNewContext(js, {
    module: mod,
    exports: mod.exports,
    require: (req: string) => {
      if (req === "vue") {
        return nodeRequire("vue");
      }
      if (req in stubs) {
        return stubs[req];
      }
      throw new Error(`loadClientSfc 未预期的依赖: ${req}`);
    },
  });
  return mod.exports.default as Component;
}
