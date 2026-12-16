/** Git 图谱引用比较;接线时放入 git.compare。 */
export default {
  action: "比较...",
  title: "比较 Git 引用",
  description: "选择分支、提交哈希或 Tag，按“左侧旧版本 → 右侧新版本”展示差异。",
  leftLabel: "左侧（旧版本）",
  rightLabel: "右侧（新版本）",
  placeholder: "分支、提交哈希或 Tag",
  swapTitle: "交换左右版本",
  compare: "比较",
  comparing: "比较中...",
  files: "变更文件（{count}）",
  empty: "两个版本之间没有差异",
  loadFailed: "加载比较结果失败",
  locateTag: "定位 Tag",
} as const;
