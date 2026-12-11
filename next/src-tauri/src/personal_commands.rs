use crate::{
    DesktopState,
    commands::{authorize, core},
};
use rosemary_core::{
    FollowedArtistShelf, Library, PersonalState, RandomReviewPage, RandomReviewScores,
};
#[tauri::command]
pub async fn creator_directory(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<Vec<rosemary_core::CreatorEntry>, String> {
    authorize(&window)?;
    core(state, |c| c.creator_directory().map_err(|e| e.to_string())).await
}
#[tauri::command]
pub async fn creator_shelf(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    kind: rosemary_core::CreatorKind,
    key: String,
    offset: usize,
) -> Result<rosemary_core::CreatorShelf, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.creator_shelf(kind, &key, offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn creator_series_books(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    offset: usize,
) -> Result<rosemary_core::CreatorBookPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.creator_series_books(&id, offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn creator_follow(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    kind: rosemary_core::CreatorKind,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |c| {
        c.follow_creator(kind, &name, enabled)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn personal_state(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<PersonalState, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.personal_state(&file_id).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn personal_favorite(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    enabled: bool,
) -> Result<PersonalState, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.set_favorite(&file_id, enabled).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn personal_artists(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<Vec<FollowedArtistShelf>, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.followed_artist_shelves().map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn personal_follow(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    name: String,
    enabled: bool,
) -> Result<Vec<rosemary_core::FollowedArtist>, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.follow_artist(&name, enabled).map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn personal_random(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    previous_work_id: Option<String>,
) -> Result<RandomReviewPage, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.random_review(previous_work_id.as_slice())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn personal_random_current(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<Option<RandomReviewPage>, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.current_random_review(&file_id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn personal_random_complete(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |c| {
        c.complete_random_review(&file_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn personal_random_scores(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
) -> Result<RandomReviewScores, String> {
    authorize(&window)?;
    core(state, move |c| {
        c.random_review_scores(&file_id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn personal_random_samples(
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
        let samples = Library::new(c)
            .archive_review_samples(&file_id)
            .map_err(|e| e.to_string())?;
        // Each record contains the 1-based page number, PNG byte length, and PNG bytes.
        let mut response = Vec::new();
        for (page, png) in samples {
            response.extend_from_slice(&page.to_le_bytes());
            response.extend_from_slice(&(png.len() as u32).to_le_bytes());
            response.extend(png);
        }
        Ok(tauri::ipc::Response::new(response))
    })
    .await
}
