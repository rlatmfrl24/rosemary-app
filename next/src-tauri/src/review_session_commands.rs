use crate::{
    DesktopState,
    commands::{authorize, core},
};
use rosemary_core::{
    DraftDecision, Library, ReviewDetail, ReviewExecution, ReviewPhase, ReviewSession,
};
#[tauri::command]
pub async fn review_session_start(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    expected_revision: i64,
    excluded_file_ids: Vec<String>,
    displayed_file_ids: Vec<String>,
    previous: Option<(String, i64)>,
) -> Result<ReviewSession, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_screened(
                expected_revision,
                &excluded_file_ids,
                &displayed_file_ids,
                previous
                    .as_ref()
                    .map(|(id, version)| (id.as_str(), *version)),
            )
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_session_active(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<Option<ReviewSession>, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_active()
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "Keep the flat Tauri invoke payload stable."
)]
pub async fn review_session_cursor(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
    phase: ReviewPhase,
    index: usize,
    candidate_id: Option<String>,
    page_index: usize,
    differences_only: bool,
) -> Result<ReviewSession, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_cursor(
                &id,
                version,
                phase,
                index,
                candidate_id.as_deref(),
                page_index,
                differences_only,
            )
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_session_detail(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
    candidate_id: String,
) -> Result<ReviewDetail, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_detail(&id, version, &candidate_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_session_decide(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
    candidate_id: String,
    evidence_token: String,
    decision: Option<DraftDecision>,
) -> Result<ReviewSession, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_decide(&id, version, &candidate_id, &evidence_token, decision)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_session_cancel(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_cancel(&id, version)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn prepare_review_execution(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    session_id: String,
    version: i64,
) -> Result<ReviewExecution, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .prepare_review_execution(&session_id, version)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn approve_review_execution(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    preview_id: String,
) -> Result<ReviewExecution, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .approve_review_execution(&preview_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn resume_review_execution(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    preview_id: String,
) -> Result<ReviewExecution, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .resume_review_execution(&preview_id)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_execution(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    preview_id: String,
) -> Result<ReviewExecution, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_execution(&preview_id)
            .map_err(|e| e.to_string())
    })
    .await
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screening {
    #[serde(flatten)]
    state: rosemary_core::review_screening::ReviewScreening,
    double_click_time_ms: u32,
}

#[tauri::command]
pub async fn review_screening(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<Screening, String> {
    authorize(&window)?;
    core(state, |catalog| {
        // Reads the user's Win32 setting. This call has no arguments or side effects.
        #[cfg(windows)]
        let double_click_time_ms =
            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
        #[cfg(not(windows))]
        let double_click_time_ms = 500;
        Ok(Screening {
            state: catalog.review_screening().map_err(|e| e.to_string())?,
            double_click_time_ms,
        })
    })
    .await
}
#[tauri::command]
pub async fn save_review_screening(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    excluded_file_ids: Vec<String>,
    page: u32,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |catalog| {
        catalog
            .save_review_screening(excluded_file_ids, page)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn review_session_refresh(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
) -> Result<ReviewSession, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_refresh(&id, version)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn review_session_acknowledge(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    id: String,
    version: i64,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |catalog| {
        Library::new(catalog)
            .review_session_acknowledge(&id, version)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn has_unfinished_review(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
) -> Result<bool, String> {
    authorize(&window)?;
    core(state, |catalog| {
        catalog
            .has_unfinished_review()
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub async fn save_review_screening_position(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    anchor_file_id: Option<String>,
    anchor_focused: bool,
    sort_order: rosemary_core::review_screening::ScreeningOrder,
) -> Result<(), String> {
    authorize(&window)?;
    core(state, move |catalog| {
        catalog
            .save_review_screening_position(anchor_file_id.as_deref(), anchor_focused, sort_order)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn set_review_artist_destination(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    file_id: String,
    enabled: bool,
) -> Result<Vec<String>, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        catalog
            .set_review_artist_destination(&file_id, enabled)
            .map_err(|e| e.to_string())
    })
    .await
}
