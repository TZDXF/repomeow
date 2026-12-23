import { cmd } from "@/lib/tauri";
import { describe, expect, it, vi } from "vitest";
import zhCN from "@/i18n/locales/zh-CN";
import enUS from "@/i18n/locales/en-US";
import {
  getEditorIcons,
  isEditorUnavailable,
  OPEN_WITH_OPTIONS,
  openWithDescKey,
  openWithLabelKey,
  sortOpenWithOptions,
} from "./open-with";
import type { OpenWithOption } from "./open-with";

/** 按 openWith 词条表取文案(与界面 t(key) 等价,避免起整套 vue-i18n) */
const openWithMessages = zhCN.openWith as Record<string, unknown>,
  explorerOption = OPEN_WITH_OPTIONS.find((option) => option.kind === "explorer")!,
  vscodeOption = OPEN_WITH_OPTIONS.find((option) => option.kind === "vscode")!;

// macOS 上「资源管理器」这一项就是访达(Finder):名称与描述都必须随平台切换,
// 否则中文界面在 Mac 上仍显示 Windows 的「资源管理器」(TZD-184)。
describe("打开方式名称随平台切换", () => {
  it("explorer 在 macOS 上取 finder 词条,其它平台保持原词条", () => {
    expect(openWithLabelKey(explorerOption, true)).toBe("openWith.finder");
    expect(openWithLabelKey(explorerOption, false)).toBe("openWith.explorer");
    expect(openWithDescKey(explorerOption, true)).toBe("openWith.openInFinder");
    expect(openWithDescKey(explorerOption, false)).toBe("openWith.openInExplorer");
  });

  it("其它打开方式的名称与平台无关", () => {
    for (const macOS of [true, false]) {
      expect(openWithLabelKey(vscodeOption, macOS)).toBe("openWith.vscode");
      expect(openWithDescKey(vscodeOption, macOS)).toBe("openWith.openInVscode");
    }
  });

  it("finders 词条在两种语言里都是 Mac 的说法", () => {
    expect(openWithMessages.finder).toBe("访达");
    expect(openWithMessages.openInFinder).toBe("访达");
    expect((enUS.openWith as Record<string, unknown>).finder).toBe("Finder");
    // 非 macOS 词条不得被顺手改成访达
    expect(openWithMessages.explorer).toBe("资源管理器");
  });

  it("平台判定默认值可省略(默认走 isMacOS)", () => {
    // 仅校验可无参调用且返回已知词条之一;真实平台由 calling 环境决定
    expect(["openWith.finder", "openWith.explorer"]).toContain(openWithLabelKey(explorerOption));
  });
});

// 排序/补齐与自定义项合并的行为与平台无关,这里只守住 explorer 仍在默认队列里,
// 避免「访达」改动顺手把它从列表里删掉。
describe("打开方式默认顺序", () => {
  it("未保存顺序时按内置顺序补齐全部项", () => {
    const order = sortOpenWithOptions([], []).map((option) => option.id);
    expect(order).toEqual(OPEN_WITH_OPTIONS.map((option) => option.id));
    expect(order).toContain("explorer");
    expect(order).toContain("vscode");
  });
});

describe("打开方式只展示已安装的应用", () => {
  const vscode = OPEN_WITH_OPTIONS.find((o) => o.kind === "vscode")!,
    kiro = OPEN_WITH_OPTIONS.find((o) => o.kind === "kiro")!,
    chatgpt = OPEN_WITH_OPTIONS.find((o) => o.kind === "chatgpt")!,
    custom: OpenWithOption = {
      id: "custom:c1",
      name: "自定义",
      command: "my-app",
      icon: explorerOption.icon,
      custom: true,
    };

  it("探测未完成(null)、空表({})时不展示任何未确认安装的编辑器", () => {
    expect(isEditorUnavailable(vscode, null)).toBe(true);
    expect(isEditorUnavailable(kiro, null)).toBe(true);
    expect(isEditorUnavailable(vscode, {})).toBe(true);
    // 平台固有能力与自定义命令不受探测影响
    expect(isEditorUnavailable(explorerOption, null)).toBe(false);
    expect(isEditorUnavailable("terminal", null)).toBe(false);
    expect(isEditorUnavailable(custom, null)).toBe(false);
  });

  it("部分结果缺键视为未安装,只有明确 true 的项才展示", () => {
    const partial = { vscode: true };
    expect(isEditorUnavailable(vscode, partial)).toBe(false);
    expect(isEditorUnavailable(kiro, partial)).toBe(true);
    expect(isEditorUnavailable(chatgpt, partial)).toBe(true);
    expect(isEditorUnavailable(chatgpt, { chatgpt: false })).toBe(true);
  });
});

vi.mock("@/lib/tauri", () => ({ cmd: vi.fn() }));

it("编辑器图标首次使用才请求,并发及后续使用共享结果", async () => {
  const icons = { vscode: "data:image/png;base64,AA==" };
  expect(cmd).not.toHaveBeenCalledWith("get_editor_icons");
  vi.mocked(cmd).mockResolvedValueOnce(icons);
  const first = getEditorIcons();
  expect(getEditorIcons()).toBe(first);
  expect(await first).toEqual(icons);
  expect(await getEditorIcons()).toEqual(icons);
  expect(cmd).toHaveBeenCalledExactlyOnceWith("get_editor_icons");
});
