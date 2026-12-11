use super::{NewArchiveDeletion, has_pending};
use crate::{
    CatalogEntry, CatalogError, Library, LibraryError, database::Database, mutation, paths,
    thumbnail_cache, transfer,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn invalid(message: &str) -> LibraryError {
    LibraryError::Invalid(message.into())
}

fn eligible(db: &Connection, file_id: &str) -> Result<CatalogEntry, LibraryError> {
    crate::quick_curation::available_for_other_work(db, file_id)?;
    let executing: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM review_sessions s, json_each(s.draft_json,'$.session.scope') b
         WHERE s.status='approved' AND json_extract(b.value,'$.fileId')=?)",
        [file_id],
        |r| r.get(0),
    )?;
    if executing {
        return Err(invalid(
            "승인한 보관 작업에 포함된 파일입니다. 실행 결과를 먼저 확인해주세요.",
        ));
    }
    let entry = match crate::query::detail_from(db, file_id) {
        Err(CatalogError::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => {
            return Err(invalid("삭제할 장서를 찾지 못했습니다."));
        }
        result => result?,
    };
    if entry.collection != "new"
        || entry.review_decision != "unreviewed"
        || entry.file_state != "available"
        || !paths::is_archive(Path::new(&entry.path))
    {
        return Err(invalid(
            "열 수 있는 미검토 신작 압축 파일만 삭제할 수 있습니다.",
        ));
    }
    check_retention(db, file_id, Path::new(&entry.path))?;
    Ok(entry)
}

pub(crate) fn check_retention(
    db: &Connection,
    file_id: &str,
    path: &Path,
) -> Result<(), LibraryError> {
    let key = paths::key(path);
    let mut plans = db.prepare(
        "SELECT i.file_id,i.source_path,i.target_path FROM retention_items i
         JOIN retention_batches b ON b.id=i.batch_id
         WHERE (b.approved_at IS NOT NULL AND i.phase='pending')
            OR i.phase IN ('copied','published','removing')",
    )?;
    for plan in plans.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })? {
        let (id, source, target) = plan?;
        if id == file_id
            || paths::key(Path::new(&source)) == key
            || paths::key(Path::new(&target)) == key
        {
            return Err(invalid("이 파일이 포함된 보관 작업을 먼저 완료해주세요."));
        }
    }
    Ok(())
}

pub(crate) fn protected_parent(
    root: &Path,
    path: &Path,
) -> Result<(transfer::Directories, String), LibraryError> {
    if !paths::inside(root, path)
        || path
            .file_name()
            .is_none_or(|name| name.to_string_lossy().contains(':'))
    {
        return Err(invalid(
            "파일이 등록된 관리 경로 안에 있는지 확인할 수 없습니다.",
        ));
    }
    let parent = path.parent().ok_or(CatalogError::InvalidPath)?;
    let directories = transfer::directories(parent, false)?;
    let canonical_root = fs::canonicalize(root)?;
    let canonical_parent = fs::canonicalize(parent)?;
    if paths::key(&canonical_root) != paths::key(&canonical_parent)
        && !paths::inside(&canonical_root, &canonical_parent)
    {
        return Err(invalid("실제 파일 위치가 등록된 관리 경로를 벗어났습니다."));
    }
    Ok((directories, transfer::directory_stamp(parent)?))
}

pub(crate) fn checked_file(
    db: &Connection,
    entry: &CatalogEntry,
    remove: bool,
) -> Result<(transfer::Directories, File, String, String), LibraryError> {
    let root = entry
        .root_path
        .as_deref()
        .ok_or_else(|| invalid("등록된 관리 경로가 없습니다."))?;
    let path = Path::new(&entry.path);
    let (directories, parent_stamp) = protected_parent(Path::new(root), path)?;
    paths::checked_path(Path::new(root), path)?;
    let file = transfer::locked_file(path, remove)?;
    if file.metadata()?.permissions().readonly() {
        return Err(invalid("읽기 전용 압축 파일입니다. 파일을 보존했습니다."));
    }
    let identity = paths::handle_identity(&file)?;
    if entry.native_stamp.as_deref() != Some(identity.stamp.as_str())
        || entry.file_size != Some(identity.size)
        || entry.modified_ns.as_deref() != Some(identity.modified.as_str())
    {
        return Err(invalid(
            "등록하거나 확인한 뒤 파일이 변경되었습니다. 현재 파일을 보존했습니다.",
        ));
    }
    let node = identity
        .stamp
        .splitn(3, ':')
        .take(2)
        .collect::<Vec<_>>()
        .join(":");
    let shared: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE id<>? AND file_state NOT IN ('source_removed','source_moved','deleted') AND native_stamp GLOB ?)",
        params![entry.file_id, format!("{node}:*")],
        |row| row.get(0),
    )?;
    if shared {
        return Err(invalid(
            "다른 장서가 같은 파일에 연결되어 있습니다. 파일을 보존했습니다.",
        ));
    }
    Ok((directories, file, identity.stamp, parent_stamp))
}

pub(crate) fn fingerprint(
    db: &Connection,
    entry: &CatalogEntry,
    parent: &str,
    stamp: &str,
) -> Result<String, LibraryError> {
    let catalog_id: String = db.query_row(
        "SELECT catalog_id FROM catalog_meta WHERE id=1",
        [],
        |row| row.get(0),
    )?;
    let mut digest = Sha256::new();
    for value in [
        catalog_id.as_str(),
        &entry.file_id,
        &entry.title,
        &entry.path,
        entry.root_path.as_deref().unwrap_or_default(),
        parent,
        stamp,
    ] {
        digest.update((value.len() as u64).to_le_bytes());
        digest.update(value.as_bytes());
    }
    Ok(format!("{:x}", digest.finalize()))
}

struct Deletion {
    file_id: String,
    source_path: String,
    root_path: String,
    parent_stamp: String,
    source_stamp: String,
    fingerprint: String,
    nonce: String,
    sha256: String,
    staged_stamp: Option<String>,
    completed: bool,
}

impl Deletion {
    fn find(db: &Connection, file_id: &str) -> Result<Option<Self>, LibraryError> {
        Ok(db.query_row(
            "SELECT file_id,source_path,root_path,parent_stamp,source_stamp,fingerprint,nonce,sha256,staged_stamp,completed_at IS NOT NULL
             FROM new_archive_deletions WHERE file_id=?",
            [file_id],
            |row| Ok(Self {
                file_id: row.get(0)?, source_path: row.get(1)?, root_path: row.get(2)?,
                parent_stamp: row.get(3)?, source_stamp: row.get(4)?, fingerprint: row.get(5)?,
                nonce: row.get(6)?, sha256: row.get(7)?, staged_stamp: row.get(8)?, completed: row.get(9)?,
            }),
        ).optional()?)
    }

    fn stage_path(&self) -> Result<PathBuf, LibraryError> {
        if self.nonce.len() != 32 || !self.nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("삭제 작업의 임시 경로를 확인할 수 없습니다."));
        }
        Ok(Path::new(&self.source_path)
            .with_file_name(format!(".rosemary-delete-{}.pending", self.nonce)))
    }

    fn verify_binding(&self, db: &Connection) -> Result<(), LibraryError> {
        let state = if self.staged_stamp.is_some() {
            "deleted"
        } else {
            "available"
        };
        let matched: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE id=? AND current_path=? AND root_path=? AND native_stamp=? AND file_state=?)",
            params![self.file_id, self.source_path, self.root_path, self.source_stamp, state],
            |row| row.get(0),
        )?;
        if !matched {
            return Err(invalid("삭제 대상으로 확인한 장서 연결이 변경되었습니다."));
        }
        Ok(())
    }

    fn matches_staged_node(&self, stamp: &str) -> bool {
        // Renaming can change ChangeTime while preserving the node, size and write time.
        stamp.rsplit_once(':').map(|(identity, _)| identity)
            == self
                .source_stamp
                .rsplit_once(':')
                .map(|(identity, _)| identity)
    }

    fn check_original_moved(&self) -> Result<(), LibraryError> {
        match paths::identity(Path::new(&self.source_path)) {
            Ok(identity) if transfer::same_node(&identity.stamp, &self.source_stamp) => Err(
                invalid("확인한 원본 파일이 원래 경로에 남아 있습니다. 파일을 보존했습니다."),
            ),
            Ok(_) | Err(CatalogError::InvalidInput(_)) => Ok(()),
            Err(CatalogError::Io(error)) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

pub(crate) fn exists(path: &Path) -> Result<bool, LibraryError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn check_original_absent(path: &Path) -> Result<(), LibraryError> {
    if exists(path)? {
        return Err(invalid(
            "원래 경로에 파일이 남아 있어 경로 제거를 확인할 수 없습니다. 해당 파일을 보존했습니다.",
        ));
    }
    Ok(())
}

fn complete(database: &Database, db: &Connection, deletion: &Deletion) -> Result<(), LibraryError> {
    thumbnail_cache::remove(database, &deletion.file_id);
    db.execute(
        "UPDATE new_archive_deletions SET completed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE file_id=?",
        [&deletion.file_id],
    )?;
    Ok(())
}

fn finish_staged(
    database: &Database,
    db: &mut Connection,
    deletion: &Deletion,
    stage: &Path,
    file: File,
    stamp: &str,
) -> Result<(), LibraryError> {
    deletion.check_original_moved()?;
    if let Some(expected) = &deletion.staged_stamp {
        if expected != stamp {
            return Err(invalid(
                "삭제 대기 파일이 변경되었습니다. 현재 파일을 보존했습니다.",
            ));
        }
    } else {
        if !deletion.matches_staged_node(stamp) {
            return Err(invalid(
                "삭제 대기 파일과 확인한 원본이 다릅니다. 현재 파일을 보존했습니다.",
            ));
        }
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        deletion.verify_binding(&tx)?;
        eligible(&tx, &deletion.file_id)?;
        tx.execute(
            "UPDATE files SET file_state='deleted' WHERE id=?",
            [&deletion.file_id],
        )?;
        tx.execute("UPDATE intake_items SET state='excluded',reason='신작 검토에서 파일을 삭제했습니다.' WHERE file_id=? AND state='ready'", [&deletion.file_id])?;
        tx.execute(
            "UPDATE new_archive_deletions SET staged_stamp=? WHERE file_id=?",
            params![stamp, deletion.file_id],
        )?;
        crate::review_session::forget_purged_incoming(&tx, &deletion.file_id)?;
        crate::curation_index::bump(&tx)?;
        tx.commit()?;
    }
    if paths::handle_identity(&file)?.stamp != stamp {
        return Err(invalid(
            "삭제 직전에 파일이 변경되었습니다. 현재 파일을 보존했습니다.",
        ));
    }
    transfer::remove(file, stage)?;
    if exists(stage)? {
        return Err(invalid("삭제 대기 파일의 제거를 확인할 수 없습니다."));
    }
    complete(database, db, deletion)?;
    check_original_absent(Path::new(&deletion.source_path))
}

fn resume(
    database: &Database,
    db: &mut Connection,
    deletion: &Deletion,
) -> Result<bool, LibraryError> {
    deletion.verify_binding(db)?;
    let source = Path::new(&deletion.source_path);
    let (_directories, parent_stamp) = protected_parent(Path::new(&deletion.root_path), source)?;
    if parent_stamp != deletion.parent_stamp {
        return Err(invalid(
            "삭제 대상으로 확인한 파일의 상위 폴더가 변경되었습니다.",
        ));
    }
    if deletion.completed {
        check_original_absent(source)?;
        thumbnail_cache::remove(database, &deletion.file_id);
        return Ok(true);
    }
    let stage = deletion.stage_path()?;
    if !exists(&stage)? {
        if deletion.staged_stamp.is_some() {
            deletion.check_original_moved()?;
            complete(database, db, deletion)?;
            check_original_absent(source)?;
            return Ok(true);
        }
        // A missing original by itself cannot prove the app moved it into the deletion stage.
        db.execute(
            "DELETE FROM new_archive_deletions WHERE file_id=?",
            [&deletion.file_id],
        )?;
        return Ok(false);
    }
    let mut file = transfer::locked_file(&stage, true)?;
    let stamp = paths::handle_identity(&file)?.stamp;
    if deletion.staged_stamp.is_none()
        && (!deletion.matches_staged_node(&stamp) || transfer::hash(&mut file)? != deletion.sha256)
    {
        return Err(invalid(
            "중단된 삭제 작업의 파일 내용이 다릅니다. 현재 파일을 보존했습니다.",
        ));
    }
    finish_staged(database, db, deletion, &stage, file, &stamp)?;
    Ok(true)
}

pub(crate) fn check_file_id(file_id: &str) -> Result<(), LibraryError> {
    if file_id.is_empty() || file_id.len() > 128 || file_id.chars().any(char::is_control) {
        return Err(invalid("삭제할 장서 ID를 확인해주세요."));
    }
    Ok(())
}

impl Library {
    pub fn prepare_new_archive_deletion(
        &self,
        file_id: &str,
    ) -> Result<NewArchiveDeletion, LibraryError> {
        check_file_id(file_id)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let db = self.catalog.database.read()?;
        if Deletion::find(&db, file_id)?.is_some_and(|deletion| !deletion.completed) {
            return Err(invalid(
                "중단된 삭제가 있습니다. 앱을 다시 열거나 이전 확인으로 삭제를 다시 시도해주세요.",
            ));
        }
        let entry = eligible(&db, file_id)?;
        let (_directories, _file, stamp, parent) = checked_file(&db, &entry, false)?;
        let fingerprint = fingerprint(&db, &entry, &parent, &stamp)?;
        Ok(NewArchiveDeletion {
            file_id: entry.item.file_id,
            title: entry.item.title,
            path: entry.path,
            fingerprint,
        })
    }

    pub fn delete_new_archive(
        &self,
        file_id: &str,
        confirmed: &str,
    ) -> Result<super::ArchiveDeletionReceipt, LibraryError> {
        check_file_id(file_id)?;
        if confirmed.len() != 64 || !confirmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("파일 삭제 확인 정보를 다시 받아주세요."));
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let revision = |db: &Connection| {
            db.query_row("SELECT revision FROM catalog_meta WHERE id=1", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        let previous_revision = revision(&db)?;
        let receipt = |db: &Connection| -> Result<super::ArchiveDeletionReceipt, LibraryError> {
            Ok(super::ArchiveDeletionReceipt {
                previous_revision,
                revision: revision(db)?,
            })
        };
        if let Some(deletion) = Deletion::find(&db, file_id)? {
            if deletion.fingerprint != confirmed {
                return Err(invalid(
                    "확인한 파일과 삭제 대상으로 지정된 파일이 다릅니다.",
                ));
            }
            if resume(&self.catalog.database, &mut db, &deletion)? {
                return receipt(&db);
            }
        }
        let entry = eligible(&db, file_id)?;
        let (_directories, mut file, stamp, parent) = checked_file(&db, &entry, true)?;
        if fingerprint(&db, &entry, &parent, &stamp)? != confirmed {
            return Err(invalid(
                "확인한 파일과 현재 파일이 다릅니다. 다시 확인해주세요.",
            ));
        }
        let original: Option<String> = db.query_row(
            "SELECT original_path FROM files WHERE id=?",
            [file_id],
            |row| row.get(0),
        )?;
        let source_key = paths::key(Path::new(&entry.path));
        let original_key = original
            .as_deref()
            .map(Path::new)
            .map(paths::key)
            .unwrap_or_else(|| source_key.clone());
        let nonce: String =
            db.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
        let sha = transfer::hash(&mut file)?;
        db.execute(
            "INSERT INTO new_archive_deletions(file_id,source_path,source_key,original_key,root_path,parent_stamp,source_stamp,fingerprint,nonce,sha256)
             VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![file_id, entry.path, source_key, original_key, entry.root_path, parent, stamp, confirmed, nonce, sha],
        )?;
        let deletion = Deletion::find(&db, file_id)?
            .ok_or_else(|| invalid("삭제 확인 기록을 찾지 못했습니다."))?;
        let path = Path::new(&entry.path);
        let stage = deletion.stage_path()?;
        if paths::handle_identity(&file)?.stamp != stamp {
            return Err(invalid(
                "삭제 직전에 파일이 변경되었습니다. 현재 파일을 보존했습니다.",
            ));
        }
        transfer::publish(&file, path, &stage)?;
        let staged_stamp = paths::handle_identity(&file)?.stamp;
        finish_staged(
            &self.catalog.database,
            &mut db,
            &deletion,
            &stage,
            file,
            &staged_stamp,
        )?;
        receipt(&db)
    }

    pub fn reconcile_new_archive_deletions(&self) -> Result<(), LibraryError> {
        if !has_pending(&self.catalog.database.read()?)? {
            return Ok(());
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let ids = db
            .prepare("SELECT file_id FROM new_archive_deletions WHERE completed_at IS NULL")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut first_error = None;
        for id in ids {
            if let Some(deletion) = Deletion::find(&db, &id)?
                && let Err(error) = resume(&self.catalog.database, &mut db, &deletion)
            {
                first_error.get_or_insert_with(|| {
                    invalid(&format!(
                        "중단된 삭제를 완료하지 못했습니다. 경로 {}. {error}",
                        deletion.source_path
                    ))
                });
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}
