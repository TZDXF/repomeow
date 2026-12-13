import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./compare-desktop-bench.mjs", import.meta.url));
function run(expected, ...dirs) {
  const result = spawnSync(process.execPath, [script, ...dirs], { encoding: "utf8" });
  assert.equal(result.status, expected, result.stderr + result.stdout);
  return expected === 2 ? result.stderr : result.stdout;
}

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "desktop-bench-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  return (name, changes = {}, meta = {}, edit = () => {}) => {
    const dir = join(root, name);
    mkdirSync(dir);
    const save = (file, data) => writeFileSync(join(dir, file + ".json"), JSON.stringify(data));
    save("environment", {
      size: 10,
      runs: 7,
      platform: "darwin",
      arch: "arm64",
      release: "27.3.0",
      cpu: "Apple M6",
      revision: "a".repeat(40),
      dirty: true,
      binary: (name === "base" ? "a" : "b").repeat(64),
      ...meta,
    });
    const times = {
      listToCards: 0,
      search: 100,
      clear: 100,
      first: 100,
      hot1: 100,
      hot2: 100,
      hot3: 100,
      second: 100,
      return: 100,
      ...changes,
    };
    const marks = { shown: 100, cards: 300, ready: 600 };
    const summary = {};
    for (const [key, n] of Object.entries({ ...marks, ...times, ipc: 1, errors: 0, gitStatus: 1 }))
      summary[key] = { min: n, median: n, max: n };
    // One outlier distinguishes independent rounds without affecting medians.
    summary.ready.max += name.length;
    save("summary", summary);
    for (let i = 0; i <= 7; i++) {
      const row = {
        ok: true,
        timeout: false,
        exit: 0,
        externalMs: { ...marks, ready: i === 1 ? summary.ready.max : 600 },
        webview: {
          stage: "done",
          count: 10,
          viewport: [1280, 800, 1],
          timings: { ...times },
          calls: [{ name: "get_editor_icons", startMs: 1 }],
        },
        backendUs: { gitQueue: [1], gitStatus: [2], listLock: [3], listQuery: [4] },
      };
      if (!i) row.webview.timings.first = 9999;
      edit(row, i);
      save(i ? `run-${i}` : "warmup", row);
    }
    return dir;
  };
}

test("only repeated >10% regression of the same metric blocks", (t) => {
  const make = fixture(t),
    base = make("base"),
    first = make("a", { first: 111 });
  assert.match(run(0, base, first), /first.*WARN/);
  assert.match(run(1, base, first, make("bb", { first: 115 })), /first.*BLOCK/);
  assert.match(run(0, base, first, make("ccc", { first: 110, search: 120 })), /search.*WARN/);
  assert.doesNotMatch(
    run(0, base, make("edge", { first: 110, listToCards: 5 })),
    /WARN|BLOCK|Infinity/,
  );
});

test("hot visits are pooled and warmup is excluded", (t) => {
  const make = fixture(t);
  const out = run(0, make("base"), make("a", { hot1: 900, hot2: 120, hot3: 80 }));
  assert.match(out, /hot .*120\.00.*WARN/);
  assert.doesNotMatch(out, /hot1/);
});

test("reject incompatible environments, changed builds and reused rounds", (t) => {
  const make = fixture(t),
    base = make("base"),
    one = make("a");
  assert.match(run(2, base, make("other", {}, { cpu: "other" })), /cpu/);
  assert.match(run(2, base, one, make("bb", {}, { binary: "c".repeat(64) })), /binary/);
  assert.match(run(2, base, one, make("b")), /duplicate/);
  assert.match(run(2, base, make("small", {}, { runs: 1 })), /runs/);
  assert.match(
    run(2, make("new-protocol", {}, { protocol: 2 }), make("old-protocol", {}, { protocol: 1 })),
    /incompatible protocol/,
  );
});

test("reject incomplete or failed samples and stale summaries", (t) => {
  const make = fixture(t),
    base = make("base");
  const missing = make("missing");
  rmSync(join(missing, "run-3.json"));
  assert.match(run(2, base, missing), /run count/);
  for (const [name, edit, pattern] of [
    ["warmup", (r) => (r.timeout = true), /warmup.json/],
    ["failed", (r) => (r.exit = 1), /run-2.json/],
    ["viewport", (r) => (r.webview.viewport[2] = 2), /viewport/],
    ["timing", (r) => delete r.webview.timings.hot3, /hot3/],
    ["stale", (r) => (r.webview.timings.first = 888), /summary/],
  ]) {
    const dir = make(name, {}, {}, (row, i) => {
      if (i === (name === "warmup" ? 0 : 2)) edit(row);
    });
    assert.match(run(2, base, dir), pattern);
  }
});
