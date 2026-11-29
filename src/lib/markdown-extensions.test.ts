import { describe, expect, it } from "vitest";
import { mermaidSecurityConfig, mergeSafePreviewers } from "./markdown-extensions";

// @stream-markdown/mermaid 扩展默认 securityLevel: "loose",loose 下 mermaid 跳过
// DOMPurify 净化;渲染内容来自不可信 Markdown,必须保持 strict 且不可放宽
// (XSS 评估的修复点,与 mergeSafePreviewers 的空沙箱钉住同性质)。
describe("mermaidSecurityConfig", () => {
  it("mermaid 渲染必须钉在 strict 安全级别", () => {
    expect(mermaidSecurityConfig).toEqual({ securityLevel: "strict" });
  });
});

// vue-stream-markdown 默认 html 预览沙箱是 allow-scripts(脚本会执行),
// mergeSafePreviewers 必须强制空沙箱且不可被调用方放宽(XSS 评估的修复点)。
describe("mergeSafePreviewers", () => {
  it("未传配置时返回空沙箱 html 预览(保留内置预览启用语义)", () => {
    expect(mergeSafePreviewers()).toEqual({ html: { sandbox: "" } });
    expect(mergeSafePreviewers(true)).toEqual({ html: { sandbox: "" } });
  });

  it("调用方配置浅合并,但 html.sandbox 强制为空不可放宽", () => {
    expect(mergeSafePreviewers({ html: { sandbox: "allow-scripts", height: "200px" } })).toEqual({
      html: { sandbox: "", height: "200px" },
    });
    expect(mergeSafePreviewers({ placement: "center" })).toEqual({
      placement: "center",
      html: { sandbox: "" },
    });
  });

  it("显式 false(关闭预览)原样保留", () => {
    expect(mergeSafePreviewers(false)).toBe(false);
  });
});
