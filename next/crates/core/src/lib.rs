mod archive;
mod archive_artist;
mod archive_delete;
mod archive_trash;
mod catalog;
mod catalog_browse;
mod creator_shelves;
mod curation;
mod curation_index;
mod database;
mod duplicate_scan;
mod intake;
mod intake_catalog;
mod intake_download;
mod intake_folder;
mod intake_http;
mod intake_output;
mod legacy_import;
mod legacy_preferences;
mod library;
mod mutation;
mod organizer;
mod paths;
mod personal;
mod query;
mod quick_curation;
mod quick_diff;
mod quick_series;
mod random_review;
mod reading_order;
mod reading_queue;
mod reading_signals;
mod recovery;
mod relationships;
mod retention;
mod review;
mod review_execution;
pub mod review_screening;
mod review_session;
mod review_tags;
mod series_candidates;
mod shelves;
mod thumbnail_cache;
mod transfer;

pub use archive_delete::{ArchiveDeletionReceipt, NewArchiveDeletion};
pub use archive_trash::{StoredArchiveAction, StoredTrashItem, StoredTrashPage};
pub use catalog::{Catalog, CatalogOverview};
pub use catalog_browse::{
    CatalogBrowseCache, CatalogBrowseItem, CatalogBrowseOrder, CatalogBrowsePage,
    CatalogBrowseQuery,
};
pub use creator_shelves::{
    CreatorBookPage, CreatorEntry, CreatorKind, CreatorPlacement, CreatorShelf,
};
pub use curation::{
    BookOrganization, CurationSummary, EditionBrief, GroupPage, IncomingRelation, PageComparison,
    Relation, RelationDecision, RelationFile, RelationKind, RelationPage, SeriesMembership,
    ShelfGroup,
};
pub use duplicate_scan::{DuplicateScanProgress, DuplicateScanReport};
pub use intake::{
    DownloadSound, DownloadSoundOptions, Intake, IntakeItem, IntakeList, IntakeListCounts,
    IntakeRun, IntakeSettings, IntakeSettingsUpdate, IntakeStatus,
};
pub use intake_folder::{ReviewFolderProgress, ReviewFolderSync};
pub use legacy_import::{ImportPreview, ImportReport, ImportStatus};
pub use legacy_preferences::{PreferenceImportPreview, PreferenceImportReport};
pub use library::{Library, LibraryError, ViewerLaunch, ViewerSettings};
pub use organizer::{HeldRevisionReport, HeldRevisionSource, OrganizeResult};
pub use personal::{
    ArtistWorkPreview, FollowedArtist, FollowedArtistShelf, PersonalArtist, PersonalState,
};
pub use query::{CatalogEntry, CatalogItem, CatalogPage, CatalogQuery, SourceGallery, normalize};
pub use quick_curation::{
    QuickAction, QuickCandidate, QuickCandidatePage, QuickKind, QuickPreview, QuickResult,
    QuickState,
};
pub use random_review::{RandomReviewItem, RandomReviewPage, RandomReviewScores};
pub use reading_order::{
    ReadingProfile, ReadingQueueItem, ReadingQueuePage, ReadingQueueQuery, ReadingReason,
};
pub use reading_queue::ReadingQueueCache;
pub use recovery::{BackupInfo, RecoveryCandidate, RecoveryPage, RecoveryRecord, RecoverySummary};
pub use retention::{RetentionBatch, RetentionIssue, RetentionItem, StorageSettings};
pub use review::{ReviewDecision, ReviewRecord};
pub use review_execution::{ReviewExecution, ReviewExecutionItem};
pub use review_session::{
    DraftDecision, ReviewCandidate, ReviewDetail, ReviewPhase, ReviewSession,
};
pub use series_candidates::{
    SeriesCandidate, SeriesCandidateIssue, SeriesCandidateWork, SeriesCandidates,
};
pub use shelves::{SeriesShelf, SeriesShelfFilter, SeriesShelfPage, ShelfWorkPreview};
use std::path::PathBuf;

pub const APP_IDENTIFIER: &str = "io.github.rlatmfrl24.rosemary.next";

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("{0}")]
    InvalidInput(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("카탈로그와 데이터 위치는 절대 경로여야 합니다.")]
    InvalidPath,
    #[error(
        "새 Rosemary 카탈로그가 아닌 데이터베이스입니다. 기존 DB는 가져오기로 처리해야 합니다."
    )]
    ForeignCatalog,
    #[error(
        "카탈로그 초기화 또는 형식 갱신이 필요합니다. 새 앱의 일반 시작 화면이나 status 명령을 먼저 실행해주세요."
    )]
    CatalogNotReady,
    #[error("카탈로그가 다른 작업에서 사용 중입니다. 작업이 끝난 뒤 새로고침해주세요.")]
    CatalogBusy,
    #[error("카탈로그 버전 {found}은 이 프로그램의 지원 버전 {supported}보다 높습니다.")]
    UnsupportedSchema { found: i64, supported: i64 },
    #[error("사용자 데이터 디렉터리를 찾을 수 없습니다.")]
    MissingDataDirectory,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

pub fn data_directory(explicit: Option<PathBuf>) -> Result<PathBuf, CatalogError> {
    let directory = explicit
        .or_else(|| dirs::data_local_dir().map(|path| path.join(APP_IDENTIFIER)))
        .ok_or(CatalogError::MissingDataDirectory)?;
    if !directory.is_absolute() {
        return Err(CatalogError::InvalidPath);
    }
    Ok(directory)
}
