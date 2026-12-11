use crate::{
    CatalogError, Library, LibraryError,
    curation::{hash, invalid},
    quick_curation::{self, QuickBook, QuickCandidate, QuickDetails, QuickEdition, QuickKind},
    quick_diff::{EditionSide, PageChange},
    quick_series::{self, SeriesPlan},
    reading_queue::{QUEUE_ELIGIBILITY, hidden_ids_json, review_file_present},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, LibraryError>;

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewPhase {
    Duplicates,
    Revisions,
    Series,
    Summary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DraftDecision {
    Keep { file_id: String },
    KeepSeparate,
    ReferRevision,
    Hold,
    Enroll,
    SkipSeries,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCandidate {
    pub id: String,
    pub phase: ReviewPhase,
    pub books: Vec<QuickBook>,
    #[serde(default)]
    pub filenames: BTreeMap<String, String>,
    pub reason: String,
    pub series_name: Option<String>,
    pub member_file_id: Option<String>,
    pub eligible: bool,
    pub decision: Option<DraftDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSession {
    pub id: String,
    pub version: i64,
    pub phase: ReviewPhase,
    pub index: usize,
    pub candidate_id: Option<String>,
    pub page_index: usize,
    pub differences_only: bool,
    pub status: String,
    pub execution_id: Option<String>,
    pub scope: Vec<QuickBook>,
    pub excluded_file_ids: Vec<String>,
    #[serde(default)]
    pub artist_file_ids: Vec<String>,
    pub candidates: Vec<ReviewCandidate>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDetail {
    pub candidate: ReviewCandidate,
    pub token: String,
    pub details: QuickDetails,
}

#[derive(Clone, Serialize, Deserialize)]
struct CandidateSource {
    candidate: ReviewCandidate,
    series: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Discovery {
    sources: BTreeMap<String, CandidateSource>,
    series: BTreeMap<String, SeriesPlan>,
}
#[derive(Serialize, Deserialize)]
struct Evidence {
    token: String,
    details: QuickDetails,
    decision: DraftDecision,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Binding {
    id: String,
    stamp: Option<String>,
    path: String,
    edition: String,
    work: String,
    collection: String,
    state: String,
    retained: bool,
    review_version: i64,
}
#[derive(Serialize, Deserialize)]
struct Draft {
    session: ReviewSession,
    baseline: BTreeMap<String, Binding>,
    discovery: Discovery,
    choices: BTreeMap<String, Evidence>,
}
pub(crate) struct ExecutionDraft {
    pub session: ReviewSession,
    pub selections: Vec<(ReviewCandidate, QuickDetails)>,
    pub issues: BTreeMap<String, String>,
}

fn json<T: Serialize + ?Sized>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v).map_err(CatalogError::from)?)
}
fn decode<T: DeserializeOwned>(s: &str) -> Result<T> {
    Ok(serde_json::from_str(s).map_err(CatalogError::from)?)
}
fn stale() -> LibraryError {
    invalid("검토 자료가 변경되었습니다. 최신 화면에서 다시 확인해주세요.").into()
}

fn binding(db: &Connection, id: &str) -> Result<Binding> {
    Ok(db.query_row("SELECT f.id,f.native_stamp,f.current_path,f.edition_id,e.work_id,f.collection,f.file_state,f.retained,coalesce(r.version,0)
        FROM files f JOIN editions e ON e.id=f.edition_id LEFT JOIN file_reviews r ON r.file_id=f.id WHERE f.id=?",[id],|r| Ok(Binding {
        id:r.get(0)?,stamp:r.get(1)?,path:r.get(2)?,edition:r.get(3)?,work:r.get(4)?,collection:r.get(5)?,state:r.get(6)?,retained:r.get(7)?,review_version:r.get(8)?
    }))?)
}

fn checked_binding(db: &Connection, id: &str) -> Result<Binding> {
    let entry = crate::query::registered_entry_from(db, id)?;
    Library::validate_registered_entry(&entry)?;
    quick_curation::available_for_other_work(db, id)?;
    let binding = binding(db, id)?;
    if binding.collection == "new" && entry.review_decision != "unreviewed" {
        return Err(stale());
    }
    Ok(binding)
}

fn pair_proof(db: &Connection, bindings: &[Binding], archive_proof: &str) -> Result<String> {
    let state:Option<(i64,String,Option<String>,bool)>=db.query_row("SELECT version,state,chosen_kind,stale FROM curation_relations
                WHERE manual=1 AND ((left_edition=?1 AND right_edition=?2) OR (left_edition=?2 AND right_edition=?1))",params![bindings[0].edition,bindings[1].edition],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    json(&(archive_proof, state))
}

fn evidence_token(
    session_id: &str,
    candidate: &ReviewCandidate,
    bindings: &[Binding],
    proof: &str,
) -> Result<String> {
    Ok(hash(&json(&(
        session_id,
        &candidate.id,
        (candidate.phase != ReviewPhase::Series).then_some(&candidate.reason),
        bindings,
        proof,
    ))?))
}

// Page comparisons were already verified when the decision was saved. Equal archive
// digests, file bindings and manual relation state reproduce the same evidence token.
fn preview_pair_token(
    db: &Connection,
    session_id: &str,
    candidate: &ReviewCandidate,
    hashes: &mut crate::review_execution::ReviewHashes,
) -> Result<String> {
    let [left, right] = candidate.books.as_slice() else {
        return Err(stale());
    };
    let bindings = [
        checked_binding(db, &left.file_id)?,
        checked_binding(db, &right.file_id)?,
    ];
    let digest = |b: &Binding, hashes: &mut crate::review_execution::ReviewHashes| {
        hashes.get(db, &b.id, &b.path, b.stamp.as_deref().ok_or_else(stale)?)
    };
    let proof = json(&(digest(&bindings[0], hashes)?, digest(&bindings[1], hashes)?))?;
    evidence_token(
        session_id,
        candidate,
        &bindings,
        &pair_proof(db, &bindings, &proof)?,
    )
}

fn pair_key(phase: ReviewPhase, books: &[QuickBook]) -> Result<String> {
    let mut ids: Vec<_> = books.iter().map(|b| &b.file_id).collect();
    ids.sort();
    Ok(hash(&json(&(phase, ids))?))
}

fn discover(db: &Transaction<'_>, scope: &[QuickBook]) -> Result<Discovery> {
    // Relation inference also maintains relational indexes. An ungrouped first screen
    // need not have refreshed those yet. Discard every index/proposal write after reading.
    db.execute_batch("SAVEPOINT staged_discovery")?;
    let result = (|| {
        crate::curation_index::refresh(db)?;
        let mut found = Discovery::default();
        if scope.is_empty() {
            return Ok(found);
        }
        let ids: BTreeSet<_> = scope.iter().map(|b| b.file_id.clone()).collect();
        let mut pairs = quick_curation::pairs(db, None, &json(&ids)?)?;
        for (group, plan) in quick_series::discover(db, &ids, Some(&ids.iter().collect()))? {
            pairs.extend(plan.conflicts.iter().cloned());
            for slot in &plan.after {
                if !ids.contains(&slot.book.file_id)
                    || plan.before.iter().any(|old| old.work_id == slot.work_id)
                {
                    continue;
                }
                let id = hash(&json(&(
                    "series",
                    &plan.series_id,
                    crate::normalize(&plan.name),
                    &slot.work_id,
                ))?);
                found.sources.insert(
                    id.clone(),
                    CandidateSource {
                        candidate: ReviewCandidate {
                            id,
                            phase: ReviewPhase::Series,
                            books: vec![slot.book.clone()],
                            filenames: BTreeMap::new(),
                            reason: group.reason.clone(),
                            series_name: Some(plan.name.clone()),
                            member_file_id: Some(slot.book.file_id.clone()),
                            eligible: false,
                            decision: None,
                        },
                        series: Some(group.id.clone()),
                    },
                );
            }
            found.series.insert(group.id, plan);
        }
        for pair in pairs {
            if !pair.books.iter().any(|b| ids.contains(&b.file_id))
                || pair
                    .books
                    .iter()
                    .any(|b| b.collection == "new" && !ids.contains(&b.file_id))
            {
                continue;
            }
            let phase = if pair.kind == QuickKind::Duplicate {
                ReviewPhase::Duplicates
            } else {
                ReviewPhase::Revisions
            };
            let id = pair_key(phase, &pair.books)?;
            found
                .sources
                .entry(id.clone())
                .or_insert_with(|| CandidateSource {
                    candidate: ReviewCandidate {
                        id,
                        phase,
                        books: pair.books,
                        filenames: BTreeMap::new(),
                        reason: pair.reason,
                        series_name: None,
                        member_file_id: None,
                        eligible: true,
                        decision: None,
                    },
                    series: None,
                });
        }
        let mut filenames = BTreeMap::new();
        let mut path = db.prepare("SELECT current_path FROM files WHERE id=?")?;
        for source in found.sources.values_mut() {
            for book in &source.candidate.books {
                if !filenames.contains_key(&book.file_id) {
                    let value: String = path.query_row([&book.file_id], |row| row.get(0))?;
                    let name = std::path::Path::new(&value)
                        .file_name()
                        .ok_or_else(stale)?
                        .to_string_lossy()
                        .into_owned();
                    filenames.insert(book.file_id.clone(), name);
                }
                source
                    .candidate
                    .filenames
                    .insert(book.file_id.clone(), filenames[&book.file_id].clone());
            }
        }
        Ok(found)
    })();
    db.execute_batch("ROLLBACK TO staged_discovery; RELEASE staged_discovery")?;
    result
}

fn scope(db: &Connection, excluded: &[String]) -> Result<Vec<QuickBook>> {
    let mut stmt=db.prepare(&format!("SELECT f.id,coalesce(w.manual_title,w.display_title),f.collection,f.current_path
        FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id LEFT JOIN file_reviews r ON f.id=r.file_id
        WHERE {QUEUE_ELIGIBILITY} AND f.id NOT IN (SELECT value FROM json_each(?)) ORDER BY f.rowid,f.id"))?;
    let mut rows = stmt.query([hidden_ids_json(excluded)?])?;
    let mut books = Vec::new();
    while let Some(row) = rows.next()? {
        if review_file_present(&row.get::<_, String>(3)?) {
            books.push(QuickBook {
                file_id: row.get(0)?,
                title: row.get(1)?,
                collection: row.get(2)?,
            });
        }
    }
    Ok(books)
}

fn load(db: &Connection, id: &str, version: i64) -> Result<Draft> {
    let raw: Option<String> = db
        .query_row(
            "SELECT draft_json FROM review_sessions WHERE id=? AND version=? AND status='draft'",
            params![id, version],
            |r| r.get(0),
        )
        .optional()?;
    decode(&raw.ok_or_else(stale)?)
}

fn save(db: &Connection, draft: &mut Draft) -> Result<ReviewSession> {
    let version = draft.session.version;
    draft.session.version += 1;
    draft.session.execution_id = None;
    if db.execute("UPDATE review_sessions SET version=?,draft_json=? WHERE id=? AND version=? AND status='draft'",params![draft.session.version,json(draft)?,draft.session.id,version])?!=1 {return Err(stale());}
    Ok(draft.session.clone())
}

fn eliminated(candidate: &ReviewCandidate, decision: &DraftDecision) -> BTreeSet<String> {
    candidate
        .books
        .iter()
        .filter(|b| match decision {
            DraftDecision::Keep { file_id } => file_id != &b.file_id,
            DraftDecision::Hold => b.collection == "new",
            _ => false,
        })
        .map(|b| b.file_id.clone())
        .collect()
}

impl Draft {
    fn pair_sources(&self) -> Result<Vec<ReviewCandidate>> {
        let mut pairs: BTreeMap<_, _> = self
            .discovery
            .sources
            .iter()
            .filter(|(_, s)| s.series.is_none())
            .map(|(id, s)| (id.clone(), s.candidate.clone()))
            .collect();
        // A putative duplicate must receive its own decision before the same pair
        // may be presented for a revision decision.
        let duplicates: Vec<_> = pairs
            .values()
            .filter(|c| c.phase == ReviewPhase::Duplicates)
            .cloned()
            .collect();
        for dup in duplicates {
            let id = pair_key(ReviewPhase::Revisions, &dup.books)?;
            if self
                .choices
                .get(&dup.id)
                .is_some_and(|e| e.decision == DraftDecision::ReferRevision)
            {
                pairs.entry(id.clone()).or_insert(ReviewCandidate {
                    id,
                    phase: ReviewPhase::Revisions,
                    reason: "공통 페이지와 변경된 페이지를 확인해 개정판 검토로 보냈습니다.".into(),
                    ..dup
                });
            } else {
                pairs.remove(&id);
            }
        }
        Ok(pairs.into_values().collect())
    }
    fn removed(&self, pairs: &[ReviewCandidate], through: ReviewPhase) -> BTreeSet<String> {
        pairs
            .iter()
            .filter(|c| c.phase <= through)
            .filter_map(|c| self.choices.get(&c.id).map(|e| eliminated(c, &e.decision)))
            .flatten()
            .collect()
    }
    fn keepers<'a>(&'a self, pairs: &'a [ReviewCandidate]) -> BTreeMap<&'a str, &'a str> {
        pairs
            .iter()
            .flat_map(|pair| {
                let keeper = self
                    .choices
                    .get(&pair.id)
                    .and_then(|entry| match &entry.decision {
                        DraftDecision::Keep { file_id } => Some(file_id.as_str()),
                        _ => None,
                    });
                pair.books.iter().filter_map(move |book| {
                    keeper
                        .filter(|id| *id != book.file_id)
                        .map(|id| (book.file_id.as_str(), id))
                })
            })
            .collect()
    }

    fn series_plan(
        &self,
        id: &str,
        removed: &BTreeSet<String>,
        keepers: &BTreeMap<&str, &str>,
    ) -> Result<SeriesPlan> {
        let source = self.discovery.sources.get(id).ok_or_else(stale)?;
        let group = source.series.as_ref().ok_or_else(stale)?;
        let mut plan = self.discovery.series.get(group).ok_or_else(stale)?.clone();
        let member = source
            .candidate
            .member_file_id
            .as_deref()
            .ok_or_else(stale)?;
        let mut deferred = removed.clone();
        let mut selected = BTreeSet::from([member]);
        for other in self
            .discovery
            .sources
            .values()
            .filter(|s| s.series.as_ref() == Some(group) && s.candidate.id != id)
        {
            let Some(file) = other.candidate.member_file_id.as_deref() else {
                continue;
            };
            match self.choices.get(&other.candidate.id).map(|e| &e.decision) {
                Some(DraftDecision::SkipSeries | DraftDecision::Hold) => {
                    deferred.insert(file.to_owned());
                }
                Some(DraftDecision::Enroll) if !removed.contains(file) => {
                    selected.insert(file);
                }
                _ => {}
            }
        }
        let before: BTreeSet<_> = plan.before.iter().map(|s| &s.work_id).collect();
        let mut replaced = BTreeSet::new();
        for slot in plan.after.iter().filter(|slot| {
            selected.contains(slot.book.file_id.as_str()) && !before.contains(&slot.work_id)
        }) {
            if slot.position.is_none() || plan.series_id.is_none() {
                continue;
            }
            let mut incumbent = plan
                .before
                .iter()
                .filter(|old| old.position == slot.position);
            if let Some(old) = incumbent.next()
                && incumbent.next().is_none()
                && keepers.get(old.book.file_id.as_str()) == Some(&slot.book.file_id.as_str())
                && self
                    .baseline
                    .get(&old.book.file_id)
                    .is_some_and(|b| b.work == old.work_id)
            {
                replaced.insert(&old.work_id);
                if slot.book.file_id == member {
                    plan.replaces = Some(old.clone());
                }
            }
        }
        (plan.after, plan.deferred) = plan.after.into_iter().partition(|slot| {
            if before.contains(&slot.work_id) {
                !replaced.contains(&slot.work_id)
            } else {
                !deferred.contains(&slot.book.file_id)
            }
        });
        let safe = plan.enrollable_file_ids();
        plan.eligible_file_ids = Some(
            safe.iter()
                .filter(|id| id.as_str() == member)
                .cloned()
                .collect(),
        );
        plan.conflicts
            .retain(|c| c.books.iter().all(|b| !deferred.contains(&b.file_id)));
        if plan.conflicts.is_empty()
            && plan
                .after
                .iter()
                .filter_map(|s| s.position)
                .collect::<BTreeSet<_>>()
                .len()
                == plan.after.iter().filter(|s| s.position.is_some()).count()
        {
            plan.issue = plan.group_issue.clone();
        }
        // Check conflicts against the full queue, then show only this proposed
        // change and other enrollments the user has already selected.
        plan.after
            .retain(|s| before.contains(&s.work_id) || selected.contains(s.book.file_id.as_str()));
        plan.gaps = quick_series::gaps(&plan.after);
        Ok(plan)
    }
    fn candidates(&self) -> Result<Vec<ReviewCandidate>> {
        let pairs = self.pair_sources()?;
        let removed = self.removed(&pairs, ReviewPhase::Revisions);
        let duplicate_removed = self.removed(&pairs, ReviewPhase::Duplicates);
        let keepers = self.keepers(&pairs);
        let mut cases = Vec::new();
        for mut c in pairs.iter().cloned() {
            c.decision = self.choices.get(&c.id).map(|e| e.decision.clone());
            let unavailable = if c.phase == ReviewPhase::Duplicates {
                &duplicate_removed
            } else {
                &removed
            };
            if c.decision.is_none() && c.books.iter().any(|b| unavailable.contains(&b.file_id)) {
                continue;
            }
            cases.push(c);
        }
        for source in self
            .discovery
            .sources
            .values()
            .filter(|s| s.series.is_some())
        {
            let mut c = source.candidate.clone();
            if c.books.iter().any(|b| removed.contains(&b.file_id)) {
                continue;
            }
            c.eligible = self
                .series_plan(&c.id, &removed, &keepers)?
                .eligible_file_ids
                .is_some_and(|ids| !ids.is_empty());
            c.decision = self.choices.get(&c.id).map(|e| e.decision.clone());
            cases.push(c);
        }
        cases.sort_by(|a, b| {
            (a.phase, &a.books[0].title, &a.id).cmp(&(b.phase, &b.books[0].title, &b.id))
        });
        Ok(cases)
    }
    fn candidate(&self, id: &str) -> Result<&ReviewCandidate> {
        self.session
            .candidates
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(stale)
    }
}
/// A confirmed purge changes membership and the draft in the same transaction as
/// the catalog tombstone, including when Windows resumes an interrupted deletion.
#[cfg(windows)]
pub(crate) fn forget_purged_incoming(tx: &Transaction<'_>, file_id: &str) -> Result<()> {
    let raw: Option<String> = tx
        .query_row(
            "SELECT draft_json FROM review_sessions WHERE status='draft'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(()) };
    let mut draft: Draft = decode(&raw)?;
    if !draft.session.scope.iter().any(|b| b.file_id == file_id) {
        if draft
            .session
            .excluded_file_ids
            .iter()
            .any(|id| id == file_id)
        {
            draft.session.excluded_file_ids.retain(|id| id != file_id);
            save(tx, &mut draft)?;
        }
        return Ok(());
    }
    draft.session.artist_file_ids.retain(|id| id != file_id);
    draft.session.scope.retain(|b| b.file_id != file_id);
    if draft.session.scope.is_empty() {
        crate::review_execution::discard_review_previews(tx)?;
        tx.execute(
            "UPDATE review_sessions SET status='cancelled' WHERE id=? AND status='draft'",
            [&draft.session.id],
        )?;
        return Ok(());
    }
    rebuild_screened_candidates(tx, &mut draft)?;
    save(tx, &mut draft)?;
    Ok(())
}

fn rebuild_screened_candidates(tx: &Transaction<'_>, draft: &mut Draft) -> Result<()> {
    let next = discover(tx, &draft.session.scope)?;
    // Only saved judgments whose group composition changed need a new series decision.
    draft.choices.retain(|id, _| {
        !draft
            .discovery
            .sources
            .get(id)
            .and_then(|s| s.series.as_ref())
            .is_some_and(|group| next.series.get(group) != draft.discovery.series.get(group))
    });
    draft.discovery = next;
    let required: BTreeSet<_> = draft
        .session
        .scope
        .iter()
        .chain(
            draft
                .discovery
                .sources
                .values()
                .flat_map(|s| &s.candidate.books),
        )
        .map(|b| b.file_id.clone())
        .collect();
    draft.baseline.retain(|id, _| required.contains(id));
    for id in required {
        if !draft.baseline.contains_key(&id) {
            draft.baseline.insert(id.clone(), binding(tx, &id)?);
        }
    }
    draft.session.candidates = draft.candidates()?;
    draft
        .choices
        .retain(|id, _| draft.session.candidates.iter().any(|c| c.id == *id));
    let rows: Vec<_> = draft
        .session
        .candidates
        .iter()
        .filter(|c| c.phase == draft.session.phase)
        .collect();
    if let Some(i) = rows
        .iter()
        .position(|c| Some(&c.id) == draft.session.candidate_id.as_ref())
    {
        draft.session.index = i;
    } else {
        draft.session.index = draft.session.index.min(rows.len().saturating_sub(1));
        draft.session.candidate_id = None;
        draft.session.page_index = 0;
    }
    Ok(())
}

impl Library {
    pub fn review_session_start(
        &self,
        expected_revision: i64,
        excluded_file_ids: &[String],
        displayed_file_ids: &[String],
    ) -> Result<ReviewSession> {
        self.review_session_screened(
            expected_revision,
            excluded_file_ids,
            displayed_file_ids,
            None,
        )
    }

    pub fn review_session_screened(
        &self,
        expected_revision: i64,
        excluded_file_ids: &[String],
        displayed_file_ids: &[String],
        previous: Option<(&str, i64)>,
    ) -> Result<ReviewSession> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let already: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM review_sessions WHERE status IN ('draft','approved') OR (status='complete' AND dismissed=0))",
            [],
            |r| r.get(0),
        )?;
        if already && previous.is_none() {
            return Err(invalid("기존 검토 세션을 이어가주세요.").into());
        }
        let revision: i64 =
            tx.query_row("SELECT revision FROM catalog_meta WHERE id=1", [], |r| {
                r.get(0)
            })?;
        let shown: BTreeSet<_> = displayed_file_ids.iter().collect();
        let excluded: BTreeSet<_> = excluded_file_ids.iter().collect();
        let mut scope = scope(&tx, &[])?;
        if expected_revision != revision
            || shown.len() != displayed_file_ids.len()
            || !excluded.is_subset(&shown)
            || shown != scope.iter().map(|b| &b.file_id).collect()
        {
            return Err(stale());
        }
        scope.retain(|b| !excluded.contains(&b.file_id));
        if scope.is_empty() {
            return Err(invalid("검토할 새 작품을 한 개 이상 남겨주세요.").into());
        }
        let included: BTreeSet<_> = scope.iter().map(|b| &b.file_id).collect();
        let artist_file_ids: Vec<_> = crate::review_screening::artist_destinations(&tx)?
            .into_iter()
            .filter(|id| included.contains(id))
            .collect();
        for id in &artist_file_ids {
            crate::retention::require_preferred_artist(&tx, id)?;
        }
        if let Some((id, version)) = previous {
            let mut draft = load(&tx, id, version)?;
            let scope_changed =
                included != draft.session.scope.iter().map(|b| &b.file_id).collect();
            if scope_changed {
                draft.session.scope = scope;
                draft.session.phase = ReviewPhase::Duplicates;
                draft.session.candidate_id = None;
                draft.session.index = 0;
                draft.session.page_index = 0;
                rebuild_screened_candidates(&tx, &mut draft)?;
            }
            draft.session.excluded_file_ids = excluded.into_iter().cloned().collect();
            draft.session.artist_file_ids = artist_file_ids;
            let session = save(&tx, &mut draft)?;
            tx.commit()?;
            return Ok(session);
        }
        let discovery = discover(&tx, &scope)?;
        let mut baseline = BTreeMap::new();
        for book in scope
            .iter()
            .chain(discovery.sources.values().flat_map(|s| &s.candidate.books))
        {
            if !baseline.contains_key(&book.file_id) {
                baseline.insert(book.file_id.clone(), binding(&tx, &book.file_id)?);
            }
        }
        let id = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let mut draft = Draft {
            session: ReviewSession {
                id,
                version: 1,
                phase: ReviewPhase::Duplicates,
                index: 0,
                candidate_id: None,
                page_index: 0,
                differences_only: false,
                status: "draft".into(),
                execution_id: None,
                scope,
                excluded_file_ids: excluded.into_iter().cloned().collect(),
                artist_file_ids,
                candidates: vec![],
            },
            discovery,
            choices: BTreeMap::new(),
            baseline,
        };
        draft.session.candidates = draft.candidates()?;
        tx.execute(
            "INSERT INTO review_sessions(id,version,status,draft_json) VALUES(?,1,'draft',?)",
            params![draft.session.id, json(&draft)?],
        )?;
        tx.execute("DELETE FROM review_screening", [])?;
        tx.commit()?;
        Ok(draft.session)
    }

    pub fn review_session_active(&self) -> Result<Option<ReviewSession>> {
        let db = self.catalog.database.read()?;
        let row:Option<(String,String,Option<String>)>=db.query_row("SELECT s.draft_json,s.status,
            (SELECT id FROM staged_review_executions e WHERE e.session_id=s.id AND e.version=s.version ORDER BY rowid DESC LIMIT 1)
            FROM review_sessions s WHERE s.status IN ('draft','approved') OR (s.status='complete' AND s.dismissed=0) ORDER BY s.rowid DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        row.map(|(raw, status, execution_id)| {
            let mut session = decode::<Draft>(&raw)?.session;
            session.status = status;
            session.execution_id = execution_id;
            Ok(session)
        })
        .transpose()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn review_session_cursor(
        &self,
        id: &str,
        version: i64,
        phase: ReviewPhase,
        index: usize,
        candidate_id: Option<&str>,
        page_index: usize,
        differences_only: bool,
    ) -> Result<ReviewSession> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut draft = load(&tx, id, version)?;
        let mut rows = draft.session.candidates.iter().filter(|c| c.phase == phase);
        if let Some(id) = candidate_id {
            if rows.nth(index).is_none_or(|c| c.id != id) {
                return Err(stale());
            }
        } else if index >= rows.count().max(1) {
            return Err(stale());
        }
        draft.session.phase = phase;
        draft.session.index = index;
        draft.session.candidate_id = candidate_id.map(str::to_owned);
        draft.session.page_index = page_index;
        draft.session.differences_only = differences_only;
        let session = save(&tx, &mut draft)?;
        tx.commit()?;
        Ok(session)
    }

    fn review_evidence(
        &self,
        db: &Connection,
        draft: &Draft,
        candidate: &ReviewCandidate,
    ) -> Result<ReviewDetail> {
        let ids = &candidate.books;
        let mut bindings = Vec::new();
        for b in ids {
            bindings.push(checked_binding(db, &b.file_id)?);
        }
        let (details, proof) = if candidate.phase == ReviewPhase::Series {
            let pairs = draft.pair_sources()?;
            let removed = draft.removed(&pairs, ReviewPhase::Revisions);
            let plan = draft.series_plan(&candidate.id, &removed, &draft.keepers(&pairs))?;
            let slot = plan
                .after
                .iter()
                .find(|s| Some(&s.book.file_id) == candidate.member_file_id.as_ref())
                .ok_or_else(stale)?;
            let group = draft
                .discovery
                .sources
                .get(&candidate.id)
                .and_then(|s| s.series.as_ref())
                .and_then(|id| draft.discovery.series.get(id))
                .ok_or_else(stale)?;
            let conflicting: Vec<_> = group
                .after
                .iter()
                .filter(|s| s.position.is_some() && s.position == slot.position)
                .collect();
            let before: Vec<_> = plan
                .before
                .iter()
                .map(|s| (&s.work_id, s.position))
                .collect();
            let proof = json(&(
                &plan.name,
                &plan.series_id,
                slot,
                before,
                conflicting,
                &plan.group_issue,
            ))?;
            let proof = match &plan.replaces {
                Some(old) => json(&(proof, old))?,
                None => proof,
            };
            (QuickDetails::Series { plan }, proof)
        } else {
            let [left, right] = ids.as_slice() else {
                return Err(stale());
            };
            let comp = self.quick_compare_archives(&left.file_id, &right.file_id, true);
            let (proof, comparison_issue) = match &comp {
                Ok(c) => (json(&(&c.left_sha, &c.right_sha))?, None),
                Err(e) => ("unavailable".into(), Some(e.to_string())),
            };
            let comparison = comp.ok();
            let identical_archive = comparison.as_ref().is_some_and(|c| c.identical_archive);
            let diff = comparison.and_then(|c| c.diff);
            let exact = identical_archive || diff.as_ref().is_some_and(|d| d.complete && d.exact);
            let partial = diff.as_ref().is_some_and(|d| {
                d.complete
                    && d.rows.iter().any(|r| {
                        matches!(
                            r.change,
                            PageChange::Unchanged | PageChange::Reencoded | PageChange::Resolution
                        )
                    })
            });
            let alternative = if candidate.phase == ReviewPhase::Duplicates && !exact && partial {
                Some(QuickCandidate {
                    id: pair_key(ReviewPhase::Revisions, ids)?,
                    kind: QuickKind::Revision,
                    books: ids.clone(),
                    reason: "공통 페이지와 변경된 페이지 확인".into(),
                    state: crate::QuickState::Pending,
                })
            } else {
                None
            };
            let suggested_keeper = if exact && left.collection != "new" {
                Some(left.file_id.clone())
            } else {
                diff.as_ref().and_then(|d| d.recommendation).map(|s| {
                    match s {
                        EditionSide::Left => left,
                        EditionSide::Right => right,
                    }
                    .file_id
                    .clone()
                })
            };
            let edition = |b: &QuickBook| -> Result<QuickEdition> {
                let e = crate::query::detail_from(db, &b.file_id)?;
                let (final_path, storage_problem) = if b.collection == "new" {
                    let target = crate::retention::storage_path(db)?
                        .ok_or_else(|| invalid("관리 저장소를 먼저 선택해주세요.").into())
                        .and_then(|root| {
                            Self::review_retention_target(
                                db,
                                &b.file_id,
                                std::path::Path::new(&root),
                                &BTreeSet::new(),
                            )
                        });
                    match target {
                        Ok(p) => (Some(p), None),
                        Err(e) => (None, Some(e.to_string())),
                    }
                } else {
                    (Some(e.path.clone()), None)
                };
                Ok(QuickEdition {
                    book: b.clone(),
                    path: e.path,
                    size: e.file_size,
                    final_path,
                    storage_problem,
                })
            };
            let details = QuickDetails::Files {
                editions: Box::new([edition(left)?, edition(right)?]),
                diff,
                comparison_issue,
                identical_archive,
                suggested_keeper,
                alternative,
            };
            (details, pair_proof(db, &bindings, &proof)?)
        };
        let token = evidence_token(&draft.session.id, candidate, &bindings, &proof)?;
        Ok(ReviewDetail {
            candidate: candidate.clone(),
            details,
            token,
        })
    }

    pub fn review_session_detail(
        &self,
        id: &str,
        version: i64,
        candidate_id: &str,
    ) -> Result<ReviewDetail> {
        let mut db = self.catalog.database.read()?;
        let tx = db.transaction()?;
        let draft = load(&tx, id, version)?;
        let candidate = draft.candidate(candidate_id)?;
        self.review_evidence(&tx, &draft, candidate)
    }

    fn checked_choice(
        &self,
        db: &Connection,
        draft: &Draft,
        candidate: &ReviewCandidate,
        evidence_token: &str,
        decision: DraftDecision,
    ) -> Result<Evidence> {
        let detail = self.review_evidence(db, draft, candidate)?;
        if evidence_token != detail.token {
            return Err(stale());
        }
        let allowed = match (&detail.details, &decision) {
            (_, DraftDecision::Hold) => true,
            (QuickDetails::Files { .. }, DraftDecision::KeepSeparate) => true,
            (QuickDetails::Files { alternative, .. }, DraftDecision::ReferRevision) => {
                alternative.is_some()
            }
            (
                QuickDetails::Files {
                    identical_archive,
                    diff,
                    ..
                },
                DraftDecision::Keep { file_id },
            ) => {
                candidate.books.iter().any(|b| &b.file_id == file_id)
                    && diff.as_ref().is_some_and(|d| {
                        d.complete
                            && (candidate.phase == ReviewPhase::Revisions
                                || *identical_archive
                                || d.exact)
                    })
            }
            (QuickDetails::Series { .. }, DraftDecision::SkipSeries) => true,
            (QuickDetails::Series { .. }, DraftDecision::Enroll) => candidate.eligible,
            _ => false,
        };
        if !allowed {
            return Err(invalid("이 근거로는 선택한 결정을 저장할 수 없습니다.").into());
        }
        Ok(Evidence {
            token: detail.token,
            details: detail.details,
            decision,
        })
    }

    pub fn review_session_decide(
        &self,
        id: &str,
        version: i64,
        candidate_id: &str,
        evidence_token: &str,
        decision: impl Into<Option<DraftDecision>>,
    ) -> Result<ReviewSession> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut draft = load(&tx, id, version)?;
        let candidate = draft.candidate(candidate_id)?.clone();
        let next = decision
            .into()
            .map(|d| self.checked_choice(&tx, &draft, &candidate, evidence_token, d))
            .transpose()?;
        let previous = draft.choices.remove(candidate_id);
        let changed = previous.as_ref().map(|e| (&e.token, &e.decision))
            != next.as_ref().map(|e| (&e.token, &e.decision));
        if changed {
            let old = previous
                .as_ref()
                .map(|e| eliminated(&candidate, &e.decision))
                .unwrap_or_default();
            let removed = next
                .as_ref()
                .map(|e| eliminated(&candidate, &e.decision))
                .unwrap_or_default();
            let impacted: BTreeSet<_> = old.symmetric_difference(&removed).cloned().collect();
            let referred = [previous.as_ref(), next.as_ref()]
                .into_iter()
                .flatten()
                .any(|e| e.decision == DraftDecision::ReferRevision);
            let ref_id = pair_key(ReviewPhase::Revisions, &candidate.books)?;
            for other in &draft.session.candidates {
                let overlaps = other.books.iter().any(|b| impacted.contains(&b.file_id));
                let dependent = other.phase >= candidate.phase && overlaps
                    || candidate.phase == ReviewPhase::Duplicates && referred && other.id == ref_id;
                if other.id != candidate_id && dependent {
                    draft.choices.remove(&other.id);
                }
            }
            if next.is_some() {
                for book in &candidate.books {
                    draft
                        .baseline
                        .insert(book.file_id.clone(), checked_binding(&tx, &book.file_id)?);
                }
            }
        }
        if let Some(choice) = next {
            draft.choices.insert(candidate_id.to_owned(), choice);
        }
        draft.session.candidates = draft.candidates()?;
        // Undoing a skip can block another enrollment into the same numbered slot.
        let blocked: Vec<_> = draft
            .session
            .candidates
            .iter()
            .filter(|c| {
                c.phase == ReviewPhase::Series
                    && !c.eligible
                    && c.decision == Some(DraftDecision::Enroll)
            })
            .map(|c| c.id.clone())
            .collect();
        for id in blocked {
            draft.choices.remove(&id);
        }
        draft.session.candidates = draft.candidates()?;
        draft
            .choices
            .retain(|id, _| draft.session.candidates.iter().any(|c| c.id == *id));
        if let Some(id) = draft.session.candidate_id.as_deref() {
            if let Some(index) = draft
                .session
                .candidates
                .iter()
                .filter(|c| c.phase == draft.session.phase)
                .position(|c| c.id == id)
            {
                draft.session.index = index;
            } else {
                draft.session.candidate_id = None;
                draft.session.index = 0;
                draft.session.page_index = 0;
            }
        }
        let session = save(&tx, &mut draft)?;
        tx.commit()?;
        Ok(session)
    }

    pub fn review_session_acknowledge(&self, id: &str, version: i64) -> Result<()> {
        let db = self.catalog.database.write()?;
        if db.execute(
            "UPDATE review_sessions SET dismissed=1 WHERE id=? AND version=? AND status='complete'",
            params![id, version],
        )? != 1
        {
            return Err(stale());
        }
        Ok(())
    }
    pub fn review_session_cancel(&self, id: &str, version: i64) -> Result<()> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let draft = load(&tx, id, version)?;
        tx.execute(
            "INSERT INTO review_screening(id,excluded_json,page) VALUES(1,?,0)
             ON CONFLICT(id) DO UPDATE SET excluded_json=excluded.excluded_json,page=0",
            [json(&draft.session.excluded_file_ids)?],
        )?;
        crate::review_execution::discard_review_previews(&tx)?;
        tx.execute("UPDATE review_sessions SET status='cancelled' WHERE id=? AND version=? AND status='draft'",params![id,version])?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn validated_review_session(
        &self,
        db: &Transaction<'_>,
        id: &str,
        version: i64,
        mut preview_hashes: Option<&mut crate::review_execution::ReviewHashes>,
    ) -> Result<ExecutionDraft> {
        let mut draft = load(db, id, version)?;
        let mut issues = BTreeMap::new();
        for book in &draft.session.scope {
            match checked_binding(db, &book.file_id) {
                Ok(actual) if Some(&actual) == draft.baseline.get(&book.file_id) => (),
                _ => {
                    issues.insert(
                        book.file_id.clone(),
                        "처음 확인한 파일의 경로·내용 또는 검토 상태가 변경되었습니다.".to_owned(),
                    );
                }
            }
        }
        // Only selected relation and series changes depend on comparison evidence.
        // Unselected candidates leave each scoped incoming file on its ordinary storage path.
        let has_effect = |decision: &DraftDecision| {
            matches!(
                decision,
                DraftDecision::Keep { .. } | DraftDecision::KeepSeparate | DraftDecision::Enroll
            )
        };
        let current = if draft.choices.values().any(|e| has_effect(&e.decision)) {
            draft.discovery = discover(db, &draft.session.scope)?;
            draft
                .candidates()?
                .into_iter()
                .map(|c| (c.id.clone(), c))
                .collect::<BTreeMap<_, _>>()
        } else {
            BTreeMap::new()
        };
        let mut selections = Vec::new();
        for candidate in &draft.session.candidates {
            let Some(choice) = draft.choices.get(&candidate.id) else {
                continue;
            };
            selections.push((candidate.clone(), choice.details.clone()));
            if !has_effect(&choice.decision) {
                continue;
            }
            let valid = current.get(&candidate.id).is_some_and(|row| {
                if choice.decision == DraftDecision::Enroll && !row.eligible {
                    return false;
                }
                let token = match (&choice.details, preview_hashes.as_deref_mut()) {
                    (
                        QuickDetails::Files {
                            diff: Some(diff), ..
                        },
                        Some(hashes),
                    ) if diff.complete => preview_pair_token(db, &draft.session.id, row, hashes),
                    _ => self
                        .review_evidence(db, &draft, row)
                        .map(|detail| detail.token),
                };
                token.is_ok_and(|token| token == choice.token)
            });
            if !valid {
                let issue = "비교 근거나 시리즈 구성이 바뀌어 재검토가 필요합니다.";
                issues.insert(candidate.id.clone(), issue.to_owned());
                for book in &candidate.books {
                    issues
                        .entry(book.file_id.clone())
                        .or_insert_with(|| issue.to_owned());
                }
            }
        }
        Ok(ExecutionDraft {
            session: draft.session,
            selections,
            issues,
        })
    }
}

impl Library {
    /// Refresh the frozen membership against new evidence without enrolling new arrivals.
    pub fn review_session_refresh(&self, id: &str, version: i64) -> Result<ReviewSession> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut draft = load(&tx, id, version)?;
        let mut changed_files = BTreeSet::new();
        for book in &mut draft.session.scope {
            let Ok(entry) = crate::query::detail_from(&tx, &book.file_id) else {
                continue;
            };
            book.title = entry.title.clone();
            if let Ok(b) = checked_binding(&tx, &book.file_id)
                && b.collection == "new"
            {
                if draft.baseline.get(&book.file_id) != Some(&b) {
                    changed_files.insert(book.file_id.clone());
                }
                draft.baseline.insert(book.file_id.clone(), b);
            }
        }
        draft.discovery = discover(&tx, &draft.session.scope)?;
        // A previously hidden downstream case can become visible as an invalid upstream
        // choice is removed. Iterate in phase order until the surviving choices are stable.
        let mut revisit = BTreeSet::new();
        loop {
            let candidates = draft.candidates()?;
            let mut invalidated = BTreeSet::new();
            for (id, evidence) in &draft.choices {
                let current = candidates.iter().find(|c| &c.id == id);
                let valid = current.is_some_and(|c| {
                    !(evidence.decision == DraftDecision::Enroll && !c.eligible)
                        && !c.books.iter().any(|b| changed_files.contains(&b.file_id))
                        && self
                            .review_evidence(&tx, &draft, c)
                            .is_ok_and(|detail| detail.token == evidence.token)
                });
                if !valid {
                    invalidated.insert(id.clone());
                }
            }
            if invalidated.is_empty() {
                draft.session.candidates = candidates;
                break;
            }
            revisit.extend(invalidated.iter().cloned());
            draft.choices.retain(|id, _| !invalidated.contains(id));
        }
        // Optional, untouched rows should not take focus after a refresh.
        if let Some(row) = draft
            .session
            .candidates
            .iter()
            .find(|row| revisit.contains(&row.id))
        {
            draft.session.phase = row.phase;
            draft.session.index = draft
                .session
                .candidates
                .iter()
                .filter(|c| c.phase == row.phase)
                .position(|c| c.id == row.id)
                .unwrap_or(0);
            draft.session.candidate_id = None;
            draft.session.page_index = 0;
        } else {
            let rows = draft
                .session
                .candidates
                .iter()
                .filter(|row| row.phase == draft.session.phase);
            if let Some(id) = draft.session.candidate_id.as_deref() {
                if let Some(index) = rows.clone().position(|row| row.id == id) {
                    draft.session.index = index;
                } else {
                    draft.session.candidate_id = None;
                    draft.session.page_index = 0;
                }
            }
            draft.session.index = draft.session.index.min(rows.count().saturating_sub(1));
        }
        let session = save(&tx, &mut draft)?;
        tx.commit()?;
        Ok(session)
    }
}
