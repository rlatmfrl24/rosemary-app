use crate::{Catalog, CatalogError, normalize, paths};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub import_id: String,
    pub profile_dir: String,
    pub total: i64,
    pub counts: BTreeMap<String, i64>,
    pub issues: Vec<String>,
    pub existing: i64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: i64,
    pub updated: i64,
    pub unchanged: i64,
    pub conflicts: i64,
    pub issues: Vec<String>,
    #[serde(skip)]
    conflict_paths: std::collections::BTreeSet<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportStatus {
    pub import_id: String,
    pub state: String,
    pub preview: ImportPreview,
    pub report: Option<ImportReport>,
}

fn invalid(message: &str) -> CatalogError {
    CatalogError::InvalidInput(message.into())
}
pub(crate) fn hash(path: &Path) -> Result<String, CatalogError> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
fn roots(settings: &Value) -> Result<Vec<PathBuf>, CatalogError> {
    let mut result = Vec::new();
    for name in ["storePath", "keepPath", "favoriteArtistPath"] {
        if let Some(s) = settings
            .get(name)
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
        {
            let p = PathBuf::from(s);
            if !p.is_absolute() {
                return Err(invalid("기존 앱의 관리 경로는 절대 경로여야 합니다."));
            }
            result.push(p);
        }
    }
    if result.is_empty() {
        return Err(invalid("기존 앱의 관리 경로가 없습니다."));
    }
    result.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    Ok(result)
}
pub(crate) fn read_snapshot(path: &Path) -> Result<Connection, CatalogError> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(Duration::from_secs(5))?;
    c.pragma_update(None, "query_only", true)?;
    c.pragma_update(None, "trusted_schema", false)?;
    Ok(c)
}

impl Catalog {
    pub fn prepare_legacy_import(&self, profile_dir: &Path) -> Result<ImportPreview, CatalogError> {
        let _lock = crate::mutation::lock(&self.database)?;
        if !profile_dir.is_absolute() {
            return Err(CatalogError::InvalidPath);
        }
        let profile_dir = fs::canonicalize(profile_dir)?;
        let settings: Value =
            serde_json::from_slice(&fs::read(profile_dir.join("settings.json"))?)?;
        roots(&settings)?;
        let retention_bytes = match fs::read(profile_dir.join("organization-retention.json")) {
            Ok(x) => x,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => b"[]".to_vec(),
            Err(e) => return Err(e.into()),
        };
        let retention: Value = serde_json::from_slice(&retention_bytes)?;
        if !retention.is_array()
            || retention.as_array().unwrap().iter().any(|r| {
                !r["path"]
                    .as_str()
                    .is_some_and(|s| Path::new(s).is_absolute())
                    || !matches!(r["kind"].as_str(), Some("file" | "directory"))
            })
        {
            return Err(invalid("기존 유지 예외 목록이 올바르지 않습니다."));
        }
        let db = self.database.read()?;
        let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let dir = self
            .database
            .path
            .parent()
            .ok_or(CatalogError::InvalidPath)?
            .join("imports")
            .join(&id);
        fs::create_dir_all(&dir)?;
        let snapshot = dir.join("source.sqlite");
        let source = read_snapshot(&profile_dir.join("crawler.sqlite"))?;
        let mut target = Connection::open(&snapshot)?;
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        let started = Instant::now();
        loop {
            match backup.step(256)? {
                rusqlite::backup::StepResult::Done => break,
                _ if started.elapsed() > Duration::from_secs(30) => {
                    return Err(invalid(
                        "원본 스냅샷이 사용 중입니다. 잠시 후 다시 시도해주세요.",
                    ));
                }
                _ => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        drop(backup);
        drop(target);
        drop(source);
        let captured = read_snapshot(&snapshot)?;
        // Explicit column reads reject unsupported schemas instead of silently dropping state.
        captured.prepare("SELECT path_key,path,stamp,record_json,source_json,observed_at,moved_to,removed_at FROM managed_library_files LIMIT 0")?;
        let mut preview = ImportPreview {
            import_id: id.clone(),
            profile_dir: profile_dir.to_string_lossy().into_owned(),
            total: 0,
            counts: BTreeMap::new(),
            issues: Vec::new(),
            existing: 0,
        };
        let mut stmt=captured.prepare("SELECT record_json FROM managed_library_files WHERE moved_to IS NULL AND removed_at IS NULL")?;
        for record in stmt.query_map([], |r| r.get::<_, String>(0))? {
            preview.total += 1;
            match serde_json::from_str::<Value>(&record?) {
                Ok(v) => {
                    *preview
                        .counts
                        .entry(v["role"].as_str().unwrap_or("unknown").into())
                        .or_default() += 1
                }
                Err(_) => preview
                    .issues
                    .push("해석할 수 없는 관리 기록이 있습니다.".into()),
            }
        }
        let profile_key = paths::key(&profile_dir);
        preview.existing = db.query_row(
            "SELECT COUNT(*) FROM legacy_bindings WHERE profile_key=?",
            [&profile_key],
            |r| r.get(0),
        )?;
        self.database.write()?.execute("INSERT INTO legacy_imports(id,profile_key,profile_dir,snapshot_path,snapshot_hash,settings_json,retention_json,preview_json) VALUES(?,?,?,?,?,?,?,?)",params![id,profile_key,preview.profile_dir,snapshot.to_string_lossy(),hash(&snapshot)?,settings.to_string(),retention.to_string(),serde_json::to_string(&preview)?])?;
        Ok(preview)
    }
    pub fn legacy_import_status(&self, id: &str) -> Result<ImportStatus, CatalogError> {
        let db = self.database.read()?;
        let (state, preview, report): (String, String, Option<String>) = db.query_row(
            "SELECT state,preview_json,report_json FROM legacy_imports WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(ImportStatus {
            import_id: id.into(),
            state,
            preview: serde_json::from_str(&preview)?,
            report: report.map(|x| serde_json::from_str(&x)).transpose()?,
        })
    }
    pub fn recent_legacy_imports(&self) -> Result<Vec<ImportStatus>, CatalogError> {
        let db = self.database.read()?;
        let ids = db
            .prepare("SELECT id FROM legacy_imports ORDER BY created_at DESC,id DESC LIMIT 10")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.iter().map(|id| self.legacy_import_status(id)).collect()
    }
    pub fn apply_legacy_import(&self, id: &str) -> Result<ImportReport, CatalogError> {
        let _lock = crate::mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (profile_key,snapshot_path,expected_hash,settings,retention,previous):(String,String,String,String,String,Option<String>)=tx.query_row("SELECT profile_key,snapshot_path,snapshot_hash,settings_json,retention_json,report_json FROM legacy_imports WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
        if let Some(report) = previous {
            return Ok(serde_json::from_str(&report)?);
        }
        let snapshot_path = Path::new(&snapshot_path);
        if hash(snapshot_path)? != expected_hash {
            return Err(invalid(
                "가져오기 스냅샷이 변경되었습니다. 다시 미리보기해주세요.",
            ));
        }
        let source = read_snapshot(snapshot_path)?;
        let roots = roots(&serde_json::from_str::<Value>(&settings)?)?;
        let retention: Value = serde_json::from_str(&retention)?;
        let mut report = ImportReport::default();
        apply_moves(&tx, &source, &profile_key, id, &roots, &mut report)?;
        let mut stmt=source.prepare("SELECT path,stamp,record_json,source_json,observed_at,moved_to,removed_at FROM managed_library_files ORDER BY path_key")?;
        for row in stmt.query_map([], |r| {
            Ok(LegacyRow {
                path: r.get(0)?,
                stamp: r.get(1)?,
                record: r.get(2)?,
                source: r.get(3)?,
                observed: r.get(4)?,
                moved: r.get(5)?,
                removed: r.get(6)?,
            })
        })? {
            let row = row?;
            apply_row(
                &tx,
                &ImportContext {
                    source: &source,
                    profile: &profile_key,
                    run: id,
                    roots: &roots,
                    retention: &retention,
                },
                &row,
                &mut report,
            )?;
        }
        tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
        tx.execute(
            "UPDATE legacy_imports SET state='completed',report_json=? WHERE id=?",
            params![serde_json::to_string(&report)?, id],
        )?;
        tx.commit()?;
        Ok(report)
    }
}

struct LegacyRow {
    path: String,
    stamp: String,
    record: String,
    source: Option<String>,
    observed: String,
    moved: Option<String>,
    removed: Option<String>,
}
fn issue(report: &mut ImportReport, path: &str, message: &str) {
    if report.conflict_paths.insert(path.into()) {
        report.conflicts += 1;
    }
    if report.issues.len() < 200 {
        report.issues.push(format!("{path}: {message}"));
    }
}
struct ImportContext<'a> {
    source: &'a Connection,
    profile: &'a str,
    run: &'a str,
    roots: &'a [PathBuf],
    retention: &'a Value,
}
fn apply_row(
    tx: &Transaction<'_>,
    context: &ImportContext<'_>,
    row: &LegacyRow,
    report: &mut ImportReport,
) -> Result<(), CatalogError> {
    let source_db = context.source;
    let profile = context.profile;
    let run = context.run;
    let roots = context.roots;
    let retention = context.retention;
    let path = Path::new(&row.path);
    let key = paths::key(path);
    if crate::archive_delete::reserved_path(tx, &key)? || tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM quick_curation_file_locks q JOIN files f ON f.id=q.file_id WHERE f.path_key=?)",
        [&key], |r| r.get::<_,bool>(0),
    )? {
        report.unchanged += 1;
        return Ok(());
    }
    let binding:Option<(String,String,String,Option<String>)>=tx.query_row("SELECT file_id,source_stamp,record_json,source_json FROM legacy_bindings WHERE profile_key=? AND path_key=?",params![profile,key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
    let local_owned = if let Some((id, ..)) = &binding {
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND file_state='deleted') OR EXISTS(SELECT 1 FROM new_archive_deletions WHERE file_id=?1) OR EXISTS(SELECT 1 FROM stored_archive_trash WHERE file_id=?1 AND phase<>'restored')",[id],|r|r.get::<_,bool>(0))? {
            report.unchanged += 1;
            return Ok(());
        }
        tx.query_row("SELECT EXISTS(SELECT 1 FROM library_managed_files WHERE file_id=?1) OR EXISTS(SELECT 1 FROM file_reconnections WHERE file_id=?1) OR EXISTS(SELECT 1 FROM retention_items WHERE file_id=?1 AND phase IN ('copied','published','removing'))",[id],|r|r.get::<_,bool>(0))?
    } else {
        false
    };
    if !local_owned && (row.moved.is_some() || row.removed.is_some()) {
        if let Some((id, ..)) = binding {
            tx.execute(
                "UPDATE files SET file_state=? WHERE id=? AND path_key=? AND file_state<>'conflict'",
                params![
                    if row.removed.is_some() {
                        "source_removed"
                    } else {
                        "source_moved"
                    },
                    id,
                    key
                ],
            )?;
        }
        return Ok(());
    }
    if !paths::is_archive(path) {
        issue(report, &row.path, "지원하지 않는 압축 형식입니다.");
        return Ok(());
    }
    let Some(root) = roots.iter().find(|r| paths::inside(r, path)) else {
        issue(report, &row.path, "관리 경로 밖의 기록입니다.");
        return Ok(());
    };
    let record: Value = match serde_json::from_str(&row.record) {
        Ok(v) => v,
        Err(_) => {
            issue(report, &row.path, "관리 원문이 손상되었습니다.");
            return Ok(());
        }
    };
    let local_role: String = if local_owned {
        tx.query_row(
            "SELECT collection FROM files WHERE id=?",
            [&binding.as_ref().unwrap().0],
            |r| r.get(0),
        )?
    } else {
        String::new()
    };
    let role = if local_owned {
        local_role.as_str()
    } else {
        record["role"].as_str().unwrap_or("store")
    };
    if !["new", "store", "favorite", "favorite-artist"].contains(&role) {
        issue(report, &row.path, "지원하지 않는 보관 구분입니다.");
        return Ok(());
    }
    let (native, mut state) = if local_owned {
        (None, "available")
    } else {
        match paths::checked_path(root, path).and_then(|_| paths::identity(path)) {
            Ok(identity) => (Some(identity), "available"),
            Err(CatalogError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                (None, "missing")
            }
            Err(e) => {
                issue(report, &row.path, &e.to_string());
                (None, "conflict")
            }
        }
    };
    let size = native.as_ref().map(|n| n.size);
    let modified = native.as_ref().map(|n| n.modified.clone());
    if native.as_ref().is_some_and(|n| n.stamp != row.stamp) {
        state = "conflict";
        issue(
            report,
            &row.path,
            "기존 카탈로그의 파일 식별·크기·변경 시각과 현재 파일이 다릅니다.",
        );
    }
    let file_id = if let Some((id, stamp, old_record, old_source)) = binding {
        let unverified_history:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM file_path_history WHERE file_id=? AND source_stamp IS NULL)",[&id],|r|r.get(0))?;
        if unverified_history && !local_owned {
            tx.execute("UPDATE files SET file_state='conflict' WHERE id=?", [&id])?;
            issue(
                report,
                &row.path,
                "이전 버전의 이동 연결에 검증 근거가 없어 기존 판단을 보존했습니다.",
            );
            return Ok(());
        }
        if stamp != row.stamp {
            if !local_owned {
                tx.execute("UPDATE files SET file_state='conflict' WHERE id=?", [&id])?;
            }
            issue(
                report,
                &row.path,
                "같은 경로의 파일 식별이 변경되었습니다. 기존 연결을 보존했습니다.",
            );
            return Ok(());
        }
        if old_record == row.record && old_source == row.source {
            report.unchanged += 1;
        } else {
            report.updated += 1;
        }
        id
    } else {
        if tx
            .query_row("SELECT 1 FROM files WHERE path_key=?", [&key], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .is_some()
        {
            issue(report, &row.path, "이미 다른 기록에 연결된 경로입니다.");
            return Ok(());
        }
        let id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        tx.execute("INSERT INTO works(id,display_title) VALUES(?,'')", [&id])?;
        tx.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [&id])?;
        tx.execute("INSERT INTO files(id,edition_id,current_path,path_key,original_path) VALUES(?1,?1,?2,?3,?2)",params![id,row.path,key])?;
        report.added += 1;
        id
    };
    let work: String = tx.query_row(
        "SELECT e.work_id FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.id=?",
        [&file_id],
        |r| r.get(0),
    )?;
    let edition: String =
        tx.query_row("SELECT edition_id FROM files WHERE id=?", [&file_id], |r| {
            r.get(0)
        })?;
    let title = record["local"]["title"]
        .as_str()
        .filter(|x| !x.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
    tx.execute(
        "UPDATE works SET display_title=?,sort_title=? WHERE id=?",
        params![title, normalize(&title), work],
    )?;
    let retained = record["retained"].as_bool().unwrap_or(false)
        || retention.as_array().unwrap().iter().any(|r| {
            let rule = Path::new(r["path"].as_str().unwrap());
            paths::key(rule) == key || (r["kind"] == "directory" && paths::inside(rule, path))
        });
    let native_stamp = if state == "available" {
        native.as_ref().map(|n| n.stamp.as_str())
    } else {
        None
    };
    if !local_owned {
        tx.execute("UPDATE files SET current_path=?,root_path=?,file_size=?,modified_ns=?,collection=?,retained=?,file_state=?,native_stamp=coalesce(?,native_stamp) WHERE id=?",params![row.path,root.to_string_lossy(),size,modified,role,retained,state,native_stamp,file_id])?;
    } else {
        tx.execute(
            "UPDATE files SET retained=? WHERE id=?",
            params![retained, file_id],
        )?;
    }
    for table in ["edition_artists", "edition_tags"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE edition_id=?"),
            [&edition],
        )?;
    }
    tx.execute(
        "DELETE FROM edition_sources WHERE edition_id=? AND origin='legacy'",
        [&edition],
    )?;
    let mut terms = vec![title, row.path.clone()];
    let metadata: Option<Value> = row
        .source
        .as_ref()
        .and_then(|s| serde_json::from_str(s).ok());
    if row.source.is_some() && metadata.is_none() {
        issue(
            report,
            &row.path,
            "출처 원문을 해석하지 못해 미연결로 보존했습니다.",
        );
    }
    let mut source_artists = false;
    if let Some(meta) = metadata.as_ref() {
        let provider = match meta["sourceKind"].as_str() {
            Some("hitomi-catalog") => Some("hitomi"),
            Some("ehentai-api") => Some("e-hentai"),
            _ => None,
        };
        if let (Some(provider), Some(native)) = (
            provider,
            meta["galleryId"]
                .as_str()
                .filter(|x| !x.is_empty())
                .filter(|_| record["sourceState"] != "conflict"),
        ) {
            tx.execute("INSERT INTO source_galleries(provider,native_id,token,original_title,japanese_title,metadata_json) VALUES(?,?,?,?,?,?) ON CONFLICT(provider,native_id) DO UPDATE SET token=excluded.token,original_title=excluded.original_title,japanese_title=excluded.japanese_title,metadata_json=excluded.metadata_json",params![provider,native,meta["token"].as_str(),meta["title"].as_str(),meta["titleJapanese"].as_str(),row.source])?;
            tx.execute("INSERT OR IGNORE INTO edition_sources(edition_id,provider,native_id,origin) VALUES(?,?,?,'legacy')",params![edition,provider,native])?;
            for key in ["title", "titleJapanese", "category", "galleryId"] {
                if let Some(s) = meta[key].as_str() {
                    terms.push(s.into());
                }
            }
            if let Some(tags) = meta["tags"].as_array() {
                for tag in tags {
                    if let (Some(ns), Some(value)) =
                        (tag["namespace"].as_str(), tag["value"].as_str())
                    {
                        tx.execute(
                            "INSERT OR IGNORE INTO edition_tags VALUES(?,?,?)",
                            params![edition, ns, value],
                        )?;
                        terms.push(format!("{ns}:{value}"));
                        terms.push(value.into());
                        if ns == "artist" {
                            source_artists = true;
                            tx.execute(
                                "INSERT OR IGNORE INTO edition_artists(edition_id,name) VALUES(?,?)",
                                params![edition, value],
                            )?;
                        }
                        if ns == "language" {
                            tx.execute(
                                "UPDATE editions SET language=? WHERE id=?",
                                params![value, edition],
                            )?;
                        }
                    }
                }
            }
        } else {
            issue(
                report,
                &row.path,
                "공급자 식별이 불명확해 자동 연결하지 않았습니다.",
            );
        }
    }
    if let Some(local) = record["local"].as_object() {
        for (k, v) in local {
            if let Some(s) = v.as_str() {
                terms.push(s.into());
                if k == "artist" && !source_artists && !s.is_empty() {
                    tx.execute(
                        "INSERT OR IGNORE INTO edition_artists(edition_id,name) VALUES(?,?)",
                        params![edition, s],
                    )?;
                }
            }
        }
    }
    let manual: Option<String> =
        tx.query_row("SELECT manual_title FROM works WHERE id=?", [&work], |r| {
            r.get(0)
        })?;
    if let Some(t) = manual {
        terms.push(t);
    }
    tx.execute("INSERT INTO search_documents(file_id,text) VALUES(?,?) ON CONFLICT(file_id) DO UPDATE SET text=excluded.text",params![file_id,normalize(&terms.join("\n"))])?;
    let collection_id = format!("legacy:{profile}:{role}");
    tx.execute(
        "INSERT OR IGNORE INTO collections VALUES(?,?,'legacy')",
        params![collection_id, role],
    )?;
    tx.execute("DELETE FROM collection_files WHERE file_id=? AND collection_id IN (SELECT id FROM collections WHERE origin='legacy')",[&file_id])?;
    tx.execute(
        "INSERT OR IGNORE INTO collection_files VALUES(?,?)",
        params![collection_id, file_id],
    )?;
    let has_reviews:bool=source_db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='managed_library_file_reviews')",[],|r|r.get(0))?;
    let review: Option<String> = if has_reviews {
        source_db.query_row("SELECT decision_json FROM managed_library_file_reviews WHERE path_key=? AND stamp=?",params![key,row.stamp],|r|r.get(0)).optional()?
    } else {
        None
    };
    tx.execute("INSERT INTO legacy_bindings(profile_key,path_key,file_id,source_stamp,record_json,source_json,review_json,source_observed_at,import_id) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(profile_key,path_key) DO UPDATE SET source_stamp=excluded.source_stamp,record_json=excluded.record_json,source_json=excluded.source_json,review_json=excluded.review_json,source_observed_at=excluded.source_observed_at,import_id=excluded.import_id",params![profile,key,file_id,row.stamp,row.record,row.source,review,row.observed,run])?;
    Ok(())
}

#[derive(Clone, PartialEq)]
struct MoveEdge {
    target: String,
    source_stamp: String,
    target_stamp: String,
    proof: Option<(String, String, String)>,
}
fn apply_moves(
    tx: &Transaction<'_>,
    source: &Connection,
    profile: &str,
    run: &str,
    roots: &[PathBuf],
    report: &mut ImportReport,
) -> Result<(), CatalogError> {
    let exists:bool=source.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='managed_library_moves')",[],|r|r.get(0))?;
    if !exists {
        return Ok(());
    }
    let has_proof:bool=source.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='managed_library_move_intents')",[],|r|r.get(0))?;
    let mut moves: BTreeMap<String, Vec<MoveEdge>> = BTreeMap::new();
    let mut stmt=source.prepare("SELECT m.source_path,m.target_path,s.stamp,t.stamp FROM managed_library_moves m JOIN managed_library_files s ON s.path=m.source_path AND s.moved_to=m.target_path JOIN managed_library_files t ON t.path=m.target_path WHERE m.completed_at IS NOT NULL ORDER BY m.id")?;
    for row in stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })? {
        let (old, target, source_stamp, target_stamp) = row?;
        let proof = if has_proof {
            source.query_row("SELECT source_stamp,target_stamp,sha256 FROM managed_library_move_intents WHERE source_path=? AND target_path=? AND status='completed' AND target_stamp IS NOT NULL AND sha256 IS NOT NULL",params![old,target],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?
        } else {
            None
        };
        let edge = MoveEdge {
            target,
            source_stamp,
            target_stamp,
            proof,
        };
        let values = moves.entry(paths::key(Path::new(&old))).or_default();
        if !values.contains(&edge) {
            values.push(edge);
        }
    }
    let bindings=tx.prepare("SELECT b.path_key,b.file_id,f.current_path,b.source_stamp,f.native_stamp FROM legacy_bindings b JOIN files f ON f.id=b.file_id WHERE b.profile_key=? AND b.path_key=f.path_key AND f.file_state<>'deleted' AND NOT EXISTS(SELECT 1 FROM new_archive_deletions WHERE file_id=f.id) AND NOT EXISTS(SELECT 1 FROM stored_archive_trash WHERE file_id=f.id AND phase<>'restored') AND NOT EXISTS(SELECT 1 FROM file_reconnections WHERE file_id=f.id) AND NOT EXISTS(SELECT 1 FROM library_managed_files WHERE file_id=f.id) AND NOT EXISTS(SELECT 1 FROM retention_items WHERE file_id=f.id AND phase IN ('copied','published','removing'))")?.query_map([profile],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?)))?.collect::<Result<Vec<_>,_>>()?;
    for (old_key, id, old_path, bound_stamp, native_stamp) in bindings {
        if !moves.contains_key(&old_key) {
            continue;
        }
        let mut current = old_key.clone();
        let mut expected = bound_stamp.clone();
        let mut steps = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut digest: Option<String> = None;
        let mut valid = native_stamp.as_ref().is_none_or(|s| s == &bound_stamp);
        let old_history:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM file_path_history WHERE file_id=? AND source_stamp IS NULL)",[&id],|r|r.get(0))?;
        valid &= !old_history;
        while let Some(targets) = moves.get(&current) {
            if targets.len() != 1 || !seen.insert(current.clone()) {
                valid = false;
                break;
            }
            let edge = &targets[0];
            let Some((source_stamp, target_stamp, sha)) = &edge.proof else {
                valid = false;
                break;
            };
            if source_stamp != &expected
                || edge.source_stamp != expected
                || target_stamp != &edge.target_stamp
                || sha.len() != 64
                || !sha.bytes().all(|b| b.is_ascii_hexdigit())
                || digest
                    .as_ref()
                    .is_some_and(|d| !d.eq_ignore_ascii_case(sha))
            {
                valid = false;
                break;
            }
            digest = Some(sha.to_lowercase());
            expected = target_stamp.clone();
            steps.push(edge.clone());
            current = paths::key(Path::new(&edge.target));
        }
        let final_path = steps.last().map(|e| e.target.as_str());
        if valid {
            valid = match final_path {
                Some(new) => {
                    let active:bool=source.query_row("SELECT EXISTS(SELECT 1 FROM managed_library_files WHERE path=? AND stamp=? AND moved_to IS NULL AND removed_at IS NULL)",params![new,expected],|r|r.get(0))?;
                    let vacant: bool = !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?)",
                        [&current],
                        |r| r.get::<_, bool>(0),
                    )?;
                    let path = Path::new(new);
                    active
                        && vacant
                        && !crate::archive_delete::reserved_path(tx, &current)?
                        && roots.iter().any(|r| paths::checked_path(r, path).is_ok())
                        && paths::identity(path).is_ok_and(|i| i.stamp == expected)
                        && digest.as_deref() == hash(path).ok().as_deref()
                        && paths::identity(path).is_ok_and(|i| i.stamp == expected)
                }
                None => false,
            };
        }
        if !valid {
            tx.execute("UPDATE files SET file_state='conflict' WHERE id=?", [&id])?;
            issue(
                report,
                &old_path,
                "이동 전후의 파일 식별·검증 근거가 부족하거나 달라 기존 연결을 보존했습니다.",
            );
            continue;
        }
        let new = final_path.unwrap();
        let mut previous = old_path;
        for edge in &steps {
            let proof = edge.proof.as_ref().unwrap();
            tx.execute("INSERT INTO file_path_history(file_id,previous_path,current_path,import_id,source_stamp,target_stamp,sha256) VALUES(?,?,?,?,?,?,?)",params![id,previous,edge.target,run,proof.0,proof.1,proof.2])?;
            previous = edge.target.clone();
        }
        tx.execute(
            "UPDATE files SET path_key=?,current_path=?,native_stamp=? WHERE id=?",
            params![current, new, expected, id],
        )?;
        tx.execute("INSERT INTO legacy_bindings SELECT profile_key,?,file_id,?,record_json,source_json,review_json,source_observed_at,? FROM legacy_bindings WHERE profile_key=? AND path_key=? ON CONFLICT(profile_key,path_key) DO NOTHING",params![current,expected,run,profile,old_key])?;
    }
    Ok(())
}
