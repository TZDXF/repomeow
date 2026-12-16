/** Git graph ref comparison; wire under git.compare. */
export default {
  action: "Compare...",
  title: "Compare Git refs",
  description:
    "Choose branches, commit hashes, or tags. Changes are shown from the older left side to the newer right side.",
  leftLabel: "Left (old)",
  rightLabel: "Right (new)",
  placeholder: "Branch, commit hash, or tag",
  swapTitle: "Swap left and right",
  compare: "Compare",
  comparing: "Comparing...",
  files: "Changed files ({count})",
  empty: "No differences between these refs",
  loadFailed: "Failed to load comparison",
  locateTag: "Locate tag",
} as const;
