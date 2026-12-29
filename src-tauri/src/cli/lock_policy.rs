//! 按规范命令路径(空格分隔的 CLI 子命令名,如 `wiki generate`)选择写锁模式。
//! 不 match 尚不存在的 Commands variant,后续新命令只需在路径表登记。

use super::Commands;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LockMode {
    /// 整个业务执行期间持有 `cli-write.lock`(普通 JSON/DB 快写)。
    Exclusive,
    /// 只在短临界区发布 revision 意图,随后释放全局锁;依赖 SQLite 事务与业务自身锁。
    ShortTransactionOnly,
}

/// 已知的长 AI 生成命令路径(含后续 Worker 将补齐的路径)。
pub(crate) fn is_short_transaction_only_path(command_path: &str) -> bool {
    matches!(
        command_path.trim(),
        "wiki generate"
            | "wiki update"
            | "wiki regenerate-page"
            | "report generate"
            | "chat send"
            | "resource skill import"
    )
}

/// 供只需按路径分类的调用方与测试使用。
pub(crate) fn lock_mode_for_path(command_path: &str) -> LockMode {
    if is_short_transaction_only_path(command_path) {
        LockMode::ShortTransactionOnly
    } else {
        LockMode::Exclusive
    }
}

pub(super) fn lock_mode_for_command(command: &Commands) -> LockMode {
    let path = match command {
        super::Commands::Wiki(super::WikiCommands::Generate { .. }) => "wiki generate",
        super::Commands::Wiki(super::WikiCommands::Update { .. }) => "wiki update",
        super::Commands::Wiki(super::WikiCommands::RegeneratePage { .. }) => "wiki regenerate-page",
        super::Commands::Report(super::ReportCommands::Generate { .. }) => "report generate",
        super::Commands::Resource(super::resource_tool::ResourceCommands::Skill(
            super::resource_tool::SkillCommands::Import { .. },
        )) => "resource skill import",
        // 后续 `wiki regenerate-page` / `chat send` 落地时在此把新 variant 映射到对应路径,
        // 或直接复用上面的字符串常量;`lock_policy_for_path` 已支持这些路径。
        _ => return LockMode::Exclusive,
    };
    lock_mode_for_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_future_slow_ai_paths_use_short_transaction_only() {
        for path in [
            "wiki generate",
            "wiki update",
            "wiki regenerate-page",
            "report generate",
            "chat send",
            "resource skill import",
        ] {
            assert_eq!(lock_mode_for_path(path), LockMode::ShortTransactionOnly);
        }
        for path in ["tag create", "pin set", "wiki config-set", "chat list", ""] {
            assert_eq!(lock_mode_for_path(path), LockMode::Exclusive);
        }
    }
}
