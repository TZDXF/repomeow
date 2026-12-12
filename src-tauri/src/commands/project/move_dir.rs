use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use super::repository::{get, update_path};
use crate::commands::wiki::WikiMove;
use crate::db::Db;
use crate::error::{AppError, AppResult, ErrorCode};
use crate::models::Project;

/// 一次目录移动的校验结果(源/目标路径)
pub(super) struct MovePlan {
    pub(super) src: PathBuf,
    pub(super) target: PathBuf,
    pub(super) target_str: String,
}

/// 校验移动参数并计算目标路径，不执行移动。
pub(super) fn prepare_move(
    conn: &Connection,
    id: i64,
    target_parent: &str,
    dir_name: &str,
) -> AppResult<MovePlan> {
    let project = get(conn, id)?;
    let src = PathBuf::from(&project.path);
    if !src.is_absolute() || !src.is_dir() {
        return Err(AppError::coded(ErrorCode::InvalidPath, &project.path));
    }
    let parent = PathBuf::from(
        crate::path_util::absolute_project_path(target_parent)
            .map_err(|_| AppError::coded(ErrorCode::InvalidPath, target_parent))?,
    );
    if !parent.is_dir() {
        return Err(AppError::coded(
            ErrorCode::InvalidPath,
            target_parent.trim(),
        ));
    }
    let dir_name = dir_name.trim();
    if dir_name.is_empty()
        || dir_name == "."
        || dir_name == ".."
        || dir_name.contains('/')
        || dir_name.contains('\\')
    {
        return Err(AppError::coded(ErrorCode::MoveInvalidDirName, dir_name));
    }
    let target = parent.join(dir_name);
    // 目标路径归一化后再比较与落库:用户输入的 parent 可能是正斜杠风格,
    // 与库里登记的反斜杠路径字面不等会让"移动到自身位置"绕过 MoveSameLocation 检查
    let target_str = crate::path_util::clean(&target)
        .to_string_lossy()
        .to_string();
    // Windows 文件系统大小写不敏感,统一按忽略大小写判断"位置未变化"
    if target_str.eq_ignore_ascii_case(&project.path) {
        return Err(AppError::coded(ErrorCode::MoveSameLocation, ""));
    }
    if parent.canonicalize()?.starts_with(src.canonicalize()?) {
        return Err(AppError::coded(ErrorCode::MoveInsideSelf, ""));
    }
    if target.try_exists()? || target.is_symlink() {
        return Err(AppError::coded(
            ErrorCode::MoveTargetExists,
            target.to_string_lossy().to_string(),
        ));
    }
    // 目标路径已被其他项目登记时提前报错,避免移动后数据库唯一键冲突
    let registered = conn
        .query_row(
            "SELECT id FROM projects WHERE path = ?1 AND id != ?2",
            params![target_str, id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    if registered.is_some() {
        return Err(AppError::coded(ErrorCode::ProjectPathConflict, target_str));
    }
    // 直接 rename 会留下指向旧位置的绝对 gitdir。不能确认关联时同样拒绝移动。
    if src.join(".git").try_exists()? {
        let error = || AppError::coded(ErrorCode::MoveWorktree, &project.path);
        let repo = git2::Repository::open(&src).map_err(|_| error())?;
        if repo.is_worktree() || !repo.worktrees().map_err(|_| error())?.is_empty() {
            return Err(error());
        }
    }
    Ok(MovePlan {
        src,
        target,
        target_str,
    })
}

/// 磁盘移动:同盘直接 rename;跨盘退回"复制 + 删除源"
pub(super) fn move_folder(src: &Path, target: &Path) -> AppResult<()> {
    if target.try_exists()? || target.is_symlink() {
        return Err(AppError::coded(
            ErrorCode::MoveTargetExists,
            target.display().to_string(),
        ));
    }
    match std::fs::rename(src, target) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            // 只有自己排他创建的目录才能在复制失败时清理。
            std::fs::create_dir(target)?;
            copy_across_devices(src, target)
        }
        Err(e) => Err(AppError::Io(e)),
    }
}

/// 跨盘移动(Windows):robocopy 复制(保留 junction/symlink 结构,/SL)成功后删除源。
/// 不用 /MOVE:复制失败时源目录保持完整;目标半成品尽力清理。
#[cfg(windows)]
fn copy_across_devices(src: &Path, target: &Path) -> AppResult<()> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("robocopy")
        .arg(src)
        .arg(target)
        .args([
            "/E",
            "/SL",
            "/COPY:DAT",
            "/DCOPY:T",
            "/R:1",
            "/W:1",
            "/NFL",
            "/NDL",
            "/NJH",
            "/NJS",
            "/NP",
        ])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(AppError::Io)?;
    // robocopy 退出码是位标记,< 8 均表示成功(0=无变化 1=已复制 2/4=额外/不匹配文件)
    let code = output.status.code().unwrap_or(16);
    if code >= 8 {
        let _ = std::fs::remove_dir_all(target);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let tail: String = stdout
            .chars()
            .rev()
            .take(200)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(AppError::coded(
            ErrorCode::MoveRobocopyFailed,
            format!("code={code} tail={tail}"),
        ));
    }
    std::fs::remove_dir_all(src).map_err(AppError::Io)
}

/// 跨盘移动(非 Windows):递归复制(符号链接按链接重建)成功后删除源
#[cfg(not(windows))]
fn copy_across_devices(src: &Path, target: &Path) -> AppResult<()> {
    if let Err(e) = copy_dir_recursive(src, target) {
        let _ = std::fs::remove_dir_all(target);
        return Err(AppError::Io(e));
    }
    std::fs::remove_dir_all(src).map_err(AppError::Io)
}

#[cfg(not(windows))]
fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_symlink() {
            let link = std::fs::read_link(entry.path())?;
            std::os::unix::fs::symlink(&link, &to)?;
        } else if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// 重新定位只改登记；物理移动与重新定位共享 Wiki、服务和数据库的一致性逻辑。
pub(super) fn relocate(db: &Db, root: &Path, id: i64, path: &str) -> AppResult<Project> {
    let project = get(&db.0.lock().unwrap(), id)?;
    let target_str = crate::path_util::absolute_project_path(path)
        .map_err(|_| AppError::coded(ErrorCode::InvalidPath, path))?;
    let target = PathBuf::from(&target_str);
    if !target.is_dir() {
        return Err(AppError::coded(ErrorCode::InvalidPath, path));
    }
    if project.path == target_str {
        return Ok(project);
    }
    let plan = MovePlan {
        src: project.path.into(),
        target,
        target_str,
    };
    apply_move(db, root, id, plan, false)
}

pub(super) fn move_dir(
    db: &Db,
    root: &Path,
    id: i64,
    parent: &str,
    name: &str,
) -> AppResult<Project> {
    let plan = prepare_move(&db.0.lock().unwrap(), id, parent, name)?;
    apply_move(db, root, id, plan, true)
}

fn apply_move(db: &Db, root: &Path, id: i64, plan: MovePlan, physical: bool) -> AppResult<Project> {
    let old_path = plan.src.to_string_lossy();
    let wiki = WikiMove::prepare(root, &old_path, &plan.target_str)?;
    crate::service::check_project_idle(root, id)?;
    // 服务注册时保存 canonical 路径。重新定位时原目录可能已不存在，尽量解析其父目录。
    let service_src = if plan.src.is_absolute() {
        plan.src
            .ancestors()
            .find_map(|ancestor| {
                Some(
                    ancestor
                        .canonicalize()
                        .ok()?
                        .join(plan.src.strip_prefix(ancestor).ok()?),
                )
            })
            .unwrap_or_else(|| plan.src.clone())
    } else {
        plan.src.clone()
    };
    if physical {
        // 大目录复制期间不持 SQLite 锁。
        move_folder(&plan.src, &plan.target)?;
    }
    let result = wiki.commit(&plan.target_str, || {
        let mut conn = db.0.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if get(&tx, id)?.path != old_path {
            return Err(AppError::coded(
                ErrorCode::ProjectPathConflict,
                old_path.as_ref(),
            ));
        }
        let project = update_path(&tx, id, &plan.target_str)?;
        crate::service::relocate_project(root, id, &service_src, &plan.target, || {
            tx.commit()?;
            Ok(project)
        })
    });
    if let Err(error) = &result {
        if physical {
            move_folder(&plan.target, &plan.src).map_err(|rollback| {
                AppError::coded(
                    ErrorCode::MoveRollbackFailed,
                    format!(
                        "{} → {}: {rollback} ({error})",
                        plan.target.display(),
                        old_path
                    ),
                )
            })?;
        }
    } else {
        for path in [&plan.src, &plan.target] {
            crate::commands::git::invalidate_status(&path.to_string_lossy());
            crate::commands::walk::invalidate(path);
        }
    }
    result
}
