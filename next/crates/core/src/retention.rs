use crate::{
    CatalogError, Library, LibraryError, ReviewDecision, mutation, paths,
    reading_queue::{QUEUE_ELIGIBILITY, hidden_ids_json, review_file_present},
    transfer,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSettings {
    pub path: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionItem {
    pub id: String,
    pub file_id: String,
    pub title: String,
    pub source_path: String,
    pub target_path: String,
    pub phase: String,
    pub error: Option<String>,
    pub resolution: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionIssue {
    pub file_id: String,
    pub title: String,
    pub path: String,
    pub message: String,
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use crate::{Catalog, ReviewDecision};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    use tempfile::TempDir;

    fn setup() -> (TempDir, Library, String) {
        let dir = tempfile::tempdir().unwrap();
        let c = Catalog::open(dir.path().join("data/catalog.sqlite")).unwrap();
        let books = dir.path().join("books");
        let store = dir.path().join("store");
        fs::create_dir(&books).unwrap();
        fs::create_dir(&store).unwrap();
        let p = books.join("book.zip");
        fs::write(&p, b"recover me").unwrap();
        let identity = paths::identity(&p).unwrap();
        let db = c.database.write().unwrap();
        db.execute_batch("INSERT INTO works(id,display_title) VALUES('work','복구 책');INSERT INTO editions(id,work_id) VALUES('edition','work');").unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES('file','edition',?1,?1,?2,?3,?4,?5,'available')",params![p.to_string_lossy(),books.to_string_lossy(),identity.size,identity.modified,identity.stamp]).unwrap();
        let l = Library::new(c);
        l.set_storage(&store).unwrap();
        l.save_review("file", &ReviewDecision::Keep).unwrap();
        let plan = l.prepare_retention(&["file".into()]).unwrap();
        (dir, l, plan.id)
    }
    #[test]
    fn stale_prepared_batch_rejects_before_any_file_moves() {
        let (dir, l, _) = setup();
        let p = dir.path().join("books/second.zip");
        fs::write(&p, b"second book").unwrap();
        let identity = paths::identity(&p).unwrap();
        let db = l.catalog.database.write().unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES('second','edition',?1,?1,?2,?3,?4,?5,'available')",params![p.to_string_lossy(),dir.path().join("books").to_string_lossy(),identity.size,identity.modified,identity.stamp]).unwrap();
        l.save_review("second", &ReviewDecision::Keep).unwrap();
        let plan = l
            .prepare_retention(&["file".into(), "second".into()])
            .unwrap();
        l.save_review("second", &ReviewDecision::Discard).unwrap();
        assert!(l.apply_retention(&plan.id).is_err());
        assert!(dir.path().join("books/book.zip").is_file());
        assert!(p.is_file());
        assert_eq!(l.retention_status(&plan.id).unwrap().state, "prepared");
    }
    #[test]
    fn approved_pending_batch_resumes_to_its_original_root() {
        let (dir, l, id) = setup();
        let plan = l.retention_status(&id).unwrap();
        let target = PathBuf::from(&plan.items[0].target_path);
        let obstructed = &target;
        fs::write(obstructed, b"temporary obstruction").unwrap();
        let partial = l.apply_retention(&id).unwrap();
        assert_eq!(partial.state, "partial");
        assert_eq!(partial.items[0].phase, "pending");
        let next = dir.path().join("next-store");
        fs::create_dir(&next).unwrap();
        l.set_storage(&next).unwrap();
        fs::remove_file(obstructed).unwrap();
        let result = l.apply_retention(&id).unwrap();
        assert_eq!(result.state, "completed");
        assert_eq!(fs::read(&target).unwrap(), b"recover me");
        assert!(!dir.path().join("books/book.zip").exists());
    }
    fn child(dir: &Path, stage: &str) -> std::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "retention::recovery_tests::crash_fixture",
                "--nocapture",
            ])
            .env("ROSEMARY_RETENTION_TEST_ROOT", dir)
            .env("ROSEMARY_RETENTION_TEST_STAGE", stage)
            .spawn()
            .unwrap()
    }
    #[test]
    #[ignore = "fixture child used only by actual crash/lock tests"]
    fn crash_fixture() {
        let root = PathBuf::from(std::env::var_os("ROSEMARY_RETENTION_TEST_ROOT").unwrap());
        let stage = std::env::var("ROSEMARY_RETENTION_TEST_STAGE").unwrap();
        let c = Catalog::open(root.join("data/catalog.sqlite")).unwrap();
        let l = Library::new(c.clone());
        let _lock = mutation::lock(&c.database).unwrap();
        if stage == "lock" {
            fs::write(root.join("locked"), b"ready").unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::process::exit(78);
        }
        let plan = l.recent_retention().unwrap().remove(0);
        let item = &plan.items[0].id;
        l.catalog
            .database
            .write()
            .unwrap()
            .execute(
                "UPDATE retention_batches SET state='running',approved_at='2026-11-18' WHERE id=?",
                [&plan.id],
            )
            .unwrap();
        c.database
            .write()
            .unwrap()
            .execute(
                "UPDATE retention_batches SET state='running',approved_at='test approval'",
                [],
            )
            .unwrap();
        let steps = match stage.as_str() {
            "prepared" => 0,
            "copied" | "publish-gap" => 1,
            "completed-gap" => 3,
            _ => 2,
        };
        for _ in 0..steps {
            assert!(l.advance_retention(item, None, false).unwrap());
        }
        if stage == "publish-gap" {
            let j = job(&c.database.read().unwrap(), item).unwrap();
            let partial = j.partial.unwrap();
            let f = transfer::locked_file(&partial, true).unwrap();
            transfer::publish(&f, &partial, &j.target).unwrap();
        }
        if stage == "remove-gap" || stage == "remove-intent" {
            let j = job(&c.database.read().unwrap(), item).unwrap();
            let (_dirs, f) = begin_removal(&c.database.write().unwrap(), &j).unwrap();
            if stage == "remove-gap" {
                transfer::remove(f, &j.source).unwrap();
            }
        }
        std::process::exit(77);
    }
    #[test]
    fn resumes_after_real_process_exit_at_copy_publish_and_remove_boundaries() {
        for stage in [
            "prepared",
            "copied",
            "published",
            "publish-gap",
            "remove-intent",
        ] {
            let (d, l, id) = setup();
            assert_eq!(child(d.path(), stage).wait().unwrap().code(), Some(77));
            let result = l.apply_retention(&id).unwrap();
            assert_eq!(result.completed, 1, "{stage}: {:?}", result.items);
            assert!(!d.path().join("books/book.zip").exists());
            assert_eq!(
                fs::read(&result.items[0].target_path).unwrap(),
                b"recover me"
            );
            assert_eq!(
                l.catalog.detail("file").unwrap().path,
                result.items[0].target_path
            );
        }
    }
    #[test]
    fn live_process_lock_blocks_other_writers_but_reads_work_and_crash_releases_it() {
        let (d, l, id) = setup();
        let mut running = child(d.path(), "lock");
        let start = Instant::now();
        while !d.path().join("locked").exists() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(l.apply_retention(&id).is_err());
        assert!(l.save_review("file", &ReviewDecision::Discard).is_err());
        assert_eq!(l.catalog.overview().unwrap().files, 1);
        running.kill().unwrap();
        running.wait().unwrap();
        assert_eq!(l.apply_retention(&id).unwrap().completed, 1);
    }
    #[test]
    fn replaced_published_file_is_not_adopted_and_source_is_preserved() {
        let (d, l, id) = setup();
        assert_eq!(
            child(d.path(), "published").wait().unwrap().code(),
            Some(77)
        );
        let target = PathBuf::from(&l.retention_status(&id).unwrap().items[0].target_path);
        fs::remove_file(&target).unwrap();
        fs::write(&target, b"recover me").unwrap();
        let result = l.apply_retention(&id).unwrap();
        assert_eq!(result.completed, 0);
        assert!(result.items[0].error.is_some());
        assert!(d.path().join("books/book.zip").exists());
    }

    #[test]
    fn staged_file_cannot_be_taken_over_by_another_prepared_batch() {
        let (d, l, older) = setup();
        let active = l.prepare_retention(&["file".into()]).unwrap();
        assert_eq!(child(d.path(), "copied").wait().unwrap().code(), Some(77));
        let blocked = l.prepare_retention(&["file".into()]).unwrap();
        assert!(blocked.items.is_empty());
        assert_eq!(blocked.issues.len(), 1);
        assert_eq!(l.apply_retention(&older).unwrap().completed, 0);
        assert!(d.path().join("books/book.zip").exists());
        assert_eq!(l.apply_retention(&active.id).unwrap().completed, 1);
    }

    #[test]
    fn recovery_remains_reachable_after_many_unapproved_previews() {
        let (_d, l, old) = setup();
        for _ in 0..12 {
            l.prepare_retention(&["file".into()]).unwrap();
        }
        let db = l.catalog.database.write().unwrap();
        db.execute(
            "UPDATE retention_batches SET state='running',approved_at='approved' WHERE id=?",
            [&old],
        )
        .unwrap();
        let item = l.retention_status(&old).unwrap().items[0].id.clone();
        l.advance_retention(&item, None, false).unwrap();
        assert!(l.recent_retention().unwrap().iter().any(|b| b.id == old));
        assert_eq!(l.apply_retention(&old).unwrap().completed, 1);
    }

    #[test]
    fn review_rejects_external_source_move_without_a_removal_intent() {
        for stage in ["copied", "published", "remove-intent"] {
            let (d, l, id) = setup();
            assert_eq!(child(d.path(), stage).wait().unwrap().code(), Some(77));
            let external = d.path().join("externally-moved.zip");
            fs::rename(d.path().join("books/book.zip"), &external).unwrap();
            let result = l.apply_retention(&id).unwrap();
            assert_eq!(result.completed, 0, "external move at {stage}");
            assert!(result.items[0].error.is_some());
            assert_eq!(fs::read(external).unwrap(), b"recover me");
            assert!(!l.catalog.detail("file").unwrap().review_applied);
        }
    }
    #[test]
    fn quick_retry_reconnects_only_the_verified_published_copy() {
        let (d, l, batch) = setup();
        let source = d.path().join("books/book.zip");
        assert_eq!(
            child(d.path(), "remove-intent").wait().unwrap().code(),
            Some(77)
        );
        let db = l.catalog.database.write().unwrap();
        db.execute(
            "UPDATE retention_batches SET quick_curation=1 WHERE id=?",
            [&batch],
        )
        .unwrap();
        let status = l.retention_status(&batch).unwrap();
        let j = job(&db, &status.items[0].id).unwrap();
        let expected = j.sha.as_deref().unwrap();
        let outside = d.path().join("external.zip");
        fs::rename(source, &outside).unwrap();
        assert_eq!(
            l.apply_retention_locked(&batch, Some(expected), false)
                .unwrap()
                .completed,
            0
        );
        let done = l
            .apply_retention_locked(&batch, Some(expected), true)
            .unwrap();
        assert_eq!((done.completed, done.relinked), (0, 1));
        assert_eq!(
            done.items[0].resolution.as_deref(),
            Some("quick_verified_target")
        );
        assert_eq!(fs::read(&j.target).unwrap(), b"recover me");
        assert_eq!(fs::read(outside).unwrap(), b"recover me");
    }
    #[test]
    fn review_completion_state_commits_with_the_final_file_result() {
        let (d, l, id) = setup();
        assert_eq!(
            child(d.path(), "completed-gap").wait().unwrap().code(),
            Some(77)
        );
        let status = l.retention_status(&id).unwrap();
        assert_eq!(status.completed, 1);
        assert_eq!(status.pending, 0);
        assert_eq!(status.state, "completed");
    }
    #[test]
    fn review_requires_confirmation_after_removal_gap() {
        let (d, l, id) = setup();
        assert_eq!(
            child(d.path(), "remove-gap").wait().unwrap().code(),
            Some(77)
        );
        let result = l.apply_retention(&id).unwrap();
        assert_eq!(result.completed, 0);
        assert_eq!(result.pending, 1);
        assert!(result.items[0].error.as_deref().unwrap().contains("확인"));
        assert!(Path::new(&result.items[0].target_path).is_file());
        assert!(!l.catalog.detail("file").unwrap().review_applied);
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetentionBatch {
    pub artist_retention: bool,
    pub id: String,
    pub state: String,
    pub root_path: String,
    pub items: Vec<RetentionItem>,
    pub issues: Vec<RetentionIssue>,
    pub completed: usize,
    pub relinked: usize,
    pub pending: usize,
}
fn invalid(message: &str) -> LibraryError {
    LibraryError::Invalid(message.into())
}
fn id(db: &rusqlite::Connection) -> Result<String, LibraryError> {
    Ok(db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?)
}
pub(crate) fn storage_path(db: &Connection) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT value FROM app_settings WHERE key='storage_path'",
        [],
        |r| r.get(0),
    )
    .optional()
}

pub(crate) fn set_storage_path(db: &Connection, path: &Path) -> Result<(), LibraryError> {
    transfer::directory_stamp(path)?;
    let path = fs::canonicalize(path)?;
    let active: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM retention_items WHERE phase IN ('copied','published','removing'))",
        [],
        |r| r.get(0),
    )?;
    if active {
        return Err(invalid(
            "진행 중인 보관 작업을 완료한 뒤 저장소를 변경해주세요.",
        ));
    }
    db.execute("INSERT INTO app_settings(key,value) VALUES('storage_path',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[path.to_string_lossy().as_ref()])?;
    Ok(())
}

fn validate_root(
    db: &Connection,
    root: &Path,
    stamp: &str,
    require_current_root: bool,
) -> Result<(), LibraryError> {
    if (require_current_root
        && storage_path(db)?.as_deref() != Some(root.to_string_lossy().as_ref()))
        || transfer::directory_stamp(root)? != stamp
    {
        return Err(invalid(
            "저장소가 변경되었습니다. 기존 파일을 보존했습니다.",
        ));
    }
    Ok(())
}

fn validate_target(db: &Connection, root: &Path, target: &Path) -> Result<(), LibraryError> {
    if !paths::inside(root, target) || !paths::is_archive(target) {
        return Err(invalid("목적지가 저장소 밖입니다."));
    }
    if crate::archive_delete::reserved_path(db, &paths::key(target))? {
        return Err(invalid(
            "목적지에 신작 삭제 기록이 있습니다. 새 보관 계획을 확인해주세요.",
        ));
    }
    Ok(())
}

fn verify_destination(source: &Path, target: &Path) -> Result<(), LibraryError> {
    transfer::directories(
        target
            .parent()
            .ok_or_else(|| invalid("목적지 경로가 올바르지 않습니다."))?,
        false,
    )?;
    if paths::key(source) != paths::key(target) {
        match fs::symlink_metadata(target) {
            Ok(_) => return Err(invalid("목적지에 파일이 있습니다. 덮어쓰지 않았습니다.")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[derive(Default)]
struct RemainingReservations {
    files: BTreeSet<String>,
    targets: BTreeSet<String>,
}
impl RemainingReservations {
    fn read(db: &Connection) -> Result<Self, LibraryError> {
        let mut reservations = Self::default();
        let mut statement = db.prepare(
            "SELECT i.file_id,i.target_path FROM retention_items i
             JOIN retention_batches b ON b.id=i.batch_id
             WHERE b.approved_at IS NOT NULL AND b.state NOT IN ('completed','reconciled')
             AND i.phase NOT IN ('done','relinked')
             AND (i.phase<>'pending' OR EXISTS(
                SELECT 1 FROM file_reviews r WHERE r.file_id=i.file_id
                AND r.decision='keep' AND r.version=i.review_version
             ))",
        )?;
        for row in statement.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))? {
            let (file_id, target) = row?;
            reservations.files.insert(file_id);
            reservations.targets.insert(paths::key(Path::new(&target)));
        }
        Ok(reservations)
    }

    fn reserve(
        &mut self,
        db: &Connection,
        file_id: &str,
        source: &Path,
        target: &Path,
    ) -> Result<(), LibraryError> {
        if self.files.contains(file_id) {
            return Err(invalid("이 작품의 승인된 보관 작업을 먼저 완료해주세요."));
        }
        if crate::archive_delete::reserved_path(db, &paths::key(source))? {
            return Err(invalid("원본에 신작 삭제 기록이 있습니다."));
        }
        let key = paths::key(target);
        let registered: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=? AND id<>?)",
            params![key, file_id],
            |r| r.get(0),
        )?;
        if registered || !self.targets.insert(key) {
            return Err(invalid("다른 작품이나 보관 작업이 사용 중인 목적지입니다."));
        }
        Ok(())
    }
}

fn add_issue(
    db: &Connection,
    batch: &str,
    file_id: &str,
    title: &str,
    path: &str,
    error: LibraryError,
) -> Result<(), LibraryError> {
    if let LibraryError::Catalog(CatalogError::Sqlite(_)) = error {
        return Err(error);
    }
    db.execute(
        "INSERT INTO retention_issues(batch_id,file_id,title,path,message) VALUES(?,?,?,?,?)",
        params![batch, file_id, title, path, error.to_string()],
    )?;
    Ok(())
}

enum RetentionSelection<'a> {
    Reviews(&'a [String]),
    Quick(&'a str),
    Staged {
        file_id: &'a str,
        target: &'a Path,
        execution: &'a str,
        step: usize,
    },
    PreferredArtist(&'a str),
    Remaining {
        revision: i64,
        hidden_file_ids: &'a [String],
        displayed_file_ids: Option<&'a [String]>,
    },
}

fn remaining_files(db: &Connection, hidden: &str) -> Result<Vec<(String, i64)>, CatalogError> {
    let mut stmt = db.prepare(&format!(
        "SELECT f.id,coalesce(r.version,0)+1,f.current_path FROM files f
         LEFT JOIN file_reviews r ON r.file_id=f.id WHERE {QUEUE_ELIGIBILITY}
         AND f.id NOT IN (SELECT value FROM json_each(?)) ORDER BY f.rowid,f.id"
    ))?;
    let mut rows = stmt.query([hidden])?;
    let mut files = Vec::new();
    while let Some(row) = rows.next()? {
        if review_file_present(&row.get::<_, String>(2)?) {
            files.push((row.get(0)?, row.get(1)?));
        }
    }
    Ok(files)
}

fn base_retention_target(
    entry: &crate::CatalogEntry,
    root: &Path,
) -> Result<PathBuf, LibraryError> {
    let registered = Path::new(
        entry
            .root_path
            .as_deref()
            .ok_or(CatalogError::InvalidPath)?,
    );
    let source = Path::new(&entry.path);
    let real = paths::checked_path(registered, source)?;
    let relative = real
        .strip_prefix(fs::canonicalize(registered)?)
        .map_err(|_| CatalogError::InvalidPath)?;
    let mut parts = relative.components();
    let first = parts.next().ok_or(CatalogError::InvalidPath)?;
    // Older registrations can use the download root instead of its review folder.
    let relative = if first.as_os_str().eq_ignore_ascii_case("new")
        && !parts.as_path().as_os_str().is_empty()
        && !registered
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("new"))
    {
        parts.as_path()
    } else {
        relative
    };
    Ok(root.join(relative))
}

fn edition_target(base: &Path, format: &str, number: u32) -> Result<PathBuf, LibraryError> {
    let mut name = base
        .file_stem()
        .ok_or(CatalogError::InvalidPath)?
        .to_os_string();
    if number == 1 {
        name.push(" (새 판본).");
    } else {
        name.push(format!(" (새 판본 {number})."));
    }
    name.push(format);
    Ok(base.with_file_name(name))
}

pub(crate) fn destination_occupied(
    db: &Connection,
    file_id: &str,
    source: &Path,
    target: &Path,
) -> Result<bool, LibraryError> {
    let key = paths::key(target);
    if paths::key(source) != key {
        match fs::symlink_metadata(target) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(crate::archive_delete::reserved_path(db, &key)?
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=? AND id<>?)",
            params![key, file_id],
            |row| row.get(0),
        )?)
}

fn retention_target(
    db: &Connection,
    entry: &crate::CatalogEntry,
    root: &Path,
    quick: bool,
) -> Result<PathBuf, LibraryError> {
    let target = base_retention_target(entry, root)?;
    if quick
        && paths::key(&target) != paths::key(Path::new(&entry.path))
        && (target.try_exists()?
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?)",
                [paths::key(&target)],
                |row| row.get::<_, bool>(0),
            )?)
    {
        return edition_target(&target, &entry.format, 1);
    }
    Ok(target)
}

fn target_for(
    db: &Connection,
    entry: &crate::CatalogEntry,
    root: &Path,
    quick: bool,
) -> Result<PathBuf, LibraryError> {
    let target = retention_target(db, entry, root, quick)?;
    validate_target(db, root, &target)?;
    verify_destination(Path::new(&entry.path), &target)?;
    Ok(target)
}

fn validate_plan_target(db: &Connection, job: &Job, quick: bool) -> Result<(), LibraryError> {
    // A staged review stores the exact, approved target on its linked retention item.
    // Do not choose a different destination when another file moves first.
    if quick && db.query_row(
        "SELECT EXISTS(SELECT 1 FROM retention_items i JOIN staged_review_results r ON r.batch_id=i.batch_id WHERE i.id=?)",
        [&job.id], |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let entry = crate::query::detail_from(db, &job.file_id)?;
    if paths::key(&retention_target(db, &entry, &job.root, quick)?) != paths::key(&job.target) {
        return Err(invalid(
            "보관 목적지 규칙 또는 파일 위치가 변경되었습니다. 새 보관 계획을 확인해주세요.",
        ));
    }
    Ok(())
}

struct Job {
    id: String,
    file_id: String,
    version: i64,
    source: PathBuf,
    source_root: PathBuf,
    source_stamp: String,
    target: PathBuf,
    phase: String,
    partial: Option<PathBuf>,
    partial_stamp: Option<String>,
    sha: Option<String>,
    target_stamp: Option<String>,
    root: PathBuf,
    root_stamp: String,
}
fn job(db: &rusqlite::Connection, item: &str) -> Result<Job, LibraryError> {
    Ok(db.query_row("SELECT i.id,i.file_id,i.review_version,i.source_path,i.source_root,i.source_stamp,i.target_path,i.phase,i.partial_path,i.partial_stamp,i.sha256,i.target_stamp,b.root_path,b.root_stamp FROM retention_items i JOIN retention_batches b ON b.id=i.batch_id WHERE i.id=?",[item],|r|Ok(Job{id:r.get(0)?,file_id:r.get(1)?,version:r.get(2)?,source:PathBuf::from(r.get::<_,String>(3)?),source_root:PathBuf::from(r.get::<_,String>(4)?),source_stamp:r.get(5)?,target:PathBuf::from(r.get::<_,String>(6)?),phase:r.get(7)?,partial:r.get::<_,Option<String>>(8)?.map(PathBuf::from),partial_stamp:r.get(9)?,sha:r.get(10)?,target_stamp:r.get(11)?,root:PathBuf::from(r.get::<_,String>(12)?),root_stamp:r.get(13)?}))?)
}

fn protected_source(j: &Job) -> Result<(transfer::Directories, std::fs::File), LibraryError> {
    let dirs = transfer::directories(
        j.source
            .parent()
            .ok_or_else(|| invalid("원본 폴더가 없습니다."))?,
        false,
    )?;
    paths::checked_path(&j.source_root, &j.source)?;
    let mut source = transfer::locked_file(&j.source, true)?;
    if paths::identity(&j.source)?.stamp != j.source_stamp
        || j.sha.as_ref().is_some_and(|expected| {
            transfer::hash(&mut source)
                .as_ref()
                .map_or(true, |actual| actual != expected)
        })
    {
        return Err(invalid("원본이 교체/수정되었습니다. 제거하지 않았습니다."));
    }
    Ok((dirs, source))
}
fn begin_removal(
    db: &rusqlite::Connection,
    j: &Job,
) -> Result<(transfer::Directories, std::fs::File), LibraryError> {
    let source = protected_source(j)?;
    db.execute(
        "UPDATE retention_items SET phase='removing',error=NULL WHERE id=?",
        [&j.id],
    )?;
    Ok(source)
}

// Legacy artist batches carry their own flag. A staged transfer always keeps its
// quick-operation guard; its approved, versioned session owns the destination.
const ARTIST_DESTINATION: &str = "b.artist_retention=1 OR (b.quick_curation=1 AND EXISTS(
    SELECT 1 FROM staged_review_results r JOIN staged_review_executions e ON e.id=r.execution_id
    JOIN review_sessions s ON s.id=e.session_id AND s.version=e.version, json_each(s.draft_json,'$.session.artistFileIds') a
    WHERE r.batch_id=b.id AND s.status IN ('approved','complete') AND a.value=i.file_id))";

// A manual reconnection can finish classification after a crash between source removal
// and the catalog commit. Only the verified destination of the approved move qualifies.
pub(crate) fn reconnect_artist_retention(
    tx: &Transaction<'_>,
    file_id: &str,
    path: &Path,
    sha: Option<&str>,
) -> Result<(), rusqlite::Error> {
    let record = tx.query_row(
        &format!("SELECT i.id,i.source_path,i.target_path,i.review_version FROM retention_items i
         JOIN retention_batches b ON b.id=i.batch_id JOIN file_reviews r ON r.file_id=i.file_id
         WHERE i.file_id=? AND ({ARTIST_DESTINATION}) AND b.approved_at IS NOT NULL
         AND i.phase IN ('published','removing') AND i.sha256=? AND r.version=i.review_version AND r.decision='keep'"),
        params![file_id,sha], |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?,row.get::<_,i64>(3)?))
    ).optional()?;
    if let Some((item, source, target, version)) = record
        && paths::key(path) == paths::key(Path::new(&target))
    {
        tx.execute(
            "UPDATE files SET collection='favorite-artist' WHERE id=?",
            [file_id],
        )?;
        tx.execute(
            "UPDATE file_reviews SET applied_version=? WHERE file_id=?",
            params![version, file_id],
        )?;
        tx.execute("INSERT INTO library_managed_files(file_id,item_id,original_path) VALUES(?,?,?) ON CONFLICT(file_id) DO UPDATE SET item_id=excluded.item_id", params![file_id,item,source])?;
    }
    Ok(())
}

fn finish_item(
    db: &mut rusqlite::Connection,
    j: &Job,
    identity: &paths::FileIdentity,
    reconnected: bool,
) -> Result<(), LibraryError> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute(&format!("UPDATE files SET current_path=?,path_key=?,root_path=?,native_stamp=?,file_size=?,modified_ns=?,sha256=?,collection=CASE WHEN (SELECT ({ARTIST_DESTINATION}) FROM retention_batches b JOIN retention_items i ON i.batch_id=b.id WHERE i.id=?) THEN 'favorite-artist' WHEN collection IN ('favorite','favorite-artist') THEN collection ELSE 'store' END,file_state='available' WHERE id=?"),params![j.target.to_string_lossy(),paths::key(&j.target),j.root.to_string_lossy(),identity.stamp,identity.size,identity.modified,j.sha,j.id,j.file_id])?;
    tx.execute("INSERT INTO library_managed_files(file_id,item_id,original_path) VALUES(?,?,?) ON CONFLICT(file_id) DO UPDATE SET item_id=excluded.item_id",params![j.file_id,j.id,j.source.to_string_lossy()])?;
    tx.execute(
        "UPDATE file_reviews SET applied_version=version WHERE file_id=? AND version=?",
        params![j.file_id, j.version],
    )?;
    tx.execute(
        "UPDATE retention_items SET phase=?2,error=NULL,resolution=?3 WHERE id=?1",
        params![
            j.id,
            if reconnected { "relinked" } else { "done" },
            reconnected.then_some("quick_verified_target")
        ],
    )?;
    tx.execute("UPDATE retention_batches
        SET state=CASE WHEN EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id AND phase='relinked')
                       THEN 'reconciled' ELSE 'completed' END
        WHERE id=(SELECT batch_id FROM retention_items WHERE id=?1)
          AND NOT EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id AND phase NOT IN ('done','relinked'))",
        [&j.id])?;
    tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn require_preferred_artist(db: &Connection, file_id: &str) -> Result<(), LibraryError> {
    let keys = crate::personal::preferred_artist_keys(db)?;
    if !crate::curation_index::visible_artists(db, file_id)?
        .iter()
        .any(|a| keys.contains(&crate::normalize(a)))
    {
        return Err(invalid(
            "이 작품에 현재 선호 작가가 없습니다. 신작 목록을 다시 확인해주세요.",
        ));
    }
    Ok(())
}

fn approve_remaining(
    tx: &Transaction<'_>,
    batch: &RetentionBatch,
    quick: bool,
) -> Result<bool, LibraryError> {
    let root_stamp: String = tx.query_row(
        "SELECT root_stamp FROM retention_batches WHERE id=?",
        [&batch.id],
        |r| r.get(0),
    )?;
    validate_root(tx, Path::new(&batch.root_path), &root_stamp, !quick)?;
    let mut reservations = RemainingReservations::read(tx)?;
    let mut eligible = tx.prepare(&format!(
        "SELECT EXISTS(SELECT 1 FROM files f LEFT JOIN file_reviews r ON r.file_id=f.id
         WHERE f.id=? AND coalesce(r.version,0)+1=? AND {QUEUE_ELIGIBILITY}
         AND f.current_path=? AND f.root_path=? AND f.native_stamp=?)"
    ))?;
    let mut approved = false;
    for item in &batch.items {
        let j = job(tx, &item.id)?;
        let result = (|| {
            if batch.artist_retention {
                require_preferred_artist(tx, &j.file_id)?;
            }
            if !quick {
                crate::quick_curation::available_for_other_work(tx, &j.file_id)?;
            }
            let eligible: bool = eligible.query_row(
                params![
                    j.file_id,
                    j.version,
                    item.source_path,
                    j.source_root.to_string_lossy(),
                    j.source_stamp
                ],
                |r| r.get(0),
            )?;
            if !eligible {
                return Err(invalid(
                    "판단 또는 등록 파일이 변경되었습니다. 새 보관 계획을 확인해주세요.",
                ));
            }
            validate_plan_target(tx, &j, quick)?;
            validate_target(tx, &j.root, &j.target)?;
            verify_destination(&j.source, &j.target)?;
            let _source = protected_source(&j)?;
            reservations.reserve(tx, &j.file_id, &j.source, &j.target)?;
            Ok(())
        })();
        if let Err(error) = result {
            if quick {
                return Err(error);
            }
            add_issue(
                tx,
                &batch.id,
                &item.file_id,
                &item.title,
                &item.source_path,
                error,
            )?;
            tx.execute("DELETE FROM retention_items WHERE id=?", [&item.id])?;
            continue;
        }
        crate::review::record_decision(
            tx,
            &j.file_id,
            ReviewDecision::Keep,
            Some(&j.source_stamp),
        )?;
        approved = true;
    }
    if approved {
        crate::curation_index::bump_without_metadata_change(tx)?;
    }
    Ok(approved)
}

impl Library {
    pub fn storage_settings(&self) -> Result<StorageSettings, LibraryError> {
        let db = self.catalog.database.read()?;
        Ok(StorageSettings {
            path: storage_path(&db)?,
        })
    }
    pub fn set_storage(&self, path: &Path) -> Result<StorageSettings, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let db = self.catalog.database.write()?;
        set_storage_path(&db, path)?;
        self.storage_settings()
    }
    pub fn prepare_retention(&self, file_ids: &[String]) -> Result<RetentionBatch, LibraryError> {
        if file_ids.is_empty()
            || file_ids.len() > 200
            || file_ids.iter().collect::<BTreeSet<_>>().len() != file_ids.len()
        {
            return Err(invalid("중복 없이 1~200개의 보관 판단을 선택해주세요."));
        }
        self.prepare_retention_batch(RetentionSelection::Reviews(file_ids))
    }

    pub fn prepare_artist_retention(&self, file_id: &str) -> Result<RetentionBatch, LibraryError> {
        if file_id.is_empty() || file_id.len() > 128 {
            return Err(invalid("보관할 신작을 확인해주세요."));
        }
        self.prepare_retention_batch(RetentionSelection::PreferredArtist(file_id))
    }

    pub fn prepare_remaining_retention(
        &self,
        revision: i64,
        hidden_file_ids: &[String],
    ) -> Result<RetentionBatch, LibraryError> {
        self.prepare_displayed_retention(revision, hidden_file_ids, None)
    }

    pub fn prepare_displayed_retention(
        &self,
        revision: i64,
        hidden_file_ids: &[String],
        displayed_file_ids: Option<&[String]>,
    ) -> Result<RetentionBatch, LibraryError> {
        self.prepare_retention_batch(RetentionSelection::Remaining {
            revision,
            hidden_file_ids,
            displayed_file_ids,
        })
    }

    fn prepare_retention_batch(
        &self,
        selection: RetentionSelection<'_>,
    ) -> Result<RetentionBatch, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.prepare_retention_locked(selection)
    }

    pub(crate) fn quick_retention_target(&self, file_id: &str) -> Result<String, LibraryError> {
        let db = self.catalog.database.read()?;
        let root = PathBuf::from(
            storage_path(&db)?.ok_or_else(|| invalid("관리 저장소를 먼저 선택해주세요."))?,
        );
        let entry = crate::query::registered_entry_from(&db, file_id)?;
        Ok(target_for(&db, &entry, &root, true)?
            .to_string_lossy()
            .into_owned())
    }

    pub(crate) fn review_retention_target(
        db: &Connection,
        file_id: &str,
        root: &Path,
        claimed: &BTreeSet<String>,
    ) -> Result<String, LibraryError> {
        let entry = crate::query::registered_entry_from(db, file_id)?;
        let source = Path::new(&entry.path);
        let base = base_retention_target(&entry, root)?;
        for number in 0..=9999 {
            let candidate = if number == 0 {
                base.clone()
            } else {
                edition_target(&base, &entry.format, number)?
            };
            if !claimed.contains(&paths::key(&candidate))
                && !destination_occupied(db, file_id, source, &candidate)?
            {
                validate_target(db, root, &candidate)?;
                verify_destination(source, &candidate)?;
                return Ok(candidate.to_string_lossy().into_owned());
            }
        }
        Err(invalid("사용할 수 있는 보관 파일명을 찾지 못했습니다."))
    }

    pub(crate) fn validate_review_destination(
        db: &Connection,
        file_id: &str,
        target: &Path,
        root: &Path,
        root_stamp: &str,
    ) -> Result<(), LibraryError> {
        validate_root(db, root, root_stamp, true)?;
        let entry = crate::query::registered_entry_from(db, file_id)?;
        validate_target(db, root, target)?;
        verify_destination(Path::new(&entry.path), target)?;
        RemainingReservations::read(db)?.reserve(db, file_id, Path::new(&entry.path), target)
    }

    pub(crate) fn prepare_staged_retention_locked(
        &self,
        file_id: &str,
        target: &Path,
        execution: &str,
        step: usize,
    ) -> Result<RetentionBatch, LibraryError> {
        self.prepare_retention_locked(RetentionSelection::Staged {
            file_id,
            target,
            execution,
            step,
        })
    }

    pub(crate) fn prepare_quick_retention_locked(
        &self,
        file_id: &str,
    ) -> Result<RetentionBatch, LibraryError> {
        self.prepare_retention_locked(RetentionSelection::Quick(file_id))
    }

    fn prepare_retention_locked(
        &self,
        selection: RetentionSelection<'_>,
    ) -> Result<RetentionBatch, LibraryError> {
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let quick = matches!(
            selection,
            RetentionSelection::Quick(_) | RetentionSelection::Staged { .. }
        );
        let staged_review = match &selection {
            RetentionSelection::Staged {
                target,
                execution,
                step,
                ..
            } => Some((*target, *execution, *step)),
            _ => None,
        };
        let artist_retention = matches!(selection, RetentionSelection::PreferredArtist(_));
        let from_reading_queue = !matches!(selection, RetentionSelection::Reviews(_));
        let mut reservations = RemainingReservations::read(&tx)?;
        let mut hidden_for_batch = None;
        let files = match selection {
            RetentionSelection::PreferredArtist(file_id)
            | RetentionSelection::Quick(file_id)
            | RetentionSelection::Staged { file_id, .. } => {
                if artist_retention {
                    require_preferred_artist(&tx, file_id)?;
                }
                let version = tx.query_row(&format!(
                    "SELECT coalesce(r.version,0)+1 FROM files f LEFT JOIN file_reviews r ON r.file_id=f.id
                     WHERE f.id=? AND {QUEUE_ELIGIBILITY}"
                ), [file_id], |row| row.get(0)).optional()?.ok_or_else(|| invalid("보관 가능한 신작 파일을 다시 확인해주세요."))?;
                vec![(file_id.to_owned(), version, None)]
            }
            RetentionSelection::Reviews(ids) => {
                let mut reviewed = tx.prepare("SELECT version,source_stamp FROM file_reviews WHERE file_id=? AND decision='keep' AND coalesce(applied_version<>version,1)")?;
                let mut files = Vec::with_capacity(ids.len());
                for file_id in ids {
                    let (version, stamp) = reviewed.query_row([file_id], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?;
                    files.push((file_id.clone(), version, Some(stamp)));
                }
                files
            }
            RetentionSelection::Remaining {
                revision,
                hidden_file_ids,
                displayed_file_ids,
            } => {
                let current: i64 =
                    tx.query_row("SELECT revision FROM catalog_meta", [], |r| r.get(0))?;
                if current != revision {
                    return Err(invalid(
                        "신작 대기열이 변경되었습니다. 대기열을 새로고침한 뒤 다시 확인해주세요.",
                    ));
                }
                let hidden = hidden_ids_json(hidden_file_ids)?;
                let mut files = remaining_files(&tx, &hidden)?;
                hidden_for_batch = Some(hidden);
                let ids: Vec<_> = files.iter().map(|(id, _)| id.clone()).collect();
                crate::curation_index::refresh(&tx)?;
                let reserved = crate::quick_curation::review_reserved_files(&tx, &ids, Some(&ids))?;
                files.retain(|(id, _)| !reserved.contains(id));
                if let Some(displayed) = displayed_file_ids {
                    let visible: BTreeSet<_> = displayed.iter().collect();
                    if visible.len() != displayed.len()
                        || visible.len() != files.len()
                        || files.iter().any(|(id, _)| !visible.contains(id))
                    {
                        return Err(invalid(
                            "일반 신작 목록이 변경되었습니다. 새로고침 후 보관할 작품을 다시 확인해주세요.",
                        ));
                    }
                }
                files
                    .into_iter()
                    .map(|(id, version)| (id, version, None))
                    .collect()
            }
        };
        let root = PathBuf::from(
            storage_path(&tx)?.ok_or_else(|| invalid("관리 저장소를 먼저 선택해주세요."))?,
        );
        let root_stamp = transfer::directory_stamp(&root)?;
        let batch = id(&tx)?;
        tx.execute(
            "INSERT INTO retention_batches(id,root_path,root_stamp,from_reading_queue,quick_curation,artist_retention,hidden_file_ids) VALUES(?,?,?,?,?,?,?)",
            params![batch, root.to_string_lossy(), root_stamp, from_reading_queue, quick, artist_retention, hidden_for_batch],
        )?;
        for (file_id, version, reviewed_stamp) in files {
            let entry = crate::query::detail_from(&tx, &file_id)?;
            let staged:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM retention_items WHERE file_id=? AND phase IN ('copied','published','removing'))",[&file_id],|r|r.get(0))?;
            let candidate = (|| {
                crate::quick_curation::available_for_other_work(&tx, &file_id)?;
                if staged {
                    return Err(invalid(
                        "이 작품의 진행 중인 보관 작업을 먼저 완료해주세요.",
                    ));
                }
                Self::validate_registered_entry(&entry)?;
                let stamp = entry
                    .native_stamp
                    .as_deref()
                    .ok_or_else(|| invalid("등록된 파일 신원이 없습니다."))?;
                if reviewed_stamp
                    .as_deref()
                    .is_some_and(|expected| expected != stamp)
                {
                    return Err(invalid("판단 후 파일이 바뀌었습니다. 다시 확인해주세요."));
                }
                if !["zip", "cbz", "rar", "cbr", "7z", "cb7"].contains(&entry.format.as_str()) {
                    return Err(invalid("지원하는 압축 파일만 보관할 수 있습니다."));
                }
                let source = Path::new(&entry.path);
                let target = match staged_review {
                    Some((target, ..)) => {
                        validate_target(&tx, &root, target)?;
                        verify_destination(source, target)?;
                        target.to_owned()
                    }
                    None => target_for(&tx, &entry, &root, quick)?,
                };
                reservations.reserve(&tx, &file_id, source, &target)?;
                Ok::<_, LibraryError>((target, stamp))
            })();
            match candidate {
                Ok((target, stamp)) => {
                    tx.execute("INSERT INTO retention_items(id,batch_id,file_id,review_version,source_path,source_root,source_stamp,title,target_path) VALUES(?,?,?,?,?,?,?,?,?)",params![id(&tx)?,batch,file_id,version,entry.path,entry.root_path,stamp,entry.title,target.to_string_lossy()])?;
                }
                Err(error) if staged_review.is_some() => return Err(error),
                Err(error) => {
                    add_issue(&tx, &batch, &file_id, &entry.title, &entry.path, error)?;
                }
            }
        }
        if let Some((_, execution, step)) = staged_review
            && tx.execute(
                "UPDATE staged_review_results SET batch_id=? WHERE execution_id=? AND step=? AND batch_id IS NULL",
                params![batch, execution, step as i64],
            )? != 1
        {
            return Err(invalid("검토 결과에 보관 작업을 기록하지 못했습니다."));
        }
        tx.commit()?;
        self.retention_status(&batch)
    }
    pub fn retention_status(&self, batch_id: &str) -> Result<RetentionBatch, LibraryError> {
        let mut db = self.catalog.database.read()?;
        let tx = db.transaction()?;
        let (state, root_path, artist_retention) = tx.query_row(
            "SELECT state,root_path,artist_retention FROM retention_batches WHERE id=?",
            [batch_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let items=tx.prepare("SELECT id,file_id,title,source_path,target_path,phase,error,resolution FROM retention_items WHERE batch_id=? ORDER BY rowid")?.query_map([batch_id],|r|Ok(RetentionItem{id:r.get(0)?,file_id:r.get(1)?,title:r.get(2)?,source_path:r.get(3)?,target_path:r.get(4)?,phase:r.get(5)?,error:r.get(6)?,resolution:r.get(7)?}))?.collect::<Result<Vec<_>,_>>()?;
        let completed = items.iter().filter(|i| i.phase == "done").count();
        let relinked = items.iter().filter(|i| i.phase == "relinked").count();
        let pending = items.len() - completed - relinked;
        let issues=tx.prepare("SELECT file_id,title,path,message FROM retention_issues WHERE batch_id=? ORDER BY rowid")?.query_map([batch_id],|r|Ok(RetentionIssue{file_id:r.get(0)?,title:r.get(1)?,path:r.get(2)?,message:r.get(3)?}))?.collect::<Result<Vec<_>,_>>()?;
        Ok(RetentionBatch {
            artist_retention,
            id: batch_id.into(),
            state,
            root_path,
            items,
            issues,
            completed,
            relinked,
            pending,
        })
    }
    pub fn recent_retention(&self) -> Result<Vec<RetentionBatch>, LibraryError> {
        let db = self.catalog.database.read()?;
        let ids = db
            .prepare(
                "SELECT id FROM retention_batches
                 WHERE quick_curation=0 AND ((approved_at IS NOT NULL AND state NOT IN ('completed','reconciled'))
                 OR id IN (SELECT id FROM retention_batches WHERE quick_curation=0 AND (from_reading_queue=0 OR approved_at IS NOT NULL)
                           ORDER BY created_at DESC,rowid DESC LIMIT 10))
                 ORDER BY (approved_at IS NOT NULL AND state NOT IN ('completed','reconciled')) DESC,created_at DESC,rowid DESC",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.iter().map(|id| self.retention_status(id)).collect()
    }
    pub fn apply_retention(&self, batch_id: &str) -> Result<RetentionBatch, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.apply_retention_locked(batch_id, None, false)
    }
    pub(crate) fn apply_retention_locked(
        &self,
        batch_id: &str,
        expected_sha: Option<&str>,
        allow_relink: bool,
    ) -> Result<RetentionBatch, LibraryError> {
        let quick = expected_sha.is_some();
        let marker: i64 = self.catalog.database.read()?.query_row(
            "SELECT quick_curation FROM retention_batches WHERE id=?",
            [batch_id],
            |row| row.get(0),
        )?;
        if marker != i64::from(quick) {
            return Err(invalid(
                "작품 정리에서 승인한 보관 작업은 해당 화면에서 계속해주세요.",
            ));
        }
        let mut status = self.retention_status(batch_id)?;
        if ["completed", "reconciled"].contains(&status.state.as_str()) {
            return Ok(status);
        }
        if status.items.is_empty() {
            return Err(invalid(
                "승인 가능한 파일이 없습니다. 항목별 문제를 확인해주세요.",
            ));
        }
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !quick {
            for item in &status.items {
                crate::quick_curation::available_for_other_work(&tx, &item.file_id)?;
            }
        }
        let prepared = status.state == "prepared";
        let remaining: bool = prepared
            && tx.query_row(
                "SELECT from_reading_queue FROM retention_batches WHERE id=?",
                [batch_id],
                |r| r.get(0),
            )?;
        if remaining && !quick && !status.artist_retention {
            crate::curation_index::refresh(&tx)?;
            let ids: Vec<_> = status.items.iter().map(|i| i.file_id.clone()).collect();
            let hidden: Option<String> = tx.query_row(
                "SELECT hidden_file_ids FROM retention_batches WHERE id=?",
                [batch_id],
                |row| row.get(0),
            )?;
            let visible = hidden
                .map(|hidden| remaining_files(&tx, &hidden))
                .transpose()?
                .map(|files| files.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
            if !crate::quick_curation::review_reserved_files(&tx, &ids, visible.as_deref())?
                .is_empty()
            {
                return Err(invalid(
                    "보관 예정 작품에 새 검토 후보가 있습니다. 일반 신작에서 보관 계획을 다시 확인해주세요.",
                ));
            }
        }
        if prepared && !remaining {
            for item in &status.items {
                let j = job(&tx, &item.id)?;
                Self::validate_retention_job(&tx, &j, true)?;
                Self::validate_registered_entry(&crate::query::detail_from(&tx, &j.file_id)?)?;
                validate_plan_target(&tx, &j, quick)?;
            }
        }
        let approved = !remaining || approve_remaining(&tx, &status, quick)?;
        if approved {
            tx.execute("UPDATE retention_batches SET state='running',approved_at=coalesce(approved_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE id=?",[batch_id])?;
        }
        tx.commit()?;
        if remaining {
            status = self.retention_status(batch_id)?;
        }
        if !approved {
            return Ok(status);
        }
        for item in &status.items {
            if ["done", "relinked"].contains(&item.phase.as_str()) {
                continue;
            }
            let result = (|| {
                while self.advance_retention(&item.id, expected_sha, allow_relink)? {}
                Ok::<_, LibraryError>(())
            })();
            if let Err(e) = result {
                db.execute(
                    "UPDATE retention_items SET error=? WHERE id=?",
                    params![e.to_string(), item.id],
                )?;
            }
        }
        let status = self.retention_status(batch_id)?;
        db.execute(
            "UPDATE retention_batches SET state=? WHERE id=?",
            params![
                if status.pending == 0 {
                    if status.relinked > 0 {
                        "reconciled"
                    } else {
                        "completed"
                    }
                } else {
                    "partial"
                },
                batch_id
            ],
        )?;
        self.retention_status(batch_id)
    }
    fn validate_retention_job(
        db: &Connection,
        j: &Job,
        require_current_root: bool,
    ) -> Result<(), LibraryError> {
        validate_root(db, &j.root, &j.root_stamp, require_current_root)?;
        validate_target(db, &j.root, &j.target)?;
        let valid:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM file_reviews r JOIN files f ON f.id=r.file_id WHERE r.file_id=? AND r.version=? AND r.decision='keep' AND r.source_stamp=? AND f.current_path=? AND f.native_stamp=? AND f.file_state='available')",params![j.file_id,j.version,j.source_stamp,j.source.to_string_lossy(),j.source_stamp],|r|r.get(0))?;
        if !valid {
            return Err(invalid(
                "판단 또는 등록 파일이 변경되었습니다. 새 보관 계획을 확인해주세요.",
            ));
        }
        Ok(())
    }
    fn advance_retention(
        &self,
        item_id: &str,
        expected_sha: Option<&str>,
        allow_relink: bool,
    ) -> Result<bool, LibraryError> {
        let mut db = self.catalog.database.write()?;
        let j = job(&db, item_id)?;
        if ["done", "relinked"].contains(&j.phase.as_str()) {
            return Ok(false);
        }
        if let (Some(expected), Some(actual)) = (expected_sha, j.sha.as_deref())
            && expected != actual
        {
            return Err(invalid(
                "비교한 파일과 보관 파일의 내용이 일치하지 않습니다.",
            ));
        }
        let other:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM retention_items WHERE file_id=? AND id<>? AND phase IN ('copied','published','removing'))",params![j.file_id,j.id],|r|r.get(0))?;
        if other {
            return Err(invalid(
                "다른 계획에서 이 작품을 보관 중입니다. 해당 작업을 먼저 완료해주세요.",
            ));
        }
        let approved: bool = db.query_row("SELECT approved_at IS NOT NULL FROM retention_batches WHERE id=(SELECT batch_id FROM retention_items WHERE id=?)",[&j.id],|r|r.get(0))?;
        Self::validate_retention_job(&db, &j, !approved)?;
        let destination_reserved: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?1 AND id<>?2)
              OR EXISTS(SELECT 1 FROM retention_items WHERE id<>?3
              AND phase IN ('copied','published','removing')
              AND lower(replace(target_path, char(92)||char(92)||'?'||char(92), ''))=?1)",
            params![paths::key(&j.target), j.file_id, j.id],
            |row| row.get(0),
        )?;
        if destination_reserved {
            return Err(invalid("다른 작품이나 보관 작업이 사용 중인 목적지입니다."));
        }
        let _dirs = transfer::directories(
            j.target
                .parent()
                .ok_or_else(|| invalid("목적지 폴더가 없습니다."))?,
            true,
        )?;
        match j.phase.as_str() {
            "pending" => {
                self.checked_entry(&j.file_id)?;
                let _source_dirs = transfer::directories(
                    j.source
                        .parent()
                        .ok_or_else(|| invalid("원본 폴더가 없습니다."))?,
                    false,
                )?;
                paths::checked_path(&j.source_root, &j.source)?;
                let mut source = transfer::locked_file(&j.source, true)?;
                if paths::identity(&j.source)?.stamp != j.source_stamp {
                    return Err(invalid("원본 파일이 교체되었습니다."));
                }
                if let Some(expected) = expected_sha
                    && transfer::hash(&mut source)? != expected
                {
                    return Err(invalid(
                        "비교한 뒤 파일 내용이 바뀌었습니다. 원본을 보존했습니다.",
                    ));
                }
                if paths::key(&j.source) == paths::key(&j.target) {
                    let sha = transfer::hash(&mut source)?;
                    db.execute("UPDATE retention_items SET phase='published',sha256=?,target_stamp=?,error=NULL WHERE id=?",params![sha,j.source_stamp,j.id])?;
                } else {
                    if j.target.try_exists()? {
                        return Err(invalid("목적지에 파일이 있습니다. 덮어쓰지 않았습니다."));
                    }
                    let partial =
                        j.target
                            .with_file_name(format!(".rosemary-{}-{}.partial", j.id, id(&db)?));
                    db.execute("UPDATE retention_items SET partial_path=?,partial_stamp=NULL,error=NULL WHERE id=?",params![partial.to_string_lossy(),j.id])?;
                    let sha = transfer::copy(&mut source, &partial)?;
                    if paths::identity(&j.source)?.stamp != j.source_stamp {
                        return Err(invalid(
                            "복사 중 원본이 변경되었습니다. 원본을 보존했습니다.",
                        ));
                    }
                    let stamp = paths::identity(&partial)?.stamp;
                    db.execute("UPDATE retention_items SET phase='copied',partial_stamp=?,sha256=?,error=NULL WHERE id=?",params![stamp,sha,j.id])?;
                }
            }
            "copied" => {
                let (_source_dirs, _source) = protected_source(&j)
                    .map_err(|e| invalid(&format!("게시 전 원본 확인 실패: {e}")))?;
                let partial = j
                    .partial
                    .as_deref()
                    .ok_or_else(|| invalid("복사 기록이 없습니다."))?;
                let expected = j
                    .partial_stamp
                    .as_deref()
                    .ok_or_else(|| invalid("복사 파일의 식별 기록이 없습니다."))?;
                if partial.parent() != j.target.parent() {
                    return Err(invalid("임시 파일이 목적지 폴더 밖입니다."));
                }
                if j.target.try_exists()? {
                    let mut target = transfer::locked_file(&j.target, false)?;
                    if partial.try_exists()?
                        || !transfer::same_node(expected, &paths::identity(&j.target)?.stamp)
                        || Some(transfer::hash(&mut target)?) != j.sha
                    {
                        return Err(invalid(
                            "목적지의 기존 파일을 작업 결과로 확인할 수 없습니다.",
                        ));
                    }
                } else {
                    let mut saved = transfer::locked_file(partial, true)?;
                    if paths::identity(partial)?.stamp != expected
                        || Some(transfer::hash(&mut saved)?) != j.sha
                    {
                        return Err(invalid("복사 파일이 변경되었습니다. 원본을 보존했습니다."));
                    }
                    transfer::publish(&saved, partial, &j.target)?;
                }
                let stamp = paths::identity(&j.target)?.stamp;
                db.execute("UPDATE retention_items SET phase='published',target_stamp=?,error=NULL WHERE id=?",params![stamp,j.id])?;
            }
            "published" | "removing" => {
                let mut target = transfer::locked_file(&j.target, false)?;
                let identity = paths::identity(&j.target)?;
                if j.target_stamp.as_deref() != Some(identity.stamp.as_str())
                    || Some(transfer::hash(&mut target)?) != j.sha
                {
                    return Err(invalid(
                        "보관 파일이 변경되었습니다. 원본을 제거하지 않았습니다.",
                    ));
                }
                let mut reconnected = false;
                if paths::key(&j.source) != paths::key(&j.target) {
                    if j.source.try_exists()? {
                        let (_source_dirs, source) = if j.phase == "published" {
                            begin_removal(&db, &j)?
                        } else {
                            protected_source(&j)?
                        };
                        transfer::remove(source, &j.source)?;
                        if j.source.try_exists()? {
                            return Err(invalid("원본 제거를 확인하지 못했습니다."));
                        }
                    } else if expected_sha.is_some() && allow_relink {
                        // On an explicit Quick retry, reconnect the verified and previously approved
                        // copy. An absent original is never recorded as proof of our removal.
                        let parent = j
                            .source
                            .parent()
                            .ok_or_else(|| invalid("원본 폴더가 없습니다."))?;
                        let _source_dirs = transfer::read_only_directories(parent)?;
                        if !paths::inside(&j.source_root, &j.source) || j.source.try_exists()? {
                            return Err(invalid(
                                "원래 위치를 확인할 수 없습니다. 파일을 보존했습니다.",
                            ));
                        }
                        reconnected = true;
                    } else {
                        return Err(invalid(
                            "원본이 없어 이 앱의 제거 완료 여부를 확정할 수 없습니다. 파일 대조·재연결에서 보관 복사본을 확인해주세요.",
                        ));
                    }
                }
                finish_item(&mut db, &j, &identity, reconnected)?;
            }
            _ => return Err(invalid("알 수 없는 보관 단계입니다.")),
        }
        Ok(true)
    }
}
