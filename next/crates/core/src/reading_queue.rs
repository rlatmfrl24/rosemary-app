use crate::curation::invalid;
use crate::reading_order::compare;
use crate::reading_signals::ReadingTaste;
use crate::{
    Catalog, CatalogError, ReadingQueueItem, ReadingQueuePage, ReadingQueueQuery, normalize,
};
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) const QUEUE_ELIGIBILITY: &str =
    "f.collection='new' AND f.file_state='available' AND coalesce(r.decision,'clear')='clear'";

pub(crate) fn review_file_present(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && crate::paths::is_archive(path) && crate::paths::identity(path).is_ok()
}

pub(crate) fn hidden_ids_json(ids: &[String]) -> Result<String, CatalogError> {
    if ids.iter().any(|id| id.is_empty() || id.len() > 128) {
        return Err(invalid("건너뛴 작품 식별자를 확인해주세요."));
    }
    Ok(serde_json::to_string(ids)?)
}

impl ReadingQueueQuery {
    pub fn validate(&self) -> Result<(), CatalogError> {
        if self
            .focus_file_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 128)
            || self.limit == 0
            || self.limit > 200
            || (self.all && self.offset != 0)
            || self.text.chars().count() > 512
            || !matches!(self.order.as_str(), "personalized" | "registered")
            || self
                .hidden_file_ids
                .iter()
                .chain(self.series_review_file_ids.iter().flatten())
                .any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(invalid("읽기 대기열 검색 조건을 확인해주세요."));
        }
        Ok(())
    }
}

type ReviewFile = (crate::CatalogItem, String, i64);

fn present_files(db: &Connection, hidden: String) -> Result<Vec<ReviewFile>, CatalogError> {
    let mut stmt = db.prepare(&format!(
        "SELECT f.id,coalesce(w.manual_title,w.display_title),f.collection,f.file_state,
         f.current_path,f.retained,'unreviewed',0,e.id,f.rowid FROM files f
         JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
         LEFT JOIN file_reviews r ON r.file_id=f.id
         WHERE ({QUEUE_ELIGIBILITY} OR
            (f.collection='new' AND f.file_state='available' AND
            EXISTS(SELECT 1 FROM quick_curation_file_locks q WHERE q.file_id=f.id)))
         AND f.id NOT IN (SELECT value FROM json_each(?)) ORDER BY f.rowid,f.id"
    ))?;
    let mut rows = stmt.query([hidden])?;
    let mut candidates = Vec::new();
    while let Some(row) = rows.next()? {
        if review_file_present(&row.get::<_, String>(4)?) {
            candidates.push((crate::query::item(row)?, row.get(8)?, row.get(9)?));
        }
    }
    Ok(candidates)
}

struct QueueSnapshot {
    data_version: i64,
    grouped: bool,
    series_members: Option<Vec<String>>,
    file_ids: Vec<String>,
    books: Vec<(ReadingQueueItem, i64, String)>,
    cases: Vec<crate::quick_curation::ReviewCase>,
    options: Vec<crate::QuickCandidate>,
    profile: crate::ReadingProfile,
    revision: i64,
}

impl QueueSnapshot {
    fn load(
        db: &Connection,
        data_version: i64,
        grouped: bool,
        series_members: Option<&[String]>,
        file_ids: Vec<String>,
        mut candidates: Vec<ReviewFile>,
    ) -> Result<Self, CatalogError> {
        let (cases, options) = if grouped {
            crate::quick_curation::review_sections(db, &file_ids, series_members)?
        } else {
            (Vec::new(), Vec::new())
        };
        let assigned: BTreeSet<_> = cases
            .iter()
            .filter(|case| case.candidate.kind != crate::QuickKind::Series)
            .flat_map(|case| &case.file_ids)
            .collect();
        candidates.retain(|(entry, _, _)| !assigned.contains(&entry.file_id));
        let editions = candidates
            .iter()
            .map(|(_, edition, _)| edition.clone())
            .collect();
        let preferred = crate::personal::preferred_artist_keys(db)?;
        let mut visible_tags = BTreeMap::new();
        let taste = ReadingTaste::load_for_queue(db, &editions, &mut visible_tags)?;
        let mut books = Vec::with_capacity(candidates.len());
        for (mut entry, edition, ordinal) in candidates {
            entry.artists = taste.artists(&edition);
            let tags = taste.tags(&edition, &entry.artists);
            let searchable = normalize(&format!(
                "{}\n{}\n{}",
                entry.title,
                entry.artists.join("\n"),
                tags.iter().cloned().collect::<Vec<_>>().join("\n")
            ));
            let recommendation = taste.recommend(&entry.artists, &tags, None, None);
            let item = ReadingQueueItem {
                tags: visible_tags.get(&edition).cloned().unwrap_or_default(),
                preferred_artists: entry
                    .artists
                    .iter()
                    .filter(|a| preferred.contains(&normalize(a)))
                    .cloned()
                    .collect(),
                entry,
                score: recommendation.score,
                reasons: recommendation.reasons,
            };
            books.push((item, ordinal, searchable));
        }
        Ok(Self {
            data_version,
            grouped,
            series_members: series_members.map(<[String]>::to_vec),
            file_ids,
            books,
            cases,
            options,
            profile: taste.profile,
            revision: db.query_row("SELECT revision FROM catalog_meta", [], |r| r.get(0))?,
        })
    }

    fn page(&self, q: &ReadingQueueQuery) -> ReadingQueuePage {
        let text = normalize(&q.text);
        let terms = text.split_whitespace().collect::<Vec<_>>();
        let mut ranked = self
            .books
            .iter()
            .filter(|(_, _, searchable)| terms.iter().all(|term| searchable.contains(term)))
            .collect::<Vec<_>>();
        ranked.sort_by(|(a, ao, _), (b, bo, _)| compare(a, *ao, b, *bo, q.order == "personalized"));
        let total = ranked.len();
        ReadingQueuePage {
            review_cases: self.cases.clone(),
            quick_options: self.options.clone(),
            focused: q
                .focus_file_id
                .as_ref()
                .and_then(|id| {
                    self.books
                        .iter()
                        .find(|(book, _, _)| &book.entry.file_id == id)
                })
                .map(|(book, _, _)| book.clone()),
            items: ranked
                .into_iter()
                .skip(q.offset as usize)
                .take(if q.all { total } else { q.limit as usize })
                .map(|(book, _, _)| book.clone())
                .collect(),
            total: total as i64,
            unavailable: 0,
            folder_warning: None,
            revision: self.revision,
            profile: self.profile.clone(),
        }
    }
}

struct QueueReader {
    path: PathBuf,
    stamp: Option<String>,
    db: Connection,
    snapshot: Option<QueueSnapshot>,
}

#[derive(Default)]
pub struct ReadingQueueCache {
    reader: Option<QueueReader>,
}

impl ReadingQueueCache {
    pub fn read(
        &mut self,
        catalog: &Catalog,
        q: &ReadingQueueQuery,
    ) -> Result<ReadingQueuePage, CatalogError> {
        q.validate()?;
        if q.group_candidates {
            catalog.refresh_curation()?;
        }
        let path = &catalog.database.path;
        let stamp = crate::paths::identity(path).ok().map(|file| file.stamp);
        if self
            .reader
            .as_ref()
            .is_none_or(|r| r.path != *path || stamp.is_none() || r.stamp != stamp)
        {
            self.reader = Some(QueueReader {
                path: path.clone(),
                stamp,
                db: catalog.database.read()?,
                snapshot: None,
            });
        }
        let reader = self.reader.as_mut().expect("opened queue connection");
        let tx = reader.db.transaction()?;
        if crate::database::check_identity(&tx)? {
            return Err(CatalogError::ForeignCatalog);
        }
        // data_version is local to this connection. File presence can change without a DB write.
        let data_version = tx.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        let candidates = present_files(&tx, hidden_ids_json(&q.hidden_file_ids)?)?;
        let ids = candidates
            .iter()
            .map(|(entry, _, _)| entry.file_id.clone())
            .collect::<Vec<_>>();
        if let Some(snapshot) = &reader.snapshot
            && snapshot.data_version == data_version
            && snapshot.grouped == q.group_candidates
            && snapshot.series_members == q.series_review_file_ids
            && snapshot.file_ids == ids
        {
            return Ok(snapshot.page(q));
        }
        let snapshot = QueueSnapshot::load(
            &tx,
            data_version,
            q.group_candidates,
            q.series_review_file_ids.as_deref(),
            ids,
            candidates,
        )?;
        let page = snapshot.page(q);
        reader.snapshot = Some(snapshot);
        Ok(page)
    }
}

impl Catalog {
    pub fn reading_queue(&self, q: &ReadingQueueQuery) -> Result<ReadingQueuePage, CatalogError> {
        ReadingQueueCache::default().read(self, q)
    }
}
