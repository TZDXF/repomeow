import { spawn, execFileSync } from "node:child_process";
import {
  cpSync,
  appendFileSync,
  copyFileSync,
  statSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir, platform, arch, release, cpus } from "node:os";
import { resolve, join } from "node:path";
import { once } from "node:events";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";

const root = fileURLToPath(new URL("../", import.meta.url));
const rust = join(root, "src-tauri");
const bin = (name) =>
  join(rust, "target", "desktop-bench", name + (platform() === "win32" ? ".exe" : ""));
const read = (path) => readFileSync(path, "utf8");
const exec = (file, args, options = {}) =>
  execFileSync(file, args, { cwd: root, encoding: "utf8", ...options });
const git = (...args) => exec("git", args).trim();
const [action, sizeArg = "10", runsArg = "7", out, ...extra] = process.argv.slice(2);
if (action === "build") {
  const { build } = await import("vite");
  await build({ root, mode: "desktop-bench", build: { outDir: join(rust, "target", "bench-ui") } });
  exec(
    "cargo",
    ["build", "--locked", "--profile", "desktop-bench", "--features", "desktop-bench", "--bins"],
    {
      cwd: rust,
      stdio: "inherit",
      env: {
        ...process.env,
        CARGO_TARGET_DIR: join(rust, "target"),
        TAURI_CONFIG: read(join(rust, "tauri.bench.conf.json")),
      },
    },
  );
  process.exit(0);
}
const stability = ["soak", "idle", "residency"].includes(action),
  size = Number(sizeArg),
  runs = stability ? 1 : Number(runsArg),
  seconds = stability ? Number(runsArg) : 0;
if (
  (!stability && action !== "run") ||
  (stability && (!Number.isInteger(seconds) || seconds < 5 || seconds > 86400)) ||
  ![10, 100, 500].includes(size) ||
  !Number.isInteger(runs) ||
  runs < 1 ||
  runs > 100 ||
  extra.length
) {
  console.error(
    "node scripts/bench-desktop.mjs build | run [10|100|500] [1..100] [new-output-dir] | soak|idle|residency <size> <seconds> [new-output-dir]",
  );
  process.exit(2);
}
const exe = bin("repomeow"),
  cli = bin("repomeow-cli");
const meta = {
  protocol: 2,
  action,
  seconds,
  size,
  runs,
  platform: platform(),
  arch: arch(),
  release: release(),
  cpu: cpus()[0].model,
  revision: git("rev-parse", "HEAD"),
  dirty: !!git("status", "--porcelain"),
  binary: createHash("sha256").update(readFileSync(exe)).digest("hex"),
};
const output = resolve(out ?? `desktop-${size}-${Date.now()}.local`);
mkdirSync(output);
const save = (name, data) =>
  writeFileSync(join(output, name + ".json"), JSON.stringify(data, null, 2) + "\n");
save("environment", meta);
const temp = mkdtempSync(join(tmpdir(), "repomeow-bench-"));
const data = join(temp, "data");
const env = {
  // A parent Git hook can export GIT_DIR / GIT_INDEX_FILE pointing at the user's checkout.
  ...Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^GIT_/i.test(key))),
  REPOMEOW_DATA_DIR: data,
  REPOMEOW_BENCH_SECONDS: String(seconds),
  REPOMEOW_BENCH_MODE: action,
  GIT_CONFIG_NOSYSTEM: "1",
  GIT_CONFIG_GLOBAL: join(temp, "gitconfig"),
  GIT_AUTHOR_DATE: "2025-01-01T00:00:00Z",
  GIT_COMMITTER_DATE: "2025-01-01T00:00:00Z",
};
function seed() {
  mkdirSync(data);
  writeFileSync(join(data, ".desktop-bench"), "");
  const template = join(temp, "template");
  mkdirSync(template);
  const repo = (...args) => exec("git", args, { cwd: template, env });
  repo("init", "-q", "-b", "main");
  writeFileSync(join(template, "README.md"), "# Benchmark\n".repeat(128));
  writeFileSync(
    join(template, "package.json"),
    JSON.stringify({ name: "fixture", scripts: { "probe-fixture": "echo fixture" } }),
  );
  repo("add", ".");
  repo(
    "-c",
    "user.name=Benchmark",
    "-c",
    "user.email=bench@example.invalid",
    "commit",
    "-qm",
    "fixture",
  );
  for (let i = 1; i <= size; i++) {
    const name = "bench-" + String(i).padStart(4, "0"),
      path = join(temp, name);
    cpSync(template, path, {
      recursive: true,
      filter: (src) => i % 10 !== 0 || src !== join(template, ".git"),
    });
    if (i % 10 === 8 || i % 10 === 9) writeFileSync(join(path, "dirty.txt"), "modified");
    exec(cli, ["project", "add", "-p", path, "--name", name], { env });
    if (!existsSync(join(data, "projects.db"))) throw new Error("missing isolated database");
  }
}
// Sample only the process launched by this driver. WebKit helper RSS is not attributable by PPID on macOS.
function sampleResources(pid, start) {
  let metrics;
  try {
    if (platform() === "win32") {
      metrics = JSON.parse(
        exec(
          "powershell.exe",
          [
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            `$p=Get-Process -Id ${pid} -ErrorAction Stop; @{rssKiB=$p.WorkingSet64/1024;cpuSeconds=$p.CPU;handles=$p.HandleCount;threads=$p.Threads.Count}|ConvertTo-Json -Compress`,
          ],
          { timeout: 5000, stdio: ["ignore", "pipe", "ignore"] },
        ),
      );
    } else {
      const [rss, cpu, cpuTime] = exec("ps", ["-p", String(pid), "-o", "rss=,%cpu=,time="], {
        timeout: 3000,
        stdio: ["ignore", "pipe", "ignore"],
        env: { ...process.env, LC_ALL: "C" },
      })
        .trim()
        .split(/\s+/);
      metrics = { rssKiB: Number(rss), cpuPercent: Number(cpu), cpuTime };
    }
    metrics.databaseBytes = statSync(join(data, "projects.db")).size;
  } catch {
    metrics = { unavailable: true };
  }
  appendFileSync(
    join(output, "resources.jsonl"),
    JSON.stringify({ elapsedMs: performance.now() - start, ...metrics }) + "\n",
  );
}
async function sample(warmup = false) {
  const marks = ["shown", "cards", "ready"];
  for (const file of [...marks, "result.json"]) rmSync(join(data, file), { force: true });
  const externalMs = {};
  // Directory watchers can replay a previous sample's deletion or coalesce several stages.
  // Probe only the three fresh markers, never the database or the user's checkout.
  const pending = new Set(marks);
  const watcher = setInterval(() => {
    for (const name of pending) {
      if (existsSync(join(data, name))) {
        externalMs[name] = performance.now() - start;
        pending.delete(name);
      }
    }
    if (!pending.size) clearInterval(watcher);
  }, 4);
  const start = performance.now();
  const child = spawn(exe, [], {
    cwd: temp,
    env: warmup ? { ...env, REPOMEOW_BENCH_MODE: "warmup" } : env,
    stdio: "ignore",
  });
  let timeout = false;
  const timer = setTimeout(
    () => {
      timeout = true;
      child.kill("SIGKILL");
    },
    60000 + seconds * 1000,
  );
  const sampling = stability
    ? setInterval(() => sampleResources(child.pid, start), seconds < 60 ? 1000 : 15000)
    : undefined;
  try {
    const [exit] = await once(child, "exit");
    const file = join(data, "result.json");
    const result = existsSync(file) ? JSON.parse(read(file)) : {};
    const ok =
      !timeout &&
      exit === 0 &&
      marks.every((k) => externalMs[k] !== undefined) &&
      externalMs.shown <= externalMs.cards &&
      externalMs.ready > externalMs.cards &&
      result.webview?.stage === "done" &&
      result.webview.count === size &&
      (!stability ||
        (result.webview.stability?.mode === action &&
          result.webview.stability.elapsedMs >= seconds * 1000));
    return { ok, timeout, exit, externalMs, ...result };
  } finally {
    clearInterval(sampling);
    const checkpoints = join(data, "checkpoints.jsonl");
    if (existsSync(checkpoints)) copyFileSync(checkpoints, join(output, "checkpoints.jsonl"));
    clearTimeout(timer);
    clearInterval(watcher);
  }
}
function stats(rows) {
  const metrics = {};
  for (const r of rows) {
    const values = {
      ...r.externalMs,
      ...r.webview.timings,
      ipc: r.webview.calls.length,
      errors: r.webview.calls.filter((c) => c.failed).length,
      gitStatus: r.backendUs.gitStatus?.length ?? 0,
    };
    for (const [key, n] of Object.entries(values)) (metrics[key] ??= []).push(n);
  }
  for (const [key, ns] of Object.entries(metrics)) {
    ns.sort((a, b) => a - b);
    const mid = Math.floor(ns.length / 2);
    metrics[key] = { min: ns[0], median: (ns[mid] + ns[ns.length - 1 - mid]) / 2, max: ns.at(-1) };
  }
  return metrics;
}
try {
  seed();
  if (stability) {
    const result = await sample();
    save("stability", result);
    if (!result.ok)
      throw new Error(
        `stability run failed at ${result.webview?.step ?? "launch/exit"}; see ${output}`,
      );
    const checkpoints = read(join(output, "checkpoints.jsonl"))
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line));
    const { cycles, rests } = result.webview.stability;
    const finish = checkpoints.at(-1)?.webview;
    const report = {
      ...result.webview.stability,
      errors: checkpoints.reduce((sum, row) => sum + row.webview.errors, 0),
      pending: finish?.pending,
      gitQueue: checkpoints.reduce((sum, row) => sum + (row.backendUs.gitQueue?.length ?? 0), 0),
      gitStatus: checkpoints.reduce((sum, row) => sum + (row.backendUs.gitStatus?.length ?? 0), 0),
      openTabs: finish?.openTabs,
    };
    save("summary", report);
    if (
      finish?.phase !== "finish" ||
      report.openTabs !== 0 ||
      (action !== "idle" && !cycles) ||
      (action !== "soak" && !rests)
    ) {
      throw new Error(`incomplete stability scenario; see ${output}`);
    }
    console.log(output, report);
  } else {
    const rows = [];
    for (let i = 0; i <= runs; i++) {
      const result = await sample(i === 0);
      save(i ? `run-${i}` : "warmup", result);
      if (!result.ok)
        throw new Error(
          `sample ${i} failed at ${result.webview?.step ?? "launch/exit"}; see ${output}`,
        );
      if (i) rows.push(result);
      console.log(`${size} projects, ${i}/${runs}: ${result.externalMs.ready.toFixed(1)} ms`);
    }
    const summary = stats(rows);
    save("summary", summary);
    const ipc = new Map();
    for (const { webview } of rows) {
      for (const call of webview.calls) {
        const bucket = ipc.get(call.name) ?? { count: 0, failed: 0, pending: 0, totalMs: 0 };
        bucket.count++;
        if (call.failed) bucket.failed++;
        if (call.durationMs === undefined) bucket.pending++;
        else bucket.totalMs += call.durationMs;
        ipc.set(call.name, bucket);
      }
    }
    save("ipc", Object.fromEntries(ipc));
    console.table(summary);
  }
} finally {
  rmSync(temp, { recursive: true, force: true, maxRetries: 3 });
}
