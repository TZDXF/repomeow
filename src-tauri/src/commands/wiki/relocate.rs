use std::fs;
use std::path::{Path, PathBuf};

use super::{operation_guard, storage::META_FILE, wiki_dir_at};
use crate::error::{AppError, AppResult, ErrorCode};

/// 在移动项目之前取得新旧两把写锁，直到数据库和服务注册表都已提交。
pub(crate) struct WikiMove {
    _source_lock: fs::File,
    _target_lock: Option<fs::File>,
    source: PathBuf,
    target: PathBuf,
}

impl WikiMove {
    pub(crate) fn prepare(root: &Path, old: &str, new: &str) -> AppResult<Self> {
        let source = wiki_dir_at(root, old);
        let target = wiki_dir_at(root, new);
        let source_lock = operation_guard(&source)?;
        // 带点的同名项目可能共用同一 writer.lock。
        let target_lock = (source.with_extension("writer.lock")
            != target.with_extension("writer.lock"))
        .then(|| operation_guard(&target))
        .transpose()?;
        for dir in [&source, &target] {
            if dir.is_symlink() || (dir.try_exists()? && !dir.is_dir()) {
                return Err(AppError::coded(
                    ErrorCode::MoveWikiConflict,
                    dir.display().to_string(),
                ));
            }
        }
        if source != target && source.try_exists()? && target.try_exists()? {
            return Err(AppError::coded(
                ErrorCode::MoveWikiConflict,
                target.display().to_string(),
            ));
        }
        Ok(Self {
            _source_lock: source_lock,
            _target_lock: target_lock,
            source,
            target,
        })
    }

    pub(crate) fn commit<T>(
        &self,
        new_path: &str,
        finish: impl FnOnce() -> AppResult<T>,
    ) -> AppResult<T> {
        if self.source == self.target || !self.source.try_exists()? {
            return finish();
        }
        let meta = self.source.join(META_FILE);
        if meta.is_symlink() {
            return Err(AppError::coded(
                ErrorCode::MoveWikiConflict,
                meta.display().to_string(),
            ));
        }
        // 不经 save_meta_in：保留未知字段、生成时间、快照和增量基线。
        let update = if meta.try_exists()? {
            let original = fs::read(&meta)?;
            let mut value: serde_json::Value =
                serde_json::from_slice(&original).map_err(std::io::Error::other)?;
            let object = value
                .as_object_mut()
                .ok_or_else(|| std::io::Error::other("Invalid Wiki metadata"))?;
            object.insert("projectPath".into(), new_path.into());
            Some((
                original,
                serde_json::to_vec_pretty(&value).map_err(std::io::Error::other)?,
            ))
        } else {
            None
        };
        fs::rename(&self.source, &self.target)?;
        let new_meta = self.target.join(META_FILE);
        let result = (|| {
            if let Some((_, updated)) = &update {
                crate::data_sync::atomic_write(&new_meta, updated)?;
            }
            finish()
        })();
        if let Err(error) = &result {
            let restored = fs::rename(&self.target, &self.source).and_then(|()| {
                if let Some((original, _)) = &update {
                    crate::data_sync::atomic_write(&meta, original)?;
                }
                Ok(())
            });
            if let Err(rollback) = restored {
                return Err(AppError::coded(
                    ErrorCode::MoveRollbackFailed,
                    format!(
                        "{} → {}: {rollback} ({error})",
                        self.target.display(),
                        self.source.display()
                    ),
                ));
            }
        }
        result
    }
}
