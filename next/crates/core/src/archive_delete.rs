use crate::CatalogError;
#[cfg(not(windows))]
use crate::{Library, LibraryError};
use rusqlite::Connection;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewArchiveDeletion {
    pub file_id: String,
    pub title: String,
    pub path: String,
    pub fingerprint: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveDeletionReceipt {
    pub previous_revision: i64,
    pub revision: i64,
}

pub(crate) fn reserved_path(db: &Connection, key: &str) -> Result<bool, CatalogError> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM new_archive_deletions WHERE source_key=?1 OR original_key=?1)
             OR EXISTS(SELECT 1 FROM stored_archive_trash WHERE phase<>'restored' AND (original_key=?1 OR former_key=?1))",
        [key],
        |row| row.get(0),
    )?)
}

pub(crate) fn has_pending(db: &Connection) -> Result<bool, CatalogError> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM new_archive_deletions WHERE completed_at IS NULL)",
        [],
        |row| row.get(0),
    )?)
}

#[cfg(not(windows))]
impl Library {
    pub fn prepare_new_archive_deletion(
        &self,
        _file_id: &str,
    ) -> Result<NewArchiveDeletion, LibraryError> {
        Err(LibraryError::Invalid(
            "신작 파일 삭제는 Windows에서 사용할 수 있습니다.".into(),
        ))
    }

    pub fn delete_new_archive(
        &self,
        _file_id: &str,
        _fingerprint: &str,
    ) -> Result<ArchiveDeletionReceipt, LibraryError> {
        Err(LibraryError::Invalid(
            "신작 파일 삭제는 Windows에서 사용할 수 있습니다.".into(),
        ))
    }

    pub fn reconcile_new_archive_deletions(&self) -> Result<(), LibraryError> {
        Ok(())
    }
}

#[cfg(windows)]
#[path = "archive_delete_windows.rs"]
pub(crate) mod windows;
