use crate::{Library, LibraryError, mutation};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewDecision {
    Keep,
    Discard,
    Clear,
}
impl ReviewDecision {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Discard => "discard",
            Self::Clear => "clear",
        }
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRecord {
    pub file_id: String,
    pub title: String,
    pub decision: String,
    pub version: i64,
    pub applied: bool,
    pub file_state: String,
}
fn record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewRecord> {
    Ok(ReviewRecord {
        file_id: row.get(0)?,
        title: row.get(1)?,
        decision: row.get(2)?,
        version: row.get(3)?,
        applied: row.get(4)?,
        file_state: row.get(5)?,
    })
}
const SELECT: &str = "SELECT f.id,coalesce(w.manual_title,w.display_title),r.decision,r.version,coalesce(r.applied_version=r.version,0),f.file_state FROM file_reviews r JOIN files f ON f.id=r.file_id JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id";

pub(crate) fn record_decision(
    tx: &Transaction<'_>,
    file_id: &str,
    decision: ReviewDecision,
    source_stamp: Option<&str>,
) -> Result<(), LibraryError> {
    tx.execute("INSERT INTO file_reviews(file_id,decision,version,source_stamp) VALUES(?,?,1,?) ON CONFLICT(file_id) DO UPDATE SET decision=excluded.decision,version=file_reviews.version+1,source_stamp=excluded.source_stamp,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",params![file_id,decision.as_str(),source_stamp])?;
    tx.execute("INSERT INTO review_history(file_id,version,decision,source_stamp) SELECT file_id,version,decision,source_stamp FROM file_reviews WHERE file_id=?",[file_id])?;
    Ok(())
}

impl Library {
    pub fn save_review(
        &self,
        file_id: &str,
        decision: &ReviewDecision,
    ) -> Result<ReviewRecord, LibraryError> {
        self.save_review_inner(file_id, decision, false)
    }
    pub fn save_stored_review(
        &self,
        file_id: &str,
        decision: &ReviewDecision,
    ) -> Result<ReviewRecord, LibraryError> {
        self.save_review_inner(file_id, decision, true)
    }
    fn save_review_inner(
        &self,
        file_id: &str,
        decision: &ReviewDecision,
        stored: bool,
    ) -> Result<ReviewRecord, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let entry = if *decision == ReviewDecision::Clear && !stored {
            self.catalog.detail(file_id)?
        } else {
            self.checked_entry(file_id)?
        };
        if stored
            && !matches!(
                entry.collection.as_str(),
                "store" | "favorite" | "favorite-artist"
            )
        {
            return Err(LibraryError::Invalid(
                "보관 장서만 재검토할 수 있습니다.".into(),
            ));
        }
        let mut db = self.catalog.database.write()?;
        crate::quick_curation::available_for_other_work(&db, file_id)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let active:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM retention_items i JOIN retention_batches b ON b.id=i.batch_id WHERE i.file_id=? AND b.approved_at IS NOT NULL AND i.phase IN ('copied','published','removing'))",[file_id],|r|r.get(0))?;
        if active {
            return Err(LibraryError::Invalid(
                "승인한 보관 작업을 먼저 완료해주세요. 판단은 아직 변경하지 않았습니다.".into(),
            ));
        }
        record_decision(&tx, file_id, *decision, entry.native_stamp.as_deref())?;
        if stored && *decision == ReviewDecision::Keep {
            tx.execute(
                "UPDATE file_reviews SET applied_version=version WHERE file_id=?",
                [file_id],
            )?;
        }
        crate::curation_index::bump_without_metadata_change(&tx)?;
        let result = tx.query_row(&format!("{SELECT} WHERE f.id=?"), [file_id], record)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn review_queue(&self) -> Result<Vec<ReviewRecord>, LibraryError> {
        let db = self.catalog.database.read()?;
        Ok(db.prepare(&format!("{SELECT} WHERE f.file_state NOT IN ('trashed','deleted') AND r.decision<>'clear' AND coalesce(r.applied_version<>r.version,1) ORDER BY coalesce(w.manual_title,w.sort_title),f.id"))?.query_map([],record)?.collect::<Result<_,_>>()?)
    }
}
