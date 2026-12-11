use crate::{CatalogError, Library, LibraryError};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) const TRASH_DIRECTORY: &str = ".rosemary-trash";
pub(crate) const STORED_COLLECTIONS: &str = "'store','favorite','favorite-artist'";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StoredArchiveAction {
    Trash,
    Purge,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTrashItem {
    pub file_id: String,
    pub operation_id: String,
    pub title: String,
    pub original_path: String,
    pub moved_at: Option<i64>,
    pub expires_at: Option<i64>,
    pub phase: String,
    pub held: bool,
    pub problem: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTrashPage {
    pub items: Vec<StoredTrashItem>,
    pub total: u32,
    pub offset: u32,
}

pub(crate) fn is_quarantine_path(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(TRASH_DIRECTORY))
}

pub(crate) fn has_pending(db: &Connection) -> Result<bool, CatalogError> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM stored_archive_trash
         WHERE paused=0 AND phase IN ('moving','restoring','purging'))",
        [],
        |row| row.get(0),
    )?)
}

// This runs on the candidate catalog before publishing it. The attached
// snapshot is the guarded live catalog captured when the restore was planned.
pub(crate) fn preserve_for_recovery(db: &Connection) -> Result<(), CatalogError> {
    db.execute_batch(
        "UPDATE stored_archive_trash SET paused=1,delete_now=0,removal_started=0,confirmation=lower(hex(randomblob(32))),
            problem='백업에만 있는 휴지통 기록입니다. 파일의 상태를 확인한 뒤 처리해주세요.'
            WHERE phase NOT IN ('restored','purged');
         UPDATE files SET file_state='trashed' WHERE id IN (
            SELECT file_id FROM stored_archive_trash WHERE phase NOT IN ('restored','purged'));
         CREATE TEMP VIEW live_trash_files AS
            SELECT f.*,e.work_id FROM trash_live.files f
            JOIN trash_live.stored_archive_trash t ON t.file_id=f.id
            JOIN trash_live.editions e ON e.id=f.edition_id;
         INSERT OR IGNORE INTO works SELECT * FROM trash_live.works
            WHERE id IN (SELECT work_id FROM live_trash_files);
         INSERT OR IGNORE INTO editions SELECT * FROM trash_live.editions
            WHERE id IN (SELECT edition_id FROM live_trash_files);
         INSERT INTO files SELECT f.* FROM trash_live.files f
            WHERE f.id IN (SELECT id FROM live_trash_files)
            ON CONFLICT(id) DO UPDATE SET
              edition_id=excluded.edition_id,current_path=excluded.current_path,path_key=excluded.path_key,
              original_path=excluded.original_path,sha256=excluded.sha256,verification_state=excluded.verification_state,
              root_path=excluded.root_path,file_size=excluded.file_size,modified_ns=excluded.modified_ns,
              collection=excluded.collection,retained=excluded.retained,file_state=excluded.file_state,native_stamp=excluded.native_stamp;
         INSERT OR IGNORE INTO edition_artists SELECT * FROM trash_live.edition_artists
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO edition_artist_overrides SELECT * FROM trash_live.edition_artist_overrides
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO edition_manual_artists SELECT * FROM trash_live.edition_manual_artists
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO edition_tags SELECT * FROM trash_live.edition_tags
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO edition_tag_overrides SELECT * FROM trash_live.edition_tag_overrides
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO edition_manual_tags SELECT * FROM trash_live.edition_manual_tags
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO source_galleries SELECT g.* FROM trash_live.source_galleries g
            WHERE EXISTS(SELECT 1 FROM trash_live.edition_sources s JOIN live_trash_files f ON f.edition_id=s.edition_id
                         WHERE s.provider=g.provider AND s.native_id=g.native_id);
         INSERT OR IGNORE INTO edition_sources SELECT * FROM trash_live.edition_sources
            WHERE edition_id IN (SELECT edition_id FROM live_trash_files);
         INSERT OR IGNORE INTO search_documents(file_id,text) SELECT file_id,text FROM trash_live.search_documents
            WHERE file_id IN (SELECT id FROM live_trash_files);
         INSERT OR IGNORE INTO work_favorites SELECT * FROM trash_live.work_favorites
            WHERE work_id IN (SELECT work_id FROM live_trash_files);
         INSERT OR REPLACE INTO file_reviews SELECT * FROM trash_live.file_reviews
            WHERE file_id IN (SELECT id FROM live_trash_files);
         INSERT OR REPLACE INTO review_history SELECT * FROM trash_live.review_history
            WHERE file_id IN (SELECT id FROM live_trash_files);
         INSERT OR IGNORE INTO book_series SELECT * FROM trash_live.book_series WHERE id IN
            (SELECT series_id FROM trash_live.series_members WHERE work_id IN (SELECT work_id FROM live_trash_files));
         INSERT OR IGNORE INTO series_members SELECT m.* FROM trash_live.series_members m
            WHERE work_id IN (SELECT work_id FROM live_trash_files)
              AND EXISTS(SELECT 1 FROM book_series WHERE id=m.series_id);
         INSERT OR REPLACE INTO stored_archive_trash SELECT * FROM trash_live.stored_archive_trash;
         DROP VIEW live_trash_files;"
    )?;
    Ok(())
}

impl Library {
    pub fn stored_trash_page(&self, offset: u32) -> Result<StoredTrashPage, LibraryError> {
        let mut connection = self.catalog.database.read()?;
        let db = connection.transaction()?;
        let total: u32 = db.query_row(
            "SELECT count(*) FROM stored_archive_trash WHERE phase NOT IN ('restored','purged')",
            [],
            |row| row.get(0),
        )?;
        let offset = (offset / 50 * 50).min(total.saturating_sub(1) / 50 * 50);
        let items = db
            .prepare(
                "SELECT t.file_id,t.operation_id,coalesce(w.manual_title,w.display_title),t.original_path,
                        t.moved_at,t.expires_at,t.phase,t.paused,t.problem
                 FROM stored_archive_trash t JOIN files f ON f.id=t.file_id
                 JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
                 WHERE t.phase NOT IN ('restored','purged')
                 ORDER BY coalesce(t.moved_at,unixepoch()) DESC,t.file_id LIMIT 50 OFFSET ?",
            )?
            .query_map([offset], |row| {
                Ok(StoredTrashItem {
                    file_id: row.get(0)?,
                    operation_id: row.get(1)?,
                    title: row.get(2)?,
                    original_path: row.get(3)?,
                    moved_at: row.get(4)?,
                    expires_at: row.get(5)?,
                    phase: row.get(6)?,
                    held: row.get(7)?,
                    problem: row.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(StoredTrashPage {
            items,
            total,
            offset,
        })
    }
}

#[cfg(windows)]
#[path = "archive_trash_windows.rs"]
mod windows;

#[cfg(not(windows))]
impl Library {
    pub fn prepare_stored_archive(
        &self,
        _file_id: &str,
        _action: StoredArchiveAction,
    ) -> Result<crate::NewArchiveDeletion, LibraryError> {
        Err(LibraryError::Invalid(
            "장서 휴지통은 Windows에서 사용할 수 있습니다.".into(),
        ))
    }
    pub fn apply_stored_archive(
        &self,
        _file_id: &str,
        _action: StoredArchiveAction,
        _confirmed: &str,
    ) -> Result<crate::ArchiveDeletionReceipt, LibraryError> {
        Err(LibraryError::Invalid(
            "장서 휴지통은 Windows에서 사용할 수 있습니다.".into(),
        ))
    }
    pub fn restore_stored_archive(
        &self,
        _file_id: &str,
        _operation_id: &str,
    ) -> Result<crate::ArchiveDeletionReceipt, LibraryError> {
        Err(LibraryError::Invalid(
            "장서 휴지통은 Windows에서 사용할 수 있습니다.".into(),
        ))
    }
    pub fn maintain_stored_trash(&self) -> Result<u32, LibraryError> {
        Ok(0)
    }
}
