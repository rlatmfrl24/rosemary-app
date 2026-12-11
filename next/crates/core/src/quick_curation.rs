use crate::{
    Catalog, CatalogEntry, CatalogError, Library, LibraryError, SourceGallery,
    archive_artist::has_imported_artist,
    curation::{hash, invalid},
    curation_index as index, mutation, normalize,
    quick_diff::QuickDiff,
    quick_series::{self, SeriesPlan},
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuickKind {
    Revision,
    Series,
    Duplicate,
    Metadata,
}

impl QuickKind {
    fn code(self) -> &'static str {
        match self {
            Self::Revision => "revision",
            Self::Series => "series",
            Self::Duplicate => "duplicate",
            Self::Metadata => "metadata",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuickState {
    #[default]
    Pending,
    Held,
    Running,
    Done,
}

impl QuickState {
    fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Held => "held",
            Self::Running => "running",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickBook {
    pub file_id: String,
    pub title: String,
    pub collection: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCandidate {
    pub id: String,
    pub kind: QuickKind,
    pub books: Vec<QuickBook>,
    pub reason: String,
    #[serde(default)]
    pub state: QuickState,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickCandidatePage {
    pub items: Vec<QuickCandidate>,
    pub total: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickEdition {
    pub book: QuickBook,
    pub path: String,
    pub size: Option<i64>,
    pub final_path: Option<String>,
    pub storage_problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSource {
    pub provider: String,
    pub native_id: String,
    pub original_title: Option<String>,
    pub japanese_title: Option<String>,
}

impl From<SourceGallery> for QuickSource {
    fn from(source: SourceGallery) -> Self {
        Self {
            provider: source.provider,
            native_id: source.native_id,
            original_title: source.original_title,
            japanese_title: source.japanese_title,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickMetadata {
    pub title: String,
    pub artists: Vec<String>,
    pub tags: Vec<String>,
    pub suggested_artists: Vec<String>,
    pub filename: String,
    pub sources: Vec<QuickSource>,
    pub manual_title: bool,
    pub manual_artists: bool,
    pub manual_tags: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QuickDetails {
    Files {
        editions: Box<[QuickEdition; 2]>,
        diff: Option<QuickDiff>,
        #[serde(default)]
        comparison_issue: Option<String>,
        identical_archive: bool,
        suggested_keeper: Option<String>,
        alternative: Option<QuickCandidate>,
    },
    Series {
        plan: SeriesPlan,
    },
    Metadata {
        current: QuickMetadata,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickPreview {
    pub candidate: QuickCandidate,
    pub token: String,
    pub details: QuickDetails,
    pub result: Option<QuickResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum QuickAction {
    Hold,
    ConfirmMissingMetadata,
    DismissSeries,
    KeepSeparate,
    Keep {
        file_id: String,
    },
    Enroll,
    EnrollNew {
        file_ids: Vec<String>,
    },
    SaveMetadata {
        title: Option<String>,
        artists: Option<Vec<String>>,
        tags: Option<Vec<String>>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickResult {
    pub state: QuickState,
    pub message: Option<String>,
    pub previous_revision: i64,
    pub revision: i64,
    pub removed_from_review: Vec<String>,
    pub keeper_id: Option<String>,
    pub keeper_path: Option<String>,
    pub action: QuickAction,
}

#[derive(Debug, Serialize, Deserialize)]
struct Binding {
    file_id: String,
    path: String,
    stamp: Option<String>,
    sha: Option<String>,
    collection: String,
    retained: bool,
}

#[derive(Serialize, Deserialize)]
struct Checkout {
    revision: i64,
    preview: QuickPreview,
    bindings: Vec<Binding>,
    batch: Option<String>,
    trash_token: Option<String>,
    linked: bool,
}

struct Operation {
    state: QuickState,
    token: String,
    action: QuickAction,
    checkout: Checkout,
    error: Option<String>,
}

#[derive(Default)]
struct Discovery {
    candidates: BTreeMap<String, QuickCandidate>,
    series: BTreeMap<String, SeriesPlan>,
}

pub(crate) fn make_candidate(
    kind: QuickKind,
    books: Vec<QuickBook>,
    reason: String,
    extra: Option<&str>,
) -> QuickCandidate {
    let mut ids = books.iter().map(|b| b.file_id.as_str()).collect::<Vec<_>>();
    ids.sort_unstable();
    let mut key = format!("{}\n{}", kind.code(), extra.unwrap_or_default());
    for id in ids {
        key.push_str(&format!("\n{}:{id}", id.len()));
    }
    QuickCandidate {
        id: hash(&key),
        kind,
        books,
        reason,
        state: QuickState::Pending,
    }
}

pub(crate) fn conflict(
    db: &Connection,
    mut left: QuickBook,
    mut right: QuickBook,
) -> Result<Option<QuickCandidate>, CatalogError> {
    if !ordered(&left, &right) {
        std::mem::swap(&mut left, &mut right);
    }
    let eligible: Option<(String, String, bool, bool)> = db
        .query_row(
            "SELECT l.native_stamp,r.native_stamp,p.kind IS NOT NULL,
                    coalesce(lower(coalesce(lh.sha256,l.sha256))=lower(coalesce(rh.sha256,r.sha256)),0)
             FROM files l JOIN files r ON r.id=?2
             LEFT JOIN quick_archive_hashes lh ON lh.file_id=l.id AND lh.stamp=l.native_stamp
             LEFT JOIN quick_archive_hashes rh ON rh.file_id=r.id AND rh.stamp=r.native_stamp
             LEFT JOIN quick_pair_evidence p ON p.a=min(l.id,r.id) AND p.b=max(l.id,r.id)
             AND p.kind='duplicate'
             AND p.a_stamp=CASE WHEN l.id<r.id THEN l.native_stamp ELSE r.native_stamp END
             AND p.b_stamp=CASE WHEN l.id<r.id THEN r.native_stamp ELSE l.native_stamp END
             WHERE l.id=?1 AND l.native_stamp IS NOT NULL AND r.native_stamp IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM curation_relations c WHERE
               ((c.left_edition=l.edition_id AND c.right_edition=r.edition_id)
               OR (c.right_edition=l.edition_id AND c.left_edition=r.edition_id))
               AND (c.state='rejected' OR (c.state='accepted' AND c.chosen_kind='sequel')))",
            params![left.file_id, right.file_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((left_stamp, right_stamp, exact, hash_match)) = eligible else {
        return Ok(None);
    };
    Ok(Some(if exact || hash_match {
        pair_candidate(
            QuickKind::Duplicate,
            vec![left, right],
            if hash_match {
                SHA_MATCH
            } else {
                "파일 또는 페이지 순서 일치 확인"
            }
            .into(),
            &left_stamp,
            &right_stamp,
        )
    } else {
        make_candidate(
            QuickKind::Revision,
            vec![left, right],
            "시리즈의 같은 권·편 번호".into(),
            None,
        )
    }))
}

pub(crate) fn ordered(left: &QuickBook, right: &QuickBook) -> bool {
    (left.collection == "new", &left.file_id) < (right.collection == "new", &right.file_id)
}

fn validate_file_id(id: &str) -> Result<(), CatalogError> {
    if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
        return Err(invalid("작품 식별자를 확인해주세요."));
    }
    Ok(())
}

fn validate_token(value: &str, length: usize) -> Result<(), CatalogError> {
    if value.len() != length || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("작품 정리 확인 정보를 다시 받아주세요."));
    }
    Ok(())
}

fn revision(db: &Connection) -> Result<i64, CatalogError> {
    Ok(
        db.query_row("SELECT revision FROM catalog_meta WHERE id=1", [], |r| {
            r.get(0)
        })?,
    )
}

pub(crate) fn available_for_other_work(db: &Connection, file_id: &str) -> Result<(), CatalogError> {
    let busy: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM quick_curation_file_locks WHERE file_id=?)",
        [file_id],
        |r| r.get(0),
    )?;
    if busy {
        return Err(invalid(
            "작품 정리에서 진행 중인 파일입니다. 해당 작업을 먼저 확인해주세요.",
        ));
    }
    Ok(())
}

pub(crate) fn require_no_active_operations(db: &Connection) -> Result<(), LibraryError> {
    let running: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM quick_curation_operations WHERE state='running')",
        [],
        |row| row.get(0),
    )?;
    if running {
        return Err(
            invalid("작품 정리에서 진행 중인 보관·휴지통 작업을 완료한 뒤 복원해주세요.").into(),
        );
    }
    Ok(())
}

const SHA_MATCH: &str = "파일 SHA-256 일치";

pub(crate) const READY: &str = "f.file_state='available' AND f.collection IN ('new','store','favorite','favorite-artist')
    AND f.native_stamp IS NOT NULL
    AND NOT EXISTS(SELECT 1 FROM new_archive_deletions a WHERE a.file_id=f.id AND a.completed_at IS NULL)
    AND NOT EXISTS(SELECT 1 FROM stored_archive_trash a WHERE a.file_id=f.id AND a.phase<>'restored')";

pub(crate) fn pairs(
    db: &Connection,
    filter: Option<QuickKind>,
    scope: &str,
) -> Result<Vec<QuickCandidate>, CatalogError> {
    if filter.is_some_and(|kind| !matches!(kind, QuickKind::Revision | QuickKind::Duplicate)) {
        return Ok(Vec::new());
    }
    let mut stmt = db.prepare(&format!(
        "WITH hashes AS MATERIALIZED (
             SELECT f.id, lower(coalesce(h.sha256,f.sha256)) AS sha256
             FROM files f LEFT JOIN quick_archive_hashes h ON h.file_id=f.id AND h.stamp=f.native_stamp
             WHERE length(coalesce(h.sha256,f.sha256))=64
         ), evidence(a,b,kind,reason) AS (
             SELECT x.file_id,y.file_id,'duplicate','검증된 파일 또는 이미지 페이지 순서가 일치'
             FROM file_manifests x JOIN file_manifests y USING(digest,page_count)
             JOIN files a ON a.id=x.file_id AND a.native_stamp=x.stamp
             JOIN files b ON b.id=y.file_id AND b.native_stamp=y.stamp
             WHERE x.file_id<y.file_id AND a.edition_id<>b.edition_id
             UNION ALL
             SELECT x.id,y.id,'duplicate','검증된 파일 또는 이미지 페이지 순서가 일치'
             FROM hashes x JOIN hashes y USING(sha256)
             JOIN files a ON a.id=x.id JOIN files b ON b.id=y.id
             WHERE x.id<y.id AND a.edition_id<>b.edition_id
             UNION ALL
             SELECT p.a,p.b,p.kind,'파일 비교 결과'
             FROM quick_pair_evidence p JOIN files a ON a.id=p.a AND a.native_stamp=p.a_stamp
             JOIN files b ON b.id=p.b AND b.native_stamp=p.b_stamp
             UNION ALL
             SELECT a.id,b.id,'revision','같은 출처의 같은 작품 번호'
             FROM edition_sources x JOIN edition_sources y USING(provider,native_id)
             JOIN files a ON a.edition_id=x.edition_id JOIN files b ON b.edition_id=y.edition_id
             WHERE x.edition_id<>y.edition_id AND a.id<b.id
             UNION ALL
             SELECT min(a.id,b.id),max(a.id,b.id),'revision','서로 다른 공통 페이지 '||count(DISTINCT x.sha256)||'쪽'
             FROM files a JOIN file_manifests am ON am.file_id=a.id AND am.stamp=a.native_stamp
             JOIN archive_pages x ON x.file_id=a.id JOIN archive_pages y ON y.sha256=x.sha256
             JOIN files b ON b.id=y.file_id JOIN file_manifests bm ON bm.file_id=b.id AND bm.stamp=b.native_stamp
             WHERE a.collection='new' AND a.file_state='available' AND am.page_count>=4 AND bm.page_count>=4
               AND a.edition_id<>b.edition_id AND (b.collection<>'new' OR a.id<b.id)
               AND (?2='[]' OR a.id IN (SELECT value FROM json_each(?2)) OR b.id IN (SELECT value FROM json_each(?2)))
             GROUP BY a.id,b.id
             HAVING count(DISTINCT x.sha256)>=4 AND count(DISTINCT x.sha256)*5>=min(am.page_count,bm.page_count)*3
         ), keys(a,b,kind,reason) AS (
             SELECT a.id,b.id,CASE WHEN coalesce(r.chosen_kind,r.suggested_kind)='duplicate' THEN 'duplicate' ELSE 'revision' END,r.reason
             FROM curation_relations r JOIN files a ON a.edition_id=r.left_edition JOIN files b ON b.edition_id=r.right_edition
             WHERE r.active=1 AND r.state<>'rejected'
               AND coalesce(r.chosen_kind,r.suggested_kind) IN ('duplicate','pages_added','revised','revision','edition')
             UNION
             SELECT a.id,b.id,'duplicate','같은 판본에 연결된 파일'
             FROM files a JOIN files b USING(edition_id) WHERE a.id<b.id
             UNION
             SELECT x.a,x.b,x.kind,x.reason FROM evidence x JOIN files a ON a.id=x.a JOIN files b ON b.id=x.b
             WHERE (?2='[]' OR x.a IN (SELECT value FROM json_each(?2)) OR x.b IN (SELECT value FROM json_each(?2)))
               AND NOT EXISTS (SELECT 1 FROM curation_relations r WHERE
                ((r.left_edition=a.edition_id AND r.right_edition=b.edition_id)
                OR (r.right_edition=a.edition_id AND r.left_edition=b.edition_id))
                AND (r.state='rejected' OR (r.state='accepted' AND r.chosen_kind='sequel')))
         ), active AS NOT MATERIALIZED (
             SELECT f.id,f.collection,coalesce(w.manual_title,w.display_title) AS title,
                 x.digest,x.page_count,f.native_stamp,lower(coalesce(h.sha256,f.sha256)) AS sha256
             FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
             LEFT JOIN file_manifests x ON x.file_id=f.id AND x.stamp=f.native_stamp
             LEFT JOIN quick_archive_hashes h ON h.file_id=f.id AND h.stamp=f.native_stamp
             WHERE {READY}
         )
         SELECT a.id,a.title,a.collection,b.id,b.title,b.collection,
           CASE WHEN (length(a.sha256)=64 AND a.sha256=b.sha256) OR (a.digest=b.digest AND a.page_count=b.page_count) THEN 'duplicate'
                ELSE coalesce(p.kind,k.kind) END AS resolved_kind,
           CASE WHEN length(a.sha256)=64 AND a.sha256=b.sha256 THEN '{SHA_MATCH}'
                WHEN p.kind='revision' THEN coalesce(p.evidence,'공통 페이지와 변경된 페이지 확인')
                WHEN p.kind='duplicate' THEN '파일 또는 페이지 순서 일치 확인' ELSE k.reason END,
           a.native_stamp,b.native_stamp
         FROM keys k JOIN active a ON a.id=k.a JOIN active b ON b.id=k.b
         LEFT JOIN quick_pair_evidence p ON p.a=min(a.id,b.id) AND p.b=max(a.id,b.id)
           AND p.a_stamp=CASE WHEN a.id<b.id THEN a.native_stamp ELSE b.native_stamp END
           AND p.b_stamp=CASE WHEN a.id<b.id THEN b.native_stamp ELSE a.native_stamp END
         WHERE (?1 IS NULL OR resolved_kind=?1)
           AND (?2='[]' OR a.id IN (SELECT value FROM json_each(?2)) OR b.id IN (SELECT value FROM json_each(?2)))
         ORDER BY a.id,b.id,k.reason"
    ))?;
    Ok(stmt
        .query_map(params![filter.map(QuickKind::code), scope], |r| {
            let mut a = QuickBook {
                file_id: r.get(0)?,
                title: r.get(1)?,
                collection: r.get(2)?,
            };
            let mut b = QuickBook {
                file_id: r.get(3)?,
                title: r.get(4)?,
                collection: r.get(5)?,
            };
            let mut a_stamp: String = r.get(8)?;
            let mut b_stamp: String = r.get(9)?;
            if !ordered(&a, &b) {
                std::mem::swap(&mut a, &mut b);
                std::mem::swap(&mut a_stamp, &mut b_stamp);
            }
            let kind = if r.get::<_, String>(6)? == "duplicate" {
                QuickKind::Duplicate
            } else {
                QuickKind::Revision
            };
            Ok(pair_candidate(
                kind,
                vec![a, b],
                r.get(7)?,
                &a_stamp,
                &b_stamp,
            ))
        })?
        .collect::<Result<_, _>>()?)
}

pub(crate) fn pair_candidate(
    kind: QuickKind,
    books: Vec<QuickBook>,
    reason: String,
    a_stamp: &str,
    b_stamp: &str,
) -> QuickCandidate {
    let ordered = if books[0].file_id < books[1].file_id {
        (a_stamp, b_stamp)
    } else {
        (b_stamp, a_stamp)
    };
    let key = format!("{}\n{}", ordered.0, ordered.1);
    make_candidate(kind, books, reason, Some(&key))
}

fn metadata_candidates(db: &Connection, scope: &str) -> Result<Vec<QuickCandidate>, CatalogError> {
    let scoped = scope != "[]";
    let restriction = if scoped {
        "AND f.id IN (SELECT value FROM json_each(?1))"
    } else {
        ""
    };
    let mut edition_tags = db.prepare("SELECT group_concat(namespace||':'||value,char(31) ORDER BY namespace,value) FROM visible_edition_tags WHERE edition_id=?")?;
    let mut stmt = db.prepare(&format!(
        "SELECT f.id,coalesce(w.manual_title,w.display_title),f.collection,
            NOT EXISTS(SELECT 1 FROM edition_artist_overrides a WHERE a.edition_id=f.edition_id),
            NOT EXISTS(SELECT 1 FROM visible_edition_tags t WHERE t.edition_id=f.edition_id)
            AND NOT EXISTS(SELECT 1 FROM edition_tag_overrides t WHERE t.edition_id=f.edition_id) AS missing_tags,
            (SELECT group_concat(a.name,char(31) ORDER BY a.artist_key) FROM effective_artists a WHERE a.edition_id=f.edition_id),
            f.edition_id
         FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
         WHERE {READY} {restriction}
         ORDER BY f.collection<>'new',f.id"
    ))?;
    let mut rows = stmt.query(rusqlite::params_from_iter(scoped.then_some(scope)))?;
    let mut candidates = Vec::new();
    while let Some(r) = rows.next()? {
        let artists = r.get::<_, Option<String>>(5)?.unwrap_or_default();
        let missing_artist =
            r.get::<_, bool>(3)? && !artists.split('\u{1f}').any(has_imported_artist);
        let missing_tags = r.get::<_, bool>(4)?;
        let title: String = r.get(1)?;
        if !missing_artist && !missing_tags && !matches!(title.trim(), "" | "N/A") {
            continue;
        }
        let reason = match (missing_artist, missing_tags) {
            (true, true) => "작가·태그 정보 확인",
            (true, false) => "작가 정보 확인",
            (false, true) => "태그 정보 확인",
            _ => "제목 확인",
        };
        let tags = if missing_tags {
            String::new()
        } else {
            edition_tags
                .query_row([r.get::<_, String>(6)?], |row| {
                    row.get::<_, Option<String>>(0)
                })?
                .unwrap_or_default()
        };
        let generation = format!("{missing_artist}:{missing_tags}:{title}\n{artists}\n{tags}");
        candidates.push(make_candidate(
            QuickKind::Metadata,
            vec![QuickBook {
                file_id: r.get(0)?,
                title,
                collection: r.get(2)?,
            }],
            reason.into(),
            Some(&generation),
        ));
    }
    Ok(candidates)
}

fn discover(
    db: &Connection,
    filter: Option<QuickKind>,
    scope: &[String],
    target: Option<&str>,
) -> Result<Discovery, CatalogError> {
    // Candidate discovery revisits catalog indexes that exceed SQLite's default 2 MiB page cache.
    db.pragma_update(None, "cache_size", -32768)?;
    let scope_json = serde_json::to_string(scope)?;
    let mut candidates: BTreeMap<_, _> = pairs(db, filter, &scope_json)?
        .into_iter()
        .map(|c| (c.id.clone(), c))
        .collect();
    let mut series = BTreeMap::new();
    if target.is_some_and(|id| candidates.contains_key(id)) {
        return Ok(Discovery { candidates, series });
    }
    if filter.is_none_or(|kind| matches!(kind, QuickKind::Series | QuickKind::Revision)) {
        let focus = scope.iter().cloned().collect();
        for (candidate, plan) in quick_series::discover(db, &focus, None)? {
            if filter != Some(QuickKind::Series) {
                for pair in plan
                    .conflicts
                    .iter()
                    .filter(|pair| filter.is_none_or(|kind| kind == pair.kind))
                {
                    candidates
                        .entry(pair.id.clone())
                        .or_insert_with(|| pair.clone());
                }
            }
            if filter != Some(QuickKind::Revision) {
                series.insert(candidate.id.clone(), plan);
                candidates.insert(candidate.id.clone(), candidate);
            }
        }
    }
    if filter.is_none_or(|kind| kind == QuickKind::Metadata) {
        candidates.extend(
            metadata_candidates(db, &scope_json)?
                .into_iter()
                .map(|c| (c.id.clone(), c)),
        );
    }
    Ok(Discovery { candidates, series })
}

fn saved_cases(
    db: &Connection,
    state: Option<QuickState>,
    kind: Option<QuickKind>,
) -> Result<Vec<QuickCandidate>, CatalogError> {
    let mut stmt = db.prepare(
        "SELECT candidate_json,state FROM quick_curation_operations o
         WHERE (?1 IS NULL OR state=?1) AND (?2 IS NULL OR kind=?2)
         AND (?1='done' OR state='running' OR kind NOT IN ('revision','duplicate') OR
              (json_extract(action_json,'$.type')<>'keepSeparate' AND NOT EXISTS(
                  SELECT 1 FROM files a JOIN files b ON b.id=json_extract(o.candidate_json,'$.books[1].fileId')
                  JOIN curation_relations r ON (r.left_edition=a.edition_id AND r.right_edition=b.edition_id)
                                           OR (r.right_edition=a.edition_id AND r.left_edition=b.edition_id)
                  WHERE a.id=json_extract(o.candidate_json,'$.books[0].fileId') AND r.state='rejected')))
         ORDER BY updated_at DESC,candidate_id",
    )?;
    stmt.query_map(
        params![state.map(QuickState::code), kind.map(QuickKind::code)],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )?
    .map(|r| {
        let (payload, state) = r?;
        let mut candidate: QuickCandidate = serde_json::from_str(&payload)?;
        candidate.state = state_from(&state);
        Ok(candidate)
    })
    .collect()
}

fn review_discovery(
    db: &Connection,
    files: &[String],
    series_members: Option<&[String]>,
) -> Result<Discovery, CatalogError> {
    if files.is_empty() {
        return Ok(Discovery::default());
    }
    let mut found = discover(db, None, files, None)?;
    let wanted: BTreeSet<_> = files.iter().collect();
    if let Some(members) = series_members {
        let allowed: BTreeSet<_> = members.iter().collect();
        let needs_scope: bool = db.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM files f WHERE f.collection='new' AND {READY}
                AND f.id NOT IN (SELECT value FROM json_each(?)))"
            ),
            [serde_json::to_string(members)?],
            |row| row.get(0),
        )?;
        if needs_scope {
            // Keep all pair conflicts as approval guards. Only rebuild the series proposals.
            found
                .candidates
                .retain(|_, case| case.kind != QuickKind::Series);
            found.series.clear();
            if !allowed.is_empty() {
                let focus = files.iter().cloned().collect();
                for (candidate, plan) in quick_series::discover(db, &focus, Some(&allowed))? {
                    found.series.insert(candidate.id.clone(), plan);
                    found.candidates.insert(candidate.id.clone(), candidate);
                }
            }
        }
    }
    for saved in saved_cases(db, None, None)? {
        if saved.state == QuickState::Held && !found.candidates.contains_key(&saved.id) {
            continue;
        }
        if saved
            .books
            .iter()
            .any(|book| wanted.contains(&book.file_id))
        {
            found.candidates.insert(saved.id.clone(), saved);
        }
    }
    Ok(found)
}

pub(crate) fn review_candidates(
    db: &Connection,
    files: &[String],
) -> Result<Vec<QuickCandidate>, CatalogError> {
    let mut items: Vec<_> = review_discovery(db, files, None)?
        .candidates
        .into_values()
        .collect();
    items.sort_by_key(|c| (c.state == QuickState::Done, c.kind));
    Ok(items)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCase {
    pub candidate: QuickCandidate,
    pub new_series: bool,
    pub pending_new_series: Vec<String>,
    pub file_ids: Vec<String>,
    pub name: String,
    pub credits: Vec<String>,
    pub eligible_file_ids: Vec<String>,
    pub blocked_count: usize,
}

pub(crate) fn review_reserved_files(
    db: &Connection,
    files: &[String],
    series_members: Option<&[String]>,
) -> Result<BTreeSet<String>, CatalogError> {
    let wanted: BTreeSet<_> = files.iter().collect();
    Ok(review_discovery(db, files, series_members)?
        .candidates
        .into_values()
        .filter(|c| c.kind != QuickKind::Metadata && c.state != QuickState::Done)
        .flat_map(|c| c.books.into_iter().map(|b| b.file_id))
        .filter(|id| wanted.contains(id))
        .collect())
}

fn priority(kind: QuickKind) -> u8 {
    match kind {
        QuickKind::Duplicate => 0,
        QuickKind::Revision => 1,
        QuickKind::Series => 2,
        QuickKind::Metadata => 3,
    }
}

pub(crate) fn review_sections(
    db: &Connection,
    files: &[String],
    series_members: Option<&[String]>,
) -> Result<(Vec<ReviewCase>, Vec<QuickCandidate>), CatalogError> {
    let wanted: BTreeSet<_> = files.iter().collect();
    let remaining = series_members.map(|ids| {
        ids.iter()
            .filter(|id| wanted.contains(*id))
            .cloned()
            .collect::<Vec<_>>()
    });
    let found = review_discovery(db, files, Some(remaining.as_deref().unwrap_or(files)))?;
    let mut owners = BTreeMap::new();
    let mut new_series_by_file = BTreeMap::<String, BTreeSet<String>>::new();
    for c in found
        .candidates
        .values()
        .filter(|c| c.state != QuickState::Done && c.kind != QuickKind::Metadata)
    {
        for b in &c.books {
            if wanted.contains(&b.file_id) {
                if let Some(plan) = found.series.get(&c.id).filter(|p| p.series_id.is_none()) {
                    new_series_by_file
                        .entry(b.file_id.clone())
                        .or_default()
                        .insert(plan.name.clone());
                }
                let rank = owners.entry(b.file_id.clone()).or_insert(priority(c.kind));
                *rank = (*rank).min(priority(c.kind));
            }
        }
    }
    let mut cases = Vec::new();
    let mut options = Vec::new();
    for c in found.candidates.into_values() {
        if c.state == QuickState::Done || c.kind == QuickKind::Metadata {
            options.push(c);
            continue;
        }
        let new: Vec<_> = c
            .books
            .iter()
            .filter(|b| wanted.contains(&b.file_id))
            .collect();
        let file_ids: Vec<_> = new
            .iter()
            .filter(|b| owners.get(&b.file_id) == Some(&priority(c.kind)))
            .map(|b| b.file_id.clone())
            .collect();
        if file_ids.is_empty() {
            continue;
        }
        let mut credits = Vec::new();
        let (name, eligible_file_ids, blocked_count) = if c.kind == QuickKind::Series {
            let plan = found.series.get(&c.id);
            let safe = plan
                .map(SeriesPlan::enrollable_file_ids)
                .unwrap_or_default()
                .into_iter()
                .collect::<BTreeSet<_>>();
            let eligible: Vec<_> = file_ids
                .iter()
                .filter(|id| safe.contains(*id))
                .cloned()
                .collect();
            let ids = serde_json::to_string(&new.iter().map(|b| &b.file_id).collect::<Vec<_>>())?;
            let mut stmt = db.prepare("WITH members AS (SELECT edition_id FROM files WHERE id IN (SELECT value FROM json_each(?1)))
                SELECT name FROM effective_artists JOIN members USING(edition_id)
                UNION SELECT value FROM visible_edition_tags JOIN members USING(edition_id) WHERE namespace='group' ORDER BY 1")?;
            for row in stmt.query_map([ids], |r| r.get::<_, String>(0))? {
                let credit = row?;
                if crate::archive_artist::has_collected_name(&credit) {
                    credits.push(credit);
                }
            }
            let name = plan
                .map(|p| p.name.clone())
                .unwrap_or_else(|| c.reason.split(" · ").next().unwrap_or(&c.reason).to_owned());
            let blocked = new.len() - eligible.len();
            (name, eligible, blocked)
        } else {
            (
                c.books
                    .iter()
                    .map(|b| b.title.as_str())
                    .collect::<Vec<_>>()
                    .join(" ↔ "),
                file_ids.clone(),
                new.len() - file_ids.len(),
            )
        };
        cases.push(ReviewCase {
            pending_new_series: if c.kind == QuickKind::Series {
                Vec::new()
            } else {
                file_ids
                    .iter()
                    .filter_map(|id| new_series_by_file.get(id))
                    .flatten()
                    .cloned()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            },
            new_series: found
                .series
                .get(&c.id)
                .is_some_and(|p| p.series_id.is_none()),
            candidate: c,
            file_ids,
            name,
            credits,
            eligible_file_ids,
            blocked_count,
        });
    }
    // A title match and a series-slot conflict can independently identify the same pair.
    cases.sort_by_key(|row| match row.candidate.state {
        QuickState::Running => 0,
        QuickState::Held => 1,
        _ => 2,
    });
    let mut seen_pairs = BTreeSet::new();
    cases.retain(|row| match row.candidate.books.as_slice() {
        [a, b] if row.candidate.kind != QuickKind::Series => {
            seen_pairs.insert((row.candidate.kind, a.file_id.clone(), b.file_id.clone()))
        }
        _ => true,
    });
    cases.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(a.candidate.id.cmp(&b.candidate.id))
    });
    Ok((cases, options))
}

impl Catalog {
    pub fn quick_for_files(&self, files: &[String]) -> Result<Vec<QuickCandidate>, CatalogError> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        if files.len() > 10_000 {
            return Err(invalid("후보를 확인할 작품 수가 너무 많습니다."));
        }
        for id in files {
            validate_file_id(id)?;
        }
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        review_candidates(&tx, files)
    }

    pub fn quick_queue(
        &self,
        kind: QuickKind,
        state: QuickState,
        offset: u32,
    ) -> Result<QuickCandidatePage, CatalogError> {
        if state == QuickState::Pending {
            self.refresh_curation()?;
        }
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let items = if state == QuickState::Pending {
            let mut candidates = discover(&tx, Some(kind), &[], None)?.candidates;
            for saved in saved_cases(&tx, None, Some(kind))? {
                candidates.remove(&saved.id);
            }
            for active in saved_cases(&tx, Some(QuickState::Running), Some(kind))? {
                candidates.insert(active.id.clone(), active);
            }
            let mut items: Vec<_> = candidates.into_values().collect();
            items.sort_by(|a, b| {
                let key = |candidate: &QuickCandidate| {
                    (
                        candidate.reason != SHA_MATCH,
                        candidate.books.iter().all(|book| book.collection != "new"),
                    )
                };
                (key(a), &a.books[0].title, &a.id).cmp(&(key(b), &b.books[0].title, &b.id))
            });
            items
        } else {
            saved_cases(&tx, Some(state), Some(kind))?
        };
        Ok(QuickCandidatePage {
            total: items.len(),
            items: items.into_iter().skip(offset as usize).take(50).collect(),
        })
    }
}

fn binding(entry: &CatalogEntry, sha: Option<String>) -> Binding {
    Binding {
        file_id: entry.file_id.clone(),
        path: entry.path.clone(),
        stamp: entry.native_stamp.clone(),
        sha,
        collection: entry.collection.clone(),
        retained: entry.retained,
    }
}

fn check_binding(db: &Connection, expected: &Binding) -> Result<CatalogEntry, LibraryError> {
    let entry = crate::query::detail_from(db, &expected.file_id)?;
    if entry.path != expected.path
        || entry.native_stamp != expected.stamp
        || entry.collection != expected.collection
    {
        return Err(invalid(
            "작품의 파일이나 보관 구분이 변경되었습니다. 후보를 다시 확인해주세요.",
        )
        .into());
    }
    Library::validate_registered_entry(&entry)?;
    Ok(entry)
}

fn read_metadata(db: &Connection, entry: CatalogEntry) -> Result<QuickMetadata, CatalogError> {
    let (manual_artists,manual_tags) = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM edition_artist_overrides WHERE edition_id=f.edition_id),
                EXISTS(SELECT 1 FROM edition_tag_overrides WHERE edition_id=f.edition_id) FROM files f WHERE id=?",
        [&entry.file_id], |r| Ok((r.get::<_,bool>(0)?,r.get::<_,bool>(1)?)),
    )?;
    let artists: Vec<String> = if manual_artists {
        db.prepare("SELECT a.name FROM edition_manual_artists a JOIN files f ON f.edition_id=a.edition_id WHERE f.id=? ORDER BY a.artist_key")?
            .query_map([&entry.file_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?
    } else {
        entry
            .artists
            .iter()
            .filter(|n| has_imported_artist(n))
            .cloned()
            .collect()
    };
    let path = Path::new(&entry.path);
    let suggested_artists = if artists.is_empty() && !manual_artists {
        crate::archive_artist::suggest(path, [])
            .map(|candidate| candidate.names)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(QuickMetadata {
        title: entry.title.clone(),
        artists,
        tags: entry.tags,
        suggested_artists,
        filename: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        sources: entry.sources.into_iter().map(Into::into).collect(),
        manual_title: entry.manual_title.is_some(),
        manual_artists,
        manual_tags,
    })
}

fn save_metadata(
    tx: &Transaction<'_>,
    file_id: &str,
    title: Option<&str>,
    artists: Option<&[String]>,
    tags: Option<&[String]>,
) -> Result<(), CatalogError> {
    if title.is_none() && artists.is_none() && tags.is_none() {
        return Err(invalid("변경할 항목을 입력해주세요."));
    }
    let (edition, work): (String, String) = tx.query_row(
        "SELECT e.id,e.work_id FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.id=?",
        [file_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if let Some(title) = title {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 512 || title.chars().any(char::is_control) {
            return Err(invalid("제목을 1~512자로 입력해주세요."));
        }
        tx.execute(
            "UPDATE works SET manual_title=? WHERE id=?",
            params![title, work],
        )?;
        tx.execute(
            "INSERT INTO quick_title_search VALUES(?,?) ON CONFLICT(work_id)
            DO UPDATE SET title_key=excluded.title_key",
            params![work, normalize(title)],
        )?;
    }
    if let Some(artists) = artists {
        if artists.len() > 50 {
            return Err(invalid("작가는 최대 50명까지 지정할 수 있습니다."));
        }
        tx.execute(
            "INSERT OR IGNORE INTO edition_artist_overrides VALUES(?)",
            [&edition],
        )?;
        tx.execute(
            "DELETE FROM edition_manual_artists WHERE edition_id=?",
            [&edition],
        )?;
        let mut seen = BTreeSet::new();
        for artist in artists {
            let name = crate::shelves::name(artist)?;
            if !crate::archive_artist::has_collected_name(&name) {
                return Err(invalid("작가를 모르면 작가 입력란을 비워주세요."));
            }
            let key = normalize(&name);
            if seen.insert(key.clone()) {
                tx.execute(
                    "INSERT INTO edition_manual_artists VALUES(?,?,?)",
                    params![edition, name, key],
                )?;
            }
        }
        tx.execute("INSERT OR IGNORE INTO curation_dirty VALUES(?)", [&edition])?;
    }
    if let Some(tags) = tags {
        if tags.len() > 300 {
            return Err(invalid("태그는 최대 300개까지 지정할 수 있습니다."));
        }
        tx.execute(
            "INSERT OR IGNORE INTO edition_tag_overrides VALUES(?)",
            [&edition],
        )?;
        tx.execute(
            "DELETE FROM edition_manual_tags WHERE edition_id=?",
            [&edition],
        )?;
        for tag in crate::intake::tags(tags)? {
            let (namespace, value) = tag
                .split_once(':')
                .ok_or_else(|| invalid("태그를 분류:이름 형식으로 입력해주세요."))?;
            tx.execute(
                "INSERT OR IGNORE INTO edition_manual_tags VALUES(?,?,?)",
                params![edition, namespace, value],
            )?;
        }
    }
    Ok(())
}

fn operation(db: &Connection, id: &str) -> Result<Option<Operation>, CatalogError> {
    let record = db.query_row(
        "SELECT state,token,action_json,checkout_json,error FROM quick_curation_operations WHERE candidate_id=?",
        [id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?)),
    ).optional()?;
    record
        .map(|(state, token, action, checkout, error)| {
            let state = state_from(&state);
            Ok(Operation {
                state,
                token,
                action: serde_json::from_str(&action)?,
                checkout: serde_json::from_str(&checkout)?,
                error,
            })
        })
        .transpose()
}

fn state_from(state: &str) -> QuickState {
    match state {
        "running" => QuickState::Running,
        "done" => QuickState::Done,
        "held" => QuickState::Held,
        _ => QuickState::Pending,
    }
}

fn write_operation(
    db: &Connection,
    checkout: &Checkout,
    action: &QuickAction,
    state: QuickState,
) -> Result<(), CatalogError> {
    let preview = &checkout.preview;
    db.execute("INSERT INTO quick_curation_operations(candidate_id,candidate_json,kind,state,token,action_json,checkout_json)
        VALUES(?,?,?,?,?,?,?) ON CONFLICT(candidate_id) DO UPDATE SET candidate_json=excluded.candidate_json,state=excluded.state,
        token=excluded.token,action_json=excluded.action_json,checkout_json=excluded.checkout_json,error=NULL,
        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        params![preview.candidate.id,serde_json::to_string(&preview.candidate)?,preview.candidate.kind.code(),state.code(),
            preview.token,serde_json::to_string(action)?,serde_json::to_string(checkout)?])?;
    Ok(())
}

fn result(db: &Connection, op: &Operation) -> Result<QuickResult, CatalogError> {
    let mut removed = Vec::new();
    let mut keeper_id = None;
    let mut keeper_path = None;
    if let QuickAction::Keep { file_id } = &op.action {
        for binding in &op.checkout.bindings {
            let current: Option<(String, String, String)> = db
                .query_row(
                    "SELECT collection,file_state,current_path FROM files WHERE id=?",
                    [&binding.file_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((role, state, path)) = current {
                if binding.collection == "new" && (role != "new" || state == "trashed") {
                    removed.push(binding.file_id.clone());
                }
                if &binding.file_id == file_id && state == "available" {
                    keeper_id = Some(file_id.clone());
                    keeper_path = Some(path);
                }
            }
        }
    }
    Ok(QuickResult {
        state: op.state,
        message: op.error.clone(),
        previous_revision: op.checkout.revision,
        revision: revision(db)?,
        removed_from_review: removed,
        keeper_id,
        keeper_path,
        action: op.action.clone(),
    })
}

impl Library {
    fn checked_review_evidence(
        db: &Connection,
        file: &str,
        stamp: &str,
    ) -> Result<CatalogEntry, LibraryError> {
        validate_file_id(file)?;
        available_for_other_work(db, file)?;
        let entry = crate::query::detail_from(db, file)?;
        if entry.native_stamp.as_deref() != Some(stamp)
            || !matches!(
                entry.collection.as_str(),
                "new" | "store" | "favorite" | "favorite-artist"
            )
        {
            return Err(invalid("근거를 확인한 파일의 등록 정보가 달라졌습니다.").into());
        }
        Self::validate_registered_entry(&entry)?;
        Ok(entry)
    }

    pub fn record_overlap_hint(
        &self,
        left: &str,
        left_stamp: &str,
        right: &str,
        right_stamp: &str,
        evidence: &str,
    ) -> Result<(), LibraryError> {
        let evidence = evidence.trim();
        if left == right
            || evidence.is_empty()
            || evidence.chars().count() > 1000
            || evidence.chars().any(char::is_control)
        {
            return Err(invalid("서로 다른 두 파일과 대조 근거를 확인해주세요.").into());
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let a = Self::checked_review_evidence(&tx, left, left_stamp)?;
        let b = Self::checked_review_evidence(&tx, right, right_stamp)?;
        if a.collection != "new" && b.collection != "new" {
            return Err(invalid("신작 파일이 포함된 쌍을 선택해주세요.").into());
        }
        let (a, sa, b, sb) = if left < right {
            (left, left_stamp, right, right_stamp)
        } else {
            (right, right_stamp, left, left_stamp)
        };
        let changed=tx.execute("INSERT INTO quick_pair_evidence(a,a_stamp,b,b_stamp,kind,evidence) VALUES(?,?,?,?,'revision',?)
            ON CONFLICT(a,b) DO UPDATE SET a_stamp=excluded.a_stamp,b_stamp=excluded.b_stamp,kind=excluded.kind,evidence=excluded.evidence
            WHERE (a_stamp,b_stamp)<>(excluded.a_stamp,excluded.b_stamp) OR (kind='revision' AND evidence IS NOT excluded.evidence)",params![a,sa,b,sb,evidence])?;
        if changed > 0 {
            index::bump_without_metadata_change(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_series_hint(
        &self,
        file: &str,
        expected_stamp: &str,
        name: &str,
        position: Option<u32>,
        evidence: &str,
    ) -> Result<(), LibraryError> {
        validate_file_id(file)?;
        let name = crate::shelves::name(name)?;
        let evidence = evidence.trim();
        if position.is_some_and(|n| n > 99999)
            || evidence.is_empty()
            || evidence.chars().count() > 1000
            || evidence.chars().any(char::is_control)
        {
            return Err(invalid("확인한 시리즈 이름·순서와 근거를 입력해주세요.").into());
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::checked_review_evidence(&tx, file, expected_stamp)?;
        let changed = tx.execute("INSERT INTO quick_series_hints(file_id,native_stamp,name,position,evidence) VALUES(?,?,?,?,?)
            ON CONFLICT(file_id) DO UPDATE SET native_stamp=excluded.native_stamp,name=excluded.name,position=excluded.position,evidence=excluded.evidence
            WHERE (native_stamp,name,position,evidence) IS NOT (excluded.native_stamp,excluded.name,excluded.position,excluded.evidence)",params![file,expected_stamp,name,position,evidence])?;
        if changed > 0 {
            index::bump_without_metadata_change(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn quick_preview(
        &self,
        id: &str,
        kind: QuickKind,
        anchor: &str,
    ) -> Result<QuickPreview, LibraryError> {
        self.quick_preview_from(id, kind, anchor, None)
    }

    pub fn quick_preview_from(
        &self,
        id: &str,
        kind: QuickKind,
        anchor: &str,
        source: Option<&crate::HeldRevisionSource>,
    ) -> Result<QuickPreview, LibraryError> {
        self.quick_preview_scoped(id, kind, anchor, source, None)
    }

    pub fn quick_preview_scoped(
        &self,
        id: &str,
        kind: QuickKind,
        anchor: &str,
        source: Option<&crate::HeldRevisionSource>,
        eligible_file_ids: Option<&[String]>,
    ) -> Result<QuickPreview, LibraryError> {
        self.quick_review_preview(id, kind, anchor, source, eligible_file_ids, None)
    }

    pub fn quick_review_preview(
        &self,
        id: &str,
        kind: QuickKind,
        anchor: &str,
        source: Option<&crate::HeldRevisionSource>,
        eligible_file_ids: Option<&[String]>,
        series_members: Option<&[String]>,
    ) -> Result<QuickPreview, LibraryError> {
        validate_token(id, 64)?;
        validate_file_id(anchor)?;
        if let Some(members) = series_members {
            if eligible_file_ids.is_none() || members.len() > 10_000 {
                return Err(invalid("검토한 시리즈 구성원을 확인해주세요.").into());
            }
            for file in members {
                validate_file_id(file)?;
            }
        }
        if let Some(ids) = eligible_file_ids {
            if kind != QuickKind::Series || source.is_some() || ids.len() > 10_000 {
                return Err(invalid("새 작품 시리즈 편입 대상을 확인해주세요.").into());
            }
            for id in ids {
                validate_file_id(id)?;
            }
        }
        self.catalog.refresh_curation()?;
        let mut db = self.catalog.database.read()?;
        let tx = db.transaction()?;
        let reported = source
            .map(|source| self.reported_revision(&tx, source, id, kind, anchor))
            .transpose()?;
        let previous = operation(&tx, id)?;
        if let Some(op) = previous.as_ref().filter(|op| op.state != QuickState::Held) {
            let mut preview = op.checkout.preview.clone();
            preview.result = Some(result(&tx, op)?);
            return Ok(preview);
        }
        let mut discovery = if let Some(candidate) = reported {
            Discovery {
                candidates: BTreeMap::from([(id.to_owned(), candidate)]),
                ..Discovery::default()
            }
        } else if let Some(ids) = eligible_file_ids {
            let mut scope = ids.to_vec();
            scope.push(anchor.into());
            review_discovery(&tx, &scope, series_members)?
        } else {
            discover(&tx, Some(kind), &[anchor.into()], Some(id))?
        };
        if source.is_none()
            && eligible_file_ids.is_none()
            && !discovery.candidates.contains_key(id)
            && matches!(kind, QuickKind::Series | QuickKind::Revision)
        {
            discovery = discover(&tx, Some(kind), &[], Some(id))?;
        }
        let Some(candidate) = discovery.candidates.remove(id) else {
            if let Some(op) = previous {
                let mut preview = op.checkout.preview.clone();
                let mut saved = result(&tx, &op)?;
                saved.message = Some("현재 파일 또는 작품 정보가 바뀐 보류 기록입니다.".into());
                preview.result = Some(saved);
                return Ok(preview);
            }
            return Err(invalid("후보가 변경되었습니다. 최신 목록에서 다시 선택해주세요.").into());
        };
        let initial_revision = revision(&tx)?;
        let mut bindings = Vec::new();
        let details = match kind {
            QuickKind::Metadata => {
                let entry = crate::query::detail_from(&tx, &candidate.books[0].file_id)?;
                bindings.push(binding(&entry, None));
                QuickDetails::Metadata {
                    current: read_metadata(&tx, entry)?,
                }
            }
            QuickKind::Series => {
                let mut plan = discovery
                    .series
                    .remove(id)
                    .ok_or_else(|| invalid("시리즈 후보가 변경되었습니다."))?;
                if let Some(ids) = eligible_file_ids {
                    plan.scope_for_review(&tx, ids, &discovery.candidates)?;
                }
                for book in candidate.books.iter().filter(|book| {
                    plan.eligible_file_ids
                        .as_ref()
                        .is_none_or(|ids| ids.binary_search(&book.file_id).is_ok())
                }) {
                    let entry = crate::query::detail_from(&tx, &book.file_id)?;
                    if eligible_file_ids.is_some() {
                        Self::validate_registered_entry(&entry)?;
                    }
                    bindings.push(binding(&entry, None));
                }
                QuickDetails::Series { plan }
            }
            QuickKind::Revision | QuickKind::Duplicate => {
                let [left, right] = candidate.books.as_slice() else {
                    return Err(invalid("비교할 두 작품을 확인해주세요.").into());
                };
                let (comparison, comparison_issue) =
                    match self.quick_compare_archives(&left.file_id, &right.file_id, false) {
                        Ok(comparison) => (Some(comparison), None),
                        Err(error) if kind == QuickKind::Revision => {
                            (None, Some(error.to_string()))
                        }
                        Err(error) => return Err(error),
                    };
                let mut editions = Vec::new();
                for (book, other, sha) in [
                    (left, right, comparison.as_ref().map(|c| c.left_sha.clone())),
                    (
                        right,
                        left,
                        comparison.as_ref().map(|c| c.right_sha.clone()),
                    ),
                ] {
                    let entry = crate::query::detail_from(&tx, &book.file_id)?;
                    if comparison_issue.is_some() {
                        Library::validate_registered_entry(&entry)?;
                    }
                    bindings.push(binding(&entry, sha));
                    let target = (book.collection == "new" && other.collection != "new")
                        .then(|| self.quick_retention_target(&book.file_id));
                    let (final_path, storage_problem) = match target {
                        Some(Ok(path)) => (Some(path), None),
                        Some(Err(error)) => (None, Some(error.to_string())),
                        None => (Some(entry.path.clone()), None),
                    };
                    editions.push(QuickEdition {
                        book: book.clone(),
                        path: entry.path,
                        size: entry.file_size,
                        final_path,
                        storage_problem,
                    });
                }
                let identical_archive = comparison.as_ref().is_some_and(|c| c.identical_archive);
                let diff = comparison.and_then(|c| c.diff);
                let exact = identical_archive || diff.as_ref().is_some_and(|diff| diff.exact);
                let alternative_kind = if kind == QuickKind::Revision && exact {
                    Some((QuickKind::Duplicate, "파일 또는 페이지 순서 일치 확인"))
                } else if kind == QuickKind::Duplicate
                    && !exact
                    && diff.as_ref().is_some_and(|diff| {
                        diff.complete
                            && diff.rows.iter().any(|row| {
                                matches!(
                                    row.change,
                                    crate::quick_diff::PageChange::Unchanged
                                        | crate::quick_diff::PageChange::Resolution
                                        | crate::quick_diff::PageChange::Reencoded
                                )
                            })
                    })
                {
                    Some((QuickKind::Revision, "공통 페이지와 변경된 페이지 확인"))
                } else {
                    None
                };
                let alternative = alternative_kind.map(|(kind, reason)| {
                    pair_candidate(
                        kind,
                        candidate.books.clone(),
                        reason.into(),
                        bindings[0].stamp.as_deref().unwrap_or_default(),
                        bindings[1].stamp.as_deref().unwrap_or_default(),
                    )
                });
                let suggested_keeper = if exact && left.collection != "new" {
                    Some(left.file_id.clone())
                } else {
                    diff.as_ref().and_then(|d| d.recommendation).map(|side| {
                        use crate::quick_diff::EditionSide;
                        match side {
                            EditionSide::Left => left.file_id.clone(),
                            EditionSide::Right => right.file_id.clone(),
                        }
                    })
                };
                QuickDetails::Files {
                    editions: Box::new(
                        editions
                            .try_into()
                            .map_err(|_| invalid("비교할 작품이 변경되었습니다."))?,
                    ),
                    diff,
                    comparison_issue,
                    identical_archive,
                    suggested_keeper,
                    alternative,
                }
            }
        };
        tx.commit()?;
        let mut writer = self.catalog.database.write()?;
        let write = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if initial_revision != revision(&write)? {
            return Err(invalid("비교 중 장서가 바뀌었습니다. 화면을 다시 열어주세요.").into());
        }
        if let QuickDetails::Files {
            alternative: Some(next),
            ..
        } = &details
        {
            let (a, b) = if bindings[0].file_id < bindings[1].file_id {
                (&bindings[0], &bindings[1])
            } else {
                (&bindings[1], &bindings[0])
            };
            write.execute(
                "INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind) VALUES(?,?,?,?,?) ON CONFLICT(a,b)
                DO UPDATE SET a_stamp=excluded.a_stamp,b_stamp=excluded.b_stamp,kind=excluded.kind,evidence=NULL",
                params![a.file_id, b.file_id, a.stamp, b.stamp, next.kind.code()],
            )?;
        }
        let token: String =
            write.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let mut preview = QuickPreview {
            candidate,
            token,
            details,
            result: None,
        };
        if let Some(op) = previous.as_ref() {
            let mut saved = result(&write, op)?;
            saved.message = None;
            preview.result = Some(saved);
        }
        write.execute("INSERT INTO quick_curation_previews VALUES(?,?,?,?,?) ON CONFLICT(candidate_id) DO UPDATE
            SET token=excluded.token,revision=excluded.revision,preview_json=excluded.preview_json,binding_json=excluded.binding_json",
            params![preview.token,id,initial_revision,serde_json::to_string(&preview).map_err(CatalogError::from)?,
                serde_json::to_string(&bindings).map_err(CatalogError::from)?])?;
        write.execute(
            "DELETE FROM quick_curation_previews WHERE rowid NOT IN
            (SELECT rowid FROM quick_curation_previews ORDER BY rowid DESC LIMIT 64) AND token<>?",
            [&preview.token],
        )?;
        write.commit()?;
        Ok(preview)
    }

    pub fn quick_approve(
        &self,
        id: &str,
        token: &str,
        action: QuickAction,
    ) -> Result<QuickResult, LibraryError> {
        validate_token(id, 64)?;
        validate_token(token, 32)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        if let Some(op) = operation(&db, id)? {
            if op.token == token && op.action == action {
                return if op.state == QuickState::Running {
                    self.run_quick_pair(id, false)
                } else {
                    Ok(result(&db, &op)?)
                };
            }
            if op.state != QuickState::Held {
                return Err(
                    invalid("이미 승인된 작업입니다. 후보에서 현재 상태를 확인해주세요.").into(),
                );
            }
        }
        let (planned_revision,payload,bindings) = db.query_row(
            "SELECT revision,preview_json,binding_json FROM quick_curation_previews WHERE token=? AND candidate_id=?",
            params![token,id], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)),
        ).optional()?.ok_or_else(|| invalid("미리보기를 다시 열고 변경 내용을 확인해주세요."))?;
        if revision(&db)? != planned_revision {
            return Err(
                invalid("미리보기 후 장서가 변경되었습니다. 후보를 다시 열어주세요.").into(),
            );
        }
        let preview: QuickPreview = serde_json::from_str(&payload).map_err(CatalogError::from)?;
        let bindings: Vec<Binding> = serde_json::from_str(&bindings).map_err(CatalogError::from)?;
        let mut checkout = Checkout {
            revision: planned_revision,
            preview,
            bindings,
            batch: None,
            trash_token: None,
            linked: false,
        };
        for binding in &checkout.bindings {
            available_for_other_work(&db, &binding.file_id)?;
            if action != QuickAction::Hold {
                check_binding(&db, binding)?;
            }
        }
        if let QuickAction::Keep { file_id } = &action {
            return self.approve_quick_pair(id, file_id, &action, &mut checkout, &mut db);
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state = match (&checkout.preview.details, &action) {
            (_, QuickAction::Hold) => QuickState::Held,
            (QuickDetails::Series { plan }, QuickAction::DismissSeries)
                if plan.eligible_file_ids.is_some() =>
            {
                index::bump_without_metadata_change(&tx)?;
                QuickState::Done
            }
            (QuickDetails::Metadata { current }, QuickAction::ConfirmMissingMetadata)
                if !matches!(current.title.trim(), "" | "N/A")
                    && (current.artists.is_empty() || current.tags.is_empty()) =>
            {
                // Record this generation as reviewed without overriding future source credits.
                index::bump_without_metadata_change(&tx)?;
                QuickState::Done
            }
            (QuickDetails::Files { .. }, QuickAction::KeepSeparate)
                if checkout.preview.candidate.kind == QuickKind::Revision =>
            {
                let [left, right] = checkout.bindings.as_slice() else {
                    return Err(invalid("비교한 두 파일을 확인해주세요.").into());
                };
                crate::relationships::keep_separate(&tx, &left.file_id, &right.file_id)?;
                QuickState::Done
            }
            (
                QuickDetails::Series { plan },
                QuickAction::Enroll | QuickAction::EnrollNew { .. },
            ) => {
                match (&action, &plan.eligible_file_ids) {
                    (QuickAction::Enroll, None) => {
                        for slot in &plan.before {
                            available_for_other_work(&tx, &slot.book.file_id)?;
                        }
                    }
                    (QuickAction::EnrollNew { file_ids }, Some(approved))
                        if file_ids == approved && !approved.is_empty() =>
                    {
                        let changed = || {
                            invalid(
                                "시리즈 구성이나 편입 대상이 바뀌었습니다. 미리보기를 다시 열어주세요.",
                            )
                        };
                        if revision(&tx)? != planned_revision {
                            return Err(changed().into());
                        }
                        let members: Vec<_> = checkout
                            .preview
                            .candidate
                            .books
                            .iter()
                            .filter(|b| b.collection == "new")
                            .map(|b| b.file_id.clone())
                            .collect();
                        let mut discovery = review_discovery(&tx, approved, Some(&members))?;
                        let mut current = discovery.series.remove(id).ok_or_else(changed)?;
                        current.scope_for_review(&tx, approved, &discovery.candidates)?;
                        if current != *plan {
                            return Err(changed().into());
                        }
                        for binding in &checkout.bindings {
                            check_binding(&tx, binding)?;
                        }
                    }
                    _ => {
                        return Err(invalid("미리보기에서 확인한 편입 대상을 선택해주세요.").into());
                    }
                }
                quick_series::apply(&tx, plan)?;
                index::bump(&tx)?;
                index::refresh(&tx)?;
                QuickState::Done
            }
            (
                QuickDetails::Metadata { .. },
                QuickAction::SaveMetadata {
                    title,
                    artists,
                    tags,
                },
            ) => {
                save_metadata(
                    &tx,
                    &checkout.bindings[0].file_id,
                    title.as_deref(),
                    artists.as_deref(),
                    tags.as_deref(),
                )?;
                if title.is_none() && artists.is_none() {
                    index::bump_without_metadata_change(&tx)?;
                } else {
                    index::bump(&tx)?;
                }
                index::refresh(&tx)?;
                QuickState::Done
            }
            _ => return Err(invalid("후보 유형에 맞는 작업을 선택해주세요.").into()),
        };
        write_operation(&tx, &checkout, &action, state)?;
        tx.commit()?;
        let op = operation(&db, id)?.ok_or_else(|| invalid("작품 정리 결과가 없습니다."))?;
        Ok(result(&db, &op)?)
    }

    pub fn quick_resume(&self, id: &str) -> Result<QuickResult, LibraryError> {
        validate_token(id, 64)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        self.run_quick_pair(id, true)
    }

    #[cfg(not(windows))]
    pub fn quick_stop(&self, _: &str) -> Result<QuickResult, LibraryError> {
        Err(invalid("보관 작업 중지는 Windows에서 사용할 수 있습니다.").into())
    }

    #[cfg(windows)]
    pub fn quick_stop(&self, id: &str) -> Result<QuickResult, LibraryError> {
        validate_token(id, 64)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let op = operation(&db, id)?.ok_or_else(|| invalid("작업을 찾지 못했습니다."))?;
        if op.state != QuickState::Running {
            return Ok(result(&db, &op)?);
        }
        let QuickAction::Keep { file_id } = &op.action else {
            return Err(invalid("보관 작업을 찾지 못했습니다.").into());
        };
        let (_, loser) = selected_files(&op.checkout, file_id)?;
        let pending = if let Some(batch_id) = &op.checkout.batch {
            let batch = self.retention_status(batch_id)?;
            let item = batch
                .items
                .first()
                .ok_or_else(|| invalid("보관 작업 기록이 없습니다."))?;
            match item.phase.as_str() {
                "pending" => Some(batch_id),
                "done" | "relinked" => None,
                _ => {
                    return Err(invalid(
                        "검증 중인 보관본이 있습니다. 파일 확인 후 작업을 이어주세요.",
                    )
                    .into());
                }
            }
        } else {
            None
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(token) = &op.checkout.trash_token {
            self.stop_unmoved_quick_trash(&tx, &loser.file_id, token)?;
        }
        if let Some(id) = pending {
            let staged = tx.query_row(
                "SELECT i.review_version,b.approved_at IS NOT NULL
                 FROM retention_items i JOIN retention_batches b ON b.id=i.batch_id WHERE b.id=?",
                [id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )?;
            let reviewed: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM file_reviews WHERE file_id=? AND version=? AND decision='keep')",
                params![file_id,staged.0], |r| r.get(0))?;
            if staged.1 && reviewed {
                crate::review::record_decision(&tx, file_id, crate::ReviewDecision::Clear, None)?;
            }
            tx.execute(
                "UPDATE retention_batches SET state='reconciled',quick_curation=2 WHERE id=?",
                [id],
            )?;
        }
        tx.execute(
            "DELETE FROM quick_curation_file_locks WHERE candidate_id=?",
            [id],
        )?;
        tx.execute("UPDATE quick_curation_operations SET state='held',error='작업을 보류했습니다. 각 파일은 확인된 위치에 유지했습니다.',
            updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE candidate_id=?",[id])?;
        index::bump_without_metadata_change(&tx)?;
        tx.commit()?;
        let current = operation(&db, id)?.ok_or_else(|| invalid("작업 결과가 없습니다."))?;
        Ok(result(&db, &current)?)
    }

    #[cfg(not(windows))]
    fn approve_quick_pair(
        &self,
        _: &str,
        _: &str,
        _: &QuickAction,
        _: &mut Checkout,
        _: &mut Connection,
    ) -> Result<QuickResult, LibraryError> {
        Err(invalid("압축 파일 보관과 휴지통 이동은 Windows에서 사용할 수 있습니다.").into())
    }

    #[cfg(not(windows))]
    fn run_quick_pair(&self, _: &str, _: bool) -> Result<QuickResult, LibraryError> {
        Err(invalid("압축 파일 보관과 휴지통 이동은 Windows에서 사용할 수 있습니다.").into())
    }

    #[cfg(windows)]
    fn approve_quick_pair(
        &self,
        id: &str,
        file_id: &str,
        action: &QuickAction,
        checkout: &mut Checkout,
        db: &mut Connection,
    ) -> Result<QuickResult, LibraryError> {
        use crate::{StoredArchiveAction, archive_delete::windows::check_retention};
        let QuickDetails::Files { editions, .. } = &checkout.preview.details else {
            return Err(invalid("비교할 두 파일을 확인해주세요.").into());
        };
        let kind = link_kind(&checkout.preview)?;
        if kind == crate::RelationKind::Duplicate
            && checkout.preview.candidate.kind == QuickKind::Revision
        {
            return Err(invalid("동일한 파일은 중복 비교에서 남길 파일을 선택해주세요.").into());
        }
        let (winner, loser) = selected_files(checkout, file_id)?;
        let winner_entry = check_binding(db, winner)?;
        check_retention(db, &winner.file_id, Path::new(&winner.path))?;
        let _verified = checked_contents(db, &winner_entry, expected_sha(winner)?)?;
        let loser_entry = check_binding(db, loser)?;
        let _verified_loser = checked_contents(db, &loser_entry, expected_sha(loser)?)?;
        let token = self
            .prepare_trash_locked(&loser.file_id, StoredArchiveAction::Trash, true)?
            .fingerprint;
        {
            // Reject contradictory existing decisions before the file changes begin.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            crate::relationships::connect_quick_pair(&tx, &loser.file_id, &winner.file_id, kind)?;
            tx.rollback()?;
        }
        let batch = if winner.collection == "new" && loser.collection != "new" {
            let target = editions
                .iter()
                .find(|edition| edition.book.file_id == winner.file_id)
                .and_then(|edition| edition.final_path.as_ref())
                .ok_or_else(|| invalid("보관할 최종 경로를 다시 확인해주세요."))?;
            let plan = self.prepare_quick_retention_locked(&winner.file_id)?;
            if plan.items.len() != 1 || &plan.items[0].target_path != target {
                return Err(invalid(
                    "보관 경로 또는 파일이 변경되었습니다. 새 계획을 확인해주세요.",
                )
                .into());
            }
            Some(plan.id)
        } else {
            None
        };
        drop((_verified, _verified_loser));
        checkout.batch = batch;
        checkout.trash_token = Some(token);
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write_operation(&tx, checkout, action, QuickState::Running)?;
        for binding in &checkout.bindings {
            tx.execute(
                "INSERT INTO quick_curation_file_locks VALUES(?,?)",
                params![binding.file_id, id],
            )?;
        }
        tx.commit()?;
        self.run_quick_pair(id, false)
    }

    #[cfg(windows)]
    fn run_quick_pair(&self, id: &str, allow_relink: bool) -> Result<QuickResult, LibraryError> {
        let mut db = self.catalog.database.write()?;
        let mut op = operation(&db, id)?
            .ok_or_else(|| invalid("이어갈 작품 정리 작업을 찾지 못했습니다."))?;
        if op.state == QuickState::Running {
            let outcome = self.finish_quick_pair(id, &mut op, &mut db, allow_relink);
            if let Err(error) = outcome {
                db.execute(
                    "UPDATE quick_curation_operations SET error=? WHERE candidate_id=?",
                    params![error.to_string(), id],
                )?;
            }
            op = operation(&db, id)?.ok_or_else(|| invalid("작품 정리 작업을 찾지 못했습니다."))?;
        }
        Ok(result(&db, &op)?)
    }

    #[cfg(windows)]
    fn finish_quick_pair(
        &self,
        id: &str,
        op: &mut Operation,
        db: &mut Connection,
        allow_relink: bool,
    ) -> Result<(), LibraryError> {
        use crate::StoredArchiveAction;
        let QuickAction::Keep { file_id } = &op.action else {
            return Err(invalid("승인된 작품 파일을 찾지 못했습니다.").into());
        };
        let (winner, loser) = selected_files(&op.checkout, file_id)?;
        let winner_entry = if let Some(batch) = &op.checkout.batch {
            let plan =
                self.apply_retention_locked(batch, Some(expected_sha(winner)?), allow_relink)?;
            let item = plan
                .items
                .first()
                .ok_or_else(|| invalid("승인한 보관 파일을 찾지 못했습니다."))?;
            if !matches!(item.phase.as_str(), "done" | "relinked") {
                return Err(invalid(format!(
                    "새 판본 보관 대기 · {}",
                    item.error
                        .as_deref()
                        .unwrap_or("파일 확인을 완료하지 못했습니다.")
                ))
                .into());
            }
            let entry = crate::query::detail_from(db, &winner.file_id)?;
            if entry.path != item.target_path {
                return Err(invalid(
                    "보관한 파일의 연결이 바뀌었습니다. 기존 판본을 보존했습니다.",
                )
                .into());
            }
            Library::validate_registered_entry(&entry)?;
            entry
        } else {
            check_binding(db, winner)?
        };
        // Hold the surviving file through the quarantine operation.
        let _verified = checked_contents(db, &winner_entry, expected_sha(winner)?)?;
        let loser_id = loser.file_id.clone();
        if !op.checkout.linked {
            check_binding(db, loser)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if op.checkout.batch.is_some() {
                tx.execute(
                    "UPDATE files SET collection=?,retained=? WHERE id=?",
                    params![loser.collection, loser.retained, winner.file_id],
                )?;
            }
            crate::relationships::connect_quick_pair(
                &tx,
                &loser_id,
                &winner.file_id,
                link_kind(&op.checkout.preview)?,
            )?;
            index::bump(&tx)?;
            index::refresh(&tx)?;
            op.checkout.linked = true;
            tx.execute(
                "UPDATE quick_curation_operations SET checkout_json=? WHERE candidate_id=?",
                params![
                    serde_json::to_string(&op.checkout).map_err(CatalogError::from)?,
                    id
                ],
            )?;
            tx.commit()?;
        }
        let (_, loser) = selected_files(&op.checkout, file_id)?;
        if !crate::relationships::is_quick_pair_connected(db, &loser_id, file_id)? {
            return Err(invalid("작품 관계가 변경되었습니다. 기존 파일을 보존했습니다.").into());
        }
        let token = op
            .checkout
            .trash_token
            .as_deref()
            .ok_or_else(|| invalid("승인한 휴지통 정보를 찾지 못했습니다."))?;
        self.apply_trash_locked(
            &loser_id,
            StoredArchiveAction::Trash,
            token,
            Some(expected_sha(loser)?),
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE quick_curation_operations SET state='done',error=NULL,
            updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE candidate_id=?",
            [id],
        )?;
        tx.execute(
            "DELETE FROM quick_curation_file_locks WHERE candidate_id=?",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(windows)]
fn selected_files<'a>(
    checkout: &'a Checkout,
    file_id: &str,
) -> Result<(&'a Binding, &'a Binding), CatalogError> {
    let [first, second] = checkout.bindings.as_slice() else {
        return Err(invalid("비교할 두 파일을 확인해주세요."));
    };
    if first.file_id == file_id {
        Ok((first, second))
    } else if second.file_id == file_id {
        Ok((second, first))
    } else {
        Err(invalid("비교한 파일 중에서 남길 판본을 선택해주세요."))
    }
}

#[cfg(windows)]
fn link_kind(preview: &QuickPreview) -> Result<crate::RelationKind, CatalogError> {
    let QuickDetails::Files {
        diff,
        identical_archive,
        ..
    } = &preview.details
    else {
        return Err(invalid("비교 화면을 먼저 확인해주세요."));
    };
    if *identical_archive || diff.as_ref().is_some_and(|d| d.exact) {
        return Ok(crate::RelationKind::Duplicate);
    }
    if preview.candidate.kind == QuickKind::Duplicate {
        return Err(invalid(
            "동일 파일 또는 같은 순서의 동일 페이지가 확인된 경우에만 중복을 정리할 수 있습니다.",
        ));
    }
    if !diff.as_ref().is_some_and(|d| d.complete) {
        return Err(invalid(
            "두 판본의 페이지를 비교할 수 있어야 개정판을 정리할 수 있습니다.",
        ));
    }
    Ok(crate::RelationKind::Revision)
}

#[cfg(windows)]
fn expected_sha(entry: &Binding) -> Result<&str, CatalogError> {
    entry
        .sha
        .as_deref()
        .ok_or_else(|| invalid("비교한 파일의 내용 검증 정보가 없습니다."))
}

#[cfg(windows)]
fn checked_contents(
    db: &Connection,
    entry: &CatalogEntry,
    sha: &str,
) -> Result<(crate::transfer::Directories, std::fs::File), LibraryError> {
    let (guard, mut file, _, _) = crate::archive_delete::windows::checked_file(db, entry, false)?;
    if crate::transfer::hash(&mut file)? != sha {
        return Err(invalid("비교한 파일의 내용이 바뀌었습니다. 현재 파일을 보존했습니다.").into());
    }
    Ok((guard, file))
}
