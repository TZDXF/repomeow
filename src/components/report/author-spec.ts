import type { GitAuthor } from "@/types";

/** 作者身份工具:匹配、去重、展示与手动输入解析。
 *
 *  匹配口径必须与后端保持一致(`commands::git::author_matches`):
 *  email 非空时按 email 精确匹配(大小写不敏感),否则按姓名匹配。
 *  前端只用它做候选勾选与去重,真正的提交过滤在后端。 */

function norm(value: string): string {
  return value.trim().toLowerCase();
}

/** 两个身份是否指向同一位作者(用于勾选状态与去重)。
 *
 *  口径与后端 `commands::report::normalize_authors` / `author_matches` 一致:
 *  email 非空时只按 email(大小写不敏感)判定,name 仅作展示;
 *  否则按姓名判定。否则「Alice <a@x>」与「a@x」会被当成两个人,
 *  却按 email 匹配到同一批提交 —— 分作者下同一个人推送两次。 */
export function isSameAuthor(a: GitAuthor, b: GitAuthor): boolean {
  const emailA = norm(a.email),
    emailB = norm(b.email);
  if (emailA || emailB) {
    // 只有一边有 email:不能确定是同一人,按不同作者处理
    return emailA !== "" && emailA === emailB;
  }
  return norm(a.name) === norm(b.name);
}

/** 展示用标签:「姓名 <邮箱>」,缺失的部分省略 */
export function authorLabel(author: GitAuthor): string {
  const name = author.name.trim(),
    email = author.email.trim();
  if (name && email) {
    return `${name} <${email}>`;
  }
  return name || email;
}

/** 一组作者的展示串(顿号连接,空身份已剔除) */
export function authorLabels(authors: GitAuthor[]): string[] {
  return authors.map(authorLabel).filter(Boolean);
}

/** 解析手动输入:「姓名 <邮箱>」「<邮箱>」「邮箱」「姓名」;无法识别返回 null */
export function parseAuthorInput(input: string): GitAuthor | null {
  const raw = input.trim();
  if (!raw) {
    return null;
  }
  const angle = raw.indexOf("<");
  if (angle >= 0) {
    const name = raw.slice(0, angle).trim(),
      email = raw
        .slice(angle + 1)
        .trim()
        .replace(/>$/, "")
        .trim();
    if (!name && !email) {
      return null;
    }
    return { name, email };
  }
  if (raw.includes("@")) {
    return { name: "", email: raw };
  }
  return { name: raw, email: "" };
}

/** 去重(保留首次出现顺序):email 非空按 email、否则按姓名,大小写与首尾空白不敏感 */
export function uniqueAuthors(authors: GitAuthor[]): GitAuthor[] {
  const seen: GitAuthor[] = [];
  for (const author of authors) {
    const normalized: GitAuthor = { name: author.name.trim(), email: author.email.trim() };
    if (!normalized.name && !normalized.email) {
      continue;
    }
    if (!seen.some((existing) => isSameAuthor(existing, normalized))) {
      seen.push(normalized);
    }
  }
  return seen;
}
