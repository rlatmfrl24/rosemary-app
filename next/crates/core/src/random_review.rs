use crate::archive_trash::STORED_COLLECTIONS;
use crate::curation_index::Union;
use crate::query::detail_from;
use crate::reading_order::ReadingRecommendation;
use crate::reading_signals::ReadingTaste;
use crate::{Catalog, CatalogEntry, CatalogError, mutation};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RandomReviewItem {
    pub work_id: String,
    pub entry: CatalogEntry,
    pub presentations: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RandomReviewPage {
    pub item: Option<RandomReviewItem>,
    pub total: i64,
    pub remaining: i64,
}

#[derive(Debug, Serialize)]
pub struct RandomReviewScores {
    pub catalog: ReadingRecommendation,
    pub favorites: ReadingRecommendation,
}

const READY: &str = "f.file_state='available' AND NOT EXISTS(
    SELECT 1 FROM retention_items i JOIN retention_batches b ON b.id=i.batch_id
    WHERE i.file_id=f.id AND b.approved_at IS NOT NULL
    AND i.phase IN ('copied','published','removing')
)";

struct Candidate {
    file: String,
    work: String,
    unit: String,
}

struct ReviewPool {
    units: Union,
    files: Vec<Candidate>,
    presentations: BTreeMap<String, i64>,
}

impl ReviewPool {
    fn load(db: &Connection) -> Result<Self, CatalogError> {
        let mut units = Union::new(std::iter::empty());
        let mut equivalents = db.prepare(
            "SELECT e.work_id, representative.work_id FROM edition_groups g
             JOIN editions e ON e.id=g.edition_id
             JOIN editions representative ON representative.id=g.group_id
             WHERE e.work_id<>representative.work_id",
        )?;
        for row in
            equivalents.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (work, other) = row?;
            units.join(&work, &other);
        }

        let mut judged = db.prepare(
            "SELECT DISTINCT e.work_id FROM (
                SELECT file_id FROM review_history WHERE decision IN ('keep','discard')
                UNION SELECT file_id FROM file_reviews WHERE decision IN ('keep','discard')
             ) r JOIN files f ON f.id=r.file_id JOIN editions e ON e.id=f.edition_id",
        )?;
        let mut reviewed = BTreeSet::new();
        for work in judged.query_map([], |r| r.get::<_, String>(0))? {
            reviewed.insert(units.root(&work?));
        }
        let mut presentations = BTreeMap::new();
        let mut progress = db.prepare(
            "SELECT work_id,presentations,reviewed_at IS NOT NULL FROM random_review_progress",
        )?;
        for row in progress.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })? {
            let (work, count, complete) = row?;
            let unit = units.root(&work);
            if complete {
                reviewed.insert(unit);
            } else {
                *presentations.entry(unit).or_insert(0) += count;
            }
        }
        let mut query = db.prepare(&format!(
            "SELECT f.id,e.work_id FROM files f JOIN editions e ON e.id=f.edition_id
             WHERE f.collection IN ({STORED_COLLECTIONS}) AND {READY} ORDER BY f.id"
        ))?;
        let mut files = Vec::new();
        for row in query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (file, work) = row?;
            let unit = units.root(&work);
            if !reviewed.contains(&unit) {
                files.push(Candidate { file, work, unit });
            }
        }
        Ok(Self {
            units,
            files,
            presentations,
        })
    }

    fn count(&self, candidate: &Candidate) -> i64 {
        self.presentations
            .get(&candidate.unit)
            .copied()
            .unwrap_or_default()
    }

    fn item(
        db: &Connection,
        candidate: &Candidate,
        presentations: i64,
    ) -> Result<RandomReviewItem, CatalogError> {
        Ok(RandomReviewItem {
            work_id: candidate.work.clone(),
            entry: detail_from(db, &candidate.file)?,
            presentations,
        })
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256
}

impl Catalog {
    pub fn random_review(&self, excluded: &[String]) -> Result<RandomReviewPage, CatalogError> {
        if excluded.iter().any(|id| !valid_id(id)) {
            return Err(CatalogError::InvalidInput(
                "재검토 제외 작품 ID를 확인해주세요.".into(),
            ));
        }
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let work_count: i64 = tx.query_row("SELECT count(*) FROM works", [], |r| r.get(0))?;
        if excluded.len() as i64 > work_count {
            return Err(CatalogError::InvalidInput(
                "제외 작품 수가 장서 수보다 많습니다.".into(),
            ));
        }
        let pool = ReviewPool::load(&tx)?;
        let excluded: BTreeSet<_> = excluded.iter().map(|work| pool.units.root(work)).collect();
        let mut seen = BTreeSet::new();
        let mut choices = Vec::new();
        for file in &pool.files {
            if seen.insert(&file.unit) && !excluded.contains(&file.unit) {
                choices.push(file);
            }
        }
        let total = seen.len() as i64;
        let remaining = choices.len() as i64;
        let item = if let Some(least) = choices.iter().map(|c| pool.count(c)).min() {
            choices.retain(|c| pool.count(c) == least);
            let index: i64 = tx.query_row(
                "SELECT (random() & 9223372036854775807) % ?",
                [choices.len() as i64],
                |r| r.get(0),
            )?;
            let candidate = choices[index as usize];
            let item = ReviewPool::item(&tx, candidate, least + 1)?;
            tx.execute(
                "INSERT INTO random_review_progress(work_id,presentations) VALUES(?,1)
                 ON CONFLICT(work_id) DO UPDATE SET presentations=presentations+1",
                [&candidate.work],
            )?;
            Some(item)
        } else {
            None
        };
        tx.commit()?;
        Ok(RandomReviewPage {
            item,
            total,
            remaining,
        })
    }

    pub fn current_random_review(
        &self,
        file_id: &str,
    ) -> Result<Option<RandomReviewPage>, CatalogError> {
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let pool = ReviewPool::load(&tx)?;
        let Some(candidate) = pool.files.iter().find(|file| file.file == file_id) else {
            return Ok(None);
        };
        let presentations = pool.count(candidate);
        if presentations == 0 {
            return Ok(None);
        }
        let total = pool
            .files
            .iter()
            .map(|f| &f.unit)
            .collect::<BTreeSet<_>>()
            .len() as i64;
        Ok(Some(RandomReviewPage {
            item: Some(ReviewPool::item(&tx, candidate, presentations)?),
            total,
            remaining: total,
        }))
    }

    pub fn complete_random_review(&self, file_id: &str) -> Result<(), CatalogError> {
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let work: Option<String> = tx
            .query_row(
                &format!(
                    "SELECT e.work_id FROM files f JOIN editions e ON e.id=f.edition_id
                 WHERE f.id=? AND f.collection IN ({STORED_COLLECTIONS}) AND {READY}"
                ),
                [file_id],
                |r| r.get(0),
            )
            .optional()?;
        let error =
            || CatalogError::InvalidInput("제시된 보관 작품만 검토 완료할 수 있습니다.".into());
        let work = work.ok_or_else(error)?;
        let existing: Option<bool> = tx
            .query_row(
                "SELECT reviewed_at IS NOT NULL FROM random_review_progress WHERE work_id=?",
                [&work],
                |r| r.get(0),
            )
            .optional()?;
        if existing.ok_or_else(error)? {
            return Ok(());
        }
        tx.execute(
            "UPDATE random_review_progress
             SET reviewed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE work_id=?",
            [work],
        )?;
        crate::curation_index::bump_without_metadata_change(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn random_review_scores(&self, file_id: &str) -> Result<RandomReviewScores, CatalogError> {
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let edition: String = tx.query_row(
            &format!(
                "SELECT f.edition_id FROM files f WHERE id=? AND collection IN ({STORED_COLLECTIONS}) AND {READY}"
            ),
            [file_id],
            |r| r.get(0),
        )?;
        let taste = ReadingTaste::load_with_favorites(&tx, &BTreeSet::from([edition.clone()]))?;
        let followed = crate::personal::follows(&tx)?;
        let artists = taste.artists(&edition);
        let tags = taste.tags(&edition, &artists);
        Ok(RandomReviewScores {
            catalog: taste.recommend(&artists, &tags, Some(&edition), Some(&followed)),
            favorites: taste.recommend_from_favorites(&artists, &tags, &edition),
        })
    }
}
