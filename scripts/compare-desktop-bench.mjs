import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";

const usage = "node scripts/compare-desktop-bench.mjs <baseline> <round-1> [round-2]";
const environment = ["platform", "arch", "release", "cpu"];
const build = ["revision", "dirty", "binary"];
const hot = ["hot1", "hot2", "hot3"];
const timings = ["listToCards", "search", "clear", "first", ...hot, "second", "return"];
const counts = ["ipc", "errors", "gitStatus"];
const valid = (n) => Number.isFinite(n) && n >= 0;
const text = (s) => typeof s === "string" && s.trim().length > 0;

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function stats(values) {
  values.sort((a, b) => a - b);
  const mid = Math.floor(values.length / 2);
  return {
    min: values[0],
    median: (values[mid] + values[values.length - 1 - mid]) / 2,
    max: values.at(-1),
  };
}

function sample(row, size, file) {
  const { externalMs: marks, webview: view, backendUs } = row;
  check(
    row.ok === true &&
      row.timeout === false &&
      row.exit === 0 &&
      view?.stage === "done" &&
      view.count === size,
    `${file}: failed or incomplete sample`,
  );
  const { viewport, calls, timings: times } = view;
  check(
    Array.isArray(viewport) && viewport.length === 3 && viewport.every((n) => valid(n) && n > 0),
    `${file}: invalid viewport`,
  );
  const { shown, cards, ready } = marks ?? {};
  check(
    [shown, cards, ready].every(valid) && shown <= cards && cards < ready,
    `${file}: invalid externalMs`,
  );
  const values = { shown, cards, ready };
  for (const key of timings) {
    check(valid(times?.[key]), `${file}: invalid ${key}`);
    values[key] = times[key];
  }
  // Pending calls (e.g. get_editor_icons) legitimately have no duration at exit.
  check(
    Array.isArray(calls) &&
      calls.length &&
      calls.every(
        (c) =>
          text(c?.name) &&
          valid(c.startMs) &&
          (c.durationMs === undefined || valid(c.durationMs)) &&
          (c.failed === undefined || typeof c.failed === "boolean"),
      ),
    `${file}: invalid calls`,
  );
  for (const key of ["gitQueue", "gitStatus", "listLock", "listQuery"]) {
    const series = backendUs?.[key];
    check(
      Array.isArray(series) && series.length && series.every(valid),
      `${file}: invalid backendUs.${key}`,
    );
  }
  return {
    ...values,
    ipc: calls.length,
    errors: calls.filter((c) => c.failed).length,
    gitStatus: backendUs.gitStatus.length,
  };
}

function load(dir) {
  const read = (file) => {
    const path = join(dir, file);
    try {
      return JSON.parse(readFileSync(path, "utf8"));
    } catch (error) {
      throw new Error(`${path}: ${error.message}`);
    }
  };
  const meta = read("environment.json");
  const { size, runs, revision, binary, dirty } = meta;
  const protocol = meta.protocol ?? 1;
  check(
    [10, 100, 500].includes(size) && Number.isInteger(runs) && runs >= 7 && runs <= 100,
    `${dir}: expected size 10/100/500 and 7..100 runs`,
  );
  for (const key of environment) check(text(meta[key]), `${dir}: invalid ${key}`);
  check(
    text(revision) &&
      /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(revision) &&
      typeof dirty === "boolean" &&
      text(binary) &&
      /^[a-f0-9]{64}$/.test(binary),
    `${dir}: invalid build metadata`,
  );
  check(
    readdirSync(dir).filter((f) => /^run-.*\.json$/.test(f)).length === runs,
    `${dir}: run count mismatch`,
  );
  const warmup = read("warmup.json");
  sample(warmup, size, join(dir, "warmup.json"));
  const viewport = warmup.webview.viewport;
  const rows = [];
  for (let i = 1; i <= runs; i++) {
    const file = `run-${i}.json`;
    const row = read(file);
    rows.push(sample(row, size, join(dir, file)));
    check(isDeepStrictEqual(viewport, row.webview.viewport), `${dir}/${file}: viewport changed`);
  }
  const summary = read("summary.json");
  const medians = {};
  for (const key of Object.keys(rows[0])) {
    const actual = stats(rows.map((r) => r[key]));
    check(isDeepStrictEqual(actual, summary[key]), `${dir}: summary mismatch for ${key}`);
    if (!hot.includes(key)) medians[key] = actual.median;
  }
  // Pool all three visits per restart, not the three per-position medians.
  medians.hot = stats(rows.flatMap((r) => hot.map((k) => r[k]))).median;
  return { dir, meta: { ...meta, protocol, viewport }, rows, medians };
}

function compare(paths) {
  check(paths.length === 2 || paths.length === 3, usage);
  const [base, ...rounds] = paths.map(load);
  for (const round of rounds) {
    for (const key of [...environment, "protocol", "size", "runs", "viewport"]) {
      check(
        isDeepStrictEqual(round.meta[key], base.meta[key]),
        `${round.dir}: incompatible ${key}`,
      );
    }
  }
  if (rounds.length === 2) {
    const [first, second] = rounds;
    for (const key of build)
      check(first.meta[key] === second.meta[key], `candidate build mismatch: ${key}`);
    check(
      !isDeepStrictEqual(first.rows, second.rows),
      "duplicate candidate samples; rerun the benchmark",
    );
  }
  const report = {};
  let blocked = false;
  for (const [key, baseline] of Object.entries(base.medians)) {
    const absolute = counts.includes(key) || baseline === 0;
    const values = rounds.map((r) => r.medians[key]);
    const hits = values.filter((v) => !absolute && v * 10 > baseline * 11).length;
    const status = hits === 2 ? "BLOCK" : hits ? "WARN" : absolute ? "INFO" : "PASS";
    blocked ||= hits === 2;
    const format = (v) =>
      `${v.toFixed(2)} (${absolute ? `Δ ${v - baseline}` : `${(((v - baseline) * 100) / baseline).toFixed(2)}%`})`;
    report[key] = {
      baseline: baseline.toFixed(2),
      round1: format(values[0]),
      ...(values.length === 2 && { round2: format(values[1]) }),
      status,
    };
  }
  console.log(
    `${base.meta.size} projects, ${base.meta.runs} runs per round; median ms or absolute counts`,
  );
  console.table(report);
  return blocked ? 1 : 0;
}

try {
  const args = process.argv.slice(2);
  if (args.length === 1 && args[0] === "--help") console.log(usage);
  else process.exitCode = compare(args);
} catch (error) {
  console.error(error.message);
  process.exitCode = 2;
}
