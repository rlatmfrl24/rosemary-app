use crate::{DesktopState, access};
use rosemary_core::{
    ArchiveDeletionReceipt, BackupInfo, CatalogBrowsePage, CatalogBrowseQuery, RecoveryPage,
    RecoveryRecord, RecoverySummary,
};
use rosemary_core::{
    Catalog, CatalogEntry, CatalogPage, CatalogQuery, Library, NewArchiveDeletion, RetentionBatch,
    ReviewDecision, ReviewRecord, StorageSettings, ViewerLaunch, ViewerSettings,
};
use serde::Serialize;
use std::path::PathBuf;
use tauri_plugin_dialog::DialogExt;

#[derive(Serialize)]
pub struct RecoverySetup {
    roots: Vec<String>,
    recent: Vec<RecoverySummary>,
}
#[tauri::command]
pub async fn library_recovery_setup(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<RecoverySetup, String> {
    authorize(&window)?;
    core(state, |c| {
        let l = Library::new(c);
        Ok(RecoverySetup {
            roots: l.recovery_roots().map_err(|e| e.to_string())?,
            recent: l.recent_recovery().map_err(|e| e.to_string())?,
        })
    })
    .await
}
#[tauri::command]
pub async fn library_create_backup(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<BackupInfo, String> {
    authorize(&window)?;
    core(state, |c| {
        Library::new(c).create_backup().map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_prepare_recovery(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    backup: String,
    roots: Vec<String>,
) -> Result<RecoverySummary, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .prepare_recovery(
                &PathBuf::from(backup),
                &roots.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_recovery_page(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    offset: u32,
) -> Result<RecoveryPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .recovery_page(&id, offset, 50, true)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_choose_recovery_candidate(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    file_id: String,
    candidate_id: Option<String>,
) -> Result<RecoveryRecord, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .choose_recovery_candidate(&id, &file_id, candidate_id.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_open_recovery_candidate(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    file_id: String,
    candidate_id: String,
) -> Result<ViewerLaunch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .open_recovery_candidate(&id, &file_id, &candidate_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_apply_recovery(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
) -> Result<RecoverySummary, String> {
    authorize(&window)?;
    let cache = state.browse_cache.clone();
    core(state, move |c| {
        Library::new(c)
            .apply_recovery(&id)
            .inspect(|_| cache.clear())
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_offer_recovery_file(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    file_id: String,
    path: String,
) -> Result<RecoveryRecord, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .offer_recovery_file(&id, &file_id, &PathBuf::from(path))
            .map_err(|e| e.to_string())
    })
    .await
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryPathKind {
    Folder,
    Backup,
    Archive,
}
#[tauri::command]
pub async fn library_choose_recovery_path(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    kind: RecoveryPathKind,
) -> Result<Option<String>, String> {
    authorize(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let dialog = app.dialog().file();
        let selected = match kind {
            RecoveryPathKind::Folder => dialog
                .set_title("현재 압축 파일이 있는 폴더")
                .blocking_pick_folder(),
            RecoveryPathKind::Backup => dialog
                .set_title("복원할 Rosemary 카탈로그 백업")
                .add_filter("SQLite 백업", &["sqlite", "db"])
                .blocking_pick_file(),
            RecoveryPathKind::Archive => dialog
                .set_title("연결할 압축 파일")
                .add_filter("압축 파일", &["zip", "cbz", "rar", "cbr", "7z", "cb7"])
                .blocking_pick_file(),
        };
        selected
            .map(|p| {
                p.into_path()
                    .map(|p| p.to_string_lossy().into_owned())
                    .map_err(|e| e.to_string())
            })
            .transpose()
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn authorize(window: &tauri::WebviewWindow) -> Result<(), String> {
    if access::trusted_sender(window.label(), &window.url().map_err(|e| e.to_string())?) {
        Ok(())
    } else {
        Err("허용되지 않은 창입니다.".into())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSetup {
    queue: Vec<ReviewRecord>,
    storage: StorageSettings,
    recent: Vec<RetentionBatch>,
}
#[tauri::command]
pub async fn library_review_setup(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<ReviewSetup, String> {
    authorize(&window)?;
    core(state, |c| {
        let l = Library::new(c);
        Ok(ReviewSetup {
            queue: l.review_queue().map_err(|e| e.to_string())?,
            storage: l.storage_settings().map_err(|e| e.to_string())?,
            recent: l.recent_retention().map_err(|e| e.to_string())?,
        })
    })
    .await
}
#[tauri::command]
pub async fn library_save_review(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    decision: ReviewDecision,
) -> Result<ReviewRecord, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .save_review(&file_id, &decision)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_prepare_new_archive_deletion(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<NewArchiveDeletion, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .prepare_new_archive_deletion(&file_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_delete_new_archive(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    fingerprint: String,
) -> Result<ArchiveDeletionReceipt, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .delete_new_archive(&file_id, &fingerprint)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_set_storage(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    path: String,
) -> Result<StorageSettings, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .set_storage(&PathBuf::from(path))
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_choose_storage(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopState>,
) -> Result<Option<StorageSettings>, String> {
    authorize(&window)?;
    let path = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("관리 저장소 선택")
            .blocking_pick_folder()
            .map(|p| p.into_path().map_err(|e| e.to_string()))
            .transpose()
    })
    .await
    .map_err(|e| e.to_string())??;
    core(state, move |c| {
        path.map(|p| Library::new(c).set_storage(&p).map_err(|e| e.to_string()))
            .transpose()
    })
    .await
}
#[tauri::command]
pub async fn library_prepare_retention(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_ids: Vec<String>,
) -> Result<RetentionBatch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .prepare_retention(&file_ids)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_prepare_artist_retention(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<RetentionBatch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .prepare_artist_retention(&file_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn library_prepare_remaining_retention(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    revision: i64,
    hidden_file_ids: Vec<String>,
    displayed_file_ids: Option<Vec<String>>,
) -> Result<RetentionBatch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .prepare_displayed_retention(revision, &hidden_file_ids, displayed_file_ids.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_apply_retention(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    batch_id: String,
) -> Result<RetentionBatch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .apply_retention(&batch_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_retention_status(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    batch_id: String,
) -> Result<RetentionBatch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .retention_status(&batch_id)
            .map_err(|e| e.to_string())
    })
    .await
}
pub(crate) async fn core<T: Send + 'static>(
    state: tauri::State<'_, DesktopState>,
    f: impl FnOnce(Catalog) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let path = state.catalog_path.clone()?;
    tauri::async_runtime::spawn_blocking(move || f(Catalog::open(path).map_err(|e| e.to_string())?))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn library_viewer_settings(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<ViewerSettings, String> {
    authorize(&window)?;
    core(state, |c| {
        Library::new(c).viewer_settings().map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn catalog_query(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    query: CatalogQuery,
) -> Result<CatalogPage, String> {
    authorize(&window)?;
    core(state, move |c| c.query(&query).map_err(|e| e.to_string())).await
}
#[tauri::command]
pub async fn catalog_browse(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    query: CatalogBrowseQuery,
) -> Result<CatalogBrowsePage, String> {
    authorize(&window)?;
    let cache = state.browse_cache.clone();
    core(state, move |c| {
        c.browse(&query, &cache).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn catalog_detail(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<CatalogEntry, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.detail(&file_id).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_open_file(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<ViewerLaunch, String> {
    authorize(&window)?;
    core(state, move |c| {
        Library::new(c)
            .open_file(&file_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_archive_thumbnail(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<tauri::ipc::Response, String> {
    authorize(&window)?;
    let _work = state
        .thumbnail_work
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    core(state.clone(), move |c| {
        Library::new(c)
            .archive_thumbnail(&file_id)
            .map(|image| tauri::ipc::Response::new(image.unwrap_or_default()))
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn library_choose_viewer(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: tauri::State<'_, DesktopState>,
) -> Result<Option<ViewerSettings>, String> {
    authorize(&window)?;
    let path = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("반디뷰 실행 파일 선택")
            .add_filter("실행 파일", &["exe"])
            .blocking_pick_file()
            .map(|p| p.into_path().map_err(|e| e.to_string()))
            .transpose()
    })
    .await
    .map_err(|e| e.to_string())??;
    core(state, move |c| {
        path.map(|p| Library::new(c).set_viewer(&p).map_err(|e| e.to_string()))
            .transpose()
    })
    .await
}
