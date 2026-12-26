//! 资源库集成测试:数据 CRUD、MCP JSON 读写、本地 bare remote
//! 同步/分叉/导入(备份保留)/聚合配置。
//!
//! 直接用 `Library::new(临时目录)` 驱动 ops/git/store,不经 AppHandle;
//! git 网络操作用本地 bare 仓库模拟远端。

use std::fs;
use std::path::{Path, PathBuf};

use crate::commands::git::git_command;
use crate::path_util::to_forward_slash;
use crate::time_util::now_ts_nanos;

use super::errors::codes;
use super::git;
use super::models::McpServerInput;
use super::ops;
use super::scan;
use super::store::{remove_dir_tolerating_readonly, Library};

/// 临时资源库:测试结束自动清理(含只读 git 对象)
struct TempLib {
    lib: Library,
    root: PathBuf,
}

impl Drop for TempLib {
    fn drop(&mut self) {
        let _ = remove_dir_tolerating_readonly(&self.root);
    }
}

fn temp_root(name: &str) -> (Library, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "repomeow-rl-{name}-{}-{}",
        std::process::id(),
        now_ts_nanos()
    ));
    (Library::new(root.clone()), root)
}

/// 建库并播种默认文件(CRUD 前置条件)
fn temp_lib(name: &str) -> TempLib {
    let (lib, root) = temp_root(name);
    lib.ensure().unwrap();
    TempLib { lib, root }
}

/// 建目录但不播种(import 等场景)
fn temp_plain(name: &str) -> TempLib {
    let (lib, root) = temp_root(name);
    TempLib { lib, root }
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = git_command(&dir.to_string_lossy())
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {} 失败: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// 本地 bare 仓库(模拟远端),返回其路径
fn make_bare(name: &str) -> PathBuf {
    let (_, parent) = temp_root(&format!("{name}-parent"));
    fs::create_dir_all(&parent).unwrap();
    let bare = parent.join("remote.git");
    let out = git_command(&parent.to_string_lossy())
        .args(["init", "--bare", "remote.git"])
        .output()
        .unwrap();
    assert!(out.status.success(), "init --bare 失败");
    bare
}

fn bare_url(bare: &Path) -> String {
    to_forward_slash(bare)
}

fn clone_repo(bare: &Path, name: &str) -> PathBuf {
    let (_, parent) = temp_root(&format!("{name}-clone-parent"));
    fs::create_dir_all(&parent).unwrap();
    let url = bare_url(bare);
    let out = git_command(&parent.to_string_lossy())
        .args(["clone", &url, name])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "clone 失败: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    parent.join(name)
}

fn commit_count(dir: &Path) -> usize {
    git_out(dir, &["log", "--oneline"]).lines().count()
}

fn skill_by_name(lib: &Library, name: &str) -> super::models::Skill {
    let data = ops::skill_list(lib).unwrap();
    data.skills
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("找不到技能 {name}"))
}

fn stdio_def(name: &str) -> McpServerInput {
    McpServerInput {
        name: name.into(),
        transport: "stdio".into(),
        command: Some("npx".into()),
        args: vec!["-y".into()],
        ..Default::default()
    }
}

// ── Skill 多分组 CRUD ──────────────────────────────────────────────────

#[test]
fn skills_are_multi_group_and_flat_listed() {
    let t = temp_lib("multi");
    let g1 = ops::group_create(&t.lib, "通用", None, None).unwrap();
    let g2 = ops::group_create(&t.lib, "前端", None, None).unwrap();
    let s = ops::skill_create(
        &t.lib,
        "审查代码",
        Some("描述".into()),
        vec![g1.id.clone(), g2.id.clone()],
        Some("# 正文".into()),
    )
    .unwrap();
    // 正文落在 skills/<directory>/SKILL.md(带 name/description frontmatter)
    let body_path = t.root.join("skills").join(&s.directory).join("SKILL.md");
    assert!(body_path.exists());
    let raw_body = fs::read_to_string(&body_path).unwrap();
    assert!(raw_body.contains("name: \"审查代码\""), "{raw_body}");
    assert!(raw_body.contains("# 正文"));
    // 扁平结构:技能单份,group_ids 多对多
    let data = ops::skill_list(&t.lib).unwrap();
    assert_eq!(data.groups.len(), 2);
    assert_eq!(data.skills.len(), 1);
    assert_eq!(data.skills[0].group_ids, vec![g1.id, g2.id]);
    let content = ops::body_read(&t.lib, &s.id).unwrap().content;
    assert!(content.contains("# 正文"));
}

#[test]
fn group_delete_detaches_skills_and_ungrouped_is_allowed() {
    let t = temp_lib("detach");
    let g1 = ops::group_create(&t.lib, "甲", None, None).unwrap();
    let g2 = ops::group_create(&t.lib, "乙", None, None).unwrap();
    ops::skill_create(
        &t.lib,
        "无分组技能",
        None,
        vec![g1.id.clone(), g2.id.clone()],
        None,
    )
    .unwrap();
    // 删除组不要求为空,自动解除关联
    ops::group_delete(&t.lib, &g1.id).unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    assert_eq!(data.groups.len(), 1);
    assert_eq!(data.skills[0].group_ids, vec![g2.id.clone()]);
    // 无分组技能
    let free = ops::skill_create(&t.lib, "散装技能", None, vec![], None).unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    assert!(data
        .skills
        .iter()
        .find(|x| x.id == free.id)
        .unwrap()
        .group_ids
        .is_empty());
}

#[test]
fn skill_update_moves_groups_renames_directory_and_deletes() {
    let t = temp_lib("upd");
    let g1 = ops::group_create(&t.lib, "一组", None, None).unwrap();
    let g2 = ops::group_create(&t.lib, "二组", None, None).unwrap();
    let s = ops::skill_create(
        &t.lib,
        "旧名",
        None,
        vec![g1.id.clone()],
        Some("v1".to_string()),
    )
    .unwrap();
    // 改名 + 换组 + 换目录(正文随目录迁移)
    let updated = ops::skill_update(
        &t.lib,
        &s.id,
        Some("新名".into()),
        Some("新描述".into()),
        Some(vec![g2.id.clone()]),
        Some("custom-dir".into()),
    )
    .unwrap();
    assert_eq!(updated.name, "新名");
    assert_eq!(updated.directory, "custom-dir");
    assert_eq!(updated.group_ids, vec![g2.id]);
    assert!(!t.root.join("skills").join(&s.directory).exists());
    assert!(t.root.join("skills/custom-dir/SKILL.md").exists());
    // 改名/改描述同步 frontmatter,正文保留
    let content = ops::body_read(&t.lib, &s.id).unwrap().content;
    assert!(content.contains("name: \"新名\""), "{content}");
    assert!(content.contains("description: \"新描述\""), "{content}");
    assert!(content.ends_with("v1"));
    // 目录安全校验
    let err =
        ops::skill_update(&t.lib, &s.id, None, None, None, Some("../evil".into())).unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_INVALID);
    let err = ops::skill_update(&t.lib, &s.id, None, None, None, Some("a/b".into())).unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_INVALID);
    // 目录冲突
    let s2 = ops::skill_create(&t.lib, "另一个", None, vec![], None).unwrap();
    let err =
        ops::skill_update(&t.lib, &s2.id, None, None, None, Some("custom-dir".into())).unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_CONFLICT);
    // 删除清理目录与元数据
    ops::skill_delete(&t.lib, &s.id).unwrap();
    assert!(!t.root.join("skills/custom-dir").exists());
    let err = ops::body_read(&t.lib, &s.id).unwrap_err();
    assert_eq!(err.code(), codes::SKILL_NOT_FOUND);
}

#[test]
fn group_color_validation_and_update() {
    let t = temp_lib("gcolor");
    let g = ops::group_create(&t.lib, "有颜色", None, Some("#A1b2C3".into())).unwrap();
    assert_eq!(g.color.as_deref(), Some("#a1b2c3"));
    // 非法颜色
    let err = ops::group_create(&t.lib, "野颜色", None, Some("red".into())).unwrap_err();
    assert_eq!(err.code(), codes::GROUP_COLOR_INVALID);
    let err = ops::group_create(&t.lib, "野颜色", None, Some("#12345".into())).unwrap_err();
    assert_eq!(err.code(), codes::GROUP_COLOR_INVALID);
    // 更新:None 保持,Some 覆盖,空串清除
    let updated = ops::group_rename(&t.lib, &g.id, "有颜色", None, None).unwrap();
    assert_eq!(updated.color.as_deref(), Some("#a1b2c3"));
    let updated = ops::group_rename(&t.lib, &g.id, "有颜色", None, Some("#FF0000".into())).unwrap();
    assert_eq!(updated.color.as_deref(), Some("#ff0000"));
    let updated = ops::group_rename(&t.lib, &g.id, "有颜色", None, Some("".into())).unwrap();
    assert_eq!(updated.color, None);
    // 序列化透传前端(无颜色时省略字段)
    let data = ops::skill_list(&t.lib).unwrap();
    let json = serde_json::to_string(&data.groups[0]).unwrap();
    assert!(!json.contains("color"));
}

#[test]
fn group_description_create_and_update() {
    let t = temp_lib("gdesc");
    // 创建带描述;旧数据(缺字段)经 serde default 兼容为空串
    let g = ops::group_create(&t.lib, "前端", Some(" 前端相关技能 ".into()), None).unwrap();
    assert_eq!(g.description, "前端相关技能");
    let g2 = ops::group_create(&t.lib, "后端", None, None).unwrap();
    assert_eq!(g2.description, "");
    // 更新:None 保持,Some 覆盖(自动 trim),空串清除
    let updated = ops::group_rename(&t.lib, &g.id, "前端", None, None).unwrap();
    assert_eq!(updated.description, "前端相关技能");
    let updated = ops::group_rename(&t.lib, &g.id, "前端", Some("新描述".into()), None).unwrap();
    assert_eq!(updated.description, "新描述");
    let updated = ops::group_rename(&t.lib, &g.id, "前端", Some("".into()), None).unwrap();
    assert_eq!(updated.description, "");
}

#[test]
fn group_set_skills_adds_and_removes_by_delta() {
    let t = temp_lib("gset");
    let g1 = ops::group_create(&t.lib, "一组", None, None).unwrap();
    let g2 = ops::group_create(&t.lib, "二组", None, None).unwrap();
    let s1 = ops::skill_create(&t.lib, "技能一", None, vec![], None).unwrap();
    let s2 = ops::skill_create(&t.lib, "技能二", None, vec![], None).unwrap();
    let s3 = ops::skill_create(&t.lib, "技能三", None, vec![g2.id.clone()], None).unwrap();

    // 未知分组 / 未知技能 → 稳定错误码
    let err = ops::group_set_skills(&t.lib, "grp_missing", &[]).unwrap_err();
    assert_eq!(err.code(), codes::GROUP_NOT_FOUND);
    let err = ops::group_set_skills(&t.lib, &g1.id, &["sk_missing".into()]).unwrap_err();
    assert_eq!(err.code(), codes::SKILL_NOT_FOUND);

    // 设定成员 {s1, s2}:多对多增量添加,重复 id 去重
    ops::group_set_skills(
        &t.lib,
        &g1.id,
        &[s1.id.clone(), s2.id.clone(), s1.id.clone()],
    )
    .unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    let ids = |name: &str| {
        data.skills
            .iter()
            .find(|s| s.name == name)
            .unwrap()
            .group_ids
            .clone()
    };
    assert_eq!(ids("技能一"), vec![g1.id.clone()]);
    assert_eq!(ids("技能二"), vec![g1.id.clone()]);

    // 重设为 {s2, s3}:s1 差量移除,s3 加入且不破坏其原有 g2 归属
    ops::group_set_skills(&t.lib, &g1.id, &[s2.id.clone(), s3.id.clone()]).unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    let ids = |name: &str| {
        data.skills
            .iter()
            .find(|s| s.name == name)
            .unwrap()
            .group_ids
            .clone()
    };
    assert_eq!(ids("技能一"), Vec::<String>::new());
    assert_eq!(ids("技能二"), vec![g1.id.clone()]);
    assert_eq!(ids("技能三"), vec![g2.id.clone(), g1.id.clone()]);
}

#[test]
fn skill_body_frontmatter_is_source_of_truth() {
    let t = temp_lib("fm");
    // 无正文 → 生成最小 SKILL.md(frontmatter 含 name/description)
    let s = ops::skill_create(
        &t.lib,
        "空正文技能",
        Some("一句话描述".into()),
        vec![],
        None,
    )
    .unwrap();
    let content = ops::body_read(&t.lib, &s.id).unwrap().content;
    assert!(
        content.contains("name: \"空正文技能\"") && content.contains("description: \"一句话描述\""),
        "{content}"
    );
    // 有正文无 frontmatter → 前置 frontmatter,正文原样
    let s2 = ops::skill_create(
        &t.lib,
        "带正文技能",
        None,
        vec![],
        Some("# 标题\n正文内容".into()),
    )
    .unwrap();
    let content = ops::body_read(&t.lib, &s2.id).unwrap().content;
    assert!(content.contains("name: \"带正文技能\""), "{content}");
    assert!(content.ends_with("# 标题\n正文内容"));
    // 用户自带 frontmatter → 原样保留
    let own = "---\nname: 自带\ndescription: 自带描述\n---\n自带正文";
    let s3 = ops::skill_create(&t.lib, "库内名", None, vec![], Some(own.into())).unwrap();
    assert_eq!(ops::body_read(&t.lib, &s3.id).unwrap().content, own);
    // 改名 → frontmatter 同步,正文保留
    let s2b = ops::skill_update(
        &t.lib,
        &s2.id,
        Some("改名技能".into()),
        Some("新描述".into()),
        None,
        None,
    )
    .unwrap();
    let content = ops::body_read(&t.lib, &s2b.id).unwrap().content;
    assert!(
        content.contains("name: \"改名技能\"") && content.contains("description: \"新描述\""),
        "{content}"
    );
    assert!(content.ends_with("# 标题\n正文内容"));
    // 仅换组不重写正文文件
    let g = ops::group_create(&t.lib, "组", None, None).unwrap();
    let before = ops::body_read(&t.lib, &s2b.id).unwrap().content;
    ops::skill_update(&t.lib, &s2b.id, None, None, Some(vec![g.id]), None).unwrap();
    assert_eq!(ops::body_read(&t.lib, &s2b.id).unwrap().content, before);
    // body_write 反向同步:frontmatter 改名回填 skills.json,正文不丢
    let edited = before
        .replace("改名技能", "正文改名")
        .replace("# 标题\n正文内容", "# 标题\n正文内容(编辑)");
    ops::body_write(&t.lib, &s2b.id, &edited).unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    assert!(data.skills.iter().any(|x| x.name == "正文改名"));
    let content = ops::body_read(&t.lib, &s2b.id).unwrap().content;
    assert!(content.ends_with("正文内容(编辑)"));
    // frontmatter 名称冲突先报错,不落盘
    let conflict = edited.replace("正文改名", "空正文技能");
    assert_eq!(
        ops::body_write(&t.lib, &s2b.id, &conflict)
            .unwrap_err()
            .code(),
        codes::SKILL_NAME_CONFLICT
    );
    assert!(ops::skill_list(&t.lib)
        .unwrap()
        .skills
        .iter()
        .any(|x| x.name == "正文改名"));
}

#[test]
fn skill_dir_path_matches_body_directory() {
    let t = temp_lib("skilldirpath");
    let a = ops::skill_create(&t.lib, "甲", None, vec![], None).unwrap();
    let b = ops::skill_create(&t.lib, "乙", None, vec![], None).unwrap();
    let c = ops::skill_create(&t.lib, "丙", None, vec![], None).unwrap();
    // 创建即按顺序分配 sort_order,保证列表展示顺序稳定
    assert_eq!(a.sort_order, 0);
    assert_eq!(c.sort_order, 2);
    // 打开目录的目标路径与正文目录一致
    let dir = ops::skill_dir_path(&t.lib, &b.id).unwrap();
    assert!(dir.ends_with(&b.directory));
}

#[test]
fn name_conflicts_and_group_reorder() {
    let t = temp_lib("conflict");
    let g1 = ops::group_create(&t.lib, "组A", None, None).unwrap();
    let g2 = ops::group_create(&t.lib, "组B", None, None).unwrap();
    let g3 = ops::group_create(&t.lib, "组C", None, None).unwrap();
    assert_eq!(
        ops::group_create(&t.lib, "组A", None, None)
            .unwrap_err()
            .code(),
        codes::GROUP_NAME_CONFLICT
    );
    assert_eq!(
        ops::group_create(&t.lib, "  ", None, None)
            .unwrap_err()
            .code(),
        codes::GROUP_NAME_REQUIRED
    );
    ops::skill_create(&t.lib, "技能X", None, vec![], None).unwrap();
    assert_eq!(
        ops::skill_create(&t.lib, "技能X", None, vec![], None)
            .unwrap_err()
            .code(),
        codes::SKILL_NAME_CONFLICT
    );
    assert_eq!(
        ops::skill_create(&t.lib, "  ", None, vec![], None)
            .unwrap_err()
            .code(),
        codes::SKILL_NAME_REQUIRED
    );
    // 引用不存在的分组
    assert_eq!(
        ops::skill_create(&t.lib, "技能Y", None, vec!["ghost".into()], None)
            .unwrap_err()
            .code(),
        codes::GROUP_NOT_FOUND
    );
    // 重排:必须与现有集合一致
    let wrong = vec![g1.id.clone()];
    assert_eq!(
        ops::group_reorder(&t.lib, &wrong).unwrap_err().code(),
        codes::GROUP_NOT_FOUND
    );
    ops::group_reorder(&t.lib, &[g3.id.clone(), g1.id.clone(), g2.id.clone()]).unwrap();
    let data = ops::skill_list(&t.lib).unwrap();
    let mut ordered: Vec<_> = data
        .groups
        .iter()
        .map(|g| (g.sort, g.name.as_str()))
        .collect();
    ordered.sort_by_key(|(sort, _)| *sort);
    let order: Vec<_> = ordered.into_iter().map(|(_, n)| n).collect();
    assert_eq!(order, vec!["组C", "组A", "组B"]);
}

// ── MCP CRUD(transport 判别)───────────────────────────────────────────

#[test]
fn mcp_crud_validates_transport_fields() {
    let t = temp_lib("mcp");
    let created = ops::mcp_create(&t.lib, &stdio_def("语义分析")).unwrap();
    assert_eq!(created.transport, "stdio");
    assert!(created.enabled);
    // 同名冲突 / 必填
    assert_eq!(
        ops::mcp_create(&t.lib, &stdio_def("语义分析"))
            .unwrap_err()
            .code(),
        codes::MCP_NAME_CONFLICT
    );
    let mut bad = stdio_def("缺命令");
    bad.command = None;
    assert_eq!(
        ops::mcp_create(&t.lib, &bad).unwrap_err().code(),
        codes::MCP_COMMAND_REQUIRED
    );
    let mut bad = McpServerInput {
        name: "远端".into(),
        transport: "http".into(),
        ..Default::default()
    };
    assert_eq!(
        ops::mcp_create(&t.lib, &bad).unwrap_err().code(),
        codes::MCP_URL_REQUIRED
    );
    bad.url = Some("https://example.com/mcp".into());
    let remote = ops::mcp_create(&t.lib, &bad).unwrap();
    assert_eq!(remote.url.as_deref(), Some("https://example.com/mcp"));
    // 非法 transport
    let mut bad = stdio_def("野路子");
    bad.transport = "carrier-pigeon".into();
    assert_eq!(
        ops::mcp_create(&t.lib, &bad).unwrap_err().code(),
        codes::MCP_TRANSPORT_INVALID
    );
    // 更新(整体替换定义,保留 created_at)
    let mut next = stdio_def("语义分析");
    next.enabled = false;
    let updated = ops::mcp_update(&t.lib, &created.id, &next).unwrap();
    assert!(!updated.enabled);
    assert_eq!(updated.created_at, created.created_at);
    // 删除
    ops::mcp_delete(&t.lib, &created.id).unwrap();
    assert_eq!(ops::mcp_list(&t.lib).unwrap().len(), 1);
    assert_eq!(
        ops::mcp_update(&t.lib, &created.id, &next)
            .unwrap_err()
            .code(),
        codes::MCP_NOT_FOUND
    );
}

// ── MCP 批量导入(部分成功语义)─────────────────────────────────────────

#[test]
fn mcp_import_skips_conflicts_and_invalid() {
    let t = temp_lib("mcp-import");
    ops::mcp_create(&t.lib, &stdio_def("已有")).unwrap();
    let defs = vec![
        stdio_def("新服务器"),
        // 与现有库重名
        stdio_def("已有"),
        // 批内重名(两个「新服务器」取第一条,其余跳过)
        stdio_def("新服务器"),
        // 缺命令
        McpServerInput {
            name: "残缺".into(),
            transport: "stdio".into(),
            ..Default::default()
        },
    ];
    let outcome = ops::mcp_import(&t.lib, &defs).unwrap();
    assert_eq!(outcome.imported.len(), 1);
    assert_eq!(outcome.imported[0].name, "新服务器");
    let reasons: Vec<_> = outcome
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(
        reasons,
        vec![
            ("已有", "conflict"),
            ("新服务器", "conflict"),
            ("残缺", "invalid")
        ]
    );
    // 落盘 + 单次快照提交
    let list = ops::mcp_list(&t.lib).unwrap();
    assert_eq!(list.len(), 2);
    assert!(git_out(&t.root, &["log", "--oneline"]).lines().count() >= 2);
    // 空入参直接返回空结果,不产生新提交
    let before = git_out(&t.root, &["rev-parse", "HEAD"]);
    let empty = ops::mcp_import(&t.lib, &[]).unwrap();
    assert!(empty.imported.is_empty() && empty.skipped.is_empty());
    assert_eq!(git_out(&t.root, &["rev-parse", "HEAD"]), before);
}

// ── 自动 git init + 快照提交 ───────────────────────────────────────────

#[test]
fn every_mutation_auto_inits_and_commits() {
    let t = temp_lib("autocommit");
    assert!(!git::is_repo(&t.lib));
    let g = ops::group_create(&t.lib, "通用", None, None).unwrap();
    assert!(git::is_repo(&t.lib));
    assert_eq!(commit_count(&t.root), 1);
    // 本地 git 配置固化,不依赖用户全局配置
    assert_eq!(
        git_out(&t.root, &["config", "user.name"]).trim(),
        "RepoMeow"
    );
    assert_eq!(
        git_out(&t.root, &["config", "commit.gpgsign"]).trim(),
        "false"
    );
    let s = ops::skill_create(&t.lib, "技能", None, vec![g.id], Some("b".into())).unwrap();
    assert_eq!(commit_count(&t.root), 2);
    assert!(git_out(&t.root, &["log", "--oneline"]).contains("新增技能:技能"));
    ops::body_write(&t.lib, &s.id, "b2").unwrap();
    assert_eq!(commit_count(&t.root), 3);
    assert!(git_out(&t.root, &["log", "--oneline"]).contains("更新技能正文:技能"));
    // 手动提交:无变更时返回 None
    assert_eq!(git::commit(&t.lib, "手动").unwrap(), None);
    assert_eq!(commit_count(&t.root), 3);
    // 无变更时快照跳过,工作区干净
    assert!(!git::dirty(&t.lib).unwrap());
}

// ── 本地 bare remote 同步 / 分叉 / 导入 / 聚合配置 ────────────────────

#[test]
fn sync_pull_push_status_and_remote_gone() {
    let a = temp_lib("sync-a");
    let bare = make_bare("sync-bare");
    ops::skill_create(&a.lib, "技能A", None, vec![], None).unwrap();
    git::remote_set(&a.lib, &bare_url(&bare)).unwrap();
    git::push_now(&a.lib).unwrap();

    // B 首次导入远端
    let b = temp_plain("sync-b");
    git::import_remote(&b.lib, &bare_url(&bare), false).unwrap();
    let data = ops::skill_list(&b.lib).unwrap();
    assert!(data.skills.iter().any(|s| s.name == "技能A"));

    // B 新增 → sync_once 推送到远端;A 落后 1
    ops::skill_create(&b.lib, "技能B", None, vec![], None).unwrap();
    let outcome = git::sync_once_impl(&b.lib);
    assert!(outcome.ok && outcome.pushed, "{outcome:?}");
    let status = git::sync_status_impl(&a.lib).unwrap();
    assert!(status.initialized && !status.diverged && !status.remote_gone);
    assert_eq!((status.ahead, status.behind), (0, 1));

    // A sync_once → pulled;双方同步
    let outcome = git::sync_once_impl(&a.lib);
    assert!(outcome.ok && outcome.pulled, "{outcome:?}");
    assert!(ops::skill_list(&a.lib)
        .unwrap()
        .skills
        .iter()
        .any(|s| s.name == "技能B"));
    let status = git::sync_status_impl(&a.lib).unwrap();
    assert_eq!((status.ahead, status.behind), (0, 0));

    // 无 remote 时显式推送报 remote_required
    let c = temp_lib("sync-noremote");
    ops::skill_create(&c.lib, "x", None, vec![], None).unwrap();
    assert_eq!(
        git::push_now(&c.lib).unwrap_err().code(),
        codes::REMOTE_REQUIRED
    );
    // A 新增 → 显式推送;dirty 预检
    ops::skill_create(&a.lib, "技能C", None, vec![], None).unwrap();
    git::push_now(&a.lib).unwrap();
    fs::write(a.root.join("library.json"), "{\"version\":1}\n").unwrap();
    assert_eq!(git::push_now(&a.lib).unwrap_err().code(), codes::DIRTY);
    git::auto_commit(&a.lib, "恢复").unwrap();

    // 远端分支删除 → remote_gone(bare 的 HEAD 先移走,才允许删除当前分支)
    let branch = git::branch(&a.lib).unwrap().unwrap();
    git_out(&bare, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git_out(&a.root, &["push", "origin", "--delete", &branch]);
    let status = git::sync_status_impl(&a.lib).unwrap();
    assert!(status.remote_gone, "{status:?}");
}

#[test]
fn diverged_fork_resolve_remote_and_local() {
    let a = temp_lib("fork-a");
    let bare = make_bare("fork-bare");
    let s1 = ops::skill_create(&a.lib, "技能A", None, vec![], None).unwrap();
    git::remote_set(&a.lib, &bare_url(&bare)).unwrap();
    git::push_now(&a.lib).unwrap();

    let b = temp_plain("fork-b");
    git::import_remote(&b.lib, &bare_url(&bare), false).unwrap();

    // 双方各自修改同名技能 → 分叉
    ops::skill_update(&a.lib, &s1.id, Some("技能A-甲".into()), None, None, None).unwrap();
    git::push_now(&a.lib).unwrap();
    ops::skill_update(&b.lib, &s1.id, Some("技能A-乙".into()), None, None, None).unwrap();
    let outcome = git::sync_once_impl(&b.lib);
    assert!(!outcome.ok && outcome.diverged, "{outcome:?}");
    assert_eq!(outcome.error_code.as_deref(), Some(codes::DIVERGED));
    // 非分叉态 resolve 报错(a 已推平,不再分叉)
    assert_eq!(
        git::resolve_fork(&a.lib, "remote").unwrap_err().code(),
        codes::NOT_DIVERGED
    );
    // 方向非法
    assert_eq!(
        git::resolve_fork(&b.lib, "sideways").unwrap_err().code(),
        codes::DIRECTION_INVALID
    );

    // 再制造分叉后 resolve remote:B 重置为远端(A)版本
    ops::skill_update(&b.lib, &s1.id, Some("技能A-乙".into()), None, None, None).unwrap();
    git::resolve_fork(&b.lib, "remote").unwrap();
    assert_eq!(skill_by_name(&b.lib, "技能A-甲").name, "技能A-甲");

    // resolve local:B 强推(显式租约)覆盖远端
    ops::skill_update(&b.lib, &s1.id, Some("技能A-丙".into()), None, None, None).unwrap();
    ops::skill_update(&a.lib, &s1.id, Some("技能A-丁".into()), None, None, None).unwrap();
    git::push_now(&a.lib).unwrap();
    assert!(!git::sync_once_impl(&b.lib).ok);
    git::resolve_fork(&b.lib, "local").unwrap();
    // 远端 = B 的视角(技能A-丙;A 的丁被覆盖)
    let cloned = clone_repo(&bare, "fork-check");
    let lib_c = Library::new(cloned);
    let data = ops::skill_list(&lib_c).unwrap();
    assert!(data.skills.iter().any(|s| s.name == "技能A-丙"));
    assert!(!data.skills.iter().any(|s| s.name == "技能A-丁"));
}

#[test]
fn import_remote_conflict_backup_and_restore() {
    let seed = temp_lib("import-seed");
    let bare = make_bare("import-bare");
    ops::skill_create(
        &seed.lib,
        "远端的技能",
        None,
        vec![],
        Some("远端正文".into()),
    )
    .unwrap();
    git::remote_set(&seed.lib, &bare_url(&bare)).unwrap();
    git::push_now(&seed.lib).unwrap();

    // 已有本地内容 → 冲突
    let t = temp_lib("import-c");
    ops::skill_create(&t.lib, "本地技能", None, vec![], None).unwrap();
    let err = git::import_remote(&t.lib, &bare_url(&bare), false).unwrap_err();
    assert_eq!(err.code(), codes::IMPORT_CONFLICT);
    // 已初始化 git → 即使 force=false 也冲突
    let t2 = temp_plain("import-c2");
    fs::create_dir_all(t2.root.join("skills")).unwrap();
    git::init(&t2.lib).unwrap();
    let err = git::import_remote(&t2.lib, &bare_url(&bare), false).unwrap_err();
    assert_eq!(err.code(), codes::IMPORT_CONFLICT);

    // force 导入:本地先备份保留,再以远端覆盖
    let result = git::import_remote(&t.lib, &bare_url(&bare), true).unwrap();
    let backup = result.backup.expect("force 导入应产生备份");
    let backup_path = PathBuf::from(&backup);
    assert!(backup_path.exists());
    // 备份里保留本地原数据
    let backup_skills = fs::read_to_string(backup_path.join("skills.json")).unwrap();
    assert!(backup_skills.contains("本地技能"));
    // 当前库为远端内容
    let data = ops::skill_list(&t.lib).unwrap();
    assert!(data.skills.iter().any(|s| s.name == "远端的技能"));
    assert!(!data.skills.iter().any(|s| s.name == "本地技能"));
    let content = ops::body_read(&t.lib, &data.skills[0].id).unwrap().content;
    assert!(content.ends_with("远端正文"), "{content}");
    // 新内容可继续同步
    ops::skill_create(&t.lib, "新的技能", None, vec![], None).unwrap();
    assert!(git::sync_once_impl(&t.lib).ok);

    // 失败导入:恢复原目录
    let t3 = temp_lib("import-restore");
    ops::skill_create(&t3.lib, "保命的技能", None, vec![], None).unwrap();
    let err = git::import_remote(&t3.lib, "https://127.0.0.1:1/never.git", true).unwrap_err();
    assert!(err.code() == "git_network_connect" || err.code() == "git_command_failed");
    // 原目录已恢复,数据完好
    assert!(ops::skill_list(&t3.lib)
        .unwrap()
        .skills
        .iter()
        .any(|s| s.name == "保命的技能"));
}

#[test]
fn remote_configure_first_import_and_branch_support() {
    // 场景 1:远端为空 → 推送本地;branch 参数可指定本地分支名
    let a = temp_lib("cfg-a");
    let bare = make_bare("cfg-bare");
    ops::skill_create(&a.lib, "本地技能", None, vec![], None).unwrap();
    let outcome = git::remote_configure_impl(&a.lib, &bare_url(&bare), Some("dev".into())).unwrap();
    assert!(outcome.ok && outcome.pushed, "{outcome:?}");
    // bare 库 HEAD 仍指向默认分支,按指定分支 clone 验证
    let (_, parent) = temp_root("cfg-clone-parent");
    fs::create_dir_all(&parent).unwrap();
    let url = bare_url(&bare);
    let out = git_command(&parent.to_string_lossy())
        .args(["clone", "-b", "dev", &url, "cfg-check"])
        .output()
        .unwrap();
    assert!(out.status.success(), "clone -b dev 失败");
    let cloned = parent.join("cfg-check");
    assert_eq!(
        git_out(&cloned, &["branch", "--show-current"]).trim(),
        "dev"
    );

    // 场景 2:本地全新(零提交)+ 远端有内容 → 首次远端优先导入
    let b = temp_plain("cfg-b");
    let outcome = git::remote_configure_impl(&b.lib, &bare_url(&bare), None).unwrap();
    assert!(outcome.ok && outcome.pulled, "{outcome:?}");
    assert!(ops::skill_list(&b.lib)
        .unwrap()
        .skills
        .iter()
        .any(|s| s.name == "本地技能"));

    // 场景 3:本地有提交 + 远端有提交且分叉 → 透出 diverged,待 resolve
    let c = temp_lib("cfg-c");
    ops::skill_create(&c.lib, "C 的技能", None, vec![], None).unwrap();
    let outcome = git::remote_configure_impl(&c.lib, &bare_url(&bare), None).unwrap();
    assert!(!outcome.ok && outcome.diverged, "{outcome:?}");
    // resolve remote 后与远端一致
    git::resolve_fork(&c.lib, "remote").unwrap();
    assert!(ops::skill_list(&c.lib)
        .unwrap()
        .skills
        .iter()
        .any(|s| s.name == "本地技能"));
}

// ── 同步结果记录(仓库外 state;网络失败不外抛)────────────────────────

#[test]
fn sync_outcome_records_error_without_failing_local_save() {
    let t = temp_lib("record");
    ops::skill_create(&t.lib, "技能", None, vec![], None).unwrap();
    // 未配置远端:sync_once 直接 ok
    let outcome = git::sync_once_impl(&t.lib);
    assert!(outcome.ok);
    // 配置一个不存在的远端:fetch 失败记录进 outcome,不抛错
    git::remote_set(&t.lib, "https://127.0.0.1:1/nonexistent.git").unwrap();
    let outcome = git::sync_once_impl(&t.lib);
    assert!(!outcome.ok);
    assert!(outcome.error_code.is_some());
    // 记录进仓库外 state 文件,且不触碰 git 跟踪内容(不弄脏 git)
    let record = super::models::SyncRecord {
        at: crate::time_util::now_ts(),
        ok: outcome.ok,
        error_code: outcome.error_code.clone(),
        error_message: outcome.error_message.clone(),
        ahead: outcome.ahead,
        behind: outcome.behind,
        diverged: outcome.diverged,
    };
    t.lib.record_sync(&record).unwrap();
    let state = t.lib.read_state();
    assert_eq!(state.last_sync.unwrap().error_code, outcome.error_code);
    assert!(t.lib.state_path().exists());
    assert!(!t.lib.state_path().starts_with(&t.root));
    assert!(
        !git::dirty(&t.lib).unwrap(),
        "记录同步状态不得弄脏 git 工作区"
    );
    // 本地数据完好(网络失败不影响已保存内容)
    assert!(ops::skill_list(&t.lib)
        .unwrap()
        .skills
        .iter()
        .any(|s| s.name == "技能"));
}

#[test]
fn library_info_reports_counts_and_git_state() {
    let t = temp_lib("info");
    let g = ops::group_create(&t.lib, "分组", None, None).unwrap();
    ops::skill_create(&t.lib, "技能", None, vec![g.id], None).unwrap();
    ops::mcp_create(&t.lib, &stdio_def("mcp1")).unwrap();
    let info = ops::library_info(&t.lib).unwrap();
    assert_eq!(
        (info.skill_count, info.group_count, info.mcp_count),
        (1, 1, 1)
    );
    assert!(info.git_initialized && !info.git_dirty);
    assert_eq!(info.remote_url, None);
    assert_eq!(info.root, t.root.to_string_lossy());
}

// ── 技能导入(文件夹 / zip / URL)────────────────────────────────────────

use std::io::Cursor;
use std::io::Write as _;
use std::time::Duration;

use super::import;
use super::store::DIR_SKILLS;

fn write_test_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut buf);
    for (name, content) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    buf.into_inner()
}

fn skill_body(root: &Path, name: &str) -> String {
    let data: super::models::SkillLibrary = lib_json(root).unwrap_or_else(|| panic!("skills.json"));
    let skill = data.skills.iter().find(|s| s.name == name).unwrap();
    fs::read_to_string(
        root.join(DIR_SKILLS)
            .join(&skill.directory)
            .join("SKILL.md"),
    )
    .unwrap()
}

fn lib_json(root: &Path) -> Option<super::models::SkillLibrary> {
    let text = fs::read_to_string(root.join(super::store::FILE_SKILLS)).ok()?;
    serde_json::from_str(&text).ok()
}

#[test]
fn import_folder_scans_skills_and_skips_conflicts_and_invalid() {
    let t = temp_lib("imp-folder");
    ops::skill_create(&t.lib, "已有技能", None, vec![], None).unwrap();

    let src = t
        .root
        .parent()
        .unwrap()
        .join(format!("imp-src-{}", now_ts_nanos()));
    let good = src.join("good-skill");
    fs::create_dir_all(&good).unwrap();
    fs::write(
        good.join("SKILL.md"),
        "---\nname: 导入技能\ndescription: 来自文件夹\n---\n正文",
    )
    .unwrap();
    fs::write(good.join("ref.md"), "# 参考").unwrap();
    // 无 name 的技能 → 跳过 invalid;深层子目录中的技能 → 也算一个技能
    let bad = src.join("bad-skill");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("SKILL.md"), "# 没有 frontmatter").unwrap();
    let nested = src.join("repo").join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join("SKILL.md"),
        "---\nname: 已有技能\n---\n重名正文",
    )
    .unwrap();

    let outcome = import::skill_import_folder(&t.lib, src.to_str().unwrap()).unwrap();
    let names: Vec<&str> = outcome.imported.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["导入技能"]);
    // read_dir 顺序不确定,断言按 (name, reason) 排序后比较
    let mut skipped = outcome
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason.as_str()))
        .collect::<Vec<_>>();
    skipped.sort_unstable();
    assert_eq!(
        skipped,
        vec![("bad-skill", "invalid"), ("已有技能", "conflict")]
    );
    // 正文与附属文件均已复制;frontmatter 保留为事实源
    assert_eq!(
        skill_body(&t.root, "导入技能"),
        "---\nname: 导入技能\ndescription: 来自文件夹\n---\n正文"
    );
    let data = lib_json(&t.root).unwrap();
    let skill = data.skills.iter().find(|s| s.name == "导入技能").unwrap();
    assert!(t
        .root
        .join(DIR_SKILLS)
        .join(&skill.directory)
        .join("ref.md")
        .exists());
    assert_eq!(skill.description, "来自文件夹");

    let _ = remove_dir_tolerating_readonly(&src);
}

#[test]
fn import_archive_extracts_zip_and_blocks_zip_slip() {
    let t = temp_lib("imp-zip");
    let zip_path = t
        .root
        .parent()
        .unwrap()
        .join(format!("imp-{}.zip", now_ts_nanos()));
    let bytes = write_test_zip(&[
        ("skill-one/SKILL.md", "---\nname: 压缩技能一\n---\n正文一"),
        ("skill-one/docs/note.md", "笔记"),
        (
            "repo-main/skill-two/SKILL.md",
            "---\nname: 压缩技能二\n---\n正文二",
        ),
        ("../evil.txt", "穿越"),
    ]);
    fs::write(&zip_path, &bytes).unwrap();

    let outcome = import::skill_import_archive(&t.lib, zip_path.to_str().unwrap()).unwrap();
    // 解压目录的 read_dir 顺序不确定,排序后比较
    let mut names: Vec<&str> = outcome.imported.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["压缩技能一", "压缩技能二"]);
    assert!(outcome.skipped.is_empty());
    assert_eq!(
        skill_body(&t.root, "压缩技能一"),
        "---\nname: 压缩技能一\n---\n正文一"
    );
    // zip-slip 条目不得落在库内或临时目录父级
    assert!(!t.root.join("evil.txt").exists());
    assert!(!t.root.join(DIR_SKILLS).join("evil.txt").exists());
    let _ = fs::remove_file(&zip_path);
}

#[test]
fn import_rejects_bad_sources_and_empty_archives() {
    let t = temp_lib("imp-bad");
    // URL 仅接受 http/https
    let err = import::skill_import_url(&t.lib, "ftp://example.com/a.zip").unwrap_err();
    assert_eq!(err.code(), codes::URL_INVALID);
    // 来源路径不存在
    let err =
        import::skill_import_folder(&t.lib, t.root.join("nope").to_str().unwrap()).unwrap_err();
    assert_eq!(err.code(), codes::IMPORT_SOURCE_INVALID);
    // 压缩包里没有 SKILL.md
    let zip_path = t
        .root
        .parent()
        .unwrap()
        .join(format!("imp-empty-{}.zip", now_ts_nanos()));
    fs::write(&zip_path, write_test_zip(&[("readme.txt", "没有技能")])).unwrap();
    let err = import::skill_import_archive(&t.lib, zip_path.to_str().unwrap()).unwrap_err();
    assert_eq!(err.code(), codes::SKILL_IMPORT_EMPTY);
    let _ = fs::remove_file(&zip_path);
    // 非 zip 字节
    let fake = t
        .root
        .parent()
        .unwrap()
        .join(format!("imp-fake-{}.zip", now_ts_nanos()));
    fs::write(&fake, b"not a zip").unwrap();
    let err = import::skill_import_archive(&t.lib, fake.to_str().unwrap()).unwrap_err();
    assert_eq!(err.code(), codes::ARCHIVE_INVALID);
    let _ = fs::remove_file(&fake);
}

/// URL 导入 = git 浅克隆:本地 git 仓库模拟 GitHub 远端,
/// 克隆后递归扫描 SKILL.md 导入,.git 不进入库内
#[test]
fn import_from_git_url_clones_and_scans() {
    let t = temp_lib("imp-git");
    // 源仓库:根目录无技能,子目录各含一个 SKILL.md(模拟技能集合仓)
    let (_, parent) = temp_root("imp-git-src");
    let src = parent.join("repo");
    fs::create_dir_all(src.join("skills/one")).unwrap();
    fs::create_dir_all(src.join("skills/two")).unwrap();
    fs::write(
        src.join("skills/one/SKILL.md"),
        "---\nname: 仓库技能一\n---\n正文一",
    )
    .unwrap();
    fs::write(
        src.join("skills/two/SKILL.md"),
        "---\nname: 仓库技能二\n---\n正文二",
    )
    .unwrap();
    git_out(&parent, &["init", "repo"]);
    git_out(&src, &["config", "user.name", "test"]);
    git_out(&src, &["config", "user.email", "test@localhost"]);
    git_out(&src, &["add", "-A"]);
    git_out(
        &src,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );

    let outcome = import::clone_and_import(&t.lib, &to_forward_slash(&src)).unwrap();
    let mut names: Vec<&str> = outcome.imported.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["仓库技能一", "仓库技能二"]);
    assert!(outcome.skipped.is_empty());
    // .git 不得被当作技能内容复制进库
    let dir = &outcome.imported[0].directory;
    assert!(!t.root.join(DIR_SKILLS).join(dir).join(".git").exists());

    // 非 git 地址:克隆失败且不留临时目录
    let not_repo = parent.join("not-repo");
    fs::create_dir_all(&not_repo).unwrap();
    let err = import::clone_and_import(&t.lib, &to_forward_slash(&not_repo)).unwrap_err();
    assert_eq!(err.code(), "git_command_failed");
    let _ = remove_dir_tolerating_readonly(&parent);
}

/// 克隆导入的体量与超时保护:工作区超限报 REPO_TOO_LARGE 且不导入;
/// 超时杀掉克隆进程并报 CLONE_TIMEOUT(巨型/缓慢仓库不得长期占用全局锁)
#[test]
fn import_from_git_url_enforces_limits() {
    let t = temp_lib("imp-git-limits");
    let (_, parent) = temp_root("imp-git-limits-src");
    let src = parent.join("repo");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("SKILL.md"), "---\nname: 限量技能\n---\n正文").unwrap();
    git_out(&parent, &["init", "repo"]);
    git_out(&src, &["config", "user.name", "test"]);
    git_out(&src, &["config", "user.email", "test@localhost"]);
    git_out(&src, &["add", "-A"]);
    git_out(
        &src,
        &["-c", "commit.gpgsign=false", "commit", "-m", "init"],
    );
    let url = to_forward_slash(&src);

    // 工作区总字节超过上限 → 拒绝导入,技能未入库
    let err =
        import::clone_and_import_with_limits(&t.lib, &url, Duration::from_secs(60), 1).unwrap_err();
    assert_eq!(err.code(), codes::REPO_TOO_LARGE);
    assert!(ops::skill_list(&t.lib).unwrap().skills.is_empty());

    // 超时为 0 → 克隆立即被杀并报超时
    let err =
        import::clone_and_import_with_limits(&t.lib, &url, Duration::ZERO, u64::MAX).unwrap_err();
    assert_eq!(err.code(), codes::CLONE_TIMEOUT);
    assert!(ops::skill_list(&t.lib).unwrap().skills.is_empty());
    let _ = remove_dir_tolerating_readonly(&parent);
}

#[test]
fn slugify_directory_keeps_safe_ascii_and_drops_unmappable_names() {
    assert_eq!(ops::slugify_directory("Find Skills"), "find-skills");
    assert_eq!(
        ops::slugify_directory("  Code_Review.v2  "),
        "code_review.v2"
    );
    assert_eq!(ops::slugify_directory("--多--空--格--"), "");
    assert_eq!(ops::slugify_directory("代码审查"), "");
    // 截断后不残留尾部连字符,且恒满足 is_safe_directory
    let long = ops::slugify_directory(&"a".repeat(80));
    assert_eq!(long.len(), 48);
    assert!(super::store::is_safe_directory(&long));
    let mixed = ops::slugify_directory("代码审查 code review 中文测试!");
    assert_eq!(mixed, "code-review");
}

#[test]
fn pick_skill_directory_uniquifies_and_falls_back_to_random() {
    let mut taken = std::collections::HashSet::new();
    taken.insert("find-skills".to_string());
    assert_eq!(
        ops::pick_skill_directory("Find Skills", &taken),
        "find-skills-2"
    );
    taken.insert("find-skills-2".to_string());
    assert_eq!(
        ops::pick_skill_directory("Find Skills", &taken),
        "find-skills-3"
    );
    // 纯中文名回退随机 id(sk_ 前缀)
    let fallback = ops::pick_skill_directory("代码审查", &taken);
    assert!(fallback.starts_with("sk_"));
    assert!(super::store::is_safe_directory(&fallback));
}

#[test]
fn skill_create_and_import_use_name_based_directories() {
    let t = temp_lib("dir-name");
    let s = ops::skill_create(&t.lib, "My Cool Skill", None, vec![], None).unwrap();
    assert_eq!(s.directory, "my-cool-skill");
    assert!(t.root.join(DIR_SKILLS).join("my-cool-skill").is_dir());
    // 同名 slug 被占用时追加序号(!使技能名不同,不会被名称冲突拦截)
    let s2 = ops::skill_create(&t.lib, "My Cool Skill!", None, vec![], None).unwrap();
    assert_eq!(s2.directory, "my-cool-skill-2");
    // 中文技能名回退随机目录
    let cn = ops::skill_create(&t.lib, "中文技能", None, vec![], None).unwrap();
    assert!(cn.directory.starts_with("sk_"));
}

// ── 市场多文件安装与更新检查 ───────────────────────────────────────────

fn market_download(
    id: &str,
    repo_dir: &str,
    files: &[(&str, &str)],
) -> (
    super::models::MarketplaceSource,
    super::models::MarketplaceDownload,
) {
    use super::models::{MarketplaceDownload, MarketplaceFile, MarketplaceSource};
    let skill_md = files
        .iter()
        .find(|(path, _)| *path == "SKILL.md" || path.ends_with("/SKILL.md"))
        .map(|(_, contents)| contents.to_string())
        .unwrap_or_default();
    (
        MarketplaceSource {
            id: id.into(),
            source: id
                .rsplit_once('/')
                .map(|(prefix, _)| prefix.to_string())
                .unwrap_or_default(),
            url: format!("https://skills.sh/{id}"),
            repo_dir: repo_dir.into(),
            installed_sha: None,
            installed_at: None,
        },
        MarketplaceDownload {
            revision: None,
            binary_files: Vec::new(),
            // 模拟 marketplace::download 的输出:路径已改写为相对技能目录
            files: files
                .iter()
                .filter_map(|(path, contents)| {
                    let relative = if repo_dir.is_empty() {
                        path.to_string()
                    } else {
                        path.strip_prefix(&format!("{repo_dir}/"))?.to_string()
                    };
                    Some(MarketplaceFile {
                        path: relative,
                        contents: contents.to_string(),
                    })
                })
                .collect(),
            skill_md,
            repo_dir: repo_dir.into(),
        },
    )
}

fn skill_file(root: &Path, skill_name: &str, relative: &str) -> PathBuf {
    let data = lib_json(root).unwrap_or_else(|| panic!("skills.json"));
    let skill = data.skills.iter().find(|s| s.name == skill_name).unwrap();
    let mut path = root.join(DIR_SKILLS).join(&skill.directory);
    for part in relative.split('/') {
        path = path.join(part);
    }
    path
}

#[test]
fn write_skill_files_rejects_unsafe_paths_and_accepts_nested() {
    let t = temp_lib("write-files");
    let files = vec![("scripts/run.py".to_string(), "print(1)".to_string())];
    t.lib.write_skill_files("demo", &files).unwrap();
    assert_eq!(
        fs::read_to_string(
            t.root
                .join(DIR_SKILLS)
                .join("demo")
                .join("scripts")
                .join("run.py")
        )
        .unwrap(),
        "print(1)"
    );
    for evil in ["../escape.md", "/abs.md", "a/../../b.md", "a//b.md", ""] {
        assert!(
            t.lib
                .write_skill_files("demo", &[(evil.to_string(), "x".to_string())])
                .is_err(),
            "{evil}"
        );
    }
    assert!(super::store::is_safe_relative_path("SKILL.md"));
    assert!(super::store::is_safe_relative_path("references/api.md"));
    assert!(!super::store::is_safe_relative_path("a/../b.md"));
    assert!(!super::store::is_safe_relative_path("/abs"));
    assert!(!super::store::is_safe_relative_path("含中文.md"));
}

#[test]
fn marketplace_install_writes_all_files_and_records_baseline() {
    let t = temp_lib("market-install-files");
    let (source, download) = market_download(
        "owner/repo/code-review",
        "skills/review",
        &[
            (
                "skills/review/SKILL.md",
                "---\nname: Code Review\ndescription: 审查\n---\n正文",
            ),
            ("skills/review/scripts/run.py", "print(1)"),
        ],
    );
    let skill =
        ops::skill_import_marketplace(&t.lib, source, download, Some("sha1".into())).unwrap();
    assert_eq!(
        fs::read_to_string(skill_file(&t.root, "Code Review", "scripts/run.py")).unwrap(),
        "print(1)"
    );
    // 正文原样落盘(含 frontmatter,name/description 事实源)
    assert_eq!(
        skill_body(&t.root, "Code Review"),
        "---\nname: Code Review\ndescription: 审查\n---\n正文"
    );
    let data = lib_json(&t.root).unwrap();
    let stored = data.skills.iter().find(|s| s.id == skill.id).unwrap();
    let market = stored.marketplace.as_ref().unwrap();
    assert_eq!(market.installed_sha.as_deref(), Some("sha1"));
    assert_eq!(market.repo_dir, "skills/review");
    assert!(market.installed_at.is_some());
    assert_eq!(market.source, "owner/repo");
}

#[test]
fn marketplace_update_rebuilds_dir_and_refreshes_baseline() {
    let t = temp_lib("market-update");
    let (source, download) = market_download(
        "owner/repo/code-review",
        "skills/review",
        &[
            (
                "skills/review/SKILL.md",
                "---\nname: Code Review\ndescription: 旧描述\n---\nv1",
            ),
            ("skills/review/old.md", "旧文件"),
        ],
    );
    let skill =
        ops::skill_import_marketplace(&t.lib, source, download, Some("sha1".into())).unwrap();
    let commits_before = commit_count(&t.root);
    let (_, next) = market_download(
        "owner/repo/code-review",
        "skills/review",
        &[
            (
                "skills/review/SKILL.md",
                "---\nname: Renamed\ndescription: 新描述\n---\nv2",
            ),
            ("skills/review/new.md", "新文件"),
        ],
    );
    let updated =
        ops::skill_apply_marketplace_update(&t.lib, &skill.id, next, Some("sha2".into())).unwrap();
    // name 保持本地名,description 跟随新 frontmatter
    assert_eq!(updated.name, "Code Review");
    assert_eq!(updated.description, "新描述");
    // 整体重建:旧文件清除、新文件写入、正文更新
    assert!(!skill_file(&t.root, "Code Review", "old.md").exists());
    assert_eq!(
        fs::read_to_string(skill_file(&t.root, "Code Review", "new.md")).unwrap(),
        "新文件"
    );
    assert_eq!(
        skill_body(&t.root, "Code Review"),
        "---\nname: Renamed\ndescription: 新描述\n---\nv2"
    );
    let data = lib_json(&t.root).unwrap();
    let market = data
        .skills
        .iter()
        .find(|s| s.id == skill.id)
        .unwrap()
        .marketplace
        .as_ref()
        .unwrap();
    assert_eq!(market.installed_sha.as_deref(), Some("sha2"));
    assert!(commit_count(&t.root) > commits_before);
}

#[test]
fn update_from_shas_and_baseline_edges() {
    assert_eq!(ops::update_from_shas(Some("a"), Some("a")), Some(false));
    assert_eq!(ops::update_from_shas(Some("a"), Some("b")), Some(true));
    assert_eq!(ops::update_from_shas(Some("a"), None), None);
    assert_eq!(ops::update_from_shas(None, Some("b")), None);
}

/// 本地目录模式(项目内非托管技能预览):overview / 单文件读取 / 扫描输入
#[test]
fn skill_dir_local_mode() {
    let root = std::env::temp_dir().join(format!(
        "repomeow-rl-skilldir-{}-{}",
        std::process::id(),
        now_ts_nanos()
    ));
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(
        root.join("SKILL.md"),
        "---\nname: local-skill\ndescription: 本地目录描述\n---\n\n# 正文\n",
    )
    .unwrap();
    fs::write(root.join("scripts/run.sh"), "echo hi\n").unwrap();
    fs::write(root.join("logo.png"), [0xFF_u8, 0xD8, 0xFF, 0x00]).unwrap();

    let report = scan::dir_overview(&root).unwrap();
    assert_eq!(report.name, "local-skill");
    assert_eq!(report.description, "本地目录描述");
    assert!(report.description_tokens > 0);
    assert_eq!(report.files[0].path, "SKILL.md");
    assert!(report
        .files
        .iter()
        .find(|f| f.path == "logo.png")
        .unwrap()
        .tokens
        .is_none());

    // frontmatter 缺 name 时回退目录名
    fs::write(root.join("SKILL.md"), "# 无 frontmatter\n").unwrap();
    let fallback = scan::dir_overview(&root).unwrap();
    assert_eq!(fallback.name, root.file_name().unwrap().to_string_lossy());
    assert_eq!(fallback.description, "");

    let body = scan::dir_file_read(&root, "SKILL.md").unwrap();
    assert!(body.content.unwrap().starts_with("# 无 frontmatter"));
    let binary = scan::dir_file_read(&root, "logo.png").unwrap();
    assert!(binary.content.is_none());
    let err = scan::dir_file_read(&root, "../evil").unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_INVALID);
    let missing = scan::dir_file_read(&root.join("nope"), "SKILL.md").unwrap_err();
    assert_eq!(missing.code(), codes::SKILL_NOT_FOUND);

    let input = scan::load_scan_input_at(&root).unwrap();
    assert_eq!(input.dir, root);
    // 二进制文件不进入扫描输入
    assert!(input.files.iter().all(|(path, _)| path != "logo.png"));
    assert!(input.files.iter().any(|(path, _)| path == "scripts/run.sh"));

    let _ = remove_dir_tolerating_readonly(&root);
}

#[test]
fn skill_file_read_and_token_report() {
    let t = temp_lib("skill-file-read");
    let skill = ops::skill_create(&t.lib, "preview-skill", None, vec![], None).unwrap();
    let dir = t.lib.root().join("skills").join(&skill.directory);
    fs::create_dir_all(dir.join("scripts")).unwrap();
    ops::body_write(
        &t.lib,
        &skill.id,
        "---\nname: preview-skill\ndescription: 一段用于统计的描述\n---\n\n# 正文\n",
    )
    .unwrap();
    fs::write(dir.join("scripts/run.sh"), "echo hi\n").unwrap();
    fs::write(dir.join("logo.png"), [0xFF_u8, 0xD8, 0xFF, 0x00]).unwrap();

    let report = scan::token_report(&t.lib, &skill.id).unwrap();
    assert!(report.description_tokens > 0);
    assert_eq!(report.files[0].path, "SKILL.md");
    let png = report.files.iter().find(|f| f.path == "logo.png").unwrap();
    assert!(png.tokens.is_none());
    assert!(report.total_tokens > 0);
    assert_eq!(
        report.total_tokens,
        report.files.iter().filter_map(|f| f.tokens).sum::<i64>()
    );

    let body = scan::skill_file_read(&t.lib, &skill.id, "SKILL.md").unwrap();
    assert!(body.content.unwrap().starts_with("---"));
    let script = scan::skill_file_read(&t.lib, &skill.id, "scripts/run.sh").unwrap();
    assert_eq!(script.content.unwrap(), "echo hi\n");
    // 二进制文件可定位但无法以文本预览
    let binary = scan::skill_file_read(&t.lib, &skill.id, "logo.png").unwrap();
    assert!(binary.content.is_none());
    // 路径穿越拒绝
    let err = scan::skill_file_read(&t.lib, &skill.id, "../evil").unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_INVALID);
    // 不存在的技能
    assert_eq!(
        scan::skill_file_read(&t.lib, "nope", "SKILL.md")
            .unwrap_err()
            .code(),
        codes::SKILL_NOT_FOUND
    );
}

#[test]
fn scan_model_resolves_explicit_choice_and_falls_back_to_default() {
    use crate::ai::catalog::{AiConfigFile, AiModelDef, AiProvider, ModelRef};

    fn provider(base_url: &str, api_key: &str, models: Vec<AiModelDef>) -> AiProvider {
        AiProvider {
            name: String::new(),
            base_url: base_url.to_string(),
            api_key: api_key.to_string(),
            api: "openai-completions".to_string(),
            headers: None,
            models,
        }
    }

    fn model(id: &str) -> AiModelDef {
        AiModelDef {
            id: id.to_string(),
            api: None,
            base_url: None,
            headers: None,
            sampling_params: None,
            name: id.to_string(),
            reasoning: false,
            input: Vec::new(),
            context_window: 0,
            max_tokens: 0,
            cost: None,
            thinking_level_map: None,
            compat: None,
        }
    }

    let mut config = AiConfigFile::default();
    config.providers.insert(
        "openai".to_string(),
        provider(
            "https://api.openai.com/v1",
            "sk-openai",
            vec![model("gpt-x")],
        ),
    );
    config.providers.insert(
        "deepseek".to_string(),
        provider(
            "https://api.deepseek.com",
            "sk-deepseek",
            vec![model("deepseek-chat")],
        ),
    );
    config.default_model = Some(ModelRef {
        provider_id: "openai".to_string(),
        model_id: "gpt-x".to_string(),
    });

    // 显式引用可解析 → 使用所选模型与厂商密钥(填全元数据)
    let (model, api_key) =
        super::resolve_scan_model(&config, Some("deepseek"), Some("deepseek-chat")).unwrap();
    assert_eq!(model.id, "deepseek-chat");
    assert_eq!(model.provider, "deepseek");
    assert_eq!(model.base_url, "https://api.deepseek.com");
    assert_eq!(api_key, "sk-deepseek");

    // 未选择 → defaultModel
    let (model, api_key) = super::resolve_scan_model(&config, None, None).unwrap();
    assert_eq!(model.id, "gpt-x");
    assert_eq!(api_key, "sk-openai");

    // 引用失效(厂商或模型不存在)与空白引用 → 回退 defaultModel
    for (provider_id, model_id) in [
        (Some("ghost"), Some("m")),
        (Some("openai"), Some("nope")),
        (Some("  "), Some(" ")),
    ] {
        let (model, api_key) = super::resolve_scan_model(&config, provider_id, model_id).unwrap();
        assert_eq!(model.id, "gpt-x", "{provider_id:?}/{model_id:?}");
        assert_eq!(api_key, "sk-openai");
    }

    // defaultModel 也未配置 → 明确报错(调用方据此跳过语义层)
    let unset = AiConfigFile::default();
    assert!(super::resolve_scan_model(&unset, None, None).is_err());
}

#[test]
fn marketplace_install_preserves_binary_attachments() {
    let t = temp_lib("marketplace-binary");
    let (source, mut download) = market_download(
        "owner/repo/binary-demo",
        "",
        &[("SKILL.md", "---\nname: binary-demo\n---\nDemo")],
    );
    download
        .binary_files
        .push(("assets/demo.png".into(), vec![0, 255, 128, 42]));
    let installed = ops::skill_import_marketplace(&t.lib, source, download, None).unwrap();
    assert_eq!(
        fs::read(
            t.lib
                .root()
                .join(DIR_SKILLS)
                .join(installed.directory)
                .join("assets/demo.png")
        )
        .unwrap(),
        vec![0, 255, 128, 42]
    );
}

#[test]
fn mcp_plaintext_roundtrip_without_remote_check() {
    let t = temp_lib("mcp-plain-offline");
    let mut def = stdio_def("本地 MCP");
    def.env.insert("API_TOKEN".into(), "test-token".into());
    let created = ops::mcp_create(&t.lib, &def).unwrap();
    // 配置一个不存在的本地远端。列表查询只读文件,不应检查远端可用性。
    let missing_remote = t.root.join("missing-remote.git");
    git::remote_set(&t.lib, &to_forward_slash(&missing_remote)).unwrap();
    let bytes = fs::read(t.root.join("mcp.json")).unwrap();
    let stored: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stored[0]["env"]["API_TOKEN"], "test-token");
    // 重新打开资源库即可读取 MCP 定义。
    let reopened = Library::new(t.root.clone());
    let list = ops::mcp_list(&reopened).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, created.id);
    assert_eq!(list[0].env.get("API_TOKEN").unwrap(), "test-token");
    assert_eq!(ops::library_info(&reopened).unwrap().mcp_count, 1);
}


struct BoundaryFixture {
    base: PathBuf,
    lib: Library,
}

impl Drop for BoundaryFixture {
    fn drop(&mut self) {
        let _ = remove_dir_tolerating_readonly(&self.base);
    }
}

#[test]
fn corrupt_skill_directory_index_rejected_without_touching_paths_or_git() {
    use super::models::SkillLibrary;

    let base = std::env::temp_dir().join(format!(
        "repomeow-rl-dir-boundary-{}-{}",
        std::process::id(),
        now_ts_nanos()
    ));
    let lib = Library::new(base.join("library"));
    lib.ensure().unwrap();
    let f = BoundaryFixture { base, lib };

    // 哨兵:一个在库根内(skills 的兄弟目录),一个在库根外(库根的兄弟目录),内容必须保持不变。
    let in_lib_sentinel_dir = f.lib.root().join("outside-in-lib");
    let out_lib_sentinel_dir = f.base.join("outside-lib");
    fs::create_dir_all(in_lib_sentinel_dir.join("sub")).unwrap();
    fs::create_dir_all(&out_lib_sentinel_dir).unwrap();
    let sentinel_payload = b"sentinel-must-survive-\x00\xff".to_vec();
    fs::write(in_lib_sentinel_dir.join("sub/KEEP.bin"), &sentinel_payload).unwrap();
    fs::write(out_lib_sentinel_dir.join("KEEP.bin"), &sentinel_payload).unwrap();

    // 先建一个正常技能让库 git 有干净 HEAD,另放一个已占用的无关目录验证迁移目标校验。
    let normal = ops::skill_create(
        &f.lib,
        "alpha-normal",
        None,
        vec![],
        Some("# alpha".to_string()),
    )
    .unwrap();
    let occupied_dir = f.lib.root().join("skills/occupied-target");
    fs::create_dir_all(&occupied_dir).unwrap();
    fs::write(occupied_dir.join("keep.txt"), b"occupied").unwrap();
    git::auto_commit(&f.lib, "fixture baseline").unwrap();
    assert!(!git::dirty(&f.lib).unwrap());

    // 目标占用拒绝覆盖,原目录与目标内容均不动。
    let err = f
        .lib
        .rename_skill_dir(&normal.directory, "occupied-target")
        .unwrap_err();
    assert_eq!(err.code(), codes::DIRECTORY_CONFLICT);
    assert!(f.lib.root().join("skills").join(&normal.directory).is_dir());
    assert_eq!(
        fs::read(occupied_dir.join("keep.txt")).unwrap(),
        b"occupied".to_vec()
    );

    let bad_directories = [
        "../outside-in-lib".to_string(),
        "../../outside-lib".to_string(),
        out_lib_sentinel_dir.to_string_lossy().into_owned(),
        "nested/dir".to_string(),
        "nested\\dir".to_string(),
        "dir:name".to_string(),
        "..".to_string(),
        ".hidden".to_string(),
        String::new(),
    ];

    for bad in &bad_directories {
        let corrupt_json = serde_json::json!({
            "groups": [],
            "skills": [{
                "id": "bad-skill",
                "directory": bad,
                "name": "corrupt-skill",
                "description": "",
                "groupIds": [],
                "sortOrder": 0,
                "createdAt": 1,
                "updatedAt": 1
            }]
        });
        let mut lib_data: SkillLibrary = serde_json::from_value(corrupt_json).unwrap();
        f.lib.write_plain_json(super::store::FILE_SKILLS, &lib_data).unwrap();
        lib_data.skills.clear();
        git::auto_commit(&f.lib, &format!("fixture corrupt index {bad}")).unwrap();
        assert!(!git::dirty(&f.lib).unwrap());

        let head_before = git_out(f.lib.root(), &["rev-parse", "HEAD"]);
        let index_before = fs::read(f.lib.root().join(super::store::FILE_SKILLS)).unwrap();
        let skills_dir_before = fs::read_dir(f.lib.root().join("skills")).unwrap().count();

        assert!(ops::skill_delete(&f.lib, "bad-skill").is_err(), "delete {bad:?}");
        assert!(
            ops::skill_update(&f.lib, "bad-skill", None, None, None, Some("fresh-renamed".into()))
                .is_err(),
            "rename {bad:?}"
        );
        assert!(
            ops::skill_update_with_body(
                &f.lib,
                "bad-skill",
                Some("corrupt-renamed".into()),
                None,
                None,
                None,
                Some("hacked body".into()),
            )
            .is_err(),
            "update {bad:?}"
        );
        assert!(f.lib.remove_skill_dir(bad).is_err());
        assert!(f.lib.rename_skill_dir(bad, "fresh-direct").is_err());
        assert!(f.lib.rename_skill_dir("from-bad", bad).is_err());
        assert!(ops::skill_dir_path(&f.lib, "bad-skill").is_err());

        assert_eq!(
            fs::read(in_lib_sentinel_dir.join("sub/KEEP.bin")).unwrap(),
            sentinel_payload,
            "in-lib sentinel modified for {bad:?}"
        );
        assert_eq!(
            fs::read(out_lib_sentinel_dir.join("KEEP.bin")).unwrap(),
            sentinel_payload,
            "outside sentinel modified for {bad:?}"
        );
        assert!(
            !f.lib.root().join("skills/fresh-renamed").exists()
                && !f.lib.root().join("skills/fresh-direct").exists(),
            "target dir must not be created for {bad:?}"
        );
        assert_eq!(
            fs::read(f.lib.root().join(super::store::FILE_SKILLS)).unwrap(),
            index_before,
            "corrupt index file rewritten for {bad:?}"
        );
        assert_eq!(
            fs::read_dir(f.lib.root().join("skills")).unwrap().count(),
            skills_dir_before
        );
        assert_eq!(git_out(f.lib.root(), &["rev-parse", "HEAD"]), head_before);
        assert!(!git::dirty(&f.lib).unwrap(), "worktree dirty after {bad:?}");
    }

    // 正常目录重命名与删除不回归。
    let restored: SkillLibrary = serde_json::from_value(serde_json::json!({
        "groups": [],
        "skills": [{
            "id": normal.id,
            "directory": normal.directory,
            "name": normal.name,
            "description": "",
            "groupIds": [],
            "sortOrder": 0,
            "createdAt": 1,
            "updatedAt": 1
        }]
    }))
    .unwrap();
    f.lib.write_plain_json(super::store::FILE_SKILLS, &restored).unwrap();
    let head_before = git_out(f.lib.root(), &["rev-parse", "HEAD"]);
    let renamed = ops::skill_update(
        &f.lib,
        &normal.id,
        None,
        None,
        None,
        Some("alpha-renamed".into()),
    )
    .unwrap();
    assert_eq!(renamed.directory, "alpha-renamed");
    assert!(!f.lib.root().join("skills").join(&normal.directory).exists());
    assert!(f.lib.root().join("skills/alpha-renamed/SKILL.md").is_file());
    assert_ne!(git_out(f.lib.root(), &["rev-parse", "HEAD"]), head_before);
    ops::skill_delete(&f.lib, &normal.id).unwrap();
    assert!(!f.lib.root().join("skills/alpha-renamed").exists());
    assert!(!git::dirty(&f.lib).unwrap());
}

#[test]
fn mcp_create_register_failure_rolls_back_index_git_and_keeps_existing() {
    let t = temp_lib("mcp-tx-rollback");
    ops::mcp_create(&t.lib, &stdio_def("existing-mcp")).unwrap();

    let head_before = git_out(&t.root, &["rev-parse", "HEAD"]);
    let mcp_json_before = fs::read(t.root.join("mcp.json")).unwrap();

    let mut new_def = stdio_def("brand-new-mcp");
    new_def.command = Some("node".into());
    let result = ops::mcp_create_with(&t.lib, &new_def, |_| {
        Err(super::errors::RlError::coded(codes::DIRECTORY_CONFLICT, "simulated manifest failure"))
    });
    assert!(result.is_err());
    assert_eq!(fs::read(t.root.join("mcp.json")).unwrap(), mcp_json_before);
    assert_eq!(git_out(&t.root, &["rev-parse", "HEAD"]), head_before);
    assert!(git_out(&t.root, &["diff", "--cached", "--name-only"]).trim().is_empty());
    assert!(!git::dirty(&t.lib).unwrap());

    // 正常创建仍然成功并产生快照提交。
    let created = ops::mcp_create_with(&t.lib, &new_def, |_| Ok(())).unwrap();
    assert_eq!(created.name, "brand-new-mcp");
    assert_ne!(git_out(&t.root, &["rev-parse", "HEAD"]), head_before);
    assert!(!git::dirty(&t.lib).unwrap());
    let list: Vec<super::models::McpServer> = t.lib.read_mcp_json().unwrap();
    assert_eq!(list.len(), 2);
}
