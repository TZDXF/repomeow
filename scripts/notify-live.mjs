/**
 * 飞书通知真实投递测试(不依赖 App 与数据库,直接打 webhook)。
 *
 * 用途:改通知卡片/签名/截断逻辑后,先在这里验证「凭据 + 签名 + 卡片结构」这层
 * 是通的,再去看设置页的「测试发送」与投递记录。
 *
 * 凭据只从环境变量读,不入库、不写进日志:
 *   REPOMEOW_FEISHU_WEBHOOK  必填,自定义机器人 webhook 地址
 *   REPOMEOW_FEISHU_SECRET   可选,机器人开启「签名校验」时填;留空则不带 sign
 *
 * 便利做法:在仓库根放 `.env.test`(已被 .gitignore 忽略,模板见 `.env.test.example`),
 * 脚本会自动加载;已存在的环境变量优先于文件。
 *
 *   pnpm notify:test
 *   pnpm notify:test --dry-run                 # 只打印将要发送的请求体(密钥脱敏)
 *   pnpm notify:test --title "自定义标题" --text "自定义正文"
 *
 * 退出码:0 投递成功;1 投递失败(飞书业务码非 0 或 HTTP 非 2xx);2 用法/配置错误。
 */
import { existsSync, readFileSync } from "node:fs";
import { createHmac } from "node:crypto";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const WEBHOOK_ENV = "REPOMEOW_FEISHU_WEBHOOK";
const SECRET_ENV = "REPOMEOW_FEISHU_SECRET";
const MAX_MARKDOWN_CHARS = 3500;

/** 读取 `.env.test` / `.env.test.local`(简易 KEY=VALUE,支持 # 注释与引号);不覆盖已有环境变量。 */
function loadEnvFiles() {
  for (const name of [".env.test.local", ".env.test"]) {
    const path = join(root, name);
    if (!existsSync(path)) continue;
    for (const raw of readFileSync(path, "utf8").split(/\r?\n/)) {
      const line = raw.trim();
      if (!line || line.startsWith("#")) continue;
      const eq = line.indexOf("=");
      if (eq <= 0) continue;
      const key = line.slice(0, eq).trim();
      let value = line.slice(eq + 1).trim();
      if (
        (value.startsWith('"') && value.endsWith('"')) ||
        (value.startsWith("'") && value.endsWith("'"))
      ) {
        value = value.slice(1, -1);
      }
      if (process.env[key] === undefined) process.env[key] = value;
    }
  }
}

/** 飞书签名:Base64(HmacSHA256(key = `${timestamp}\n${secret}`, data = ""))。 */
function sign(timestamp, secret) {
  return createHmac("sha256", `${timestamp}\n${secret}`).update("").digest("base64");
}

/** 与 `src-tauri/src/commands/notify/feishu.rs::truncate_markdown` 保持一致。 */
function truncateMarkdown(text) {
  const chars = [...text];
  if (chars.length <= MAX_MARKDOWN_CHARS) return text;
  return `${chars.slice(0, MAX_MARKDOWN_CHARS).join("")}\n\n…(内容过长已截断，完整内容请在 RepoMeow 内查看)`;
}

/** 与 `feishu.rs::build_payload` 保持一致(卡片 2.0 + update_multi: true)。 */
function buildPayload({ secret, timestamp, title, markdown }) {
  const payload = {
    msg_type: "interactive",
    card: {
      schema: "2.0",
      config: { update_multi: true },
      header: { title: { tag: "plain_text", content: title }, template: "blue" },
      body: {
        direction: "vertical",
        elements: [{ tag: "markdown", content: truncateMarkdown(markdown) }],
      },
    },
  };
  if (secret) {
    payload.timestamp = String(timestamp);
    payload.sign = sign(timestamp, secret);
  }
  return payload;
}

/** 凭据脱敏:不把 webhook 末段与签名密钥打进日志。 */
function mask(webhook) {
  const token = webhook.replace(/\/+$/, "").split("/").pop() ?? "";
  return `…${token.slice(-6)}`;
}

function parseArgs(argv) {
  const options = {
    dryRun: false,
    title: "🧪 RepoMeow 通知连通测试",
    text: `这是一条来自 \`pnpm notify:test\` 的测试消息。\n\n- 时间:${new Date().toISOString()}\n- 签名校验:{{SIGN}}\n\n收到即说明 webhook 与签名配置可用。`,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--dry-run") options.dryRun = true;
    else if (arg === "--title") options.title = argv[++i] ?? "";
    else if (arg === "--text") options.text = argv[++i] ?? "";
    else if (arg === "--help" || arg === "-h") {
      console.log(
        "Usage: pnpm notify:test [--dry-run] [--title <标题>] [--text <正文>]\n" +
          `凭据:${WEBHOOK_ENV} / ${SECRET_ENV}(或仓库根 .env.test,模板 .env.test.example)`,
      );
      process.exit(0);
    } else {
      console.error(`未知参数:${arg}`);
      process.exit(2);
    }
  }
  return options;
}

async function main() {
  loadEnvFiles();
  const options = parseArgs(process.argv.slice(2));
  const webhook = (process.env[WEBHOOK_ENV] ?? "").trim();
  const secret = (process.env[SECRET_ENV] ?? "").trim();

  if (!webhook) {
    console.error(
      `缺少 ${WEBHOOK_ENV}。在仓库根建 .env.test(参考 .env.test.example)或直接导出环境变量:\n` +
        `  export ${WEBHOOK_ENV}='https://open.feishu.cn/open-apis/bot/v2/hook/<token>'\n` +
        `  export ${SECRET_ENV}='<签名密钥>'   # 机器人未开签名校验时省略`,
    );
    process.exit(2);
  }
  if (!/^https:\/\/open\.feishu\.cn\/open-apis\/bot\/v2\/hook\/[\w-]+/.test(webhook)) {
    console.error(`${WEBHOOK_ENV} 不是飞书自定义机器人 webhook 地址(已脱敏:${mask(webhook)})`);
    process.exit(2);
  }

  const payload = buildPayload({
    secret,
    timestamp: Math.floor(Date.now() / 1000),
    title: options.title,
    markdown: options.text.replace("{{SIGN}}", secret ? "已启用" : "未配置密钥"),
  });

  if (options.dryRun) {
    console.log(
      JSON.stringify(
        {
          ...payload,
          ...(payload.sign ? { sign: "<已计算，已脱敏>", timestamp: payload.timestamp } : {}),
          webhook: mask(webhook),
        },
        null,
        2,
      ),
    );
    console.log("\n--dry-run:未发送。");
    return 0;
  }

  const response = await fetch(webhook, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
    signal: AbortSignal.timeout(15000),
  }).catch((error) => {
    console.error(`请求失败(webhook ${mask(webhook)}):${error?.message ?? error}`);
    return null;
  });
  if (!response) return 1;

  const body = await response.text();
  let parsed = null;
  try {
    parsed = JSON.parse(body);
  } catch {
    // 非 JSON 响应按原文摘要输出
  }
  const code = parsed?.code ?? parsed?.StatusCode ?? parsed?.status_code;
  const message = parsed?.msg ?? parsed?.StatusMessage ?? parsed?.message ?? "";
  const ok = response.ok && (code === undefined || code === 0);

  const summary = {
    ok,
    httpStatus: response.status,
    code: code ?? null,
    msg: message,
    webhook: mask(webhook),
    signed: Boolean(secret),
  };
  console.log(JSON.stringify(summary, null, 2));
  if (!ok) {
    console.error(body.slice(0, 200));
    return 1;
  }
  return 0;
}

process.exit(await main());
