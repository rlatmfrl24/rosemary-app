use crate::CatalogError;
use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior};
use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

pub(crate) const APPLICATION_ID: i64 = 0x52534d59;
pub(crate) const SCHEMA_VERSION: i64 = 26;
const OPEN_WAIT: Duration = Duration::from_secs(35);

#[derive(Clone)]
pub(crate) struct Database {
    pub(crate) path: PathBuf,
}

fn is_lock_error(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(error, _)
            if matches!(error.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn wait_for_open(db: &Connection, deadline: Instant) -> rusqlite::Result<()> {
    db.busy_timeout(deadline.saturating_duration_since(Instant::now()))
}

fn enable_wal(db: &Connection, deadline: Instant) -> Result<(), CatalogError> {
    loop {
        wait_for_open(db, deadline)?;
        match db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0)) {
            Ok(_) => return Ok(()),
            Err(error) if is_lock_error(&error) && Instant::now() < deadline => {
                // Journal-mode changes can bypass SQLite's busy handler during concurrent startup.
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub(crate) fn check_identity(db: &Connection) -> Result<bool, CatalogError> {
    let (tables, application, version): (i64, i64, i64) = db.query_row(
        "SELECT COUNT(*), (SELECT application_id FROM pragma_application_id),
         (SELECT user_version FROM pragma_user_version)
         FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if application == APPLICATION_ID {
        if version > SCHEMA_VERSION {
            return Err(CatalogError::UnsupportedSchema {
                found: version,
                supported: SCHEMA_VERSION,
            });
        }
        if version == SCHEMA_VERSION {
            return Ok(false);
        }
        if (1..SCHEMA_VERSION).contains(&version) {
            return Ok(true);
        }
    }
    if application == 0 && version == 0 && tables == 0 {
        return Ok(true);
    }
    Err(CatalogError::ForeignCatalog)
}

fn valid_backup(path: &Path, version: i64, catalog_id: &str) -> bool {
    let result = (|| -> rusqlite::Result<bool> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let identity: (i64, String) = db.query_row(
            "SELECT (SELECT user_version FROM pragma_user_version),catalog_id FROM catalog_meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(identity == (version, catalog_id.to_owned())
            && db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok")
    })();
    result.unwrap_or(false)
}

impl Database {
    pub(crate) fn open_existing(path: &Path) -> Result<Self, CatalogError> {
        if !path.is_absolute() {
            return Err(CatalogError::InvalidPath);
        }
        if !path.is_file() {
            return Err(CatalogError::CatalogNotReady);
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        if check_identity(&db)? {
            return Err(CatalogError::CatalogNotReady);
        }
        Ok(Self {
            path: path.to_owned(),
        })
    }

    pub(crate) fn open(path: &Path) -> Result<Self, CatalogError> {
        Self::open_until(path, Instant::now() + OPEN_WAIT).map_err(|error| match error {
            CatalogError::Sqlite(ref sqlite) if is_lock_error(sqlite) => CatalogError::CatalogBusy,
            error => error,
        })
    }

    fn open_until(path: &Path, deadline: Instant) -> Result<Self, CatalogError> {
        if !path.is_absolute() {
            return Err(CatalogError::InvalidPath);
        }
        if path.exists() {
            // A writable connection may checkpoint a foreign WAL even when no SQL mutation is issued.
            let preflight = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            wait_for_open(&preflight, deadline)?;
            if !check_identity(&preflight)? {
                return Ok(Self {
                    path: path.to_owned(),
                });
            }
        }
        fs::create_dir_all(path.parent().ok_or(CatalogError::InvalidPath)?)?;
        let mut db = Connection::open(path)?;
        wait_for_open(&db, deadline)?;
        // Foreign/future databases must be rejected before changing journal mode or schema.
        if !check_identity(&db)? {
            return Ok(Self {
                path: path.to_owned(),
            });
        }
        enable_wal(&db, deadline)?;
        db.pragma_update(None, "foreign_keys", true)?;
        // A competing opener may be backing up an older catalog before it migrates.
        wait_for_open(&db, deadline)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if check_identity(&tx)? {
            let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version > 0 {
                let backup_dir = path
                    .parent()
                    .ok_or(CatalogError::InvalidPath)?
                    .join("backups");
                fs::create_dir_all(&backup_dir)?;
                let current: String =
                    tx.query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
                let mut backup_path = backup_dir.join(format!("schema-{version}.sqlite"));
                if !backup_path.exists() || !valid_backup(&backup_path, version, &current) {
                    let nonce: String =
                        tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
                    if backup_path.exists() {
                        backup_path = backup_dir.join(format!("schema-{version}-{nonce}.sqlite"));
                    }
                    let temporary = backup_dir.join(format!("schema-{version}-{nonce}.pending"));
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&temporary)?;
                    {
                        let source =
                            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                        let mut destination = Connection::open(&temporary)?;
                        rusqlite::backup::Backup::new(&source, &mut destination)?
                            .run_to_completion(256, Duration::from_millis(10), None)?;
                    }
                    if !valid_backup(&temporary, version, &current) {
                        return Err(CatalogError::InvalidInput(
                            "이전 전 백업의 무결성을 확인하지 못했습니다.".into(),
                        ));
                    }
                    #[cfg(windows)]
                    fs::rename(&temporary, &backup_path)?;
                    #[cfg(not(windows))]
                    {
                        fs::hard_link(&temporary, &backup_path)?;
                        fs::remove_file(&temporary)?;
                    }
                }
            } else {
                tx.execute_batch(include_str!("migrations/0001_catalog.sql"))?;
            }
            if version < 2 {
                tx.execute_batch(include_str!("migrations/0002_library_catalog.sql"))?;
            }
            if version < 3 {
                tx.execute_batch(include_str!("migrations/0003_legacy_import.sql"))?;
            }
            if version < 4 {
                tx.execute_batch(include_str!("migrations/0004_file_identity.sql"))?;
            }
            if version < 5 {
                tx.execute_batch(include_str!("migrations/0005_review_retention.sql"))?;
            }
            if version < 6 {
                tx.execute_batch(include_str!("migrations/0006_retention_review_fixes.sql"))?;
            }
            if version < 7 {
                tx.execute_batch(include_str!("migrations/0007_catalog_recovery.sql"))?;
            }
            if version < 8 {
                tx.execute_batch(include_str!("migrations/0008_intake.sql"))?;
            }
            if version < 9 {
                tx.execute_batch(include_str!("migrations/0009_curation.sql"))?;
            }
            if version < 10 {
                tx.execute_batch(include_str!("migrations/0010_personal.sql"))?;
            }
            if version < 11 {
                tx.execute_batch(include_str!("migrations/0011_intake_dismissals.sql"))?;
            }
            if version < 12 {
                tx.execute_batch(include_str!("migrations/0012_new_archive_deletions.sql"))?;
            }
            if version < 13 {
                tx.execute_batch(include_str!("migrations/0013_remaining_retention.sql"))?;
            }
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            if version < 14 {
                tx.execute_batch(include_str!("migrations/0014_stored_archive_trash.sql"))?;
            }
            if version < 15 {
                tx.execute_batch(include_str!("migrations/0015_intake_artist_inference.sql"))?;
            }
            if version < 16 {
                tx.execute_batch(include_str!("migrations/0016_random_review.sql"))?;
            }
            if version < 17 {
                tx.execute_batch(include_str!("migrations/0017_quick_curation.sql"))?;
            }
            if version < 18 {
                tx.execute_batch(include_str!("migrations/0018_duplicate_hashes.sql"))?;
            }
            if version < 19 {
                tx.execute_batch(include_str!("migrations/0019_intake_crawl_bounds.sql"))?;
            }
            if version < 20 {
                tx.execute_batch(include_str!("migrations/0020_artist_retention.sql"))?;
            }
            if version < 21 {
                tx.execute_batch(include_str!("migrations/0021_review_series_hints.sql"))?;
            }
            if version < 22 {
                tx.execute_batch(include_str!("migrations/0022_retention_review_scope.sql"))?;
            }
            if version < 23 {
                tx.execute_batch(include_str!("migrations/0023_review_sessions.sql"))?;
            }
            if version < 24 {
                tx.execute_batch(include_str!("migrations/0024_staged_review_execution.sql"))?;
            }
            if version < 25 {
                tx.execute_batch(include_str!(
                    "migrations/0025_review_screening_position.sql"
                ))?;
            }
            if version < 26 {
                tx.execute_batch(include_str!("migrations/0026_legacy_revision_tokens.sql"))?;
            }
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        Ok(Self {
            path: path.to_owned(),
        })
    }

    pub(crate) fn snapshot(&self, path: &Path) -> Result<(), CatalogError> {
        let source = self.read()?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        let mut target = Connection::open(path)?;
        copy_into(&source, &mut target)
    }
    pub(crate) fn read(&self) -> Result<Connection, CatalogError> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        if check_identity(&db)? {
            return Err(CatalogError::ForeignCatalog);
        }
        Ok(db)
    }

    pub(crate) fn write(&self) -> Result<Connection, CatalogError> {
        let _verified = self.read()?;
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "foreign_keys", true)?;
        if check_identity(&db)? {
            return Err(CatalogError::ForeignCatalog);
        }
        Ok(db)
    }
}

pub(crate) fn copy_into(source: &Connection, target: &mut Connection) -> Result<(), CatalogError> {
    let backup = rusqlite::backup::Backup::new(source, target)?;
    let started = Instant::now();
    loop {
        match backup.step(256)? {
            rusqlite::backup::StepResult::Done => return Ok(()),
            _ if started.elapsed() > Duration::from_secs(30) => {
                return Err(CatalogError::InvalidInput(
                    "데이터베이스가 사용 중입니다. 잠시 후 다시 시도해주세요.".into(),
                ));
            }
            _ => thread::sleep(Duration::from_millis(5)),
        }
    }
}
