use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

const BACKGROUND_TASK_EVENT: &str = "background://task-progress";
static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TaskOutcome {
    Succeeded,
    Partial,
    Failed,
    Skipped,
    Unknown,
}

#[derive(Clone, Serialize)]
struct BackgroundTaskPayload<'a> {
    task_id: &'a str,
    kind: &'a str,
    label: &'a str,
    completed: usize,
    total: usize,
    status: &'a str,
    outcome: Option<TaskOutcome>,
    error_code: Option<&'static str>,
    delivery: Option<TaskOutcome>,
    project_id: Option<i64>,
}

/// finished 只表示离开作用域；未明确提交结果（如 panic）时不能推断成功。
/// 事件仅携带稳定错误码，不传播报告、仓库内容或渠道响应。
pub(crate) struct BackgroundTask {
    app: AppHandle,
    outcome: Option<TaskOutcome>,
    error_code: Option<&'static str>,
    delivery: Option<TaskOutcome>,
    task_id: String,
    kind: &'static str,
    label: String,
    completed: usize,
    total: usize,
    project_id: Option<i64>,
}

impl BackgroundTask {
    pub(crate) fn new(
        app: &AppHandle,
        kind: &'static str,
        label: impl Into<String>,
        total: usize,
    ) -> Self {
        Self::create(app, kind, label.into(), total, None)
    }

    /// 创建一个可从前端任务中心跳回项目详情的后台任务。
    pub(crate) fn new_for_project(
        app: &AppHandle,
        kind: &'static str,
        label: impl Into<String>,
        total: usize,
        project_id: i64,
    ) -> Self {
        Self::create(app, kind, label.into(), total, Some(project_id))
    }

    fn create(
        app: &AppHandle,
        kind: &'static str,
        label: String,
        total: usize,
        project_id: Option<i64>,
    ) -> Self {
        let task = Self {
            app: app.clone(),
            outcome: None,
            error_code: None,
            delivery: None,
            task_id: format!("{kind}-{}", NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed)),
            kind,
            label,
            completed: 0,
            total,
            project_id,
        };
        task.emit("running");
        task
    }

    pub(crate) fn id(&self) -> &str {
        &self.task_id
    }

    pub(crate) fn set_completed(&mut self, completed: usize) {
        self.completed = completed.min(self.total);
        self.emit("running");
    }

    pub(crate) fn finish(mut self, outcome: TaskOutcome, error_code: Option<&'static str>) {
        self.outcome = Some(outcome);
        self.error_code = error_code;
    }

    pub(crate) fn set_delivery(&mut self, delivery: Option<TaskOutcome>) {
        self.delivery = delivery;
    }

    fn emit(&self, status: &str) {
        let _ = self.app.emit(
            BACKGROUND_TASK_EVENT,
            BackgroundTaskPayload {
                task_id: &self.task_id,
                kind: self.kind,
                label: &self.label,
                completed: self.completed,
                total: self.total,
                status,
                outcome: self.outcome,
                error_code: self.error_code,
                delivery: self.delivery,
                project_id: self.project_id,
            },
        );
    }
}

impl Drop for BackgroundTask {
    fn drop(&mut self) {
        self.outcome.get_or_insert(TaskOutcome::Unknown);
        self.emit("finished");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_outcome_serialization_preserves_real_progress() {
        let payload = BackgroundTaskPayload {
            task_id: "report-1",
            kind: "report",
            label: "daily",
            completed: 2,
            total: 4,
            status: "finished",
            outcome: Some(TaskOutcome::Unknown),
            error_code: None,
            delivery: None,
            project_id: None,
        };
        let json = serde_json::to_value(payload).unwrap();
        assert_eq!(json["completed"], 2);
        assert_eq!(json["total"], 4);
        assert_eq!(json["outcome"], "unknown");
        assert!(json.get("error").is_none());
    }
}
