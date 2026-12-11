use crate::{CatalogError, Library, LibraryError, paths};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
mod apply;
mod inventory;
mod pages;
mod review;
pub use review::{HeldRevisionReport, HeldRevisionSource};

type Result<T> = std::result::Result<T, LibraryError>;
fn invalid(message: impl ToString) -> LibraryError {
    LibraryError::Invalid(message.to_string())
}
fn json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(invalid)
}
fn decode<T: serde::de::DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(invalid)
}
fn rank(role: &str) -> u8 {
    match role {
        "favorite" => 0,
        "favorite-artist" => 1,
        "store" => 2,
        "new" => 3,
        _ => 4,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Book {
    id: String,
    path: PathBuf,
    root: PathBuf,
    role: String,
    title: String,
    stamp: String,
    size: i64,
    sha: String,
    language: String,
    keys: BTreeSet<String>,
}
impl Book {
    fn order(&self) -> (u8, String, &str) {
        (rank(&self.role), paths::key(&self.path), &self.id)
    }
    fn parent(&self) -> Result<&Path> {
        self.path
            .parent()
            .ok_or_else(|| invalid("파일의 상위 경로가 없습니다."))
    }
}

fn excluded_pairs(db: &Connection, books: &[Book]) -> Result<BTreeSet<(usize, usize)>> {
    let indices: BTreeMap<_, _> = books
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.as_str(), i))
        .collect();
    let mut excluded = BTreeSet::new();
    let mut query = db.prepare(
        "SELECT a.id,b.id FROM curation_relations r
        JOIN files a ON a.edition_id=r.left_edition JOIN files b ON b.edition_id=r.right_edition
        WHERE r.state='rejected' OR (r.state='accepted' AND r.chosen_kind='sequel')",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let (a, b): (String, String) = (row.get(0)?, row.get(1)?);
        if let (Some(&a), Some(&b)) = (indices.get(a.as_str()), indices.get(b.as_str())) {
            excluded.insert((a.min(b), a.max(b)));
        }
    }
    Ok(excluded)
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Reason {
    Hash,
    Pages,
    Resolution,
    Repacked,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Choice {
    keep: Book,
    lose: Book,
    location: Book,
    target: PathBuf,
    reason: Reason,
    #[serde(default)]
    evidence: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Issue {
    paths: Vec<PathBuf>,
    reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Addition {
    book: Book,
    relink: Option<String>,
    #[serde(default)]
    source: Option<crate::intake_catalog::ArchiveSource>,
}
#[derive(Debug, Default, Serialize, Deserialize)]
struct Plan {
    #[serde(default)]
    proof_version: u32,
    stage: String,
    catalog: String,
    scanned: usize,
    pairs: usize,
    additions: Vec<Addition>,
    choices: Vec<Choice>,
    held: Vec<Issue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    held_files: BTreeMap<String, review::ReportedFile>,
}
#[derive(Debug, Serialize)]
pub struct OrganizeResult {
    pub id: String,
    pub stage: String,
    pub scanned: usize,
    pub pairs: usize,
    pub planned: usize,
    pub deleted: usize,
    pub bytes: i64,
    pub planned_bytes: i64,
    pub registered: usize,
    pub relinked: usize,
    pub held: usize,
    pub report: PathBuf,
}
struct Journal {
    db: Connection,
    dir: PathBuf,
}
impl Journal {
    fn open(lib: &Library) -> Result<Self> {
        let dir = lib
            .catalog
            .database
            .path
            .parent()
            .ok_or(CatalogError::InvalidPath)?
            .join("organize-runs");
        fs::create_dir_all(&dir)?;
        crate::transfer::directories(&dir, false)?;
        let db = Connection::open(dir.join("runs.sqlite"))?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY,plan TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS steps(run TEXT NOT NULL,key TEXT NOT NULL,state TEXT NOT NULL,detail TEXT NOT NULL,PRIMARY KEY(run,key));
            CREATE TABLE IF NOT EXISTS page_cache(stamp TEXT PRIMARY KEY, data TEXT NOT NULL);")?;
        Ok(Self { db, dir })
    }
    fn step(&self, id: &str, key: &str) -> Result<(String, String)> {
        Ok(self
            .db
            .query_row(
                "SELECT state,detail FROM steps WHERE run=? AND key=?",
                params![id, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default())
    }
    fn set(&self, id: &str, key: &str, state: &str, detail: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO steps VALUES(?,?,?,?)",
            params![id, key, state, detail],
        )?;
        Ok(())
    }
    fn result(&self, id: &str, plan: &Plan) -> Result<OrganizeResult> {
        let steps: BTreeMap<String, (String, String)> = self
            .db
            .prepare("SELECT key,state,detail FROM steps WHERE run=? ORDER BY key")?
            .query_map([id], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        let done = |key: &str| steps.get(key).is_some_and(|s| s.0 == "done");
        let completed: Vec<_> = plan.choices.iter().filter(|o| done(&o.lose.id)).collect();
        let report = self.dir.join(format!("{id}.json"));
        let result = OrganizeResult {
            id: id.into(),
            stage: plan.stage.clone(),
            scanned: plan.scanned,
            pairs: plan.pairs,
            planned: plan.choices.len(),
            deleted: completed.len(),
            bytes: completed.iter().map(|o| o.lose.size).sum(),
            planned_bytes: plan.choices.iter().map(|o| o.lose.size).sum(),
            registered: plan
                .additions
                .iter()
                .filter(|a| a.relink.is_none() && done(&format!("add:{}", a.book.id)))
                .count(),
            relinked: plan
                .additions
                .iter()
                .filter(|a| a.relink.is_some() && done(&format!("add:{}", a.book.id)))
                .count(),
            held: plan.held.len()
                + steps
                    .values()
                    .filter(|s| s.0 == "held" || s.0 == "retry")
                    .count(),
            report: report.clone(),
        };
        let mut out = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer_pretty(
            &mut out,
            &serde_json::json!({"summary":&result,"plan":plan,"results":steps}),
        )
        .map_err(invalid)?;
        out.as_file().sync_all()?;
        out.persist(&report).map_err(|e| e.error)?;
        Ok(result)
    }
}
fn report(progress: &str, done: usize, total: usize) {
    if done == 0 || done == total || done.is_multiple_of(25) {
        eprintln!("{progress} {done}/{total}");
    }
}
impl Library {
    pub fn organize_preview(&self, stage: &str) -> Result<OrganizeResult> {
        if !matches!(stage, "Hash" | "Editions") {
            return Err(invalid("정리 단계는 Hash 또는 Editions입니다."));
        }
        let journal = Journal::open(self)?;
        let id: String = journal
            .db
            .query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        self.scan_organizer(&journal, &id, stage)
    }
    fn scan_organizer(&self, journal: &Journal, id: &str, stage: &str) -> Result<OrganizeResult> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(journal.dir.join(format!("{id}.lock")))?;
        lock.try_lock()
            .map_err(|_| invalid("같은 실행 ID로 전수 조사가 진행 중입니다."))?;
        let mut plan = Plan {
            proof_version: 2,
            stage: stage.into(),
            catalog: self.catalog.overview()?.catalog_id,
            ..Default::default()
        };
        journal.db.execute(
            "INSERT OR IGNORE INTO runs VALUES(?,?)",
            params![id, json(&plan)?],
        )?;
        journal.set(id, "preview", "scanning", stage)?;
        eprintln!("미리보기 실행 ID {id}");
        let mut books = inventory::read(self, &mut plan)?;
        let excluded = excluded_pairs(&self.catalog.database.read()?, &books)?;
        plan.scanned = books.len();
        let mut sizes: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (i, b) in books.iter().enumerate() {
            if b.size > 0 {
                sizes.entry(b.size).or_default().push(i)
            }
        }
        let mut edges = BTreeMap::<(usize, usize), Reason>::new();
        let mut proofs = BTreeMap::new();
        let mut unavailable = BTreeSet::new();
        let targets: Vec<_> = sizes
            .values()
            .filter(|g| g.len() > 1)
            .flatten()
            .copied()
            .collect();
        for (i, &idx) in targets.iter().enumerate() {
            report("파일 해시 검사", i, targets.len());
            if let Err(e) = inventory::hash(&mut books[idx]) {
                plan.held.push(Issue {
                    paths: vec![books[idx].path.clone()],
                    reason: e.to_string(),
                });
                unavailable.insert(idx);
            }
        }
        report("파일 해시 검사", targets.len(), targets.len());
        let mut hashes: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &idx in &targets {
            if !unavailable.contains(&idx) {
                hashes.entry(&books[idx].sha).or_default().push(idx)
            }
        }
        for group in hashes.values_mut().filter(|g| g.len() > 1) {
            group.sort_by_key(|&i| books[i].order());
            for (i, &a) in group.iter().enumerate() {
                for &b in &group[i + 1..] {
                    if !excluded.contains(&(a.min(b), a.max(b))) {
                        edges.insert((a, b), Reason::Hash);
                    }
                }
            }
        }
        if stage == "Editions" {
            let mut keys: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, b) in books.iter().enumerate() {
                for k in &b.keys {
                    keys.entry(k.clone()).or_default().push(i);
                }
            }
            let mut pairs = BTreeSet::new();
            for group in keys.values().filter(|g| g.len() > 1) {
                for (i, &a) in group.iter().enumerate() {
                    for &b in &group[i + 1..] {
                        if !excluded.contains(&(a, b)) {
                            pairs.insert((a, b));
                        }
                    }
                }
            }
            plan.pairs = pairs.len();
            pairs.retain(|&(a, b)| {
                !unavailable.contains(&a)
                    && !unavailable.contains(&b)
                    && !edges.contains_key(&(a, b))
                    && !edges.contains_key(&(b, a))
            });
            for ((a, b), verdict) in pages::compare_groups(&journal.dir, &books, pairs)? {
                match verdict {
                    Ok((left, r, proof)) => {
                        let edge = if left { (a, b) } else { (b, a) };
                        edges.insert(edge, r);
                        proofs.insert(edge, proof);
                    }
                    Err(reason) => plan.held.push(Issue {
                        paths: vec![books[a].path.clone(), books[b].path.clone()],
                        reason,
                    }),
                }
            }
            report("개정판 대조", plan.pairs, plan.pairs);
        }
        // Only a surviving, directly compared file may authorize a deletion.
        let losers: BTreeSet<_> = edges.keys().map(|&(_, l)| l).collect();
        let mut groups = BTreeMap::<usize, Vec<(usize, Reason)>>::new();
        let mut assigned = BTreeSet::new();
        let mut winners: Vec<_> = edges
            .keys()
            .map(|&(w, _)| w)
            .filter(|w| !losers.contains(w))
            .collect();
        winners.sort_by_key(|&i| books[i].order());
        winners.dedup();
        for w in winners {
            for (&(_, l), &why) in edges.range((w, 0)..=(w, usize::MAX)) {
                if assigned.insert(l) {
                    groups.entry(w).or_default().push((l, why));
                }
            }
        }
        for l in losers.difference(&assigned) {
            plan.held.push(Issue {
                paths: vec![books[*l].path.clone()],
                reason: "최종 보관 판본과 직접 비교할 수 없습니다.".into(),
            });
        }
        for (w, group) in groups {
            let location = group
                .iter()
                .map(|&(l, _)| l)
                .chain([w])
                .min_by_key(|&i| books[i].order())
                .unwrap();
            let anchor = &books[location];
            let mut target = if rank(&anchor.role) < rank(&books[w].role) {
                anchor
                    .parent()?
                    .join(books[w].path.file_name().ok_or(CatalogError::InvalidPath)?)
            } else {
                books[w].path.clone()
            };
            if paths::key(&target) != paths::key(&books[w].path)
                && group
                    .iter()
                    .any(|(l, _)| paths::key(&books[*l].path) == paths::key(&target))
            {
                let stem = target
                    .file_stem()
                    .ok_or(CatalogError::InvalidPath)?
                    .to_string_lossy();
                let ext = target
                    .extension()
                    .ok_or(CatalogError::InvalidPath)?
                    .to_string_lossy();
                let id: String = books[w].id.chars().take(10).collect();
                target = target.with_file_name(format!("{stem} (개정판 {id}).{ext}"));
            }
            for (l, reason) in group {
                let result =
                    inventory::hash(&mut books[w]).and_then(|()| inventory::hash(&mut books[l]));
                if let Err(e) = result {
                    plan.held.push(Issue {
                        paths: vec![books[l].path.clone()],
                        reason: e.to_string(),
                    });
                    continue;
                }
                let evidence = proofs
                    .remove(&(w, l))
                    .unwrap_or_else(|| format!("압축 파일 전체 SHA-256 일치 · {}", books[w].sha));
                plan.choices.push(Choice {
                    keep: books[w].clone(),
                    lose: books[l].clone(),
                    location: books[location].clone(),
                    target: target.clone(),
                    reason,
                    evidence,
                });
            }
        }
        let reported: BTreeSet<_> = plan
            .held
            .iter()
            .filter(|i| i.paths.len() == 2)
            .flat_map(|i| i.paths.iter().map(|p| paths::key(p)))
            .collect();
        for book in &books {
            let key = paths::key(&book.path);
            if reported.contains(&key) {
                plan.held_files
                    .insert(key, review::ReportedFile::from(book));
            }
        }
        journal.db.execute(
            "UPDATE runs SET plan=? WHERE id=?",
            params![json(&plan)?, id],
        )?;
        journal.set(id, "preview", "ready", stage)?;
        journal.result(id, &plan)
    }
    pub fn organize_resume(&self, id: &str) -> Result<OrganizeResult> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("실행 ID가 올바르지 않습니다."));
        }
        let j = Journal::open(self)?;
        let plan: Plan = decode(&j.db.query_row(
            "SELECT plan FROM runs WHERE id=?",
            [id],
            |r| r.get::<_, String>(0),
        )?)?;
        if plan.catalog != self.catalog.overview()?.catalog_id {
            return Err(invalid("다른 카탈로그에서 만든 정리 계획입니다."));
        }
        if j.step(id, "preview")?.0 == "scanning" {
            return self.scan_organizer(&j, id, &plan.stage);
        }
        if j.step(id, "backup")?.0 != "done" && j.step(id, "apply")?.0.is_empty() {
            return j.result(id, &plan);
        }
        self.organize_apply(id)
    }
    #[cfg(not(windows))]
    pub fn organize_apply(&self, _: &str) -> Result<OrganizeResult> {
        Err(invalid("장서 영구삭제는 Windows에서 실행해주세요."))
    }
}
