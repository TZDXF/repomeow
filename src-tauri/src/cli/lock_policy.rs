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

/// 已知的长 AI 生成 / 长任务命令路径。
pub(crate) fn is_short_transaction_only_path(command_path: &str) -> bool {
    matches!(
        command_path.trim(),
        "wiki generate"
            | "wiki update"
            | "wiki regenerate-page"
            | "report generate"
            | "report schedule-run"
            // history-create / history-update --notify 落库后即提交短事务并释放连接锁，
            // 随后可能发数秒 HTTP webhook:绝不持有 cli-write.lock 跨 HTTP 等待。
            | "report history-create"
            | "report history-update"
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
        super::Commands::Report(super::ReportCommands::ScheduleRun { .. }) => "report schedule-run",
        super::Commands::Report(super::ReportCommands::HistoryCreate { .. }) => {
            "report history-create"
        }
        super::Commands::Report(super::ReportCommands::HistoryUpdate { .. }) => {
            "report history-update"
        }
        super::Commands::Resource(super::resource_tool::ResourceCommands::Skill(
            super::resource_tool::SkillCommands::Import { .. },
        )) => "resource skill import",
        super::Commands::Chat(super::ChatCommands::Send { .. }) => "chat send",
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
            "report schedule-run",
            "report history-create",
            "report history-update",
            "chat send",
            "resource skill import",
        ] {
            assert_eq!(lock_mode_for_path(path), LockMode::ShortTransactionOnly);
        }
        for path in [
            "tag create",
            "pin set",
            "wiki config-set",
            "chat list",
            "report schedule-set",
            "report schedule-delete",
            "",
        ] {
            assert_eq!(lock_mode_for_path(path), LockMode::Exclusive);
        }
    }

    #[test]
    fn slow_commands_map_to_short_transaction_only_by_variant() {
        let cli = |args: &[&str]| {
            <super::super::Cli as clap::Parser>::try_parse_from(
                std::iter::once("repomeow-cli").chain(args.iter().copied()),
            )
            .unwrap()
            .command
        };
        for args in [
            &["wiki", "generate", "-p", "/tmp/p"][..],
            &["wiki", "update", "-p", "/tmp/p"],
            &[
                "wiki",
                "regenerate-page",
                "-p",
                "/tmp/p",
                "--page-id",
                "overview",
            ],
            &[
                "report",
                "generate",
                "-p",
                "/tmp/p",
                "--period-type",
                "daily",
            ],
            &["report", "schedule-run", "--id", "s1"],
            &[
                "report",
                "history-create",
                "-p",
                "/tmp/p",
                "--period-type",
                "daily",
                "--content",
                "body",
            ],
            &["report", "history-update", "--id", "1", "--content", "body"],
            &["chat", "send", "-p", "/tmp/p", "--message", "hi"],
        ] {
            let command = cli(args);
            assert_eq!(
                lock_mode_for_command(&command),
                LockMode::ShortTransactionOnly,
                "slow command {args:?} must be ShortTransactionOnly"
            );
        }
        for args in [
            &["report", "schedule-set", "--content", "{}"][..],
            &["report", "schedule-delete", "--id", "s1"],
        ] {
            let command = cli(args);
            assert_eq!(lock_mode_for_command(&command), LockMode::Exclusive);
        }
    }
}
