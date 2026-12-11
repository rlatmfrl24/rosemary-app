use super::*;
use crate::quick_curation::{
    QuickBook, QuickCandidate, QuickKind, QuickState, READY, ordered, pair_candidate,
};
use rusqlite::OpenFlags;
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct ReportedFile {
    id: String,
    stamp: String,
}

impl From<&Book> for ReportedFile {
    fn from(book: &Book) -> Self {
        Self {
            id: book.id.clone(),
            stamp: book.stamp.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldRevisionSource {
    pub run: String,
    pub index: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldRevisionReport {
    pub run: String,
    pub rows: Vec<HeldRevisionRow>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldRevisionRow {
    pub index: usize,
    pub titles: [String; 2],
    pub group: &'static str,
    pub reason: String,
    pub available: usize,
    pub priority: &'static str,
    pub pages: [Option<usize>; 2],
    pub ordered_matches: usize,
    pub coverage: usize,
    pub status: &'static str,
    pub candidate: Option<QuickCandidate>,
}

fn group(reason: &str) -> &'static str {
    if prefix(reason).is_some() {
        "내용·순서 확인 불가"
    } else if reason.contains("단일 정지 이미지") {
        "정지 이미지 판별 제한"
    } else if reason.contains("언어가 다릅니다") {
        "언어 차이"
    } else if reason.contains("중복된 ZIP") {
        "ZIP 내부 이름 중복"
    } else if reason.contains("개선된 페이지") {
        "페이지·압축 개선 없음"
    } else if reason.contains("부록") {
        "부록 차이"
    } else if reason.contains("image format") {
        "이미지 형식 미확인"
    } else {
        "기타 확인 필요"
    }
}

fn prefix(reason: &str) -> Option<usize> {
    reason
        .strip_prefix("기존 ")?
        .strip_suffix("쪽의 동일 내용 또는 순서를 확인할 수 없습니다.")?
        .parse::<usize>()
        .ok()?
        .checked_sub(1)
}

type Fingerprint = (u32, u64);
#[derive(Deserialize)]
struct Manifest {
    images: Vec<Member>,
}
#[derive(Deserialize)]
struct Member {
    crc: u32,
    size: u64,
}

// Unique page fingerprints avoid counting a repeated blank or credit page many times.
// LIS counts matches in the same relative order, including matches after insertions.
fn ordered_matches(a: &[Fingerprint], b: &[Fingerprint]) -> usize {
    let mut positions = HashMap::new();
    for (i, fingerprint) in b.iter().enumerate() {
        positions
            .entry(fingerprint)
            .and_modify(|position| *position = None)
            .or_insert(Some(i));
    }
    let mut counts = HashMap::new();
    for fingerprint in a {
        *counts.entry(fingerprint).or_insert(0usize) += 1;
    }
    let mut ends = Vec::new();
    for fingerprint in a {
        if counts[fingerprint] != 1 {
            continue;
        }
        if let Some(Some(i)) = positions.get(fingerprint) {
            let n = ends.partition_point(|j| j < i);
            if n == ends.len() {
                ends.push(*i);
            } else {
                ends[n] = *i;
            }
        }
    }
    ends.len()
}

fn priority(reason: &str, matches: usize, coverage: usize) -> &'static str {
    if prefix(reason).is_some() && matches >= 3 && coverage >= 50 {
        "높음"
    } else if matches >= 2
        && matches!(
            group(reason),
            "내용·순서 확인 불가" | "정지 이미지 판별 제한" | "부록 차이"
        )
    {
        "일부 대응"
    } else {
        "직접 확인"
    }
}

fn readonly(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

struct Source {
    journal: Connection,
    plan: Plan,
    run: String,
}

impl Source {
    fn open(profile: &Path, catalog: &str, requested: Option<&str>) -> Result<Option<Self>> {
        let path = profile.join("organize-runs").join("runs.sqlite");
        if !path.try_exists()? {
            return Ok(None);
        }
        let path = paths::checked_path(profile, &path)?;
        let journal = readonly(&path)?;
        let found:Option<(String,String)>=journal.query_row(
            "SELECT r.id,r.plan FROM runs r JOIN steps s ON s.run=r.id AND s.key='preview' AND s.state='ready'
             WHERE (?1 IS NULL OR r.id=?1) AND json_extract(r.plan,'$.stage')='Editions'
             AND json_extract(r.plan,'$.catalog')=?2 ORDER BY r.rowid DESC LIMIT 1",
            params![requested,catalog], |r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((run, raw)) = found else {
            return Ok(None);
        };
        let plan = decode(&raw)?;
        Ok(Some(Self { journal, plan, run }))
    }

    fn bindings(
        &self,
        profile: &Path,
        issues: &[(usize, &Issue)],
    ) -> Result<BTreeMap<String, ReportedFile>> {
        let wanted: BTreeSet<_> = issues
            .iter()
            .flat_map(|(_, i)| i.paths.iter().map(|p| paths::key(p)))
            .collect();
        let mut found: BTreeMap<_, _> = self
            .plan
            .held_files
            .iter()
            .filter(|(k, _)| wanted.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if self.plan.held_files.is_empty() {
            // Older manifests recorded paths only. Bind them to the pre-apply catalog snapshot.
            // Resolve the backup name inside this profile, including when reviewing a copied profile.
            let backup: Option<String> = self
                .journal
                .query_row(
                    "SELECT detail FROM steps WHERE run=? AND key='backup' AND state='done'",
                    [&self.run],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(name) = backup.as_deref().and_then(|s| Path::new(s).file_name()) {
                let dir = profile.join("backups");
                let path = dir.join(name);
                if path.try_exists()? {
                    let backup = readonly(&paths::checked_path(profile, &path)?)?;
                    let id: String =
                        backup
                            .query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
                    if id != self.plan.catalog {
                        return Err(invalid("정리 시점 백업의 장서 식별자가 다릅니다."));
                    }
                    let mut statement=backup.prepare("SELECT id,current_path,native_stamp FROM files WHERE file_state='available' AND native_stamp IS NOT NULL")?;
                    let mut rows = statement.query([])?;
                    let mut ambiguous = BTreeSet::new();
                    while let Some(row) = rows.next()? {
                        let key = paths::key(Path::new(row.get_ref(1)?.as_str().map_err(invalid)?));
                        if wanted.contains(&key)
                            && found
                                .insert(
                                    key.clone(),
                                    ReportedFile {
                                        id: row.get(0)?,
                                        stamp: row.get(2)?,
                                    },
                                )
                                .is_some()
                        {
                            ambiguous.insert(key);
                        }
                    }
                    for key in ambiguous {
                        found.remove(&key);
                    }
                }
            }
            for addition in &self.plan.additions {
                let key = paths::key(&addition.book.path);
                if wanted.contains(&key) {
                    found.insert(key, ReportedFile::from(&addition.book));
                }
            }
        }
        for binding in found.values_mut().filter(|v| v.id.starts_with("scan-")) {
            if let Some(id) = self
                .journal
                .query_row(
                    "SELECT detail FROM steps WHERE run=? AND key=? AND state='done'",
                    params![self.run, format!("add:{}", binding.id)],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                binding.id = id;
            }
        }
        Ok(found)
    }
}

struct Side {
    title: String,
    reported: Option<ReportedFile>,
    book: Option<(QuickBook, String, String)>,
    manifest: Option<Vec<Fingerprint>>,
}

fn side(
    db: &Connection,
    journal: &Connection,
    path: &Path,
    binding: Option<&ReportedFile>,
    rank: bool,
) -> Result<Side> {
    let mut side = Side {
        reported: binding.cloned(),
        title: path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        book: None,
        manifest: None,
    };
    let Some(binding) = binding else {
        return Ok(side);
    };
    if rank {
        let raw: Option<String> = journal
            .prepare_cached("SELECT data FROM page_cache WHERE stamp=?")?
            .query_row([&binding.stamp], |r| r.get(0))
            .optional()?;
        if let Some(raw) = raw {
            side.manifest = Some(
                decode::<Manifest>(&raw)?
                    .images
                    .into_iter()
                    .map(|e| (e.crc, e.size))
                    .collect(),
            );
        }
    }
    let mut query=db.prepare_cached(&format!("SELECT coalesce(w.manual_title,w.display_title), f.collection,f.current_path,f.root_path,
        f.native_stamp,f.edition_id,({READY}) AND (f.native_stamp=?2 OR EXISTS (SELECT 1 FROM file_reconnections x WHERE x.file_id=f.id
        AND x.old_stamp=?2 AND x.new_stamp=f.native_stamp AND x.confidence='verified' AND length(x.sha256)=64 AND x.sha256=f.sha256))
        FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.id=?1"))?;
    let mut rows = query.query(params![binding.id, binding.stamp])?;
    if let Some(r) = rows.next()? {
        side.title = r.get(0)?;
        if r.get::<_, bool>(6)? {
            let path = PathBuf::from(r.get::<_, String>(2)?);
            let root = PathBuf::from(r.get::<_, String>(3)?);
            let stamp: String = r.get(4)?;
            if paths::checked_path(&root, &path)
                .and_then(|p| paths::identity(&p))
                .is_ok_and(|identity| identity.stamp == stamp)
            {
                side.book = Some((
                    QuickBook {
                        file_id: binding.id.clone(),
                        title: side.title.clone(),
                        collection: r.get(1)?,
                    },
                    stamp,
                    r.get(5)?,
                ));
            }
        }
    }
    Ok(side)
}

fn make_row(
    db: &Connection,
    index: usize,
    issue: &Issue,
    a: &Side,
    b: &Side,
) -> Result<HeldRevisionRow> {
    let pages = [
        a.manifest.as_ref().map(Vec::len),
        b.manifest.as_ref().map(Vec::len),
    ];
    let matches = match (&a.manifest, &b.manifest) {
        (Some(a), Some(b)) => ordered_matches(a, b)
            .max(prefix(&issue.reason).unwrap_or_default())
            .min(a.len().min(b.len())),
        _ => prefix(&issue.reason).unwrap_or_default(),
    };
    let coverage = pages[0].zip(pages[1]).map_or(0, |(x, y)| {
        (matches * 100).checked_div(x.min(y)).unwrap_or(0)
    });
    let mut status = "파일 확인 필요";
    let mut candidate = None;
    if let (Some((left, ls, le)), Some((right, rs, re))) = (&a.book, &b.book) {
        let decision: Option<String> = db.prepare_cached("SELECT state FROM curation_relations
           WHERE ((left_edition=?1 AND right_edition=?2) OR (left_edition=?2 AND right_edition=?1)) AND
           (state='rejected' OR (state='accepted' AND chosen_kind='sequel'))")?.query_row(params![le,re],|r|r.get(0)).optional()?;
        if decision.as_deref() == Some("rejected") {
            status = "서로 다른 작품으로 유지";
        } else if le == re || decision.is_some() {
            status = "기존 관계 판단";
        } else {
            let (first, second, s, t) = if ordered(left, right) {
                (left, right, ls, rs)
            } else {
                (right, left, rs, ls)
            };
            let mut c = pair_candidate(
                QuickKind::Revision,
                vec![first.clone(), second.clone()],
                issue.reason.clone(),
                s,
                t,
            );
            let state: Option<String> = db
                .prepare_cached("SELECT state FROM quick_curation_operations WHERE candidate_id=?")?
                .query_row([&c.id], |r| r.get(0))
                .optional()?;
            (status, c.state) = match state.as_deref() {
                Some("held") => ("사용자 보류", QuickState::Held),
                Some("done") => ("처리 완료", QuickState::Done),
                Some("running") => ("처리 중", QuickState::Running),
                _ => ("비교 대기", QuickState::Pending),
            };
            candidate = Some(c);
        }
    }
    // A completed or interrupted decision is still reachable after it moved a file.
    // Only restore a saved operation keyed by this report's original file identities.
    if (a.book.is_none() || b.book.is_none())
        && let (Some(x), Some(y)) = (&a.reported, &b.reported)
    {
        let historical_book = |binding: &ReportedFile, side: &Side| QuickBook {
            file_id: binding.id.clone(),
            title: side.title.clone(),
            collection: String::new(),
        };
        let historical = pair_candidate(
            QuickKind::Revision,
            vec![historical_book(x, a), historical_book(y, b)],
            String::new(),
            &x.stamp,
            &y.stamp,
        );
        let saved:Option<(String,String)>=db.prepare_cached("SELECT state,candidate_json FROM quick_curation_operations WHERE candidate_id=? AND state IN ('done','running') AND json_extract(action_json,'$.type')<>'keepSeparate'")?
            .query_row([historical.id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        if let Some((state, raw)) = saved {
            let mut record: QuickCandidate = decode(&raw)?;
            (status, record.state) = if state == "done" {
                ("처리 완료", QuickState::Done)
            } else {
                ("처리 중", QuickState::Running)
            };
            candidate = Some(record);
        }
    }
    let mut titles = [a.title.clone(), b.title.clone()];
    let mut pages = pages;
    if let (Some(candidate), Some(second)) = (&candidate, &b.reported)
        && candidate
            .books
            .first()
            .is_some_and(|book| book.file_id == second.id)
    {
        titles.swap(0, 1);
        pages.swap(0, 1);
    }
    Ok(HeldRevisionRow {
        index,
        titles,
        group: group(&issue.reason),
        reason: issue.reason.clone(),
        available: usize::from(a.book.is_some()) + usize::from(b.book.is_some()),
        priority: priority(&issue.reason, matches, coverage),
        pages,
        ordered_matches: matches,
        coverage,
        status,
        candidate,
    })
}

impl Library {
    fn report_rows(
        &self,
        db: &Connection,
        source: Option<&HeldRevisionSource>,
    ) -> Result<Option<HeldRevisionReport>> {
        let profile = self
            .catalog
            .database
            .path
            .parent()
            .ok_or(CatalogError::InvalidPath)?;
        let catalog: String =
            db.query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
        let Some(report) = Source::open(profile, &catalog, source.map(|s| s.run.as_str()))? else {
            return Ok(None);
        };
        let issues: Vec<_> = report
            .plan
            .held
            .iter()
            .enumerate()
            .filter(|(i, issue)| issue.paths.len() == 2 && source.is_none_or(|s| s.index == *i))
            .collect();
        let bindings = report.bindings(profile, &issues)?;
        let mut sides = BTreeMap::new();
        let mut rows = Vec::with_capacity(issues.len());
        for (index, issue) in issues {
            let keys = [paths::key(&issue.paths[0]), paths::key(&issue.paths[1])];
            for (key, path) in keys.iter().zip(&issue.paths) {
                if !sides.contains_key(key) {
                    sides.insert(
                        key.clone(),
                        side(
                            db,
                            &report.journal,
                            path,
                            bindings.get(key),
                            source.is_none(),
                        )?,
                    );
                }
            }
            rows.push(make_row(
                db,
                index,
                issue,
                &sides[&keys[0]],
                &sides[&keys[1]],
            )?);
        }
        rows.sort_by_key(|r| {
            (
                r.status != "비교 대기",
                match r.priority {
                    "높음" => 0,
                    "일부 대응" => 1,
                    _ => 2,
                },
                std::cmp::Reverse(r.coverage),
                std::cmp::Reverse(r.ordered_matches),
                r.index,
            )
        });
        Ok(Some(HeldRevisionReport {
            run: report.run,
            rows,
        }))
    }

    pub fn held_revisions(&self) -> Result<Option<HeldRevisionReport>> {
        let mut db = self.catalog.database.read()?;
        let tx = db.transaction()?;
        self.report_rows(&tx, None)
    }

    pub(crate) fn reported_revision(
        &self,
        db: &Connection,
        source: &HeldRevisionSource,
        id: &str,
        kind: QuickKind,
        anchor: &str,
    ) -> Result<QuickCandidate> {
        if kind != QuickKind::Revision
            || source.run.len() != 32
            || !source.run.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid("개정판 보류 보고서를 확인해주세요."));
        }
        self.report_rows(db, Some(source))?
            .and_then(|r| r.rows.into_iter().next()?.candidate)
            .filter(|c| c.id == id && c.books.iter().any(|b| b.file_id == anchor))
            .ok_or_else(|| {
                invalid("보고서의 두 파일 또는 관계가 바뀌었습니다. 후보 목록을 갱신해주세요.")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_only_ordered_unique_fingerprints() {
        let a = [(0, 0), (0, 0), (1, 5), (2, 5), (3, 5), (4, 5)];
        let b = [(0, 0), (0, 0), (2, 5), (1, 5), (8, 9), (3, 5), (4, 5)];
        assert_eq!(ordered_matches(&a, &b), 3);
        assert_eq!(ordered_matches(&a, &[(1, 5), (1, 5)]), 0);
    }
    #[test]
    fn high_priority_requires_substantial_comparable_evidence() {
        let reason = "기존 4쪽의 동일 내용 또는 순서를 확인할 수 없습니다.";
        assert_eq!(prefix(reason), Some(3));
        assert_eq!(priority(reason, 3, 50), "높음");
        assert_ne!(priority(reason, 3, 49), "높음");
        assert_ne!(priority("판본의 언어가 다릅니다.", 20, 100), "높음");
        assert_eq!(priority(reason, 0, 0), "직접 확인");
    }
}
