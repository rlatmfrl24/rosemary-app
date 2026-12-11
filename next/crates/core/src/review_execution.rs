use crate::{
    CatalogError, Library, LibraryError, RelationKind, curation_index, mutation, paths,
    quick_curation::{QuickBook, QuickDetails},
    relationships,
    review_session::{DraftDecision, ExecutionDraft, ReviewPhase},
    transfer,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

type Result<T> = std::result::Result<T, LibraryError>;
fn invalid(message: impl Into<String>) -> LibraryError {
    LibraryError::Invalid(message.into())
}
fn nonce(db: &Connection) -> Result<String> {
    Ok(db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewExecution {
    pub id: String,
    pub session_id: String,
    pub version: i64,
    pub state: String,
    pub items: Vec<ReviewExecutionItem>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewExecutionItem {
    pub key: String,
    pub candidate_id: String,
    pub kind: String,
    pub file_id: String,
    pub title: String,
    pub source_path: String,
    pub target_path: Option<String>,
    pub detail: String,
    pub status: String,
    pub error: Option<String>,
    pub series_name: Option<String>,
    pub position: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_title: Option<String>,
    pub keeper_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Binding {
    id: String,
    path: String,
    stamp: String,
    sha: String,
    collection: String,
    root: String,
    title: String,
    edition: String,
    work: String,
    review_version: i64,
}
#[derive(Serialize, Deserialize)]
enum Operation {
    Keep,
    Retain {
        #[serde(default)]
        artist: bool,
        root: String,
        root_stamp: String,
    },
    Relation {
        other: String,
        kind: Option<RelationKind>,
        before: Option<(String, String, String, Option<String>, i64)>,
    },
    Trash {
        keeper: String,
        token: String,
        operation: String,
        relation: RelationKind,
    },
    Series {
        id: String,
        existing: bool,
        work: String,
        #[serde(default)]
        replaces: Option<crate::quick_series::SeriesSlot>,
    },
    Defer,
}
#[derive(Serialize, Deserialize)]
struct Step {
    item: ReviewExecutionItem,
    action: Operation,
    guards: Vec<String>,
}
#[derive(Serialize, Deserialize, Default)]
struct Plan {
    files: BTreeMap<String, Binding>,
    steps: Vec<Step>,
}

pub(crate) fn discard_review_previews(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM staged_review_results WHERE execution_id IN (
            SELECT id FROM staged_review_executions WHERE state='prepared'
         );
         DELETE FROM staged_review_executions WHERE state='prepared';",
    )?;
    Ok(())
}

pub(crate) fn require_review_execution_finished(db: &Connection) -> Result<()> {
    let active: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM review_sessions WHERE status='approved')",
        [],
        |r| r.get(0),
    )?;
    if active {
        return Err(invalid(
            "신작 검토의 승인된 보관 작업을 마친 뒤 복원해주세요.",
        ));
    }
    Ok(())
}

fn identity(db: &Connection, id: &str) -> Result<(String, String, i64)> {
    Ok(db.query_row("SELECT f.edition_id,e.work_id,coalesce(r.version,0) FROM files f JOIN editions e ON e.id=f.edition_id LEFT JOIN file_reviews r ON r.file_id=f.id WHERE f.id=?", [id], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)
}
fn contents(path: &Path) -> Result<(transfer::Directories, File, String)> {
    let dirs = transfer::read_only_directories(path.parent().ok_or(CatalogError::InvalidPath)?)?;
    let mut f = transfer::locked_file(path, false)?;
    let sha = transfer::hash(&mut f)?;
    Ok((dirs, f, sha))
}
/// Only digests previously verified on this exact native file identity can replace
/// a preview read. Approval always hashes the locked files again.
#[derive(Default)]
pub(crate) struct ReviewHashes {
    verified: BTreeMap<String, (String, String)>,
    read_from_disk: bool,
}

impl ReviewHashes {
    fn for_session(db: &Connection, session: &str) -> Result<Self> {
        let mut hashes = Self::default();
        let latest: Option<String>=db.query_row(
            "SELECT id FROM staged_review_executions WHERE session_id=? ORDER BY rowid DESC LIMIT 1",
            [session],|row|row.get(0)).optional()?;
        let Some(id) = latest else {
            return Ok(hashes);
        };
        // A failed integrity check must be recoverable even if an old digest cache was damaged.
        hashes.read_from_disk = db.query_row("SELECT EXISTS(SELECT 1 FROM staged_review_results WHERE execution_id=? AND status IN ('rereview','failed'))", [&id], |row|row.get(0))?;
        if !hashes.read_from_disk {
            hashes.verified = db
                .prepare(
                    "SELECT f.key, json_extract(f.value,'$.stamp'),json_extract(f.value,'$.sha')
                 FROM staged_review_executions e,json_each(e.plan_json,'$.files') f WHERE e.id=?",
                )?
                .query_map([id], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(hashes)
    }
    pub(crate) fn get(
        &mut self,
        db: &Connection,
        id: &str,
        path: &str,
        stamp: &str,
    ) -> Result<String> {
        let cached=match self.verified.get(id) {
            Some((known,sha)) if known==stamp => Some(sha.clone()),
            _ if self.read_from_disk => None,
            _ => db.prepare_cached(
                "SELECT archive_sha FROM file_manifests WHERE file_id=?1 AND stamp=?2
                 UNION ALL SELECT sha256 FROM quick_archive_hashes WHERE file_id=?1 AND stamp=?2 LIMIT 1"
            )?.query_row(params![id,stamp], |row| row.get(0)).optional()?,
        };
        let path = Path::new(path);
        let _dirs =
            transfer::read_only_directories(path.parent().ok_or(CatalogError::InvalidPath)?)?;
        let mut file = transfer::locked_file(path, false)?;
        let sha = match cached
            .filter(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            Some(digest) => digest.to_ascii_lowercase(),
            None => transfer::hash(&mut file)?,
        };
        if paths::identity(path)?.stamp != stamp {
            return Err(invalid("미리보기를 준비하는 동안 파일이 변경되었습니다."));
        }
        self.verified
            .insert(id.to_owned(), (stamp.to_owned(), sha.clone()));
        Ok(sha)
    }
}

fn bind(db: &Connection, id: &str, hashes: &mut ReviewHashes) -> Result<Binding> {
    crate::quick_curation::available_for_other_work(db, id)?;
    let entry = crate::query::registered_entry_from(db, id)?;
    Library::validate_registered_entry(&entry)?;
    let sha = hashes.get(
        db,
        id,
        &entry.path,
        entry
            .native_stamp
            .as_deref()
            .ok_or(CatalogError::InvalidPath)?,
    )?;
    Library::validate_registered_entry(&entry)?;
    let (edition, work, review_version) = identity(db, id)?;
    Ok(Binding {
        id: id.into(),
        path: entry.path.clone(),
        title: entry.title.clone(),
        stamp: entry.native_stamp.unwrap_or_default(),
        sha,
        root: entry.root_path.unwrap_or_default(),
        collection: entry.item.collection,
        edition,
        work,
        review_version,
    })
}
fn verify(
    db: &Connection,
    b: &Binding,
    retained: Option<&str>,
) -> Result<(transfer::Directories, File)> {
    crate::quick_curation::available_for_other_work(db, &b.id)?;
    let entry = crate::query::registered_entry_from(db, &b.id)?;
    let (edition, work, version) = identity(db, &b.id)?;
    if entry.path != retained.unwrap_or(&b.path)
        || edition != b.edition
        || work != b.work
        || entry.title != b.title
        || (retained.is_none()
            && (entry.native_stamp.as_deref() != Some(&b.stamp)
                || entry.collection != b.collection
                || version != b.review_version))
    {
        return Err(invalid(
            "파일 위치, 작품 정보 또는 검토 판단이 변경되었습니다.",
        ));
    }
    Library::validate_registered_entry(&entry)?;
    let (dirs, file, sha) = contents(Path::new(&entry.path))?;
    if sha != b.sha {
        return Err(invalid(
            "최종 미리보기에서 확인한 파일 내용이 변경되었습니다.",
        ));
    }
    Library::validate_registered_entry(&entry)?;
    Ok((dirs, file))
}
type RelationState = (String, String, String, Option<String>, i64);
fn relation_state(db: &Connection, a: &Binding, b: &Binding) -> Result<Option<RelationState>> {
    let id = crate::curation::pair_key(&a.edition, &b.edition);
    Ok(db.query_row("SELECT left_edition,right_edition,state,chosen_kind,version FROM curation_relations WHERE id=? AND manual=1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?)
}
fn agreed_relation(
    db: &Connection,
    loser: &Binding,
    keeper: &Binding,
    kind: RelationKind,
) -> Result<bool> {
    if loser.edition == keeper.edition {
        return Ok(true);
    }
    Ok(
        relation_state(db, loser, keeper)?.is_some_and(|(left, right, state, k, _)| {
            state == "accepted"
                && k.as_deref() == Some(kind.code())
                && (!kind.directed() || (left == loser.edition && right == keeper.edition))
        }),
    )
}
fn step(
    db: &Connection,
    book: &QuickBook,
    candidate: &str,
    kind: &str,
    detail: &str,
    guards: Vec<String>,
    action: Operation,
) -> Step {
    let path = db
        .query_row(
            "SELECT current_path FROM files WHERE id=?",
            [&book.file_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or_default();
    Step {
        item: ReviewExecutionItem {
            key: String::new(),
            candidate_id: candidate.into(),
            kind: kind.into(),
            file_id: book.file_id.clone(),
            title: book.title.clone(),
            source_path: path,
            target_path: None,
            detail: detail.into(),
            status: if matches!(action, Operation::Defer) {
                "deferred"
            } else {
                "pending"
            }
            .into(),
            error: None,
            series_name: None,
            position: None,
            replaced_title: None,
            keeper_id: None,
        },
        action,
        guards,
    }
}
fn mark(item: &mut ReviewExecutionItem, error: impl ToString) {
    item.status = "rereview".into();
    item.error = Some(error.to_string());
}

#[cfg(windows)]
fn trash_token(library: &Library, id: &str) -> Result<String> {
    Ok(library
        .prepare_trash_locked(id, crate::StoredArchiveAction::Trash, true)?
        .fingerprint)
}
#[cfg(not(windows))]
fn trash_token(_: &Library, _: &str) -> Result<String> {
    Err(invalid("휴지통 이동은 Windows에서 사용할 수 있습니다."))
}

impl Library {
    fn plan_review(
        &self,
        db: &Transaction<'_>,
        draft: ExecutionDraft,
        hashes: &mut ReviewHashes,
    ) -> Result<Plan> {
        let mut plan = Plan::default();
        let mut issues = draft.issues;
        let scoped: BTreeSet<_> = draft
            .session
            .scope
            .iter()
            .map(|b| b.file_id.clone())
            .collect();
        let excluded: BTreeSet<_> = draft.session.excluded_file_ids.iter().cloned().collect();
        let mut books: BTreeMap<_, _> = draft
            .session
            .scope
            .iter()
            .map(|b| (b.file_id.clone(), b.clone()))
            .collect();
        for id in &excluded {
            if let Ok(entry) = crate::query::registered_entry_from(db, id) {
                books.insert(
                    id.clone(),
                    QuickBook {
                        file_id: id.clone(),
                        title: entry.title.clone(),
                        collection: entry.collection.clone(),
                    },
                );
            }
        }
        let mut owners: BTreeMap<String, String> = BTreeMap::new();
        let mut guards: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut held = BTreeSet::new();
        let mut winners = BTreeSet::new();
        let mut losers = BTreeMap::new();
        let mut series_ids: BTreeMap<String, String> = BTreeMap::new();
        let mut independent = BTreeSet::new();
        for candidate in &draft.session.candidates {
            if candidate.decision.is_none()
                || matches!(candidate.decision, Some(DraftDecision::ReferRevision))
            {
                continue;
            }
            let members: Vec<_> = candidate
                .books
                .iter()
                .filter(|b| {
                    candidate
                        .member_file_id
                        .as_ref()
                        .is_none_or(|m| m == &b.file_id)
                })
                .collect();
            if members.iter().any(|b| excluded.contains(&b.file_id)) {
                continue;
            }
            for b in &members {
                books.insert(b.file_id.clone(), (*b).clone());
                owners
                    .entry(b.file_id.clone())
                    .or_insert_with(|| candidate.id.clone());
                guards
                    .entry(b.file_id.clone())
                    .or_default()
                    .extend(members.iter().map(|other| other.file_id.clone()));
                if let Some(e) = issues.get(&candidate.id).cloned() {
                    issues.insert(b.file_id.clone(), e);
                }
                if matches!(candidate.decision, Some(DraftDecision::SkipSeries)) {
                    independent.insert(b.file_id.clone());
                }
                if matches!(candidate.decision, Some(DraftDecision::Hold)) {
                    held.insert(b.file_id.clone());
                }
            }
        }
        for (id, b) in &books {
            if excluded.contains(id) || held.contains(id) {
                continue;
            }
            if !scoped.contains(id) && !owners.contains_key(id) {
                continue;
            }
            match bind(db, &b.file_id, hashes) {
                Ok(binding) => {
                    plan.files.insert(id.clone(), binding);
                }
                Err(e) => {
                    issues.insert(id.clone(), e.to_string());
                }
            }
        }
        let mut links = Vec::new();
        let mut trash = Vec::new();
        let mut series = Vec::new();
        for (candidate, details) in draft.selections {
            let ids: Vec<_> = candidate.books.iter().map(|b| b.file_id.clone()).collect();
            let decision = candidate.decision.as_ref();
            if matches!(
                decision,
                Some(DraftDecision::ReferRevision | DraftDecision::Hold)
            ) {
                continue;
            }
            match (&details, decision) {
                (
                    QuickDetails::Files {
                        identical_archive,
                        diff,
                        ..
                    },
                    Some(DraftDecision::Keep { .. } | DraftDecision::KeepSeparate),
                ) => {
                    let [a, b] = candidate.books.as_slice() else {
                        return Err(invalid("두 판본의 검토 기록을 확인해주세요."));
                    };
                    if ids.iter().any(|id| excluded.contains(id))
                        || !ids.iter().any(|id| scoped.contains(id))
                    {
                        continue;
                    }
                    let (loser, keeper, kind) = match decision {
                        Some(DraftDecision::Keep { file_id }) => {
                            let (loser, keeper) = if file_id == &a.file_id {
                                (b, a)
                            } else if file_id == &b.file_id {
                                (a, b)
                            } else {
                                return Err(invalid("승인한 대표 파일이 비교 범위 밖에 있습니다."));
                            };
                            let exact = diff
                                .as_ref()
                                .is_some_and(|d| d.complete && (*identical_archive || d.exact));
                            let kind = if exact {
                                RelationKind::Duplicate
                            } else if matches!(candidate.phase, ReviewPhase::Revisions)
                                && !exact
                                && diff.as_ref().is_some_and(|d| d.complete)
                            {
                                RelationKind::Revision
                            } else {
                                for id in &ids {
                                    issues.insert(
                                        id.clone(),
                                        "비교 근거를 다시 확인해주세요.".into(),
                                    );
                                }
                                continue;
                            };
                            if losers
                                .insert(loser.file_id.clone(), keeper.file_id.clone())
                                .is_some()
                            {
                                issues.insert(
                                    loser.file_id.clone(),
                                    "같은 파일에 겹치는 휴지통 판단이 있습니다.".into(),
                                );
                            }
                            winners.insert(keeper.file_id.clone());
                            (loser, keeper, Some(kind))
                        }
                        _ => (a, b, None),
                    };
                    let (Some(l), Some(k)) = (
                        plan.files.get(&loser.file_id),
                        plan.files.get(&keeper.file_id),
                    ) else {
                        continue;
                    };
                    let before = relation_state(db, l, k)?;
                    let mut link = step(
                        db,
                        loser,
                        &candidate.id,
                        "relation",
                        if kind.is_none() && l.edition == k.edition {
                            "같은 판본의 두 파일 별도 보관"
                        } else if kind.is_none() {
                            "두 판본 별도 보관"
                        } else if kind == Some(RelationKind::Duplicate) {
                            "완전 중복 관계 확인"
                        } else {
                            "개정판 관계 확인"
                        },
                        ids.clone(),
                        Operation::Relation {
                            other: keeper.file_id.clone(),
                            kind,
                            before,
                        },
                    );
                    link.item.keeper_id = Some(keeper.file_id.clone());
                    links.push(link);
                    if let Some(relation) = kind {
                        let operation = nonce(db)?;
                        let target = Path::new(&l.root)
                            .join(crate::archive_trash::TRASH_DIRECTORY)
                            .join(format!("{operation}.trash"));
                        let token = match trash_token(self, &loser.file_id) {
                            Ok(t) => t,
                            Err(e) => {
                                issues.insert(loser.file_id.clone(), e.to_string());
                                String::new()
                            }
                        };
                        let mut item = step(
                            db,
                            loser,
                            &candidate.id,
                            "trash",
                            "남길 파일을 검증한 뒤 휴지통으로 이동",
                            ids,
                            Operation::Trash {
                                keeper: keeper.file_id.clone(),
                                token,
                                operation,
                                relation,
                            },
                        );
                        item.item.keeper_id = Some(keeper.file_id.clone());
                        item.item.target_path = Some(target.to_string_lossy().into_owned());
                        trash.push(item);
                    }
                }
                (QuickDetails::Series { plan: p }, Some(DraftDecision::Enroll)) => {
                    let member = candidate
                        .member_file_id
                        .as_deref()
                        .ok_or_else(|| invalid("시리즈 편입 대상을 확인해주세요."))?;
                    if excluded.contains(member) || !scoped.contains(member) {
                        continue;
                    }
                    let Some(slot) = p.after.iter().find(|s| s.book.file_id == member) else {
                        issues.insert(member.into(), "시리즈 구성원이 변경되었습니다.".into());
                        continue;
                    };
                    if !p
                        .eligible_file_ids
                        .as_ref()
                        .is_some_and(|ids| ids.iter().any(|id| id == member))
                    {
                        issues.insert(
                            member.into(),
                            "시리즈 편입 범위를 다시 확인해주세요.".into(),
                        );
                        continue;
                    }
                    let key = crate::normalize(&p.name);
                    let series_id = if let Some(id) = &p.series_id {
                        id.clone()
                    } else if let Some(id) = series_ids.get(&key) {
                        id.clone()
                    } else {
                        let id = nonce(db)?;
                        series_ids.insert(key, id.clone());
                        id
                    };
                    let mut members = vec![member.into()];
                    if let Some(old) = &p.replaces {
                        let prior = &old.book.file_id;
                        if losers.get(prior).map(String::as_str) != Some(member)
                            || plan.files.get(prior).is_none_or(|b| b.work != old.work_id)
                        {
                            issues.insert(
                                member.into(),
                                "교체할 기존 권을 다시 확인해주세요.".into(),
                            );
                            continue;
                        }
                        members.push(prior.clone());
                    }
                    let mut item = step(
                        db,
                        &slot.book,
                        &candidate.id,
                        "series",
                        &format!(
                            "{} · {}",
                            p.name,
                            slot.position
                                .map(|p| format!("{p}권"))
                                .unwrap_or_else(|| "순서 미지정".into())
                        ),
                        members,
                        Operation::Series {
                            id: series_id,
                            existing: p.series_id.is_some(),
                            work: slot.work_id.clone(),
                            replaces: p.replaces.clone(),
                        },
                    );
                    item.item.series_name = Some(p.name.clone());
                    item.item.position = slot.position;
                    if let Some(old) = &p.replaces {
                        item.item.replaced_title = Some(old.book.title.clone());
                        item.item
                            .detail
                            .push_str(&format!(" 교체 · 기존본 {}", old.book.title));
                    }
                    series.push(item);
                }
                _ => {}
            }
        }
        for id in losers.keys().filter(|id| winners.contains(*id)) {
            issues.insert(id.clone(), "남길 파일과 휴지통 대상이 겹칩니다.".into());
        }
        let mut targets = BTreeSet::new();
        for (id, book) in &books {
            let owner = owners.get(id).unwrap_or(id);
            let related: Vec<_> = guards
                .get(id)
                .map(|ids| ids.iter().cloned().collect())
                .unwrap_or_else(|| vec![id.clone()]);
            if excluded.contains(id) || held.contains(id) {
                plan.steps.push(step(
                    db,
                    book,
                    owner,
                    "defer",
                    if excluded.contains(id) {
                        "이번 검토에서 제외"
                    } else {
                        "결정 보류"
                    },
                    related,
                    Operation::Defer,
                ));
                continue;
            }
            if losers.contains_key(id) && plan.files.contains_key(id) {
                continue;
            }
            if !scoped.contains(id) && !owners.contains_key(id) {
                continue;
            }
            let mut s = step(
                db,
                book,
                owner,
                "keep",
                "현재 위치에서 유지",
                related,
                Operation::Keep,
            );
            s.item.target_path = Some(s.item.source_path.clone());
            if book.collection == "new" && scoped.contains(id) {
                s.item.kind = "retain".into();
                let artist = draft.session.artist_file_ids.contains(id);
                s.item.detail = if artist {
                    "작가 장서에 보관"
                } else if independent.contains(id) {
                    "시리즈에 편입하지 않고 독립 보관"
                } else {
                    "일반 장서에 보관"
                }
                .into();
                s.item.target_path = None;
                let destination = (|| -> Result<_> {
                    if artist {
                        crate::retention::require_preferred_artist(db, id)?;
                    }
                    let root = crate::retention::storage_path(db)?
                        .ok_or_else(|| invalid("관리 저장소를 선택해주세요."))?;
                    let path = Self::review_retention_target(db, id, Path::new(&root), &targets)?;
                    let stamp = transfer::directory_stamp(Path::new(&root))?;
                    Ok((path, root, stamp))
                })();
                match destination {
                    Ok((target, root, root_stamp)) => {
                        targets.insert(paths::key(Path::new(&target)));
                        s.action = Operation::Retain {
                            artist,
                            root,
                            root_stamp,
                        };
                        s.item.target_path = Some(target);
                    }
                    Err(e) => {
                        issues.insert(id.clone(), e.to_string());
                    }
                }
            }
            plan.steps.push(s);
        }
        plan.steps.extend(links);
        plan.steps.extend(series);
        plan.steps.extend(trash);
        issues.extend(check_planned_relations(db, &plan)?);
        // A file may belong to more than one pair. Propagate conflicts through that component
        // only, so a blocked survivor cannot release another pair's discarded copy.
        loop {
            let n = issues.len();
            for s in &plan.steps {
                let error = s.guards.iter().find_map(|id| issues.get(id).cloned());
                if let Some(e) = error {
                    for id in &s.guards {
                        issues.entry(id.clone()).or_insert_with(|| e.clone());
                    }
                }
            }
            if issues.len() == n {
                break;
            }
        }
        for (i, s) in plan.steps.iter_mut().enumerate() {
            s.item.key = i.to_string();
            if !matches!(s.action, Operation::Defer) {
                if let Some(e) = s
                    .guards
                    .iter()
                    .find_map(|id| issues.get(id))
                    .or_else(|| issues.get(&s.item.candidate_id))
                {
                    mark(&mut s.item, e);
                } else if s.guards.iter().any(|id| held.contains(id)) {
                    s.action = Operation::Defer;
                    s.item.kind = "defer".into();
                    s.item.status = "deferred".into();
                    s.item.detail = "연관 판본의 결정 보류".into();
                }
            }
        }
        Ok(plan)
    }

    pub fn prepare_review_execution(
        &self,
        session_id: &str,
        version: i64,
    ) -> Result<ReviewExecution> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut hashes = ReviewHashes::for_session(&tx, session_id)?;
        let draft = self.validated_review_session(&tx, session_id, version, Some(&mut hashes))?;
        let plan = self.plan_review(&tx, draft, &mut hashes)?;
        discard_review_previews(&tx)?;
        let id = nonce(&tx)?;
        tx.execute(
            "INSERT INTO staged_review_executions VALUES(?,?,?,'prepared',?)",
            params![
                id,
                session_id,
                version,
                serde_json::to_string(&plan).map_err(CatalogError::from)?
            ],
        )?;
        for (i, s) in plan.steps.iter().enumerate() {
            let operation = match &s.action {
                Operation::Trash { operation, .. } => Some(operation),
                _ => None,
            };
            tx.execute(
                "INSERT INTO staged_review_results(execution_id,step,status,error,trash_operation_id) VALUES(?,?,?,?,?)",
                params![id, i as i64, s.item.status, s.item.error, operation],
            )?;
        }
        tx.commit()?;
        Ok(ReviewExecution {
            id,
            session_id: session_id.into(),
            version,
            state: "prepared".into(),
            items: plan.steps.into_iter().map(|step| step.item).collect(),
        })
    }
    pub fn review_execution(&self, preview_id: &str) -> Result<ReviewExecution> {
        let mut db = self.catalog.database.read()?;
        let tx = db.transaction()?;
        let (session_id, version, state, plan) = load(&tx, preview_id)?;
        let mut items = Vec::with_capacity(plan.steps.len());
        let mut statement = tx.prepare("SELECT step,status,error FROM staged_review_results WHERE execution_id=? ORDER BY step")?;
        let mut rows = statement.query([preview_id])?;
        for (i, s) in plan.steps.into_iter().enumerate() {
            let row = rows
                .next()?
                .ok_or_else(|| invalid("실행 기록이 누락되었습니다."))?;
            if row.get::<_, i64>(0)? != i as i64 {
                return Err(invalid("실행 기록의 순서가 변경되었습니다."));
            }
            let mut item = s.item;
            item.status = row.get(1)?;
            item.error = row.get(2)?;
            items.push(item);
        }
        Ok(ReviewExecution {
            id: preview_id.into(),
            session_id,
            version,
            state,
            items,
        })
    }
    pub fn approve_review_execution(&self, preview_id: &str) -> Result<ReviewExecution> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (session, version, state, plan) = load(&tx, preview_id)?;
        if state != "prepared" {
            drop(tx);
            return self.review_execution(preview_id);
        }
        let latest:String=tx.query_row("SELECT id FROM staged_review_executions WHERE session_id=? AND version=? ORDER BY rowid DESC LIMIT 1",params![session,version],|r|r.get(0))?;
        if latest != preview_id {
            return Err(invalid("새로 준비한 최종 미리보기에서 승인해주세요."));
        }
        let draft = self.validated_review_session(&tx, &session, version, None)?;
        let mut issues = draft.issues;
        issues.extend(check_planned_relations(&tx, &plan)?);
        // Freeze approval before publishing any effect. A changed candidate keeps its judgment editable.
        for b in plan.files.values() {
            if let Err(e) = verify(&tx, b, None) {
                issues.insert(b.id.clone(), e.to_string());
            }
        }
        for s in &plan.steps {
            if s.item.status == "rereview" {
                issues.insert(
                    s.item.candidate_id.clone(),
                    s.item.error.clone().unwrap_or_default(),
                );
            }
            if let Err(e) = self.preflight_step(&tx, &plan, s) {
                issues.insert(s.item.file_id.clone(), e.to_string());
            }
        }
        let mut changed = false;
        for (i, s) in plan.steps.iter().enumerate() {
            if matches!(s.action, Operation::Defer) {
                continue;
            }
            let issue = issues
                .get(&s.item.candidate_id)
                .or_else(|| s.guards.iter().find_map(|id| issues.get(id)));
            if let Some(e) = issue {
                record(&tx, preview_id, i, "rereview", Some(e))?;
                changed = true;
            } else {
                record(&tx, preview_id, i, "pending", None)?;
            }
        }
        if changed {
            tx.commit()?;
            return self.review_execution(preview_id);
        }
        if tx.execute("UPDATE review_sessions SET status='approved' WHERE id=? AND version=? AND status='draft'",params![session,version])?!=1{
            return Err(invalid("검토 판단이 바뀌었습니다. 최신 미리보기를 확인해주세요."));
        }
        tx.execute(
            "UPDATE staged_review_executions SET state='running' WHERE id=?",
            [preview_id],
        )?;
        tx.commit()?;
        self.run_review(preview_id, false)
    }
    pub fn resume_review_execution(&self, preview_id: &str) -> Result<ReviewExecution> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.run_review(preview_id, true)
    }
    fn preflight_step(&self, db: &Connection, plan: &Plan, s: &Step) -> Result<()> {
        match &s.action {
            Operation::Retain {
                artist,
                root,
                root_stamp,
            } => {
                if *artist {
                    crate::retention::require_preferred_artist(db, &s.item.file_id)?;
                }
                let target = s
                    .item
                    .target_path
                    .as_deref()
                    .ok_or_else(|| invalid("승인할 보관 목적지가 없습니다."))?;
                Self::validate_review_destination(
                    db,
                    &s.item.file_id,
                    Path::new(target),
                    Path::new(root),
                    root_stamp,
                )?;
            }
            Operation::Relation { other, before, .. } => {
                if relation_state(db, &plan.files[&s.item.file_id], &plan.files[other])? != *before
                {
                    return Err(invalid("승인할 작품 관계가 변경되었습니다."));
                }
            }
            Operation::Trash { token, .. } => {
                if trash_token(self, &s.item.file_id)? != *token {
                    return Err(invalid("휴지통 이동 대상이 바뀌었습니다."));
                }
            }
            Operation::Series { .. } => check_series(db, s, false)?,
            _ => {}
        }
        Ok(())
    }
    fn run_review(&self, id: &str, retry: bool) -> Result<ReviewExecution> {
        let mut db = self.catalog.database.write()?;
        let (session, version, state, plan) = load(&db, id)?;
        match state.as_str() {
            "prepared" => return Err(invalid("실행하려면 최종 미리보기를 승인해주세요.")),
            "completed" => return self.review_execution(id),
            _ => {}
        }
        let approved: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM review_sessions WHERE id=? AND version=? AND status='approved')",
            params![session, version], |r| r.get(0),
        )?;
        if !approved {
            // A completed session can have a partial result containing only items to re-review.
            return self.review_execution(id);
        }
        for i in 0..plan.steps.len() {
            let (status, batch): (String, Option<String>) = db.query_row(
                "SELECT status,batch_id FROM staged_review_results WHERE execution_id=? AND step=?",
                params![id, i as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if !matches!(status.as_str(), "pending" | "failed") {
                continue;
            }
            match self.execute_step(&mut db, id, i, &plan, batch.as_deref(), retry) {
                Ok(()) => {}
                Err(e) => record(&db, id, i, "failed", Some(&e.to_string()))?,
            }
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        classify_changed_failures(&tx, id, &plan)?;
        let retryable: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM staged_review_results WHERE execution_id=? AND status IN ('failed','pending'))", [id], |r| r.get(0))?;
        let partial:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM staged_review_results WHERE execution_id=? AND status IN ('failed','rereview','pending'))",[id],|r|r.get(0))?;
        tx.execute(
            "UPDATE staged_review_executions SET state=? WHERE id=?",
            params![if partial { "partial" } else { "completed" }, id],
        )?;
        if !retryable {
            tx.execute(
                "UPDATE review_sessions SET status='complete' WHERE id=? AND status='approved'",
                [session],
            )?;
        }
        tx.commit()?;
        self.review_execution(id)
    }

    fn execute_step(
        &self,
        db: &mut Connection,
        id: &str,
        i: usize,
        plan: &Plan,
        batch: Option<&str>,
        retry: bool,
    ) -> Result<()> {
        let s = &plan.steps[i];
        let file = s.item.file_id.as_str();
        let b = plan
            .files
            .get(file)
            .ok_or_else(|| invalid("승인한 파일 정보를 찾지 못했습니다."))?;
        // A completed or interrupted retention must be reconciled by its original job.
        // Other steps require the exact completed receipt before following a moved file.
        for guard in &s.guards {
            if guard == file
                && (matches!(s.action, Operation::Retain { .. }) && batch.is_some()
                    || matches!(s.action, Operation::Trash { .. }))
            {
                continue;
            }
            verify_current(db, id, plan, guard)?;
        }
        match &s.action {
            Operation::Keep => {
                record(db, id, i, "completed", None)?;
            }
            Operation::Defer => {
                record(db, id, i, "deferred", None)?;
            }
            Operation::Retain { .. } => {
                let target = s
                    .item
                    .target_path
                    .as_deref()
                    .ok_or_else(|| invalid("승인한 보관 목적지가 없습니다."))?;
                let batch = match batch {
                    Some(batch) => {
                        let matches_plan: bool = db.query_row(
                            "SELECT EXISTS(SELECT 1 FROM retention_items WHERE batch_id=? AND file_id=? AND target_path=?)",
                            params![batch, file, target], |row| row.get(0),
                        )?;
                        if !matches_plan {
                            return Err(invalid("승인한 보관 목적지와 실행 기록이 다릅니다."));
                        }
                        batch.to_owned()
                    }
                    None => {
                        self.preflight_step(db, plan, s)?;
                        self.prepare_staged_retention_locked(file, Path::new(target), id, i)?
                            .id
                    }
                };
                let result = self.apply_retention_locked(&batch, Some(&b.sha), retry)?;
                let item = result
                    .items
                    .first()
                    .ok_or_else(|| invalid("보관 파일 기록이 없습니다."))?;
                if result.pending != 0 || result.completed + result.relinked != 1 {
                    return Err(invalid(
                        item.error
                            .as_deref()
                            .unwrap_or("보관 파일을 확인하지 못했습니다."),
                    ));
                }
                verify(db, b, Some(&item.target_path))?;
                record(
                    db,
                    id,
                    i,
                    "completed",
                    if result.relinked > 0 {
                        Some(
                            "검증된 보관본에 다시 연결했습니다. 원본 제거 여부는 확인되지 않았습니다.",
                        )
                    } else {
                        None
                    },
                )?;
            }
            Operation::Relation {
                other,
                kind,
                before,
            } => {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                curation_index::refresh(&tx)?;
                let k = &plan.files[other];
                if relation_state(&tx, b, k)? != *before {
                    return Err(invalid("미리보기 후 관계 판단이 변경되었습니다."));
                }
                let _keeper = ready_file(&tx, id, plan, other)?;
                if let Some(kind) = kind {
                    relationships::connect_quick_pair(&tx, file, other, *kind)?;
                    if !agreed_relation(&tx, b, k, *kind)? {
                        return Err(invalid(
                            "승인한 관계 종류 또는 방향이 기존 관계와 다릅니다.",
                        ));
                    }
                    curation_index::bump(&tx)?;
                } else {
                    let _other = ready_file(&tx, id, plan, file)?;
                    if b.edition != k.edition {
                        relationships::keep_separate(&tx, file, other)?;
                    }
                }
                record(&tx, id, i, "completed", None)?;
                tx.commit()?;
            }
            Operation::Series {
                id: series,
                work,
                replaces,
                ..
            } => {
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let _member = ready_file(&tx, id, plan, file)?;
                check_series(&tx, s, true)?;
                if let Some(old) = replaces {
                    require_related_step(&tx, id, plan, |step| {
                        step.item.file_id == old.book.file_id
                            && matches!(&step.action, Operation::Relation { other, kind: Some(_), .. } if other == file)
                    })?;
                    tx.execute(
                        "UPDATE series_members SET work_id=? WHERE series_id=? AND work_id=? AND position=?",
                        params![work, series, old.work_id, s.item.position],
                    )?;
                } else {
                    let name = s
                        .item
                        .series_name
                        .as_deref()
                        .ok_or_else(|| invalid("시리즈 이름이 없습니다."))?;
                    tx.execute("INSERT INTO book_series(id,name,name_key) VALUES(?,?,?) ON CONFLICT(id) DO NOTHING",params![series,name,crate::normalize(name)])?;
                    tx.execute(
                        "INSERT INTO series_members(series_id,work_id,position) VALUES(?,?,?)",
                        params![series, work, s.item.position],
                    )?;
                }
                curation_index::bump(&tx)?;
                record(&tx, id, i, "completed", None)?;
                tx.commit()?;
            }
            Operation::Trash {
                keeper,
                operation,
                token,
                relation,
            } => {
                #[cfg(windows)]
                {
                    crate::quick_curation::available_for_other_work(db, file)?;
                    let started: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM stored_archive_trash WHERE file_id=? AND operation_id=? AND confirmation=?)",params![file,operation,token],|r|r.get(0))?;
                    if !started {
                        verify_current(db, id, plan, file)?;
                    }
                    let _survivor = ready_file(db, id, plan, keeper)?;
                    if !agreed_relation(db, b, &plan.files[keeper], *relation)? {
                        return Err(invalid("남길 파일과의 승인된 관계를 확인할 수 없습니다."));
                    }
                    require_related_step(db, id, plan, |step| {
                        step.item.candidate_id == s.item.candidate_id
                            && matches!(step.action, Operation::Relation { .. })
                    })?;
                    for (index, step) in plan.steps.iter().enumerate() {
                        let Operation::Series {
                            id: series,
                            work,
                            replaces: Some(old),
                            ..
                        } = &step.action
                        else {
                            continue;
                        };
                        if old.book.file_id == file && &step.item.file_id == keeper {
                            let switched: bool = db.query_row(
                                "SELECT EXISTS(SELECT 1 FROM series_members WHERE series_id=? AND work_id=? AND position=?)",
                                params![series, work, step.item.position], |row| row.get(0),
                            )?;
                            if !switched || !step_completed(db, id, index)? {
                                return Err(invalid(
                                    "교체할 권의 시리즈 연결을 먼저 완료해주세요.",
                                ));
                            }
                        }
                    }
                    self.apply_planned_trash_locked(
                        file,
                        crate::StoredArchiveAction::Trash,
                        token,
                        Some(&b.sha),
                        Some(operation),
                    )?;
                }
                #[cfg(not(windows))]
                {
                    let _ = (keeper, operation, token, relation);
                    return Err(invalid("휴지통 이동은 Windows에서 사용할 수 있습니다."));
                }
            }
        }
        Ok(())
    }
}

fn load(db: &Connection, id: &str) -> Result<(String, i64, String, Plan)> {
    let (session, version, state, json): (String, i64, String, String) = db
        .query_row(
            "SELECT session_id,version,state,plan_json FROM staged_review_executions WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or_else(|| invalid("최신 최종 미리보기를 다시 열어주세요."))?;
    Ok((
        session,
        version,
        state,
        serde_json::from_str(&json).map_err(CatalogError::from)?,
    ))
}
fn record(db: &Connection, id: &str, i: usize, status: &str, error: Option<&str>) -> Result<()> {
    db.execute(
        "UPDATE staged_review_results SET status=?,error=? WHERE execution_id=? AND step=?",
        params![status, error, id, i as i64],
    )?;
    Ok(())
}
fn step_completed(db: &Connection, id: &str, index: usize) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM staged_review_results WHERE execution_id=? AND step=? AND status='completed')",
        params![id, index as i64], |row| row.get(0),
    )?)
}

fn require_related_step(
    db: &Connection,
    id: &str,
    plan: &Plan,
    matches: impl FnMut(&Step) -> bool,
) -> Result<()> {
    if let Some(index) = plan.steps.iter().position(matches)
        && step_completed(db, id, index)?
    {
        return Ok(());
    }
    Err(invalid("승인한 관계를 먼저 확인해주세요."))
}

fn retained_file(
    db: &Connection,
    id: &str,
    plan: &Plan,
    file: &str,
    require_complete: bool,
) -> Result<Option<String>> {
    let Some((i, step)) = plan
        .steps
        .iter()
        .enumerate()
        .find(|(_, s)| s.item.file_id == file && matches!(s.action, Operation::Retain { .. }))
    else {
        return Ok(None);
    };
    let (status, batch): (String, Option<String>) = db.query_row(
        "SELECT status,batch_id FROM staged_review_results WHERE execution_id=? AND step=?",
        params![id, i as i64],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if status != "completed" {
        if require_complete || batch.is_some() {
            return Err(invalid("승인한 파일의 보관이 아직 완료되지 않았습니다."));
        }
        return Ok(None);
    }
    let target=db.query_row("SELECT i.target_path FROM retention_items i JOIN library_managed_files m ON m.item_id=i.id AND m.file_id=i.file_id JOIN files f ON f.id=i.file_id WHERE i.batch_id=? AND i.file_id=? AND i.phase IN ('done','relinked') AND i.target_path=f.current_path AND i.target_stamp=f.native_stamp",params![batch,file],|r|r.get::<_,String>(0)).optional()?;
    if target.is_none() || target != step.item.target_path {
        return Err(invalid("승인한 보관본의 파일 신원을 확인하지 못했습니다."));
    }
    Ok(target)
}
fn verify_current(
    db: &Connection,
    id: &str,
    plan: &Plan,
    file: &str,
) -> Result<(transfer::Directories, File)> {
    let b = plan
        .files
        .get(file)
        .ok_or_else(|| invalid("승인한 파일 신원이 없습니다."))?;
    verify(db, b, retained_file(db, id, plan, file, false)?.as_deref())
}
fn ready_file(
    db: &Connection,
    id: &str,
    plan: &Plan,
    file: &str,
) -> Result<(transfer::Directories, File)> {
    let b = plan
        .files
        .get(file)
        .ok_or_else(|| invalid("승인한 파일 신원이 없습니다."))?;
    verify(db, b, retained_file(db, id, plan, file, true)?.as_deref())
}
fn check_series(db: &Connection, s: &Step, allow_created: bool) -> Result<()> {
    let Operation::Series {
        id,
        existing,
        work,
        replaces,
    } = &s.action
    else {
        return Err(invalid("승인한 시리즈 작업을 확인할 수 없습니다."));
    };
    let name = s
        .item
        .series_name
        .as_deref()
        .ok_or_else(|| invalid("시리즈 이름이 없습니다."))?;
    let current = db
        .query_row(
            "SELECT id,name FROM book_series WHERE name_key=?",
            [crate::normalize(name)],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    if current
        .as_ref()
        .is_some_and(|(found, n)| found != id || n != name || (!*existing && !allow_created))
        || (current.is_none() && *existing)
    {
        return Err(invalid("시리즈 이름 또는 대상이 변경되었습니다."));
    }
    let mut slots = db.prepare(
        "SELECT work_id FROM series_members WHERE series_id=? AND (work_id=? OR position=?)",
    )?;
    let occupied = slots
        .query_map(params![id, work, s.item.position], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let expected = replaces
        .as_ref()
        .map(|old| std::slice::from_ref(&old.work_id))
        .unwrap_or(&[]);
    if occupied != expected {
        return Err(invalid("시리즈 편입 또는 권 번호가 기존 기록과 겹칩니다."));
    }
    Ok(())
}

// A collision before copying is safe to release. After copying, the original
// batch still owns the temporary file and must finish or reconcile it.
fn release_occupied_destination(
    tx: &Transaction<'_>,
    id: &str,
    index: i64,
    s: &Step,
) -> Result<()> {
    let Operation::Retain { .. } = s.action else {
        return Ok(());
    };
    let Some(target) = s.item.target_path.as_deref() else {
        return Ok(());
    };
    let occupied = match crate::retention::destination_occupied(
        tx,
        &s.item.file_id,
        Path::new(&s.item.source_path),
        Path::new(target),
    ) {
        // A sharing or filesystem error may be transient.
        Err(LibraryError::Io(_)) => false,
        result => result?,
    };
    if !occupied {
        return Ok(());
    }
    if !release_unstarted_retention(tx, id, index, &s.item.file_id)? {
        return Ok(());
    }
    record(
        tx,
        id,
        index as usize,
        "rereview",
        Some("승인한 보관 경로가 사용 중입니다. 새 미리보기에서 보관 경로를 확인해주세요."),
    )?;
    Ok(())
}

fn release_unstarted_retention(
    tx: &Transaction<'_>,
    id: &str,
    index: i64,
    file_id: &str,
) -> Result<bool> {
    let batch: Option<String> = tx.query_row(
        "SELECT batch_id FROM staged_review_results WHERE execution_id=? AND step=?",
        params![id, index],
        |r| r.get(0),
    )?;
    if let Some(batch) = batch {
        let unstarted = tx
            .query_row(
                "SELECT b.approved_at IS NOT NULL,i.review_version,i.source_stamp
             FROM retention_batches b JOIN retention_items i ON i.batch_id=b.id
             WHERE b.id=? AND i.file_id=? AND i.phase='pending' AND i.partial_path IS NULL",
                params![batch, file_id],
                |row| {
                    Ok((
                        row.get::<_, bool>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((approved, version, stamp)) = unstarted else {
            return Ok(false);
        };
        if approved && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM file_reviews WHERE file_id=? AND version=? AND decision='keep' AND source_stamp=?)",
            params![file_id, version, stamp], |r| r.get::<_, bool>(0),
        )? {
            crate::review::record_decision(tx, file_id, crate::ReviewDecision::Clear, None)?;
            curation_index::bump_without_metadata_change(tx)?;
        }
        tx.execute(
            "UPDATE staged_review_results SET batch_id=NULL WHERE execution_id=? AND step=?",
            params![id, index],
        )?;
        tx.execute("DELETE FROM retention_issues WHERE batch_id=?", [&batch])?;
        tx.execute("DELETE FROM retention_items WHERE batch_id=?", [&batch])?;
        tx.execute("DELETE FROM retention_batches WHERE id=?", [&batch])?;
    }
    Ok(true)
}

pub(crate) fn discard_restored_review_approvals(tx: &Transaction<'_>) -> Result<()> {
    discard_review_previews(tx)?;
    let unstarted = tx.prepare(
        "SELECT e.id,r.step,i.file_id
         FROM review_sessions s JOIN staged_review_executions e ON e.session_id=s.id AND e.version=s.version
         JOIN staged_review_results r ON r.execution_id=e.id JOIN retention_items i ON i.batch_id=r.batch_id
         WHERE s.status='approved' AND i.phase='pending' AND i.partial_path IS NULL",
    )?.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, step, file) in unstarted {
        release_unstarted_retention(tx, &id, step, &file)?;
    }
    tx.execute(
        "UPDATE review_sessions SET status='cancelled' WHERE status='approved'",
        [],
    )?;
    Ok(())
}

// Only release a permanently changed selection when no approved transfer or quarantine
// needs its recovery owner. A transient sharing violation keeps the original receipt retryable.
fn classify_changed_failures(db: &Transaction<'_>, id: &str, plan: &Plan) -> Result<()> {
    let failures=db.prepare("SELECT step FROM staged_review_results WHERE execution_id=? AND status='failed' ORDER BY step")?
        .query_map([id],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if failures.is_empty() {
        return Ok(());
    }
    for &index in &failures {
        release_occupied_destination(db, id, index, &plan.steps[index as usize])?;
    }
    let blocked = db
        .prepare(
            "SELECT step FROM staged_review_results WHERE execution_id=? AND status='rereview'",
        )?
        .query_map([id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|i| {
            let s = plan.steps.get(i as usize)?;
            matches!(s.action, Operation::Retain { .. }).then_some(s.item.file_id.as_str())
        })
        .collect::<BTreeSet<_>>();
    let transferring:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM staged_review_results r JOIN retention_batches b ON b.id=r.batch_id JOIN retention_items i ON i.batch_id=b.id WHERE r.execution_id=? AND b.approved_at IS NOT NULL AND i.phase NOT IN ('done','relinked'))",[id],|r|r.get(0))?;
    if transferring {
        return Ok(());
    }
    for s in &plan.steps {
        if let Operation::Trash { operation, .. } = &s.action {
            let moving:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM stored_archive_trash WHERE operation_id=? AND phase='moving')",[operation],|r|r.get(0))?;
            if moving {
                return Ok(());
            }
        }
    }
    for index in failures {
        let s = &plan.steps[index as usize];
        let mut changed = s
            .guards
            .iter()
            .any(|guard| blocked.contains(guard.as_str()));
        for guard in &s.guards {
            let Some(b) = plan.files.get(guard) else {
                continue;
            };
            // Retention can commit before the enclosing receipt. Use its durable result.
            let saved:Option<(String,String)>=db.query_row("SELECT i.target_path,i.target_stamp FROM staged_review_results r JOIN retention_items i ON i.batch_id=r.batch_id WHERE r.execution_id=? AND i.file_id=? AND i.phase IN ('done','relinked')",params![id,guard],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            let (path, stamp) = saved
                .as_ref()
                .map(|(p, s)| (p.as_str(), s.as_str()))
                .unwrap_or((&b.path, &b.stamp));
            let entry = crate::query::registered_entry_from(db, guard)?;
            if entry.file_state == "trashed"
                && plan.steps.iter().any(|s| {
                    s.item.file_id == *guard && matches!(s.action, Operation::Trash { .. })
                })
            {
                // A missing wrapper receipt after a completed trash is recoverable by token.
                continue;
            }
            let (edition, work, version) = identity(db, guard)?;
            let unregistered = entry.path != path
                || entry.title != b.title
                || edition != b.edition
                || work != b.work
                || entry.native_stamp.as_deref() != Some(stamp)
                || entry.file_state != "available"
                || (saved.is_none()
                    && (version != b.review_version || entry.collection != b.collection));
            let physical = match paths::identity(Path::new(path)) {
                Ok(actual) => actual.stamp != stamp,
                Err(CatalogError::Io(e)) => e.kind() == std::io::ErrorKind::NotFound,
                Err(CatalogError::InvalidInput(_)) => true,
                Err(_) => false,
            };
            changed |= unregistered || physical;
        }
        if changed {
            db.execute("UPDATE staged_review_results SET status='rereview' WHERE execution_id=? AND step=? AND status='failed'",params![id,index])?;
        }
    }
    Ok(())
}

fn check_planned_relations(tx: &Transaction<'_>, plan: &Plan) -> Result<BTreeMap<String, String>> {
    let mut issues = BTreeMap::new();
    let links: Vec<_> = plan
        .steps
        .iter()
        .filter(|s| matches!(s.action, Operation::Relation { .. }))
        .collect();
    if links.is_empty() {
        return Ok(issues);
    }
    tx.execute_batch("SAVEPOINT staged_relation_validation")?;
    let validation = (|| -> Result<()> {
        curation_index::refresh(tx)?;
        for s in links {
            let Operation::Relation { other, kind, .. } = &s.action else {
                continue;
            };
            let b = &plan.files[&s.item.file_id];
            let k = &plan.files[other];
            tx.execute_batch("SAVEPOINT staged_relation_item")?;
            let attempt = (|| -> Result<()> {
                if let Some(kind) = kind {
                    relationships::connect_quick_pair(tx, &b.id, &k.id, *kind)?;
                    if !agreed_relation(tx, b, k, *kind)? {
                        return Err(invalid(
                            "승인한 관계 종류 또는 방향이 기존 관계와 다릅니다.",
                        ));
                    }
                } else if b.edition != k.edition {
                    relationships::keep_separate(tx, &b.id, &k.id)?;
                }
                Ok(())
            })();
            if let Err(error) = attempt {
                tx.execute_batch("ROLLBACK TO staged_relation_item")?;
                for id in &s.guards {
                    issues.insert(id.clone(), error.to_string());
                }
            }
            tx.execute_batch("RELEASE staged_relation_item")?;
        }
        Ok(())
    })();
    tx.execute_batch("ROLLBACK TO staged_relation_validation; RELEASE staged_relation_validation")?;
    validation?;
    Ok(issues)
}
