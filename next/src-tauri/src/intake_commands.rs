use crate::{
    DesktopState,
    commands::{authorize, core},
    download_audio,
};
use rosemary_core::{DownloadSoundOptions, Intake, IntakeList, IntakeSettingsUpdate, IntakeStatus};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub(crate) struct IntakeWork {
    sequence: AtomicU64,
    stopped_through: Arc<AtomicU64>,
}

impl IntakeWork {
    fn validate(&self, operation: u64) -> Result<(), String> {
        if operation == 0 || operation > self.sequence.load(Ordering::Acquire) {
            return Err("수집 작업 번호를 확인하지 못했습니다.".into());
        }
        Ok(())
    }

    fn stop_check(&self, operation: u64) -> Result<impl Fn() -> bool + use<>, String> {
        self.validate(operation)?;
        let stopped = Arc::clone(&self.stopped_through);
        Ok(move || stopped.load(Ordering::Acquire) >= operation)
    }
}

#[tauri::command]
pub async fn intake_begin_work(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    cycle: Option<bool>,
) -> Result<u64, String> {
    authorize(&window)?;
    let operation = state.intake_work.sequence.fetch_add(1, Ordering::AcqRel) + 1;
    if cycle.unwrap_or_default() {
        core(state, |c| {
            Intake::for_work_queue(c)
                .begin_cycle()
                .map_err(|e| e.to_string())
        })
        .await?;
    }
    Ok(operation)
}

#[tauri::command]
pub fn intake_stop_work(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    operation: u64,
) -> Result<(), String> {
    authorize(&window)?;
    state.intake_work.validate(operation)?;
    state
        .intake_work
        .stopped_through
        .fetch_max(operation, Ordering::AcqRel);
    Ok(())
}

#[tauri::command]
pub async fn intake_status(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    offset: u32,
    list: Option<IntakeList>,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    core(state, move |c| {
        Intake::for_work_queue(c)
            .with_list(list.unwrap_or_default())
            .status(offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn intake_dismiss(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    key: String,
    offset: u32,
    list: Option<IntakeList>,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    core(state, move |c| {
        Intake::for_work_queue(c)
            .with_list(list.unwrap_or_default())
            .dismiss(&key, offset)
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn intake_configure(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    update: IntakeSettingsUpdate,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    core(state, move |c| {
        Intake::for_work_queue(c)
            .configure_section(update)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn intake_download_sound(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    enabled: Option<bool>,
) -> Result<bool, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        let intake = Intake::new(catalog);
        match enabled {
            Some(enabled) => intake.set_download_sound_enabled(enabled),
            None => intake.download_sound_enabled(),
        }
        .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn intake_download_sound_options(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    options: Option<DownloadSoundOptions>,
) -> Result<DownloadSoundOptions, String> {
    authorize(&window)?;
    core(state, move |catalog| {
        let intake = Intake::new(catalog);
        match options {
            Some(options) => intake.set_download_sound_options(options),
            None => intake.download_sound_options(),
        }
        .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn intake_preview_download_sound(
    window: tauri::WebviewWindow,
    options: DownloadSoundOptions,
) -> Result<(), String> {
    authorize(&window)?;
    options.validate().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || download_audio::play(options))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) fn play_download_sound_if_enabled(intake: &Intake) {
    if intake.download_sound_enabled().unwrap_or(false)
        && let Ok(options) = intake.download_sound_options()
        && options.volume > 0
    {
        let _ = download_audio::play(options);
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntakeAction {
    Launch,
    Prepare,
    Finish,
    Start,
    Crawl,
    Dispatch,
    Sync,
}
#[tauri::command]
pub async fn intake_prepare_collection(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    operation: u64,
    allow_launch: bool,
) -> Result<Option<IntakeStatus>, String> {
    authorize(&window)?;
    let stopped = state.intake_work.stop_check(operation)?;
    core(state, move |c| {
        Intake::for_work_queue(c)
            .with_stop_check(stopped)
            .prepare_collection_downloader(allow_launch)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn intake_step(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    action: IntakeAction,
    operation: u64,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    let stopped = state.intake_work.stop_check(operation)?;
    core(state, move |c| {
        let i = Intake::for_work_queue(c).with_stop_check(stopped);
        match action {
            IntakeAction::Launch => i.launch_downloader(),
            IntakeAction::Prepare => i.prepare_downloader(),
            IntakeAction::Finish => i.finish_cycle(),
            IntakeAction::Start => i.start(),
            IntakeAction::Crawl => i.crawl_step(),
            IntakeAction::Dispatch => i.dispatch_next(),
            IntakeAction::Sync => {
                i.sync_downloads_with_completion(|| play_download_sound_if_enabled(&i))
            }
        }
        .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn intake_connect(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    key: String,
    path: String,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    core(state, move |c| {
        let intake = Intake::for_work_queue(c);
        intake
            .connect_archive_with_completion(&key, std::path::Path::new(&path), || {
                play_download_sound_if_enabled(&intake)
            })
            .map_err(|e| e.to_string())
    })
    .await
}
#[tauri::command]
pub async fn intake_choose_path(
    window: tauri::WebviewWindow,
    archive: bool,
) -> Result<Option<String>, String> {
    authorize(&window)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let dialog = window.dialog().file().set_title(if archive {
        "완료한 압축 파일 선택"
    } else {
        "다운로드 폴더 선택"
    });
    if archive {
        dialog
            .add_filter("압축 파일", &["zip", "cbz"])
            .pick_file(move |p| {
                let _ = tx.send(p);
            });
    } else {
        dialog.pick_folder(move |p| {
            let _ = tx.send(p);
        });
    }
    tauri::async_runtime::spawn_blocking(move || {
        rx.recv()
            .map_err(|e| e.to_string())?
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

#[tauri::command]
pub async fn intake_dispatch_item(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, DesktopState>,
    key: String,
    operation: u64,
) -> Result<IntakeStatus, String> {
    authorize(&window)?;
    let stopped = state.intake_work.stop_check(operation)?;
    core(state, move |c| {
        Intake::for_work_queue(c)
            .with_stop_check(stopped)
            .dispatch_item(&key)
            .map_err(|e| e.to_string())
    })
    .await
}
