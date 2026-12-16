import { describe, expect, it } from "vitest";
import { hasCommitRisk, type GitCommitPreflight } from "./commit-dialog";

function preflight(): GitCommitPreflight {
  return {
    files: [],
    conflicts: [],
    sensitive_files: [],
    large_files: [],
    large_file_threshold: 10 * 1024 * 1024,
  };
}

describe("CommitDialog 风险判断", () => {
  it("无提示或仅有冲突时不触发风险确认", () => {
    expect(hasCommitRisk(null)).toBe(false);
    expect(hasCommitRisk(preflight())).toBe(false);
    const value = preflight();
    value.conflicts.push("conflicted.txt");
    expect(hasCommitRisk(value)).toBe(false);
  });

  it("敏感文件或超大文件任一存在都需要确认", () => {
    const sensitive = preflight();
    sensitive.sensitive_files.push(".env.local");
    expect(hasCommitRisk(sensitive)).toBe(true);
    const large = preflight();
    large.large_files.push({ path: "dist/archive.zip", size: 20 * 1024 * 1024 });
    expect(hasCommitRisk(large)).toBe(true);
  });
});
