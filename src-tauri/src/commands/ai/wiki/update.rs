use super::*;

/// 增量更新的变更检测、受影响页面筛选、页面生成与 meta 推进全部在后端完成;
/// 生成始终使用内置 Agent,模型/思考强度从项目 Wiki 目录的 config.json 读取。
/// 自动更新不比较旧 Wiki 记录的生成器或模型,直接用当前项目配置重生成受影响
/// 页面;遇到旧 Wiki 或历史改写时仍静默跳过。手动更新遇到旧版三方 agent 后端
/// 生成的 Wiki(generator 不一致)时返回错误,由界面沿既有语义退化为整本重生成。
#[tauri::command]
pub async fn ai_update_wiki(
    app: AppHandle,
    db: State<'_, Db>,
    request: UpdateWikiRequest,
    on_event: Channel<WikiUpdateEvent>,
) -> AppResult<WikiUpdateResult> {
    let run = RegisteredRun::new(request.run_id.clone());
    let data_dir = crate::app_data_dir(&app)?;
    // 通知只在「后台自动更新真的改了页面」时发:手动更新是用户自己的操作,
    // CLI/headless(`cli_update_wiki`)也不推;项目关了自己的「Wiki 更新通知」同样不推
    let notify = request.automatic
        && crate::commands::notify::project_wiki_notify_enabled(&db, &request.project_path);
    let project_path = request.project_path.clone();
    let automatic = request.automatic;
    let result = update_wiki_at(&data_dir, &db, request, &run.id, &run.token, &|event| {
        let _ = on_event.send(event);
    })
    .await?;
    if !result.updated_page_ids.is_empty() {
        // Wiki 更新阶段 Hook:自动/手动增量更新只要有页面更新就触发
        let titles = updated_page_titles(&data_dir, &project_path, &result.updated_page_ids);
        let mut ctx = crate::commands::hook::runner::build_trigger_context(
            &app,
            &project_path,
            "wiki_update",
            if automatic { "automatic" } else { "manual" },
        );
        if ctx.project_id > 0 {
            ctx.work_dir = Some(crate::path_util::clean_str(&project_path));
            ctx.wiki_updated_pages = titles.clone();
            ctx.changed_files = Vec::new();
            crate::commands::hook::runner::spawn_stage_hooks_with_context(&app, ctx);
        }
        if notify {
            let project_name = project_name_at(&db, &project_path);
            // 通知是旁路:dispatch 内部已写投递记录与 stderr,失败不影响返回值
            crate::commands::notify::notify_wiki_update(&app, &project_name, &titles).await;
        }
    }
    Ok(result)
}

/// 项目名(供通知展示):优先取 projects 表,取不到退回路径末段
fn project_name_at(db: &Db, project_path: &str) -> String {
    let clean = crate::path_util::clean_str(project_path);
    let from_db = {
        let conn = db.0.lock().unwrap();
        conn.query_row(
            "SELECT name FROM projects WHERE archived_at IS NULL AND path = ?1",
            rusqlite::params![clean],
            |row| row.get::<_, String>(0),
        )
        .ok()
    };
    match from_db {
        Some(name) if !name.trim().is_empty() => name,
        _ => std::path::Path::new(&clean)
            .file_name()
            .map(|part| part.to_string_lossy().to_string())
            .filter(|part| !part.is_empty())
            .unwrap_or_else(|| clean.clone()),
    }
}

/// 把更新页 id 换成页面标题(读不到标题时退回 id),让通知可读
pub(crate) fn updated_page_titles(
    data_dir: &std::path::Path,
    project_path: &str,
    page_ids: &[String],
) -> Vec<String> {
    let titles: std::collections::HashMap<String, String> =
        wiki::load_wiki_at(data_dir, project_path)
            .map(|data| {
                data.meta
                    .outline
                    .into_iter()
                    .map(|page| (page.id, page.title))
                    .collect()
            })
            .unwrap_or_default();
    page_ids
        .iter()
        .map(|id| {
            titles
                .get(id)
                .filter(|title| !title.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| id.clone())
        })
        .collect()
}

/// CLI(headless)增量更新:同步等待所有受影响页面生成完成。
pub(crate) async fn cli_update_wiki(
    data_dir: &std::path::Path,
    db: &Db,
    request: UpdateWikiRequest,
) -> AppResult<WikiUpdateResult> {
    let run_id = request.run_id.clone();
    let token = CancellationToken::new();
    update_wiki_at(data_dir, db, request, &run_id, &token, &|_| {}).await
}

async fn update_wiki_at(
    data_dir: &std::path::Path,
    db: &Db,
    request: UpdateWikiRequest,
    run_id: &str,
    cancel: &CancellationToken,
    on_event: &(dyn Fn(WikiUpdateEvent) + Send + Sync),
) -> AppResult<WikiUpdateResult> {
    let _guard = wiki::operation_guard(&wiki::wiki_dir_at(data_dir, &request.project_path))?;
    let Some(data) = wiki::load_wiki_at(data_dir, &request.project_path) else {
        return Ok(WikiUpdateResult::default());
    };
    let config = wiki::load_wiki_config_at(data_dir, &request.project_path)?;
    let Some(from_sha) = data.meta.head_sha.clone() else {
        if request.automatic {
            return Ok(WikiUpdateResult::default());
        }
        return Err(AppError::coded(ErrorCode::GitCommandFailed, "no head sha"));
    };
    if should_reject_wiki_backend_change(
        data.meta.generator.as_deref(),
        "builtin",
        request.automatic,
    ) {
        return Err(AppError::coded(
            ErrorCode::AiRequestFailed,
            "generator mismatch",
        ));
    }
    let changed = match wiki::wiki_changed_files(request.project_path.clone(), from_sha) {
        Ok(changed) => changed,
        Err(_) if request.automatic => return Ok(WikiUpdateResult::default()),
        Err(error) => return Err(error),
    };
    let changed_set: HashSet<&str> = changed.files.iter().map(String::as_str).collect();
    let affected: Vec<_> = data
        .meta
        .outline
        .iter()
        .filter(|page| {
            page.relevant_files
                .iter()
                .any(|file| changed_set.contains(file.as_str()))
        })
        .cloned()
        .collect();
    let total = affected.len();
    on_event(WikiUpdateEvent {
        completed: 0,
        total,
    });

    let mut generated_model = data.meta.model.clone();
    let mut generated_generator = data.meta.generator.clone();
    if !affected.is_empty() {
        generated_generator = Some("builtin".into());
        for (index, page) in affected.iter().enumerate() {
            generated_model = generate_builtin_page_to_disk(
                data_dir,
                db,
                run_id,
                &request.project_path,
                page,
                &request.language,
                &changed.files,
                config.model.as_deref(),
                config.thinking.as_deref(),
                cancel,
                Arc::new(|_| {}),
                Arc::new(|_| {}),
                Arc::new(|_| {}),
            )
            .await?;
            on_event(WikiUpdateEvent {
                completed: index + 1,
                total,
            });
        }
    }

    if let Some(head_sha) = changed.head_sha {
        wiki::save_wiki_meta_at(
            data_dir,
            &request.project_path,
            wiki::WikiMeta {
                head_sha: Some(head_sha),
                model: generated_model,
                generator: generated_generator,
                ..data.meta
            },
            Some(wiki::WikiCommitKind::Update),
        )?;
    }
    Ok(WikiUpdateResult {
        updated_page_ids: affected.into_iter().map(|page| page.id).collect(),
    })
}
