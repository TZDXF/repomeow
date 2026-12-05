//! 报告作者维度:「指定作者」模式解析、作者候选列表与分作者归组。
//!
//! 作者模式一共三档,序列化保持字符串不变以避免破坏既有调用方:
//! `me`(仅当前 git 用户)/ `all`(所有人)/ `custom`(指定作者集合,配合 `authors`)。
//! `me` / `all` 的语义与改动前一致,匹配规则见 `commands::git::author_matches`。

use serde::Serialize;

use crate::commands::git::{author_matches, run_git_author_candidates};
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::GitAuthor;

pub(crate) const MODE_ME: &str = "me";
pub(crate) const MODE_ALL: &str = "all";
pub(crate) const MODE_CUSTOM: &str = "custom";

/// 解析后的作者过滤条件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthorFilter {
    /// 所有人(历史行为)
    All,
    /// 仅当前 git 用户(历史行为,按仓库解析 user.name)
    Me,
    /// 指定作者集合(非空)
    Custom(Vec<GitAuthor>),
}

impl AuthorFilter {
    /// 分作者生成只对「指定作者」生效;me/all 的语义保持单份汇总报告。
    pub(crate) fn split_authors(&self) -> Vec<GitAuthor> {
        match self {
            Self::Custom(list) => list.clone(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn is_custom(&self) -> bool {
        matches!(self, Self::Custom(_))
    }
}

/// 去除空白、丢弃空身份、按**匹配口径**去重(保留先出现的顺序)。
///
/// 去重口径必须与 `author_matches` 一致,否则同一个人会被拆成两份报告:
/// - email 非空:按 email(大小写不敏感)去重,name 只作为展示标签,保留首次出现的写法
///   (`Alice <a@x>` 与 `a@x`、`a@x` 与 `Bob <a@x>` 都只算一位作者);
/// - email 为空:按 name 去重(此时匹配也只看 name)。
pub(crate) fn normalize_authors(authors: &[GitAuthor]) -> Vec<GitAuthor> {
    let mut seen: Vec<GitAuthor> = Vec::new();
    for author in authors {
        let trimmed = GitAuthor {
            name: author.name.trim().to_string(),
            email: author.email.trim().to_string(),
        };
        if trimmed.name.is_empty() && trimmed.email.is_empty() {
            continue;
        }
        let duplicated = seen.iter().any(|existing| {
            if !trimmed.email.trim().is_empty() {
                return existing.email.eq_ignore_ascii_case(&trimmed.email);
            }
            existing.name.eq_ignore_ascii_case(&trimmed.name)
        });
        if !duplicated {
            seen.push(trimmed);
        }
    }
    seen
}

/// 解析 `author_mode` + `authors`。
/// 非法模式、或 `custom` 下没有任何有效作者都返回 `invalid_author_mode`:
/// 静默降级成「所有人」会把别人的提交写进报告,比报错更危险。
pub(crate) fn parse_author_filter(mode: &str, authors: &[GitAuthor]) -> AppResult<AuthorFilter> {
    match mode.trim() {
        MODE_ME => Ok(AuthorFilter::Me),
        MODE_ALL | "" => Ok(AuthorFilter::All),
        MODE_CUSTOM => {
            let normalized = normalize_authors(authors);
            if normalized.is_empty() {
                return Err(AppError::coded(
                    ErrorCode::ReportInvalidAuthorMode,
                    "author_mode=custom 需要至少一位作者",
                ));
            }
            Ok(AuthorFilter::Custom(normalized))
        }
        other => Err(AppError::coded(
            ErrorCode::ReportInvalidAuthorMode,
            format!("author_mode 必须是 me、all 或 custom,收到 {other:?}"),
        )),
    }
}

/// 解析一行作者描述(CLI / 手动添加用):支持
/// `Name <email>`、`<email>`、纯 email、纯姓名。
pub(crate) fn parse_author_spec(input: &str) -> Option<GitAuthor> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }
    let (name, email) = if let Some((name_part, rest)) = raw.split_once('<') {
        let name = name_part.trim();
        let email = rest.trim().trim_end_matches('>').trim();
        (name.to_string(), email.to_string())
    } else if raw.contains('@') {
        (String::new(), raw.to_string())
    } else {
        (raw.to_string(), String::new())
    };
    if name.is_empty() && email.is_empty() {
        return None;
    }
    Some(GitAuthor { name, email })
}

/// 一位作者在某份报告里的提交分布:(项目 id, 项目名, 项目描述, 提交)。
pub(crate) type AuthorProjectCommits =
    Vec<(i64, String, String, Vec<crate::models::GitCommitInfo>)>;

/// 把逐项目的提交按下标分给指定作者:返回 (作者, 该作者在各项目的提交)。
///
/// `commits_by_project` 每项为 (项目 id, 名称, 描述, 该项目的全部提交),
/// `author_of` 按 (项目下标, 提交下标) 取真实作者身份。没有任何提交的作者
/// 不出现在结果里(调用方据此跳过空作者,不写空报告)。
pub(crate) fn split_by_author(
    authors: &[GitAuthor],
    commits_by_project: &[(i64, String, String, Vec<crate::models::GitCommitInfo>)],
    author_of: &dyn Fn(usize, usize) -> Option<GitAuthor>,
) -> Vec<(GitAuthor, AuthorProjectCommits)> {
    let mut groups: Vec<(GitAuthor, AuthorProjectCommits)> = Vec::new();
    for spec in authors {
        let mut projects: AuthorProjectCommits = Vec::new();
        for (project_index, (pid, name, desc, commits)) in commits_by_project.iter().enumerate() {
            let mut matched = Vec::new();
            for (commit_index, commit) in commits.iter().enumerate() {
                if let Some(actual) = author_of(project_index, commit_index) {
                    if author_matches(spec, &actual.name, &actual.email) {
                        matched.push(commit.clone());
                    }
                }
            }
            if !matched.is_empty() {
                projects.push((*pid, name.clone(), desc.clone(), matched));
            }
        }
        if !projects.is_empty() {
            groups.push((spec.clone(), projects));
        }
    }
    groups
}

/// 作者候选(前端「指定作者」选择列表的一项)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportAuthorCandidate {
    pub name: String,
    pub email: String,
    /// 时间范围内的提交数(用于排序与「该范围内是否还有提交」提示)
    pub commit_count: i64,
}

/// 聚合多位作者候选:按 name+email 去重、提交数累加、按提交数倒序 + 名称升序。
pub(crate) fn aggregate_candidates(found: &[GitAuthor]) -> Vec<ReportAuthorCandidate> {
    let mut buckets: Vec<ReportAuthorCandidate> = Vec::new();
    for author in found {
        let name = author.name.trim().to_string();
        let email = author.email.trim().to_string();
        if name.is_empty() && email.is_empty() {
            continue;
        }
        match buckets.iter_mut().find(|candidate| {
            candidate.name.eq_ignore_ascii_case(&name)
                && candidate.email.eq_ignore_ascii_case(&email)
        }) {
            Some(existing) => existing.commit_count += 1,
            None => buckets.push(ReportAuthorCandidate {
                name,
                email,
                commit_count: 1,
            }),
        }
    }
    buckets.sort_by(|a, b| {
        b.commit_count
            .cmp(&a.commit_count)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.email.to_lowercase().cmp(&b.email.to_lowercase()))
    });
    buckets
}

/// 默认候选窗口(未指定日期范围时回看的天数)。
const DEFAULT_CANDIDATE_DAYS: i64 = 30;

/// 列出所选项目在时间范围内实际提交过的作者(去重、带提交数)。
/// `project_ids` 为空时覆盖全部未归档项目;`date_from` / `date_to` 缺省为最近 30 天。
/// 候选用于「指定作者」选择,口径与生成报告一致(跳过合并提交)。
/// 命令入口在 `report::list_report_authors`(tauri 命令宏需定义在 mod.rs)。
pub(crate) async fn list_report_authors_impl(
    db: &Db,
    project_ids: Vec<i64>,
    date_from: Option<String>,
    date_to: Option<String>,
) -> AppResult<Vec<ReportAuthorCandidate>> {
    let today = crate::time_util::now_local().date_naive();
    let date_from = date_from
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            (today - chrono::Duration::days(DEFAULT_CANDIDATE_DAYS))
                .format("%Y-%m-%d")
                .to_string()
        });
    let date_to = date_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| today.format("%Y-%m-%d").to_string());

    let paths = project_paths(db, &project_ids)?;
    let since = format!("{date_from} 00:00:00");
    let until = format!("{date_to} 23:59:59");
    let found = tokio::task::spawn_blocking(move || {
        let mut found: Vec<GitAuthor> = Vec::new();
        for path in paths {
            if let Ok(authors) =
                run_git_author_candidates(&path, Some(&since), Some(&until), Some(2000))
            {
                found.extend(authors);
            }
        }
        found
    })
    .await
    .map_err(|error| AppError::coded(ErrorCode::ReportTaskFailed, error.to_string()))?;

    Ok(aggregate_candidates(&found))
}

/// 读取参与候选的项目路径:指定 id 时按 id 过滤,空 id 时取全部未归档项目。
fn project_paths(db: &Db, project_ids: &[i64]) -> AppResult<Vec<String>> {
    let conn = db.0.lock().unwrap();
    let mut stmt =
        conn.prepare("SELECT id, path FROM projects WHERE archived_at IS NULL ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let selected: Vec<i64> = project_ids.to_vec();
    Ok(rows
        .filter_map(Result::ok)
        .filter(|(id, _)| selected.is_empty() || selected.contains(id))
        .map(|(_, path)| path)
        .collect())
}

/// 作者标签(历史卡片 / 列表展示):「姓名 <邮箱>」按需拼接,空邮箱只显示姓名。
pub(crate) fn author_label(author: &GitAuthor) -> String {
    let name = author.name.trim();
    let email = author.email.trim();
    match (name.is_empty(), email.is_empty()) {
        (false, false) => format!("{name} <{email}>"),
        (false, true) => name.to_string(),
        (true, false) => email.to_string(),
        (true, true) => String::new(),
    }
}

/// 从 JSON 文本读回作者数组(库里的 `authors` 列);非法/空串 → 空数组。
pub(crate) fn authors_from_json(raw: &str) -> Vec<GitAuthor> {
    if raw.trim().is_empty() {
        return Vec::new();
    }
    serde_json::from_str(raw).unwrap_or_default()
}

/// 写入库前的序列化;空数组存空串,便于「无作者信息」与「空 JSON」区分不出歧义。
pub(crate) fn authors_to_json(authors: &[GitAuthor]) -> String {
    if authors.is_empty() {
        String::new()
    } else {
        serde_json::to_string(authors).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::GitCommitInfo;

    fn author(name: &str, email: &str) -> GitAuthor {
        GitAuthor {
            name: name.to_string(),
            email: email.to_string(),
        }
    }

    fn commit(subject: &str) -> GitCommitInfo {
        GitCommitInfo {
            hash: subject.to_string(),
            author: "ignored".to_string(),
            date: "2026-12-04 10:00:00".to_string(),
            subject: subject.to_string(),
        }
    }

    #[test]
    fn parse_author_filter_keeps_legacy_modes() {
        // me / all 的行为与旧实现完全一致;空模式沿用「所有人」
        assert_eq!(parse_author_filter("me", &[]).unwrap(), AuthorFilter::Me);
        assert_eq!(parse_author_filter("all", &[]).unwrap(), AuthorFilter::All);
        assert_eq!(parse_author_filter("", &[]).unwrap(), AuthorFilter::All);
        // 前后空白不应影响判定
        assert_eq!(parse_author_filter(" me ", &[]).unwrap(), AuthorFilter::Me);
    }

    #[test]
    fn parse_author_filter_custom_requires_authors() {
        let filter = parse_author_filter(
            "custom",
            &[author("Alice", "alice@example.com"), author("bob", "")],
        )
        .unwrap();
        assert_eq!(
            filter,
            AuthorFilter::Custom(vec![
                author("Alice", "alice@example.com"),
                author("bob", ""),
            ])
        );

        // custom 但作者为空 → 报错,而不是静默降级成「所有人」
        let err = parse_author_filter("custom", &[author("  ", "  ")]).unwrap_err();
        assert_eq!(err.code(), "invalid_author_mode");
        assert!(filter.split_authors().len() == 2);
    }

    #[test]
    fn parse_author_filter_rejects_unknown_mode() {
        let err = parse_author_filter("everyone", &[]).unwrap_err();
        assert_eq!(err.code(), "invalid_author_mode");
    }

    #[test]
    fn normalize_authors_trims_and_dedupes() {
        let normalized = normalize_authors(&[
            author(" Alice ", "alice@example.com"),
            author("alice", "ALICE@example.com"),
            author("", ""),
            author("", "bob@example.com"),
        ]);
        assert_eq!(
            normalized,
            vec![
                author("Alice", "alice@example.com"),
                author("", "bob@example.com"),
            ]
        );
    }

    #[test]
    fn normalize_authors_dedupes_by_email_not_name() {
        // 去重口径 = 匹配口径:email 非空时只看 email,name 仅作展示。
        // 否则同一个人以两种写法出现时会被拆成两份报告、推送两次。
        let normalized = normalize_authors(&[
            author("Alice", "alice@corp.com"),
            author("", "alice@corp.com"),
            author("alice", "ALICE@corp.com"),
            author("Bob", "alice@corp.com"),
        ]);
        assert_eq!(normalized, vec![author("Alice", "alice@corp.com")]);

        // 同一姓名、不同 email 仍然是两位作者(含大小写不同的 email 也算同一人)
        let same_name = normalize_authors(&[
            author("Alice", "alice@corp.com"),
            author("Alice", "alice@home.com"),
        ]);
        assert_eq!(same_name.len(), 2);

        // email 为空的条目按 name 去重,且不会被"同名的有邮箱条目"吞掉
        let name_only = normalize_authors(&[
            author("Carol", ""),
            author("carol", ""),
            author("Carol", "carol@corp.com"),
        ]);
        assert_eq!(
            name_only,
            vec![author("Carol", ""), author("Carol", "carol@corp.com")]
        );
    }

    #[test]
    fn split_by_author_same_email_two_spellings_yields_one_group() {
        // 质检复现输入:同一 email 两种写法 + split → 只应产出 1 份报告
        let authors = normalize_authors(&[
            author("Alice", "alice@corp.com"),
            author("", "alice@corp.com"),
        ]);
        assert_eq!(authors.len(), 1);
        let commits = vec![commit("a1"), commit("a2")];
        let by_project = vec![(1, "demo".to_string(), String::new(), commits)];
        let groups = split_by_author(&authors, &by_project, &|_, _| {
            Some(author("Alice", "alice@corp.com"))
        });
        assert_eq!(groups.len(), 1, "同一个人只能有一份报告");
        assert_eq!(groups[0].1[0].3.len(), 2);
    }

    #[test]
    fn parse_author_filter_custom_merges_same_email() {
        // CLI 侧同一条路径:--author "Alice <a@x>" --author "a@x" 只保留一位
        let filter = parse_author_filter(
            "custom",
            &[
                author("Alice", "alice@corp.com"),
                author("", "alice@corp.com"),
            ],
        )
        .unwrap();
        assert_eq!(
            filter.split_authors(),
            vec![author("Alice", "alice@corp.com")]
        );
    }

    #[test]
    fn parse_author_spec_supports_cli_formats() {
        assert_eq!(
            parse_author_spec("Alice <alice@example.com>"),
            Some(author("Alice", "alice@example.com"))
        );
        assert_eq!(
            parse_author_spec("alice@example.com"),
            Some(author("", "alice@example.com"))
        );
        assert_eq!(parse_author_spec("Alice"), Some(author("Alice", "")));
        assert_eq!(parse_author_spec("   "), None);
        assert_eq!(parse_author_spec("<>"), None);
    }

    #[test]
    fn split_by_author_distinguishes_same_name() {
        // 同名不同 email 的两位作者:按 email 精确匹配,不能互相串味
        let authors = vec![
            author("Alice", "alice@corp.com"),
            author("Alice", "alice@home.com"),
        ];
        let commits = vec![commit("a1"), commit("a2"), commit("a3")];
        let identities = [
            author("Alice", "alice@corp.com"),
            author("Alice", "alice@home.com"),
            author("Alice", "alice@corp.com"),
        ];
        let by_project = vec![(7, "demo".to_string(), String::new(), commits)];
        let groups = split_by_author(&authors, &by_project, &|_, index| {
            identities.get(index).cloned()
        });
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].1[0].3.len(), 2);
        assert_eq!(groups[1].1[0].3.len(), 1);
    }

    #[test]
    fn split_by_author_skips_authors_without_commits() {
        let authors = vec![author("Alice", "alice@example.com"), author("Bob", "")];
        let commits = vec![commit("a1")];
        let by_project = vec![(1, "demo".to_string(), String::new(), commits)];
        let groups = split_by_author(&authors, &by_project, &|_, _| {
            Some(author("Alice", "alice@example.com"))
        });
        // 无提交的 Bob 不产生分组 → 调用方不会写空报告
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, author("Alice", "alice@example.com"));
    }

    #[test]
    fn split_by_author_with_empty_authors_returns_nothing() {
        let commits = vec![commit("a1")];
        let by_project = vec![(1, "demo".to_string(), String::new(), commits)];
        let groups = split_by_author(&[], &by_project, &|_, _| {
            Some(author("Alice", "alice@example.com"))
        });
        assert!(groups.is_empty());
    }

    #[test]
    fn aggregate_candidates_counts_and_sorts() {
        let found = vec![
            author("Alice", "alice@example.com"),
            author("Bob", "bob@example.com"),
            author("Alice", "alice@example.com"),
            author("bob", "bob@example.com"),
            author("Zoe", "zoe@example.com"),
        ];
        let candidates = aggregate_candidates(&found);
        assert_eq!(candidates.len(), 3);
        assert_eq!(candidates[0].name, "Alice");
        assert_eq!(candidates[0].commit_count, 2);
        assert_eq!(candidates[1].name, "Bob");
        assert_eq!(candidates[1].commit_count, 2);
        assert_eq!(candidates[2].name, "Zoe");
    }

    #[test]
    fn authors_json_roundtrip() {
        let list = vec![author("Alice", "alice@example.com")];
        assert_eq!(authors_from_json(&authors_to_json(&list)), list);
        assert!(authors_from_json("").is_empty());
        assert!(authors_from_json("not-json").is_empty());
        assert_eq!(author_label(&list[0]), "Alice <alice@example.com>");
        assert_eq!(author_label(&author("Bob", "")), "Bob");
    }
}
