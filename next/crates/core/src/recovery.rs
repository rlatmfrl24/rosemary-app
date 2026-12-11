use crate::{Catalog, Library, LibraryError, ViewerLaunch, database, mutation, paths, transfer};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub path: String,
    pub catalog_id: String,
    pub files: i64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoverySummary {
    pub id: String,
    pub state: String,
    pub backup_path: String,
    pub catalog_id: String,
    pub total: i64,
    pub unchanged: i64,
    pub verified: i64,
    pub needs_confirmation: i64,
    pub missing: i64,
    pub selected: i64,
    pub current_reviews: i64,
    pub backup_reviews: i64,
    pub scan_issues: Vec<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryCandidate {
    pub id: String,
    pub path: String,
    pub root: String,
    pub size: i64,
    pub evidence: String,
    pub verified: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryRecord {
    pub file_id: String,
    pub title: String,
    pub old_path: String,
    pub status: String,
    pub candidates: Vec<RecoveryCandidate>,
    pub selected: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryPage {
    pub summary: RecoverySummary,
    pub items: Vec<RecoveryRecord>,
    pub total: i64,
    pub offset: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Candidate {
    id: String,
    path: String,
    root: String,
    stamp: String,
    size: i64,
    modified: String,
    sha: Option<String>,
    evidence: String,
    verified: bool,
}
impl Candidate {
    fn wire(&self) -> RecoveryCandidate {
        RecoveryCandidate {
            id: self.id.clone(),
            path: self.path.clone(),
            root: self.root.clone(),
            size: self.size,
            evidence: self.evidence.clone(),
            verified: self.verified,
        }
    }
}
struct ScanFile {
    path: PathBuf,
    root: PathBuf,
    stamp: String,
    size: i64,
    modified: String,
}
struct Original {
    id: String,
    title: String,
    path: String,
    stamp: Option<String>,
    sha: Option<String>,
    size: Option<i64>,
    work: String,
    edition: String,
    state: String,
}
fn invalid(message: &str) -> LibraryError {
    LibraryError::Invalid(message.into())
}
fn random(db: &Connection) -> Result<String, LibraryError> {
    Ok(db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
}
fn json<T: Serialize>(value: &T) -> Result<String, LibraryError> {
    serde_json::to_string(value).map_err(|e| invalid(&e.to_string()))
}
fn parse<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, LibraryError> {
    serde_json::from_str(value)
        .map_err(|e| invalid(&format!("복원 작업 기록이 손상되었습니다: {e}")))
}
fn hash_path(path: &Path) -> Result<String, LibraryError> {
    transfer::hash(&mut fs::File::open(path)?)
}
#[derive(Default)]
struct RecoveryCosts {
    workers: usize,
    verified: u64,
    hashed: u64,
    verification: Duration,
    hashing: Duration,
    updates: Duration,
    parsing: Duration,
    directories: Duration,
    location: Duration,
    opening: Duration,
    identity: Duration,
}
fn recovery_trace(started: Instant, stage: &str, costs: &RecoveryCosts) {
    if std::env::var("ROSEMARY_RECOVERY_PROFILE").as_deref() == Ok("1") {
        eprintln!(
            "{}",
            serde_json::json!({"kind":"recovery_profile","stage":stage,"elapsedMs":started.elapsed().as_secs_f64()*1000.0,"workers":costs.workers,"verified":costs.verified,"hashed":costs.hashed,"verificationMs":costs.verification.as_secs_f64()*1000.0,"hashingMs":costs.hashing.as_secs_f64()*1000.0,"updatesMs":costs.updates.as_secs_f64()*1000.0,"parsingMs":costs.parsing.as_secs_f64()*1000.0,"directoriesMs":costs.directories.as_secs_f64()*1000.0,"locationMs":costs.location.as_secs_f64()*1000.0,"openingMs":costs.opening.as_secs_f64()*1000.0,"identityMs":costs.identity.as_secs_f64()*1000.0})
        );
    }
}
fn path_id(path: &Path) -> String {
    format!("{:x}", Sha256::digest(paths::key(path).as_bytes()))
}
fn backup_source(path: &Path) -> Result<Connection, LibraryError> {
    if !path.is_absolute() {
        return Err(invalid("백업은 절대 경로로 선택해주세요."));
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.pragma_update(None, "query_only", true)?;
    db.pragma_update(None, "trusted_schema", false)?;
    let (app,version):(i64,i64)=db.query_row("SELECT (SELECT application_id FROM pragma_application_id),(SELECT user_version FROM pragma_user_version)",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    if app != database::APPLICATION_ID || !(1..=database::SCHEMA_VERSION).contains(&version) {
        return Err(invalid("지원하는 Rosemary 카탈로그 백업이 아닙니다."));
    }
    if db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok"
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(invalid("백업의 무결성/참조 관계를 확인하지 못했습니다."));
    }
    Ok(db)
}
fn state_db(dir: &Path, write: bool) -> Result<Connection, LibraryError> {
    transfer::directories(dir, false)?;
    let db = Connection::open_with_flags(
        dir.join("state.sqlite"),
        if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        },
    )?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    if db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? != 0x52535243 {
        return Err(invalid("복원 작업 기록이 아닙니다."));
    }
    Ok(db)
}
fn meta(db: &Connection, key: &str) -> Result<String, LibraryError> {
    Ok(db.query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0))?)
}
fn put(db: &Connection, key: &str, value: &str) -> Result<(), LibraryError> {
    db.execute("INSERT INTO meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
    Ok(())
}
fn scan(
    root: &Path,
    folder: &Path,
    depth: usize,
    out: &mut Vec<ScanFile>,
    issues: &mut Vec<String>,
) -> Result<(), LibraryError> {
    if depth > 48 || out.len() > 200_000 {
        return Err(invalid(
            "검사 범위가 너무 큽니다. 필요한 폴더만 선택해주세요.",
        ));
    }
    let _guard = transfer::directories(folder, false)?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        if crate::archive_trash::is_quarantine_path(&path) {
            continue;
        }
        let m = fs::symlink_metadata(&path)?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            m.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = m.file_type().is_symlink();
        if link {
            if issues.len() < 100 {
                issues.push(format!("링크 제외: {}", path.display()));
            }
            continue;
        }
        if m.is_dir() {
            if let Err(e) = scan(root, &path, depth + 1, out, issues)
                && issues.len() < 100
            {
                issues.push(format!("{}: {e}", path.display()));
            }
        } else if m.is_file()
            && archive(&path)
            && let Ok(identity) =
                paths::checked_path(root, &path).and_then(|_| paths::identity(&path))
        {
            out.push(ScanFile {
                path,
                root: root.to_owned(),
                stamp: identity.stamp,
                size: identity.size,
                modified: identity.modified,
            });
        }
    }
    Ok(())
}
fn archive(path: &Path) -> bool {
    paths::is_archive(path)
}
fn expected_hash(db: &Connection, record: &Original) -> Result<Option<String>, LibraryError> {
    if record.sha.is_some() {
        return Ok(record.sha.clone());
    }
    let Some(stamp) = record.stamp.as_deref() else {
        return Ok(None);
    };
    Ok(db.query_row("SELECT sha256 FROM retention_items WHERE file_id=? AND source_stamp=? AND sha256 IS NOT NULL ORDER BY rowid LIMIT 1",params![record.id,stamp],|r|r.get(0)).optional()?.flatten())
}
fn candidates(
    record: &Original,
    files: &[ScanFile],
    expected: Option<&str>,
    cache: &mut HashMap<String, String>,
) -> Result<(String, Vec<Candidate>, Option<String>), LibraryError> {
    if ["source_moved", "source_removed", "deleted", "trashed"].contains(&record.state.as_str()) {
        return Ok(("inactive".into(), vec![], None));
    }
    let mut choices = Vec::new();
    let original_key = paths::key(Path::new(&record.path));
    for f in files {
        let exact = paths::key(&f.path) == original_key
            && record.stamp.as_deref() == Some(f.stamp.as_str());
        let same_node = record
            .stamp
            .as_deref()
            .is_some_and(|s| transfer::same_node(s, &f.stamp));
        let same_name = f.path.file_name() == Path::new(&record.path).file_name();
        let managed = f
            .path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|s| s == record.edition.as_str())
            && f.path
                .parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .is_some_and(|s| s == record.work.as_str());
        if !exact && !(same_node || managed || (same_name && record.size == Some(f.size))) {
            continue;
        }
        let mut sha = None;
        let mut verified = exact;
        let mut evidence = if exact {
            "원래 경로와 전체 파일 신원 일치"
        } else if same_node {
            "파일 고유 ID 일치, 변경 이력 확인 필요"
        } else if managed {
            "작품/판본 저장 폴더 일치, 내용 확인 필요"
        } else {
            "파일명/크기 일치, 내용 확인 필요"
        }
        .to_string();
        if let Some(expected) = expected {
            let key = paths::key(&f.path);
            let digest = if let Some(value) = cache.get(&key) {
                value.clone()
            } else {
                let mut h = transfer::locked_file(&f.path, false)?;
                let digest = transfer::hash(&mut h)?;
                if paths::identity(&f.path)?.stamp != f.stamp {
                    return Err(invalid("대조 중 파일이 변경되었습니다."));
                }
                cache.insert(key, digest.clone());
                digest
            };
            if digest != expected {
                continue;
            }
            sha = Some(digest);
            verified = true;
            evidence = "기록된 내용 해시와 현재 파일 일치".into();
        }
        choices.push(Candidate {
            id: path_id(&f.path),
            path: f.path.to_string_lossy().into_owned(),
            root: f.root.to_string_lossy().into_owned(),
            stamp: f.stamp.clone(),
            size: f.size,
            modified: f.modified.clone(),
            sha,
            evidence,
            verified,
        });
        if exact {
            let id = choices.last().unwrap().id.clone();
            return Ok(("unchanged".into(), vec![choices.pop().unwrap()], Some(id)));
        }
        if choices.len() > 100 {
            return Ok(("needs_confirmation".into(), vec![], None));
        }
    }
    let verified: Vec<_> = choices.iter().filter(|c| c.verified).collect();
    if verified.len() == 1 {
        let selected = verified[0].id.clone();
        Ok(("verified".into(), choices, Some(selected)))
    } else if choices.is_empty() {
        Ok(("missing".into(), choices, None))
    } else {
        Ok(("needs_confirmation".into(), choices, None))
    }
}

impl Library {
    fn recovery_dir(&self, id: &str) -> Result<PathBuf, LibraryError> {
        if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("복원 작업 ID가 올바르지 않습니다."));
        }
        let base = self
            .catalog
            .database
            .path
            .parent()
            .ok_or_else(|| invalid("카탈로그 경로가 없습니다."))?
            .join("recovery");
        let dir = base.join(id);
        transfer::directories(&dir, false)?;
        Ok(dir)
    }
    pub fn recovery_roots(&self) -> Result<Vec<String>, LibraryError> {
        let db = self.catalog.database.read()?;
        Ok(db.prepare("SELECT root_path FROM files WHERE root_path IS NOT NULL UNION SELECT value FROM app_settings WHERE key='storage_path' ORDER BY 1")?.query_map([],|r|r.get(0))?.collect::<Result<_,_>>()?)
    }
    pub fn create_backup(&self) -> Result<BackupInfo, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let db = self.catalog.database.read()?;
        let directory = self.catalog.database.path.parent().unwrap().join("backups");
        fs::create_dir_all(&directory)?;
        transfer::directories(&directory, false)?;
        let path = directory.join(format!("manual-{}.sqlite", random(&db)?));
        self.catalog.database.snapshot(&path)?;
        let overview = self.catalog.overview()?;
        Ok(BackupInfo {
            path: path.to_string_lossy().into_owned(),
            catalog_id: overview.catalog_id,
            files: overview.files,
        })
    }
    pub fn prepare_recovery(
        &self,
        backup: &Path,
        roots: &[PathBuf],
    ) -> Result<RecoverySummary, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        if roots.is_empty() || roots.len() > 16 {
            return Err(invalid("현재 파일이 있는 폴더를 1~16개 선택해주세요."));
        }
        let mut roots: Vec<PathBuf> = roots
            .iter()
            .map(|r| {
                transfer::directory_stamp(r)?;
                Ok(fs::canonicalize(r)?)
            })
            .collect::<Result<_, LibraryError>>()?;
        roots.sort();
        roots.dedup();
        let input = backup_source(backup)?;
        let live = self.catalog.database.read()?;
        crate::quick_curation::require_no_active_operations(&live)?;
        crate::review_execution::require_review_execution_finished(&live)?;
        let current_id: String =
            live.query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
        let backup_id: String =
            input.query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
        let occupied: bool = live.query_row("SELECT EXISTS(SELECT 1 FROM files) OR EXISTS(SELECT 1 FROM works) OR EXISTS(SELECT 1 FROM editions) OR EXISTS(SELECT 1 FROM source_galleries)", [], |r| r.get(0))?;
        if occupied && current_id != backup_id {
            return Err(invalid(
                "현재 장서와 다른 카탈로그의 백업입니다. 현재 장서를 덮어쓰지 않았습니다.",
            ));
        }
        let id = random(&live)?;
        let base = self
            .catalog
            .database
            .path
            .parent()
            .unwrap()
            .join("recovery");
        fs::create_dir_all(&base)?;
        transfer::directories(&base, false)?;
        let dir = base.join(&id);
        fs::create_dir(&dir)?;
        self.catalog.database.snapshot(&dir.join("before.sqlite"))?;
        let mut target = Connection::open(dir.join("candidate.sqlite"))?;
        database::copy_into(&input, &mut target)?;
        drop(target);
        drop(input);
        let candidate = Catalog::open(dir.join("candidate.sqlite"))?;
        let db = candidate.database.read()?;
        let mut state = Connection::open(dir.join("state.sqlite"))?;
        state.execute_batch("PRAGMA application_id=1381192259;CREATE TABLE meta(key TEXT PRIMARY KEY,value TEXT NOT NULL);CREATE TABLE roots(path TEXT PRIMARY KEY,stamp TEXT NOT NULL);CREATE TABLE records(file_id TEXT PRIMARY KEY,title TEXT,old_path TEXT,old_stamp TEXT,expected_sha TEXT,status TEXT,candidates_json TEXT NOT NULL,selected TEXT,selection_kind TEXT);")?;
        for (key, value) in [
            ("id", id.clone()),
            ("state", "preparing".into()),
            ("backup_path", backup.to_string_lossy().into_owned()),
            ("catalog_id", backup_id),
            ("guard_hash", hash_path(&dir.join("before.sqlite"))?),
            ("token", random(&live)?),
            (
                "created",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    .to_string(),
            ),
            (
                "current_reviews",
                live.query_row("SELECT count(*) FROM file_reviews", [], |r| {
                    r.get::<_, i64>(0)
                })?
                .to_string(),
            ),
            (
                "backup_reviews",
                db.query_row("SELECT count(*) FROM file_reviews", [], |r| {
                    r.get::<_, i64>(0)
                })?
                .to_string(),
            ),
        ] {
            put(&state, key, &value)?;
        }
        let mut scanned = Vec::new();
        let mut issues = Vec::new();
        for root in &roots {
            state.execute(
                "INSERT INTO roots VALUES(?,?)",
                params![root.to_string_lossy(), transfer::directory_stamp(root)?],
            )?;
            scan(root, root, 0, &mut scanned, &mut issues)?;
        }
        let trash_paths = live
            .prepare(
                "SELECT original_key FROM stored_archive_trash WHERE phase<>'restored'
            UNION SELECT former_key FROM stored_archive_trash WHERE phase<>'restored'",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<std::collections::HashSet<_>, _>>()?;
        scanned.retain(|file| !trash_paths.contains(&paths::key(&file.path)));
        scanned.sort_by_key(|f| paths::key(&f.path));
        scanned.dedup_by(|a, b| paths::key(&a.path) == paths::key(&b.path));
        put(&state, "scan_issues", &json(&issues)?)?;
        let records=db.prepare("SELECT f.id,coalesce(w.manual_title,w.display_title),f.current_path,f.native_stamp,f.sha256,f.file_size,e.work_id,e.id,f.file_state FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id ORDER BY f.id")?.query_map([],|r|Ok(Original{id:r.get(0)?,title:r.get(1)?,path:r.get(2)?,stamp:r.get(3)?,sha:r.get(4)?,size:r.get(5)?,work:r.get(6)?,edition:r.get(7)?,state:r.get(8)?}))?.collect::<Result<Vec<_>,_>>()?;
        let same_live = current_id == meta(&state, "catalog_id")?;
        let mut hashes = HashMap::new();
        let by_path: HashMap<_, _> = scanned.iter().map(|f| (paths::key(&f.path), f)).collect();
        let tx = state.transaction()?;
        let trashed_ids = live
            .prepare("SELECT file_id FROM stored_archive_trash WHERE phase<>'restored'")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<std::collections::HashSet<_>, _>>()?;
        for mut record in records {
            if trashed_ids.contains(&record.id) {
                record.state = "trashed".into();
            }
            let sha = expected_hash(&db, &record)?.or(if same_live {
                expected_hash(&live, &record)?
            } else {
                None
            });
            let exact = by_path
                .get(&paths::key(Path::new(&record.path)))
                .filter(|f| record.stamp.as_deref() == Some(f.stamp.as_str()));
            let pool = exact.map_or(scanned.as_slice(), |f| std::slice::from_ref(*f));
            let (status, choices, selected) =
                candidates(&record, pool, sha.as_deref(), &mut hashes)?;
            tx.execute(
                "INSERT INTO records VALUES(?,?,?,?,?,?,?,?,?)",
                params![
                    record.id,
                    record.title,
                    record.path,
                    record.stamp,
                    sha,
                    status,
                    json(&choices)?,
                    selected,
                    "verified"
                ],
            )?;
        }
        tx.execute("UPDATE records SET selected=NULL,status='needs_confirmation' WHERE status<>'unchanged' AND selected IN (SELECT selected FROM records WHERE selected IS NOT NULL GROUP BY selected HAVING count(*)>1)",[])?;
        tx.execute(
            "CREATE UNIQUE INDEX one_selected_file ON records(selected) WHERE selected IS NOT NULL",
            [],
        )?;
        tx.commit()?;
        put(&state, "state", "prepared")?;
        drop(db);
        drop(live);
        self.recovery_summary(&id)
    }

    fn recovery_summary(&self, id: &str) -> Result<RecoverySummary, LibraryError> {
        let dir = self.recovery_dir(id)?;
        let state = state_db(&dir, false)?;
        let mut status = meta(&state, "state")?;
        let token = meta(&state, "token")?;
        let db = self.catalog.database.read()?;
        let applied: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM catalog_recovery_receipts WHERE id=? AND token=?)",
            params![id, token],
            |r| r.get(0),
        )?;
        if applied {
            status = "applied".into();
        }
        let counts:(i64,i64,i64,i64,i64,i64)=state.query_row("SELECT count(*),coalesce(sum(status='unchanged'),0),coalesce(sum(status='verified'),0),coalesce(sum(status='needs_confirmation' AND selected IS NULL),0),coalesce(sum(status='missing'),0),coalesce(sum(selected IS NOT NULL),0) FROM records",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
        Ok(RecoverySummary {
            id: id.into(),
            state: status,
            backup_path: meta(&state, "backup_path")?,
            catalog_id: meta(&state, "catalog_id")?,
            total: counts.0,
            unchanged: counts.1,
            verified: counts.2,
            needs_confirmation: counts.3,
            missing: counts.4,
            selected: counts.5,
            current_reviews: meta(&state, "current_reviews")?
                .parse()
                .map_err(|_| invalid("현재 판단 개수가 잘못되었습니다."))?,
            backup_reviews: meta(&state, "backup_reviews")?
                .parse()
                .map_err(|_| invalid("백업 판단 개수가 잘못되었습니다."))?,
            scan_issues: parse(&meta(&state, "scan_issues")?)?,
        })
    }
    pub fn recent_recovery(&self) -> Result<Vec<RecoverySummary>, LibraryError> {
        let base = self
            .catalog
            .database
            .path
            .parent()
            .unwrap()
            .join("recovery");
        if !base.exists() {
            return Ok(vec![]);
        }
        transfer::directories(&base, false)?;
        let mut rows = Vec::new();
        for entry in fs::read_dir(base)? {
            let entry = entry?;
            let id = entry.file_name().to_string_lossy().into_owned();
            if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            if let Ok(db) = state_db(&entry.path(), false)
                && meta(&db, "state").is_ok_and(|s| s != "preparing")
                && let Ok(created) = meta(&db, "created")
            {
                rows.push((created, id));
            }
        }
        rows.sort_by(|a, b| b.cmp(a));
        rows.into_iter()
            .take(10)
            .map(|(_, id)| self.recovery_summary(&id))
            .collect()
    }
    pub fn recovery_page(
        &self,
        id: &str,
        offset: u32,
        limit: u16,
        only_issues: bool,
    ) -> Result<RecoveryPage, LibraryError> {
        if limit == 0 || limit > 200 {
            return Err(invalid("복원 목록은 1~200개씩 조회해주세요."));
        }
        let dir = self.recovery_dir(id)?;
        let mut db = state_db(&dir, false)?;
        let tx = db.transaction()?;
        let filter = if only_issues {
            "status NOT IN ('unchanged','inactive')"
        } else {
            "1=1"
        };
        let total = tx.query_row(
            &format!("SELECT count(*) FROM records WHERE {filter}"),
            [],
            |r| r.get(0),
        )?;
        let items=tx.prepare(&format!("SELECT file_id,title,old_path,status,candidates_json,selected FROM records WHERE {filter} ORDER BY title,file_id LIMIT ? OFFSET ?"))?.query_map(params![limit,offset],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,Option<String>>(5)?)))?.map(|row|{let(a,b,c,d,e,f)=row?;let candidates:Vec<Candidate>=parse(&e)?;Ok(RecoveryRecord{file_id:a,title:b,old_path:c,status:d,candidates:candidates.iter().map(Candidate::wire).collect(),selected:f})}).collect::<Result<Vec<_>,LibraryError>>()?;
        Ok(RecoveryPage {
            summary: self.recovery_summary(id)?,
            items,
            total,
            offset,
        })
    }
    pub fn offer_recovery_file(
        &self,
        id: &str,
        file_id: &str,
        path: &Path,
    ) -> Result<RecoveryRecord, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        if self.recovery_summary(id)?.state == "applied" {
            return Err(invalid("이미 적용한 복원 작업입니다."));
        }
        if !archive(path) {
            return Err(invalid("지원하는 압축 파일을 선택해주세요."));
        }
        if crate::archive_delete::reserved_path(&self.catalog.database.read()?, &paths::key(path))?
        {
            return Err(invalid(
                "휴지통 또는 삭제 작업에서 보호하는 파일 경로입니다.",
            ));
        }
        let dir = self.recovery_dir(id)?;
        let mut db = state_db(&dir, true)?;
        let tx = db.transaction()?;
        let (title,old_path,raw,expected):(String,String,String,Option<String>)=tx.query_row("SELECT title,old_path,candidates_json,expected_sha FROM records WHERE file_id=? AND status<>'inactive'",[file_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        let roots = tx
            .prepare("SELECT path FROM roots ORDER BY length(path) DESC")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let root=roots.into_iter().find(|root|paths::inside(Path::new(root),path)).ok_or_else(||invalid("대조한 폴더 안의 파일을 지정해주세요. 필요한 폴더를 추가해 새 대조를 준비할 수 있습니다."))?;
        let _parent = transfer::directories(
            path.parent()
                .ok_or_else(|| invalid("파일 폴더가 없습니다."))?,
            false,
        )?;
        let path = paths::checked_path(Path::new(&root), path)?;
        let identity = paths::identity(&path)?;
        let mut choice = Candidate {
            id: path_id(&path),
            path: path.to_string_lossy().into_owned(),
            root,
            stamp: identity.stamp,
            size: identity.size,
            modified: identity.modified,
            sha: None,
            verified: expected.is_some(),
            evidence: if expected.is_some() {
                "직접 지정 · 기록된 내용 해시 일치"
            } else {
                "직접 지정 · 이전 내용 근거 없음, 작품 확인 필요"
            }
            .into(),
        };
        let (_dirs, mut file) = checked_candidate(&tx, &choice)?;
        let sha = transfer::hash(&mut file)?;
        if expected.as_ref().is_some_and(|e| e != &sha) {
            return Err(invalid("기록된 내용 해시와 다른 파일입니다."));
        }
        choice.sha = Some(sha);
        let mut choices: Vec<Candidate> = parse(&raw)?;
        choices.retain(|c| c.id != choice.id);
        if choices.len() >= 100 {
            return Err(invalid(
                "후보가 너무 많습니다. 폴더 범위를 좁혀 새로 대조해주세요.",
            ));
        }
        choices.push(choice);
        tx.execute("UPDATE records SET status='needs_confirmation',selected=NULL,selection_kind='unselected',candidates_json=? WHERE file_id=?",params![json(&choices)?,file_id])?;
        tx.commit()?;
        Ok(RecoveryRecord {
            file_id: file_id.into(),
            title,
            old_path,
            status: "needs_confirmation".into(),
            candidates: choices.iter().map(Candidate::wire).collect(),
            selected: None,
        })
    }
    pub fn choose_recovery_candidate(
        &self,
        id: &str,
        file_id: &str,
        candidate_id: Option<&str>,
    ) -> Result<RecoveryRecord, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        if self.recovery_summary(id)?.state == "applied" {
            return Err(invalid("이미 적용한 복원 작업입니다."));
        }
        let dir = self.recovery_dir(id)?;
        let mut db = state_db(&dir, true)?;
        let tx = db.transaction()?;
        let raw: String = tx.query_row(
            "SELECT candidates_json FROM records WHERE file_id=?",
            [file_id],
            |r| r.get(0),
        )?;
        let mut choices: Vec<Candidate> = parse(&raw)?;
        if let Some(candidate_id) = candidate_id {
            let choice = choices
                .iter_mut()
                .find(|c| c.id == candidate_id)
                .ok_or_else(|| invalid("이 항목에서 제안한 후보만 선택할 수 있습니다."))?;
            let (_dirs, mut file) = checked_candidate(&tx, choice)?;
            let sha = transfer::hash(&mut file)?;
            if choice.sha.as_ref().is_some_and(|expected| expected != &sha) {
                return Err(invalid("기록된 해시와 다른 파일입니다."));
            }
            choice.sha = Some(sha);
            if paths::identity(Path::new(&choice.path))?.stamp != choice.stamp {
                return Err(invalid("확인 중 파일이 변경되었습니다."));
            }
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE selected=? AND file_id<>?)",
                params![candidate_id, file_id],
                |r| r.get(0),
            )?;
            if used {
                return Err(invalid(
                    "이미 다른 작품에 선택된 파일입니다. 두 작품을 같은 파일에 연결하지 않습니다.",
                ));
            }
        }
        tx.execute(
            "UPDATE records SET selected=?,selection_kind=?,candidates_json=? WHERE file_id=?",
            params![
                candidate_id,
                if candidate_id.is_some() {
                    "user_confirmed"
                } else {
                    "unselected"
                },
                json(&choices)?,
                file_id
            ],
        )?;
        tx.commit()?;
        let (title, old_path, status, selected) = db.query_row(
            "SELECT title,old_path,status,selected FROM records WHERE file_id=?",
            [file_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        Ok(RecoveryRecord {
            file_id: file_id.into(),
            title,
            old_path,
            status,
            candidates: choices.iter().map(Candidate::wire).collect(),
            selected,
        })
    }
    pub fn open_recovery_candidate(
        &self,
        id: &str,
        file_id: &str,
        candidate_id: &str,
    ) -> Result<ViewerLaunch, LibraryError> {
        let dir = self.recovery_dir(id)?;
        let db = state_db(&dir, false)?;
        let raw: String = db.query_row(
            "SELECT candidates_json FROM records WHERE file_id=?",
            [file_id],
            |r| r.get(0),
        )?;
        let choices: Vec<Candidate> = parse(&raw)?;
        let choice = choices
            .iter()
            .find(|c| c.id == candidate_id)
            .ok_or_else(|| invalid("등록된 복원 후보가 아닙니다."))?;
        let (_dirs, mut file) = checked_candidate(&db, choice)?;
        if let Some(sha) = &choice.sha
            && transfer::hash(&mut file)? != *sha
        {
            return Err(invalid("복원 후보의 내용이 변경되었습니다."));
        }
        self.launch_archive(Path::new(&choice.path), file_id)
    }
    pub fn apply_recovery(&self, id: &str) -> Result<RecoverySummary, LibraryError> {
        let _intake = crate::Intake::new(self.catalog.clone()).lock()?;
        let started = Instant::now();
        let mut costs = RecoveryCosts::default();
        recovery_trace(started, "start", &costs);
        let _lock = mutation::lock(&self.catalog.database)?;
        let summary = self.recovery_summary(id)?;
        if summary.state == "applied" {
            return Ok(summary);
        }
        let live = self.catalog.database.read()?;
        if crate::archive_delete::has_pending(&live)? || crate::archive_trash::has_pending(&live)? {
            return Err(invalid(
                "중단된 파일 정리 작업이 있습니다. 앱을 다시 열어 처리한 후 복원해주세요.",
            ));
        }
        crate::quick_curation::require_no_active_operations(&live)?;
        crate::review_execution::require_review_execution_finished(&live)?;
        drop(live);
        let dir = self.recovery_dir(id)?;
        let state = state_db(&dir, true)?;
        let check = dir.join(format!("check-{}.sqlite", random(&state)?));
        self.catalog.database.snapshot(&check)?;
        if hash_path(&check)? != meta(&state, "guard_hash")? {
            return Err(invalid(
                "대조 이후 현재 카탈로그가 변경되었습니다. 새 백업/대조를 준비해주세요. 현재 판단은 덮어쓰지 않았습니다.",
            ));
        }
        recovery_trace(started, "snapshot_checked", &costs);
        let publication = dir.join(format!("publication-{}.sqlite", random(&state)?));
        let source = backup_source(&dir.join("candidate.sqlite"))?;
        let mut output = Connection::open(&publication)?;
        database::copy_into(&source, &mut output)?;
        drop(output);
        drop(source);
        let candidate = Catalog::open(&publication)?;
        recovery_trace(started, "candidate_ready", &costs);
        let mut db = candidate.database.write()?;
        db.execute(
            "ATTACH DATABASE ? AS trash_live",
            [dir.join("before.sqlite").to_string_lossy().as_ref()],
        )?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Restoring metadata cannot authorize unfinished file operations from the backup.
        crate::review_execution::discard_restored_review_approvals(&tx)?;
        // A backup cannot authorize continuing an interrupted file deletion.
        tx.execute(
            "DELETE FROM new_archive_deletions WHERE completed_at IS NULL",
            [],
        )?;
        tx.execute_batch(
            "DELETE FROM quick_curation_file_locks;
             DELETE FROM quick_curation_previews;
             DELETE FROM quick_curation_operations WHERE state='running';
             UPDATE retention_batches SET quick_curation=2 WHERE quick_curation=1 AND state NOT IN ('completed','reconciled');",
        )?;
        let records=state.prepare("SELECT file_id,old_path,old_stamp,status,candidates_json,selected,selection_kind FROM records ORDER BY file_id")?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,String>(6)?)))?.collect::<Result<Vec<_>,_>>()?;
        let mut protected = Vec::new();
        let mut protection = CandidateProtection::default();
        let mut choices = Vec::new();
        for (_, _, _, _, raw, selected, _) in &records {
            let tick = Instant::now();
            let candidates: Vec<Candidate> = parse(raw)?;
            costs.parsing += tick.elapsed();
            if let Some(selected) = selected {
                let choice = candidates
                    .into_iter()
                    .find(|c| &c.id == selected)
                    .ok_or_else(|| invalid("선택한 후보 기록이 없습니다."))?;
                let tick = Instant::now();
                protection.protect_location(&state, &choice, &mut costs)?;
                costs.verification += tick.elapsed();
                choices.push(choice);
            }
        }
        recovery_trace(started, "locations_checked", &costs);
        for (file_id, _, _, _, _, selected, _) in &records {
            if selected.is_some() {
                tx.execute(
                    "UPDATE files SET path_key=? WHERE id=?",
                    params![format!("recovery:{id}:{file_id}"), file_id],
                )?;
            }
        }
        recovery_trace(started, "paths_reserved", &costs);
        let locked = lock_candidates(&choices)?;
        costs.verification += locked.costs.verification;
        costs.opening += locked.costs.opening;
        costs.identity += locked.costs.identity;
        costs.workers = locked.costs.workers;
        recovery_trace(started, "files_locked", &costs);
        let mut files = locked.files.into_iter();
        let mut choices = choices.into_iter();
        for (file_id, old_path, old_stamp, status, _, selected, kind) in records {
            if selected.is_some() {
                let choice = choices
                    .next()
                    .ok_or_else(|| invalid("선택한 후보 기록이 없습니다."))?;
                let mut file = files
                    .next()
                    .ok_or_else(|| invalid("검증한 파일 핸들이 없습니다."))?;
                let needs_hash = !(status == "unchanged" && choice.sha.is_none());
                let sha = if !needs_hash {
                    None
                } else {
                    let tick = Instant::now();
                    let actual = transfer::hash(&mut file)?;
                    costs.hashing += tick.elapsed();
                    costs.hashed += 1;
                    if choice.sha.as_deref() != Some(actual.as_str()) {
                        return Err(invalid(
                            "선택한 파일의 내용이 변경되었습니다. 다시 대조해주세요.",
                        ));
                    }
                    Some(actual)
                };
                let tick = Instant::now();
                if paths::identity(Path::new(&choice.path))?.stamp != choice.stamp {
                    return Err(invalid("적용 전 파일이 변경되었습니다."));
                }
                costs.verification += tick.elapsed();
                costs.identity += tick.elapsed();
                costs.verified += 1;
                let tick = Instant::now();
                tx.execute("UPDATE files SET current_path=?,path_key=?,root_path=?,native_stamp=?,file_size=?,modified_ns=?,sha256=coalesce(?,sha256),file_state='available' WHERE id=?",params![choice.path,paths::key(Path::new(&choice.path)),choice.root,choice.stamp,choice.size,choice.modified,sha,file_id])?;
                if paths::key(Path::new(&old_path)) != paths::key(Path::new(&choice.path))
                    || old_stamp.as_deref() != Some(choice.stamp.as_str())
                {
                    tx.execute("INSERT INTO file_reconnections(recovery_id,file_id,old_path,new_path,old_stamp,new_stamp,sha256,confidence) SELECT ?1,?2,?3,?4,?5,?6,?7,?8 WHERE NOT EXISTS(SELECT 1 FROM file_reconnections WHERE recovery_id=?1 AND file_id=?2)",params![id,file_id,old_path,choice.path,old_stamp,choice.stamp,sha,kind])?;
                    crate::retention::reconnect_artist_retention(
                        &tx,
                        &file_id,
                        Path::new(&choice.path),
                        sha.as_deref(),
                    )?;
                    tx.execute("UPDATE retention_items SET phase='relinked',error=NULL,resolution=? WHERE file_id=? AND phase<>'done' AND phase<>'relinked'",params![format!("사용자 파일 연결 확인: {id}; 이전 원본 정리 미확정"),file_id])?;
                }
                costs.updates += tick.elapsed();
                protected.push(file);
                if costs.verified.is_multiple_of(1000) {
                    recovery_trace(started, "verifying_files", &costs);
                }
            } else if status != "inactive" {
                tx.execute(
                    "UPDATE files SET file_state=? WHERE id=?",
                    params![
                        if status == "missing" {
                            "missing"
                        } else {
                            "conflict"
                        },
                        file_id
                    ],
                )?;
            }
        }
        recovery_trace(started, "files_checked", &costs);
        tx.execute("UPDATE retention_batches SET state='reconciled' WHERE NOT EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id AND phase NOT IN ('done','relinked')) AND EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id AND phase='relinked')",[])?;
        let live = self.catalog.database.read()?;
        let mut dismissals = live.prepare("SELECT source_key FROM intake_dismissals")?;
        for key in dismissals.query_map([], |row| row.get::<_, String>(0))? {
            tx.execute(
                "INSERT OR IGNORE INTO intake_dismissals(source_key) VALUES(?)",
                [key?],
            )?;
        }
        drop(dismissals);
        for key in ["viewer_path", "storage_path"] {
            tx.execute("DELETE FROM app_settings WHERE key=?", [key])?;
            if let Some(value) = live
                .query_row("SELECT value FROM app_settings WHERE key=?", [key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
            {
                tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
            }
        }
        let read_intake = |db: &Connection| -> Result<Option<crate::IntakeSettings>, LibraryError> {
            let value: Option<String> = db
                .query_row(
                    "SELECT value FROM app_settings WHERE key='intake'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            value.as_deref().map(parse).transpose()
        };
        if let Some(mut restored) = read_intake(&tx)? {
            // A catalog snapshot cannot authorize launching an executable or enabling automatic collection.
            let local = read_intake(&live)?.unwrap_or_default();
            restored.downloader_dir = local.downloader_dir;
            restored.auto_start = local.auto_start;
            tx.execute(
                "UPDATE app_settings SET value=? WHERE key='intake'",
                [json(&restored)?],
            )?;
        }
        crate::archive_trash::preserve_for_recovery(&tx)?;
        tx.execute(
            "INSERT OR IGNORE INTO catalog_recovery_receipts(id,token) VALUES(?,?)",
            params![id, meta(&state, "token")?],
        )?;
        tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
        tx.commit()?;
        recovery_trace(started, "candidate_committed", &costs);
        drop(db);
        drop(live);
        put(&state, "state", "applying")?;
        #[cfg(test)]
        recovery_checkpoint("before-publish");
        self.publish_recovery(&publication, started, &costs)?;
        #[cfg(test)]
        recovery_checkpoint("after-publish");
        put(&state, "state", "applied")?;
        drop(protected);
        drop(protection);
        recovery_trace(started, "complete", &costs);
        self.recovery_summary(id)
    }
    fn publish_recovery(
        &self,
        publication: &Path,
        started: Instant,
        costs: &RecoveryCosts,
    ) -> Result<(), LibraryError> {
        recovery_trace(started, "publication_start", costs);
        let source = backup_source(publication)?;
        recovery_trace(started, "publication_validated", costs);
        let mut target = self.catalog.database.write()?;
        database::copy_into(&source, &mut target)?;
        recovery_trace(started, "publication_copied", costs);
        if target.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? != "ok" {
            return Err(invalid(
                "복원 후 카탈로그 무결성을 확인하지 못했습니다. 적용 전 백업을 보존했습니다.",
            ));
        }
        recovery_trace(started, "publication_checked", costs);
        Ok(())
    }
}

fn checked_candidate(
    state: &Connection,
    choice: &Candidate,
) -> Result<(CandidateProtection, fs::File), LibraryError> {
    let mut protection = CandidateProtection::default();
    let file = protection.check(state, choice)?;
    Ok((protection, file))
}

#[derive(Default)]
struct CandidateProtection {
    roots: std::collections::HashSet<String>,
    directories: HashMap<PathBuf, transfer::Directories>,
}
impl CandidateProtection {
    fn check(&mut self, state: &Connection, choice: &Candidate) -> Result<fs::File, LibraryError> {
        self.check_with_costs(state, choice, &mut RecoveryCosts::default())
    }
    fn check_with_costs(
        &mut self,
        state: &Connection,
        choice: &Candidate,
        costs: &mut RecoveryCosts,
    ) -> Result<fs::File, LibraryError> {
        self.protect_location(state, choice, costs)?;
        lock_candidate(choice, costs)
    }
    fn protect_location(
        &mut self,
        state: &Connection,
        choice: &Candidate,
        costs: &mut RecoveryCosts,
    ) -> Result<(), LibraryError> {
        let tick = Instant::now();
        let path = Path::new(&choice.path);
        let parent = path
            .parent()
            .ok_or_else(|| invalid("후보 폴더가 없습니다."))?;
        if let std::collections::hash_map::Entry::Vacant(entry) =
            self.directories.entry(parent.to_owned())
        {
            entry.insert(transfer::read_only_directories(parent)?);
        }
        if !self.roots.contains(&choice.root) {
            let expected: String = state.query_row(
                "SELECT stamp FROM roots WHERE path=?",
                [&choice.root],
                |r| r.get(0),
            )?;
            if transfer::directory_stamp(Path::new(&choice.root))? != expected {
                return Err(invalid("검사 폴더가 변경되었습니다."));
            }
            self.roots.insert(choice.root.clone());
        }
        costs.directories += tick.elapsed();
        let tick = Instant::now();
        paths::checked_path(Path::new(&choice.root), path)?;
        costs.location += tick.elapsed();
        Ok(())
    }
}
fn lock_candidate(choice: &Candidate, costs: &mut RecoveryCosts) -> Result<fs::File, LibraryError> {
    let path = Path::new(&choice.path);
    let tick = Instant::now();
    let file = transfer::locked_file(path, false)?;
    costs.opening += tick.elapsed();
    let tick = Instant::now();
    if paths::identity(path)?.stamp != choice.stamp {
        return Err(invalid("대조 후 후보 파일이 교체/변경되었습니다."));
    }
    costs.identity += tick.elapsed();
    Ok(file)
}

struct LockedCandidates {
    files: Vec<fs::File>,
    costs: RecoveryCosts,
}
fn lock_candidates(choices: &[Candidate]) -> Result<LockedCandidates, LibraryError> {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    };
    let workers = choices.len().min(8);
    let mut slots: Vec<Option<fs::File>> = (0..choices.len()).map(|_| None).collect();
    let next = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let started_workers = AtomicUsize::new(0);
    let (sender, receiver) = mpsc::sync_channel(workers.max(1));
    let mut error = None;
    let mut costs = RecoveryCosts::default();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let sender = sender.clone();
            let next = &next;
            let stopped = &stopped;
            let started_workers = &started_workers;
            scope.spawn(move || {
                started_workers.fetch_add(1, Ordering::Relaxed);
                loop {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= choices.len() {
                        break;
                    }
                    let mut costs = RecoveryCosts::default();
                    let tick = Instant::now();
                    let result = lock_candidate(&choices[index], &mut costs);
                    costs.verification = tick.elapsed();
                    if result.is_err() {
                        stopped.store(true, Ordering::Relaxed);
                    }
                    if sender
                        .send((index, result.map(|file| (file, costs))))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (index, result) in receiver {
            match result {
                Ok((file, part)) => {
                    slots[index] = Some(file);
                    costs.verification += part.verification;
                    costs.opening += part.opening;
                    costs.identity += part.identity;
                }
                Err(failure) => {
                    error.get_or_insert(failure);
                }
            }
        }
    });
    if let Some(error) = error {
        return Err(error);
    }
    costs.workers = started_workers.load(Ordering::Relaxed);
    let files = slots
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid("일부 파일 확인이 끝나지 않았습니다. 복원하지 않았습니다."))?;
    Ok(LockedCandidates { files, costs })
}

#[cfg(test)]
fn recovery_checkpoint(stage: &str) {
    if std::env::var("ROSEMARY_RECOVERY_TEST_STAGE").as_deref() == Ok(stage) {
        std::process::exit(77)
    }
}

#[cfg(test)]
mod crash_tests {
    use super::*;
    use crate::ReviewDecision;
    #[test]
    #[cfg(windows)]
    fn protected_directory_cannot_move_before_archive_is_opened() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("books");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("book.zip"), b"book").unwrap();
        let guards = transfer::directories(&root, false).unwrap();
        assert!(fs::rename(&root, d.path().join("moved")).is_err());
        drop(guards);
        let write_directory = || {
            fs::OpenOptions::new()
                .access_mode(0x40000000)
                .share_mode(7)
                .custom_flags(0x02000000)
                .open(&root)
        };
        let guards = transfer::read_only_directories(&root).unwrap();
        assert!(write_directory().is_err());
        assert!(fs::read_dir(&root).is_ok());
        drop(guards);
        drop(write_directory().unwrap());
        fs::rename(&root, d.path().join("moved")).unwrap();
    }
    #[test]
    #[cfg(windows)]
    fn parallel_file_checks_keep_all_locks_and_release_them_on_failure() {
        let d = tempfile::tempdir().unwrap();
        let root = d
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let state = Connection::open_in_memory().unwrap();
        state
            .execute_batch("CREATE TABLE roots(path TEXT PRIMARY KEY,stamp TEXT)")
            .unwrap();
        state
            .execute(
                "INSERT INTO roots VALUES(?,?)",
                params![root, transfer::directory_stamp(d.path()).unwrap()],
            )
            .unwrap();
        let choices: Vec<_> = (0..20)
            .map(|n| {
                let path = d.path().join(format!("{n}.zip"));
                fs::write(&path, b"book").unwrap();
                let identity = paths::identity(&path).unwrap();
                Candidate {
                    id: n.to_string(),
                    path: path.canonicalize().unwrap().to_string_lossy().into_owned(),
                    root: root.clone(),
                    stamp: identity.stamp,
                    size: identity.size,
                    modified: identity.modified,
                    sha: None,
                    verified: true,
                    evidence: "test".into(),
                }
            })
            .collect();
        let mut protection = CandidateProtection::default();
        let mut costs = RecoveryCosts::default();
        for choice in &choices {
            protection
                .protect_location(&state, choice, &mut costs)
                .unwrap();
        }
        let locked = lock_candidates(&choices).unwrap();
        assert_eq!(locked.files.len(), 20);
        assert_eq!(locked.costs.workers, 8);
        for choice in &choices {
            assert!(fs::write(&choice.path, b"new!").is_err());
            assert!(fs::rename(&choice.path, d.path().join("moved.zip")).is_err());
        }
        drop(locked);
        let mut invalid = choices.clone();
        invalid.last_mut().unwrap().stamp = "changed".into();
        assert!(lock_candidates(&invalid).is_err());
        for choice in &choices {
            fs::write(&choice.path, b"book").unwrap();
        } // No background worker retains a file after failure.
    }
    #[test]
    #[cfg(windows)]
    fn protection_blocks_file_replacement_and_reuses_directory_handles() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("book.zip");
        fs::write(&path, b"book").unwrap();
        let identity = paths::identity(&path).unwrap();
        let root = d
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let state = Connection::open_in_memory().unwrap();
        state
            .execute_batch("CREATE TABLE roots(path TEXT PRIMARY KEY,stamp TEXT)")
            .unwrap();
        state
            .execute(
                "INSERT INTO roots VALUES(?,?)",
                params![root, transfer::directory_stamp(d.path()).unwrap()],
            )
            .unwrap();
        let choice = Candidate {
            id: "file".into(),
            path: path.canonicalize().unwrap().to_string_lossy().into_owned(),
            root,
            stamp: identity.stamp,
            size: identity.size,
            modified: identity.modified,
            sha: None,
            verified: true,
            evidence: "test".into(),
        };
        let mut protection = CandidateProtection::default();
        let file = protection.check(&state, &choice).unwrap();
        let another = protection.check(&state, &choice).unwrap();
        assert_eq!(protection.directories.len(), 1);
        assert!(fs::write(&path, b"new!").is_err());
        assert!(fs::rename(&path, d.path().join("moved.zip")).is_err());
        drop((file, another, protection));
        assert_eq!(fs::read(&path).unwrap(), b"book");
    }
    #[test]
    #[ignore = "child used at restore publication boundaries"]
    fn worker() {
        let directory = std::env::var("ROSEMARY_RECOVERY_TEST_ROOT").unwrap();
        let id = std::env::var("ROSEMARY_RECOVERY_TEST_ID").unwrap();
        Library::new(Catalog::open(Path::new(&directory).join("catalog.sqlite")).unwrap())
            .apply_recovery(&id)
            .unwrap();
    }
    #[test]
    fn changing_selection_after_interruption_discards_the_previous_publication() {
        let d = tempfile::tempdir().unwrap();
        let c = Catalog::open(d.path().join("catalog.sqlite")).unwrap();
        let books = d.path().join("books");
        let store = d.path().join("store");
        fs::create_dir(&books).unwrap();
        fs::create_dir(&store).unwrap();
        let source = books.join("book.zip");
        fs::write(&source, b"book").unwrap();
        let identity = paths::identity(&source).unwrap();
        let db = c.database.write().unwrap();
        db.execute_batch("INSERT INTO works(id,display_title) VALUES('w','책');INSERT INTO editions(id,work_id) VALUES('e','w');").unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES('f','e',?1,?1,?2,?3,?4,?5,'available')",params![source.to_string_lossy(),books.to_string_lossy(),identity.size,identity.modified,identity.stamp]).unwrap();
        drop(db);
        let l = Library::new(c.clone());
        l.set_storage(&store).unwrap();
        l.save_review("f", &ReviewDecision::Keep).unwrap();
        let batch = l.prepare_retention(&["f".into()]).unwrap();
        let backup = l.create_backup().unwrap();
        fs::rename(&source, store.join("book.zip")).unwrap();
        let p = l
            .prepare_recovery(Path::new(&backup.path), &[books, store])
            .unwrap();
        let item = l.recovery_page(&p.id, 0, 50, true).unwrap().items.remove(0);
        l.choose_recovery_candidate(&p.id, "f", Some(&item.candidates[0].id))
            .unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "recovery::crash_tests::worker"])
            .env("ROSEMARY_RECOVERY_TEST_ROOT", d.path())
            .env("ROSEMARY_RECOVERY_TEST_ID", &p.id)
            .env("ROSEMARY_RECOVERY_TEST_STAGE", "before-publish")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(77));
        l.choose_recovery_candidate(&p.id, "f", None).unwrap();
        l.apply_recovery(&p.id).unwrap();
        assert_eq!(c.detail("f").unwrap().path, source.to_string_lossy());
        assert_eq!(
            l.retention_status(&batch.id).unwrap().items[0].phase,
            "pending"
        );
        assert_eq!(
            c.database
                .read()
                .unwrap()
                .query_row("SELECT count(*) FROM file_reconnections", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn interrupted_restore_retries_and_a_lost_response_never_replays() {
        for stage in ["before-publish", "after-publish"] {
            let d = tempfile::tempdir().unwrap();
            let c = Catalog::open(d.path().join("catalog.sqlite")).unwrap();
            let roots = d.path().join("books");
            fs::create_dir(&roots).unwrap();
            let path = roots.join("book.zip");
            fs::write(&path, b"book").unwrap();
            let identity = paths::identity(&path).unwrap();
            let db = c.database.write().unwrap();
            db.execute_batch("INSERT INTO works(id,display_title) VALUES('w','보관 책');INSERT INTO editions(id,work_id) VALUES('e','w');").unwrap();
            db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES('f','e',?1,?1,?2,?3,?4,?5,'available')",params![path.to_string_lossy(),roots.to_string_lossy(),identity.size,identity.modified,identity.stamp]).unwrap();
            drop(db);
            let l = Library::new(c.clone());
            let backup = l.create_backup().unwrap();
            l.save_review("f", &ReviewDecision::Keep).unwrap();
            let p = l
                .prepare_recovery(Path::new(&backup.path), &[roots])
                .unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "recovery::crash_tests::worker"])
                .env("ROSEMARY_RECOVERY_TEST_ROOT", d.path())
                .env("ROSEMARY_RECOVERY_TEST_ID", &p.id)
                .env("ROSEMARY_RECOVERY_TEST_STAGE", stage)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(77));
            let decision = c.detail("f").unwrap().review_decision.clone();
            if stage == "before-publish" {
                assert_eq!(decision, "keep");
                l.apply_recovery(&p.id).unwrap();
                assert_eq!(c.detail("f").unwrap().review_decision, "unreviewed");
            } else {
                assert_eq!(decision, "unreviewed");
                l.save_review("f", &ReviewDecision::Discard).unwrap();
                l.apply_recovery(&p.id).unwrap();
                assert_eq!(c.detail("f").unwrap().review_decision, "discard");
            }
            assert_eq!(l.recovery_summary(&p.id).unwrap().state, "applied");
            assert_eq!(
                c.database
                    .read()
                    .unwrap()
                    .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "ok"
            );
        }
    }
}
