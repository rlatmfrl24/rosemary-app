#![cfg_attr(
    all(windows, any(not(debug_assertions), feature = "custom-protocol")),
    windows_subsystem = "windows"
)]

mod access;
mod commands;
mod curation_commands;
mod download_audio;
mod intake_commands;
mod personal_commands;
mod reading_commands;
mod review_session_commands;
mod stored_trash_commands;

use rosemary_core::{
    Catalog, CatalogBrowseCache, CatalogOverview, Library, ReadingQueueCache, data_directory,
};
use serde::Serialize;
use std::{
    env,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::Manager;

struct DesktopState {
    catalog_path: Result<PathBuf, String>,
    browse_cache: Arc<CatalogBrowseCache>,
    reading_cache: Arc<Mutex<ReadingQueueCache>>,
    intake_work: intake_commands::IntakeWork,
    thumbnail_work: tokio::sync::Semaphore,
    duplicate_scan_work: tokio::sync::Semaphore,
    trash_maintenance: AtomicBool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DesktopOverview {
    path: String,
    catalog: CatalogOverview,
    deletion_error: Option<String>,
}

#[tauri::command]
async fn catalog_overview(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<DesktopOverview, String> {
    if !access::trusted_sender(
        window.label(),
        &window.url().map_err(|error| error.to_string())?,
    ) {
        return Err("카탈로그 호출이 허용되지 않은 창입니다.".into());
    }
    let path = state.catalog_path.clone()?;
    let maintenance_path = path.clone();
    let overview =
        tauri::async_runtime::spawn_blocking(move || -> Result<DesktopOverview, String> {
            let catalog = Catalog::open(&path).map_err(|error| error.to_string())?;
            let deletion_error = Library::new(catalog.clone())
                .reconcile_new_archive_deletions()
                .err()
                .map(|error| error.to_string());
            Ok(DesktopOverview {
                path: path.to_string_lossy().into_owned(),
                catalog: catalog.overview().map_err(|error| error.to_string())?,
                deletion_error,
            })
        })
        .await
        .map_err(|error| error.to_string())??;
    if !state.trash_maintenance.swap(true, Ordering::AcqRel) {
        stored_trash_commands::start_maintenance(window.app_handle().clone(), maintenance_path);
    }
    Ok(overview)
}

fn main() {
    let mut context = tauri::generate_context!();
    if env::args_os().any(|argument| argument == "--background") {
        for window in &mut context.config_mut().app.windows {
            window.visible = false;
            window.focus = false;
        }
    }
    if env::args_os().any(|argument| argument == "--review-revisions") {
        for window in &mut context.config_mut().app.windows {
            if window.label == "main" {
                window.url = tauri::WebviewUrl::App("index.html#review-revisions".into());
            }
        }
    }
    let data_override = env::var_os("ROSEMARY_DATA_DIR").map(PathBuf::from);
    let development_profile = !cfg!(feature = "custom-protocol") && data_override.is_none();
    let catalog_path = data_directory(data_override)
        .map(|directory| {
            if development_profile {
                directory.join("development").join("catalog.sqlite")
            } else {
                directory.join("catalog.sqlite")
            }
        })
        .map_err(|error| error.to_string());
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(DesktopState {
            catalog_path,
            browse_cache: Default::default(),
            reading_cache: Default::default(),
            intake_work: Default::default(),
            thumbnail_work: tokio::sync::Semaphore::new(4),
            duplicate_scan_work: tokio::sync::Semaphore::new(1),
            trash_maintenance: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            catalog_overview,
            personal_commands::personal_state,
            personal_commands::personal_favorite,
            personal_commands::personal_artists,
            personal_commands::creator_directory,
            personal_commands::creator_shelf,
            personal_commands::creator_series_books,
            personal_commands::creator_follow,
            personal_commands::personal_follow,
            personal_commands::personal_random,
            personal_commands::personal_random_current,
            personal_commands::personal_random_complete,
            personal_commands::personal_random_scores,
            personal_commands::personal_random_samples,
            reading_commands::reading_queue,
            reading_commands::reading_set_tag_preference,
            curation_commands::curation_refresh,
            curation_commands::curation_quick_files,
            curation_commands::curation_quick_queue,
            curation_commands::curation_held_revisions,
            curation_commands::curation_duplicate_scan,
            curation_commands::curation_quick_preview,
            review_session_commands::review_screening,
            review_session_commands::set_review_artist_destination,
            review_session_commands::has_unfinished_review,
            review_session_commands::save_review_screening,
            review_session_commands::save_review_screening_position,
            review_session_commands::review_session_start,
            review_session_commands::review_session_active,
            review_session_commands::review_session_cursor,
            review_session_commands::review_session_detail,
            review_session_commands::review_session_decide,
            review_session_commands::review_session_refresh,
            review_session_commands::review_session_cancel,
            review_session_commands::review_session_acknowledge,
            review_session_commands::prepare_review_execution,
            review_session_commands::approve_review_execution,
            review_session_commands::resume_review_execution,
            review_session_commands::review_execution,
            curation_commands::curation_quick_approve,
            curation_commands::curation_quick_resume,
            curation_commands::curation_quick_stop,
            curation_commands::curation_quick_page_preview,
            curation_commands::curation_relations,
            curation_commands::curation_organization,
            curation_commands::curation_incoming,
            curation_commands::curation_groups,
            curation_commands::curation_series_shelves,
            curation_commands::curation_series_candidates,
            curation_commands::curation_approve_series_candidate,
            curation_commands::curation_alias,
            curation_commands::curation_artists,
            curation_commands::curation_series,
            curation_commands::curation_membership,
            curation_commands::curation_compare,
            curation_commands::curation_propose,
            curation_commands::curation_decide,
            curation_commands::curation_accept,
            intake_commands::intake_status,
            intake_commands::intake_dismiss,
            intake_commands::intake_dispatch_item,
            intake_commands::intake_configure,
            intake_commands::intake_download_sound,
            intake_commands::intake_download_sound_options,
            intake_commands::intake_preview_download_sound,
            intake_commands::intake_prepare_collection,
            intake_commands::intake_step,
            intake_commands::intake_begin_work,
            intake_commands::intake_stop_work,
            intake_commands::intake_connect,
            intake_commands::intake_choose_path,
            commands::library_viewer_settings,
            commands::catalog_query,
            commands::catalog_browse,
            commands::catalog_detail,
            commands::library_open_file,
            commands::library_archive_thumbnail,
            commands::library_choose_viewer,
            commands::library_review_setup,
            commands::library_save_review,
            commands::library_prepare_new_archive_deletion,
            commands::library_delete_new_archive,
            stored_trash_commands::stored_trash_list,
            stored_trash_commands::stored_trash_prepare,
            stored_trash_commands::stored_trash_apply,
            stored_trash_commands::stored_trash_restore,
            commands::library_set_storage,
            commands::library_choose_storage,
            commands::library_prepare_retention,
            commands::library_prepare_artist_retention,
            commands::library_prepare_remaining_retention,
            commands::library_apply_retention,
            commands::library_retention_status,
            commands::library_recovery_setup,
            commands::library_create_backup,
            commands::library_prepare_recovery,
            commands::library_recovery_page,
            commands::library_choose_recovery_candidate,
            commands::library_open_recovery_candidate,
            commands::library_apply_recovery,
            commands::library_choose_recovery_path,
            commands::library_offer_recovery_file
        ])
        .run(context)
        .expect("Rosemary 창을 시작하지 못했습니다.");
}
