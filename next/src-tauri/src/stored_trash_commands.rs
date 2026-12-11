use crate::{
    DesktopState,
    commands::{authorize, core},
};
use rosemary_core::{
    ArchiveDeletionReceipt, Catalog, Library, NewArchiveDeletion, StoredArchiveAction,
    StoredTrashPage,
};
use std::{path::PathBuf, time::Duration};
use tauri::Emitter;

#[tauri::command]
pub async fn stored_trash_list(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    offset: u32,
) -> Result<StoredTrashPage, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .stored_trash_page(offset)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub async fn stored_trash_prepare(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    action: StoredArchiveAction,
) -> Result<NewArchiveDeletion, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .prepare_stored_archive(&file_id, action)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub async fn stored_trash_apply(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    action: StoredArchiveAction,
    fingerprint: String,
) -> Result<ArchiveDeletionReceipt, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .apply_stored_archive(&file_id, action, &fingerprint)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub async fn stored_trash_restore(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    operation_id: String,
) -> Result<ArchiveDeletionReceipt, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .restore_stored_archive(&file_id, &operation_id)
            .map_err(|error| error.to_string())
    })
    .await
}

pub(crate) fn start_maintenance(app: tauri::AppHandle, path: PathBuf) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let catalog_path = path.clone();
            let outcome = tauri::async_runtime::spawn_blocking(move || {
                Library::new(Catalog::open_existing(catalog_path)?).maintain_stored_trash()
            })
            .await;
            match outcome {
                Ok(Ok(n)) if n > 0 => {
                    let _ = app.emit("stored-trash-changed", ());
                }
                Ok(Err(error)) => eprintln!("휴지통 확인 오류: {error}"),
                Err(error) => eprintln!("휴지통 확인 중단: {error}"),
                _ => {}
            }
        }
    });
}
