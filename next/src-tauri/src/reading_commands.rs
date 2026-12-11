use crate::{
    DesktopState,
    commands::{authorize, core},
    intake_commands::play_download_sound_if_enabled,
};
use rosemary_core::{
    Catalog, Intake, IntakeSettings, ReadingQueuePage, ReadingQueueQuery, ReviewFolderProgress,
};
use std::path::PathBuf;
use tauri::ipc::JavaScriptChannelId;

#[tauri::command]
pub async fn reading_queue(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    query: ReadingQueueQuery,
    scan_folder: Option<bool>,
    scan_progress: Option<JavaScriptChannelId>,
) -> Result<ReadingQueuePage, String> {
    authorize(&window)?;
    let path = state.catalog_path.clone()?;
    let cache = state.reading_cache.clone();
    let scan_progress =
        scan_progress.map(|id| id.channel_on::<_, ReviewFolderProgress>(window.as_ref().clone()));
    tauri::async_runtime::spawn_blocking(move || {
        query.validate().map_err(|e| e.to_string())?;
        let catalog = Catalog::open_existing(path).map_err(|e| e.to_string())?;
        let folder_warning = if scan_folder == Some(true) && query.offset == 0 {
            let legacy = std::env::var_os("ROSEMARY_LEGACY_PROFILE").map(PathBuf::from);
            let intake = Intake::new(catalog.clone());
            match intake.sync_review_folder_with_progress(legacy.as_deref(), |progress| {
                if let Some(channel) = &scan_progress {
                    let _ = channel.send(progress);
                }
            }) {
                Ok(report) => {
                    if report.download_queue_completed {
                        play_download_sound_if_enabled(&intake);
                    }
                    (report.unverified > 0).then(|| {
                        format!(
                            "신규 폴더에서 압축 파일 {}개를 검증하지 못했습니다.",
                            report.unverified
                        )
                    })
                }
                Err(e) => Some(format!("신규 폴더를 확인하지 못했습니다. {e}")),
            }
        } else {
            None
        };
        let mut page = cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .read(&catalog, &query)
            .map_err(|e| e.to_string())?;
        page.folder_warning = folder_warning;
        Ok(page)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reading_set_tag_preference(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    tag: String,
    preference: String,
) -> Result<IntakeSettings, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Intake::new(catalog)
            .set_tag_preference(&tag, &preference)
            .map_err(|e| e.to_string())
    })
    .await
}
