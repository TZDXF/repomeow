use serde::{Deserialize, Serialize};

use crate::commands::wiki;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateWikiRequest {
    pub(crate) run_id: String,
    pub(crate) project_path: String,
    pub(crate) project_name: String,
    pub(crate) language: String,
    pub(crate) concurrency: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegenerateWikiPageRequest {
    pub(crate) run_id: String,
    pub(crate) project_path: String,
    pub(crate) language: String,
    pub(crate) page: wiki::WikiOutlinePage,
    #[serde(default)]
    pub(crate) changed_files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWikiRequest {
    pub(crate) run_id: String,
    pub(crate) project_path: String,
    pub(crate) language: String,
    #[serde(default)]
    pub(crate) automatic: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegeneratedWikiPage {
    pub(crate) model: String,
    pub(crate) generator: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiUpdateEvent {
    pub(super) completed: usize,
    pub(super) total: usize,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiUpdateResult {
    pub(crate) updated_page_ids: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WikiGenerationEvent {
    Phase {
        phase: String,
    },
    Page {
        page: wiki::WikiOutlinePage,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        /// 该页生成耗时(毫秒,done 时上报)
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    Progress {
        page_id: String,
        content: String,
    },
    Retry {
        #[serde(skip_serializing_if = "Option::is_none")]
        page_id: Option<String>,
        attempt: usize,
        max_attempts: usize,
        delay_seconds: u64,
        reason: String,
    },
    Context {
        file_count: usize,
        tree_truncated: bool,
        has_readme: bool,
        manifest_count: usize,
    },
    ActivityBatch {
        activity_type: String,
        items: Vec<String>,
    },
}
