use crate::{
    DesktopState,
    commands::{authorize, core},
};
use rosemary_core::{
    BookOrganization, CurationSummary, DuplicateScanProgress, DuplicateScanReport, GroupPage,
    IncomingRelation, Library, QuickAction, QuickCandidate, QuickCandidatePage, QuickKind,
    QuickPreview, QuickResult, QuickState, Relation, RelationDecision, RelationKind, RelationPage,
    SeriesCandidates, SeriesShelfFilter, SeriesShelfPage, ShelfGroup,
};
use std::time::{Duration, Instant};
use tauri::ipc::JavaScriptChannelId;

#[tauri::command]
pub async fn curation_quick_files(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    files: Vec<String>,
) -> Result<Vec<QuickCandidate>, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.quick_for_files(&files).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_quick_queue(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    kind: QuickKind,
    filter: QuickState,
    offset: u32,
) -> Result<QuickCandidatePage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.quick_queue(kind, filter, offset)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_duplicate_scan(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    progress: JavaScriptChannelId,
) -> Result<DuplicateScanReport, String> {
    authorize(&window)?;
    let _permit = state
        .duplicate_scan_work
        .try_acquire()
        .map_err(|_| "파일 해시 검사가 이미 진행 중입니다.".to_owned())?;
    let progress = progress.channel_on::<_, DuplicateScanProgress>(window.as_ref().clone());
    core(state.clone(), move |catalog| {
        let mut next_update = Instant::now();
        Library::new(catalog)
            .scan_duplicate_hashes(|step| {
                let now = Instant::now();
                if step.completed == step.total || now >= next_update {
                    let _ = progress.send(step);
                    next_update = now + Duration::from_millis(100);
                }
            })
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_held_revisions(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<Option<rosemary_core::HeldRevisionReport>, String> {
    authorize(&window)?;
    core(state, |catalog| {
        Library::new(catalog)
            .held_revisions()
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Keep the flat Tauri invoke payload stable."
)]
pub async fn curation_quick_preview(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    kind: QuickKind,
    anchor: String,
    held: Option<rosemary_core::HeldRevisionSource>,
    eligible_file_ids: Option<Vec<String>>,
    series_members: Option<Vec<String>>,
) -> Result<QuickPreview, String> {
    authorize(&window)?;
    let _permit = state
        .thumbnail_work
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    core(state.clone(), move |c| {
        Library::new(c)
            .quick_review_preview(
                &id,
                kind,
                &anchor,
                held.as_ref(),
                eligible_file_ids.as_deref(),
                series_members.as_deref(),
            )
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_quick_approve(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    token: String,
    action: QuickAction,
) -> Result<QuickResult, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .quick_approve(&id, &token, action)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_quick_resume(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
) -> Result<QuickResult, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c).quick_resume(&id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_quick_stop(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
) -> Result<QuickResult, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c).quick_stop(&id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_quick_page_preview(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    number: u32,
) -> Result<tauri::ipc::Response, String> {
    authorize(&window)?;
    if number == 0 || number > 5000 || file_id.is_empty() || file_id.len() > 128 {
        return Err("작품과 페이지를 다시 선택해주세요.".into());
    }
    let _permit = state
        .thumbnail_work
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    core(state.clone(), move |c| {
        Library::new(c)
            .quick_page_preview(&file_id, number)
            .map(|image| tauri::ipc::Response::new(image.unwrap_or_default()))
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_refresh(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<CurationSummary, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.refresh_curation().map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_relations(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    filter: String,
    kind: Option<RelationKind>,
    offset: u32,
) -> Result<RelationPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.relation_page_by_kind(&filter, kind, offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_organization(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<BookOrganization, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.book_organization(&file_id).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_incoming(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    source_key: String,
) -> Result<Vec<IncomingRelation>, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.incoming_relations(&source_key).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_groups(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    kind: String,
    query: String,
    offset: u32,
) -> Result<GroupPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.group_page(&kind, &query, offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_series_shelves(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    query: String,
    offset: u32,
    filter: Option<SeriesShelfFilter>,
) -> Result<SeriesShelfPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.filtered_series_shelves(&query, offset, filter.unwrap_or_default())
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_series_candidates(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<SeriesCandidates, String> {
    authorize(&window)?;
    core(state, |c| c.series_candidates().map_err(|e| e.to_string())).await
}
#[tauri::command]
pub async fn curation_approve_series_candidate(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    candidate_id: String,
) -> Result<ShelfGroup, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.approve_series_candidate(&candidate_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_alias(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    from: String,
    to: Option<String>,
) -> Result<CurationSummary, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.set_artist_alias(&from, to.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_artists(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    names: Option<Vec<String>>,
) -> Result<CurationSummary, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.set_book_artists(&file_id, names)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_series(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: Option<String>,
    name: String,
    file_id: Option<String>,
    position: Option<u32>,
) -> Result<ShelfGroup, String> {
    authorize(&window)?;
    core(state, move |c| {
        match (id.as_deref(), file_id.as_deref()) {
            (None, Some(file)) => c.create_series_for_book(&name, file, position),
            (id, None) if position.is_none() => c.save_series(id, &name),
            _ => return Err("시리즈와 편입할 작품을 확인해주세요.".to_owned()),
        }
        .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_membership(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    series_id: String,
    position: Option<u32>,
    remove: bool,
) -> Result<CurationSummary, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.assign_series(&file_id, &series_id, position, remove)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_compare(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    left: String,
    right: String,
) -> Result<Relation, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .compare_files(&left, &right)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_decide(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
    decision: RelationDecision,
) -> Result<Relation, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .decide_relation(&id, version, &decision)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn curation_accept(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    items: Vec<(String, i64)>,
) -> Result<Vec<Relation>, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .accept_relations(&items)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn curation_propose(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    left: String,
    right: String,
) -> Result<Relation, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.propose_relation(&left, &right).map_err(|e| e.to_string())
    })
    .await
}
