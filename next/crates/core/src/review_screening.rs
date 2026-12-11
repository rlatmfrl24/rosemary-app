use crate::{Catalog, CatalogError, curation::invalid, reading_queue::QUEUE_ELIGIBILITY};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Eq, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreeningOrder {
    #[default]
    Personalized,
    Registered,
    Title,
}
impl ScreeningOrder {
    fn as_str(self) -> &'static str {
        match self {
            Self::Personalized => "personalized",
            Self::Registered => "registered",
            Self::Title => "title",
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewScreening {
    pub artist_file_ids: Vec<String>,
    pub excluded_file_ids: Vec<String>,
    pub page: u32,
    pub anchor_file_id: Option<String>,
    pub anchor_focused: bool,
    pub sort_order: ScreeningOrder,
}
// A per-file screening preference; applying it belongs to the approved retention batch.
pub(crate) fn artist_destinations(db: &rusqlite::Connection) -> Result<Vec<String>, CatalogError> {
    let mut stmt = db.prepare(&format!(
        "SELECT DISTINCT f.id FROM json_each((SELECT value FROM app_settings WHERE key='review_artist_destinations')) a
        JOIN files f ON f.id=a.value LEFT JOIN file_reviews r ON r.file_id=f.id
        WHERE {QUEUE_ELIGIBILITY} ORDER BY f.id"
    ))?;
    Ok(stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

impl Catalog {
    pub fn has_unfinished_review(&self) -> Result<bool, CatalogError> {
        let db = self.database.read()?;
        Ok(db.query_row(
            &format!(
                "SELECT CASE
                    WHEN EXISTS(SELECT 1 FROM review_sessions
                        WHERE status IN ('draft','approved') OR (status='complete' AND dismissed=0)) THEN 1
                    WHEN EXISTS(SELECT 1 FROM review_screening) THEN EXISTS(
                        SELECT 1 FROM files f LEFT JOIN file_reviews r ON r.file_id=f.id
                        WHERE {QUEUE_ELIGIBILITY})
                    ELSE 0 END"
            ),
            [],
            |row| row.get(0),
        )?)
    }

    pub fn set_review_artist_destination(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Vec<String>, crate::LibraryError> {
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut ids: std::collections::BTreeSet<_> =
            artist_destinations(&tx)?.into_iter().collect();
        if enabled {
            let available: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM files f LEFT JOIN file_reviews r ON r.file_id=f.id WHERE f.id=? AND {QUEUE_ELIGIBILITY})"), [id], |r|r.get(0))?;
            if !available {
                return Err(invalid("검수할 신작을 다시 선택해주세요.").into());
            }
            crate::retention::require_preferred_artist(&tx, id)?;
            ids.insert(id.to_owned());
        } else {
            ids.remove(id);
        }
        let ids: Vec<_> = ids.into_iter().collect();
        tx.execute("INSERT INTO app_settings(key,value) VALUES('review_artist_destinations',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(&ids).map_err(CatalogError::from)?])?;
        tx.commit()?;
        Ok(ids)
    }

    pub fn review_screening(&self) -> Result<ReviewScreening, CatalogError> {
        let db = self.database.read()?;
        let artist_file_ids = artist_destinations(&db)?;
        let stored: Option<(String, u32,Option<String>,bool,String)> = db
            .query_row(
                "SELECT excluded_json,page,anchor_file_id,anchor_focused,sort_order FROM review_screening WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)),
            )
            .optional()?;
        match stored {
            Some((json, page, anchor_file_id, anchor_focused, sort)) => Ok(ReviewScreening {
                artist_file_ids,
                excluded_file_ids: serde_json::from_str(&json)?,
                page,
                anchor_file_id,
                anchor_focused,
                sort_order: match sort.as_str() {
                    "personalized" => ScreeningOrder::Personalized,
                    "registered" => ScreeningOrder::Registered,
                    "title" => ScreeningOrder::Title,
                    _ => return Err(invalid("검수 정렬 값을 확인할 수 없습니다.")),
                },
            }),
            None => Ok(ReviewScreening {
                artist_file_ids,
                ..Default::default()
            }),
        }
    }
    pub fn save_review_screening_position(
        &self,
        anchor_file_id: Option<&str>,
        anchor_focused: bool,
        sort_order: ScreeningOrder,
    ) -> Result<(), CatalogError> {
        if anchor_file_id
            .is_some_and(|id| id.is_empty() || id.len() > 256 || id.chars().any(char::is_control))
            || anchor_focused && anchor_file_id.is_none()
        {
            return Err(invalid("검수 목록의 작품 위치가 올바르지 않습니다."));
        }
        // A delayed scroll event must not recreate a draft after the review has started.
        // Exclusions belong to the screening action and are never overwritten by navigation.
        self.database.write()?.execute("INSERT INTO review_screening(id,excluded_json,page,anchor_file_id,anchor_focused,sort_order)
            SELECT 1,'[]',0,?1,?2,?3 WHERE NOT EXISTS(SELECT 1 FROM review_sessions WHERE status IN ('draft','approved') OR (status='complete' AND dismissed=0))
            ON CONFLICT(id) DO UPDATE SET page=0,anchor_file_id=excluded.anchor_file_id,anchor_focused=excluded.anchor_focused,sort_order=excluded.sort_order",
            params![anchor_file_id,anchor_focused,sort_order.as_str()])?;
        Ok(())
    }

    pub fn save_review_screening(
        &self,
        excluded_file_ids: Vec<String>,
        page: u32,
    ) -> Result<(), CatalogError> {
        if excluded_file_ids
            .iter()
            .any(|id| id.is_empty() || id.len() > 256)
        {
            return Err(invalid("제외할 작품을 확인할 수 없습니다."));
        }
        self.database.write()?.execute("INSERT INTO review_screening(id,excluded_json,page) VALUES(1,?,?) ON CONFLICT(id) DO UPDATE SET excluded_json=excluded.excluded_json,page=excluded.page",params![serde_json::to_string(&excluded_file_ids)?,page])?;
        Ok(())
    }
}
