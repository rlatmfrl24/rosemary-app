use super::{StoredArchiveAction, TRASH_DIRECTORY, is_quarantine_path};
use crate::{
    ArchiveDeletionReceipt, CatalogEntry, CatalogError, Library, LibraryError, NewArchiveDeletion,
    archive_delete::windows::{
        check_file_id, check_retention, checked_file, exists, fingerprint, protected_parent,
    },
    curation_index, mutation, paths, thumbnail_cache, transfer,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    mem::size_of,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_DESCRIPTOR,
        FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileIdType, GetVolumeInformationByHandleW, OpenFileById,
    },
};

const KEEP_SECONDS: i64 = 30 * 24 * 60 * 60;

fn invalid(message: &str) -> LibraryError {
    LibraryError::Invalid(message.into())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn revision(db: &Connection) -> Result<i64, LibraryError> {
    Ok(
        db.query_row("SELECT revision FROM catalog_meta WHERE id=1", [], |row| {
            row.get(0)
        })?,
    )
}

fn receipt(
    db: &Connection,
    previous_revision: i64,
) -> Result<ArchiveDeletionReceipt, LibraryError> {
    Ok(ArchiveDeletionReceipt {
        previous_revision,
        revision: revision(db)?,
    })
}

fn active_entry(
    db: &Connection,
    id: &str,
    quick: bool,
    confirmed_batch_purge: bool,
) -> Result<CatalogEntry, LibraryError> {
    let entry = crate::query::detail_from(db, id)?;
    if !matches!(
        entry.collection.as_str(),
        "store" | "favorite" | "favorite-artist"
    ) && !(quick
        && entry.collection == "new"
        && (entry.review_decision == "unreviewed" || confirmed_batch_purge))
        || entry.file_state != "available"
        || !paths::is_archive(Path::new(&entry.path))
        || is_quarantine_path(Path::new(&entry.path))
    {
        return Err(invalid(
            "등록된 경로에서 열 수 있는 보관 장서만 정리할 수 있습니다.",
        ));
    }
    check_retention(db, id, Path::new(&entry.path))?;
    let deleting: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM new_archive_deletions WHERE file_id=? AND completed_at IS NULL)", [id], |row| row.get(0))?;
    if deleting {
        return Err(invalid("신작 삭제 작업이 진행 중입니다."));
    }
    Ok(entry)
}

fn confirmation(
    db: &Connection,
    entry: &CatalogEntry,
    parent: &str,
    stamp: &str,
    scope: &str,
    operation: &str,
    action: StoredArchiveAction,
) -> Result<String, LibraryError> {
    let signature = fingerprint(db, entry, parent, stamp)?;
    let action = match action {
        StoredArchiveAction::Trash => "trash",
        StoredArchiveAction::Purge => "purge",
    };
    let mut hash = Sha256::new();
    for value in [signature.as_str(), scope, operation, action] {
        hash.update((value.len() as u64).to_le_bytes());
        hash.update(value.as_bytes());
    }
    Ok(format!("{:x}", hash.finalize()))
}

struct Record {
    id: String,
    operation: String,
    original: PathBuf,
    root: PathBuf,
    original_parent: String,
    trash_parent: String,
    stamp: String,
    sha: String,
    confirmed: String,
    phase: String,
    delete_now: bool,
    staged: Option<String>,
    paused: bool,
    removal_started: bool,
}

impl Record {
    fn find(db: &Connection, id: &str) -> Result<Option<Self>, LibraryError> {
        Ok(db.query_row(
            "SELECT file_id,operation_id,original_path,root_path,original_parent_stamp,trash_parent_stamp,
                    original_stamp,sha256,confirmation,phase,delete_now,staged_stamp,paused,removal_started
             FROM stored_archive_trash WHERE file_id=?",
            [id],
            |row| Ok(Self {
                id: row.get(0)?, operation: row.get(1)?,
                original: PathBuf::from(row.get::<_, String>(2)?), root: PathBuf::from(row.get::<_, String>(3)?),
                original_parent: row.get(4)?, trash_parent: row.get(5)?, stamp: row.get(6)?, sha: row.get(7)?,
                confirmed: row.get(8)?, phase: row.get(9)?, delete_now: row.get(10)?,
                staged: row.get(11)?, paused: row.get(12)?, removal_started: row.get(13)?,
            }),
        ).optional()?)
    }

    fn stage(&self) -> Result<PathBuf, LibraryError> {
        if self.operation.len() != 32 || !self.operation.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("휴지통 저장 경로를 확인할 수 없습니다."));
        }
        Ok(self
            .root
            .join(TRASH_DIRECTORY)
            .join(format!("{}.trash", self.operation)))
    }

    fn guard_original(&self) -> Result<transfer::Directories, LibraryError> {
        let (guard, stamp) = protected_parent(&self.root, &self.original)?;
        if stamp != self.original_parent {
            return Err(invalid(
                "원래 파일의 폴더가 변경되었습니다. 파일을 보존했습니다.",
            ));
        }
        Ok(guard)
    }

    fn guard_stage(&self, stage: &Path) -> Result<transfer::Directories, LibraryError> {
        let (guard, stamp) = protected_parent(&self.root, stage)?;
        if stamp != self.trash_parent {
            return Err(invalid(
                "휴지통 폴더가 변경되었습니다. 파일을 보존했습니다.",
            ));
        }
        Ok(guard)
    }

    fn binding(&self, db: &Connection, state: &str) -> Result<CatalogEntry, LibraryError> {
        let entry = crate::query::detail_from(db, &self.id)?;
        if Path::new(&entry.path) != self.original
            || entry.root_path.as_deref().map(Path::new) != Some(self.root.as_path())
            || entry.native_stamp.as_deref() != Some(&self.stamp)
            || entry.file_state != state
            || !matches!(
                entry.collection.as_str(),
                "store" | "favorite" | "favorite-artist" | "new"
            )
            || !paths::is_archive(&self.original)
            || is_quarantine_path(&self.original)
        {
            return Err(invalid(
                "휴지통의 장서 연결이 변경되었습니다. 파일을 보존했습니다.",
            ));
        }
        check_retention(db, &self.id, &self.original)?;
        Ok(entry)
    }

    fn verified(
        &self,
        path: &Path,
        expected: Option<&str>,
        remove: bool,
    ) -> Result<File, LibraryError> {
        if !exists(path)? {
            return Err(invalid(
                "작업 중인 파일의 위치를 확인할 수 없습니다. 휴지통 기록을 보존했습니다.",
            ));
        }
        paths::checked_path(&self.root, path)?;
        let mut file = transfer::locked_file(path, remove)?;
        let stamp = paths::handle_identity(&file)?.stamp;
        let matches = expected.map_or_else(
            || {
                stamp
                    .rsplit_once(':')
                    .zip(self.stamp.rsplit_once(':'))
                    .is_some_and(|(a, b)| a.0 == b.0)
            },
            |expected| stamp == expected,
        );
        if !matches
            || file.metadata()?.permissions().readonly()
            || transfer::hash(&mut file)? != self.sha
        {
            return Err(invalid(
                "이동 전후 파일 정보가 다릅니다. 현재 파일을 보존했습니다.",
            ));
        }
        Ok(file)
    }

    fn staged_stamp(&self) -> Result<&str, LibraryError> {
        self.staged
            .as_deref()
            .ok_or_else(|| invalid("이동이 확인된 휴지통 파일을 찾을 수 없습니다."))
    }

    fn held(
        &self,
        db: &Connection,
        remove: bool,
    ) -> Result<(PathBuf, transfer::Directories, File), LibraryError> {
        self.binding(db, "trashed")?;
        let stage = self.stage()?;
        let guard = self.guard_stage(&stage)?;
        let file = self.verified(&stage, Some(self.staged_stamp()?), remove)?;
        Ok((stage, guard, file))
    }

    fn may_confirm_purge(&self) -> bool {
        matches!(self.phase.as_str(), "held" | "purging")
            || (self.phase == "restoring" && self.paused && self.staged.is_some())
    }
}

fn verify_interrupted_removal(record: &Record, stage: &Path) -> Result<(), LibraryError> {
    if !record.removal_started || record.phase != "purging" {
        return Err(invalid(
            "휴지통 파일이 사라졌습니다. 파일 위치를 확인해주세요.",
        ));
    }
    let mut stamp = record.staged_stamp()?.split(':');
    let serial = stamp.next().and_then(|part| part.parse::<u32>().ok());
    let id = stamp
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .ok_or_else(|| invalid("삭제한 파일의 식별 정보를 확인할 수 없습니다."))?;
    let sharing = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let parent = stage.parent().ok_or(CatalogError::InvalidPath)?;
    let local = std::fs::canonicalize(parent)?;
    if !matches!(
        local.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    ) {
        return Err(invalid("휴지통의 삭제 완료를 확인할 수 없는 볼륨입니다."));
    }
    let folder = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(sharing)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(parent)?;
    let mut name = [0u16; 16];
    let mut found_serial = 0;
    // The protected directory handle identifies the volume even if the tracked file was moved.
    let known_volume = unsafe {
        GetVolumeInformationByHandleW(
            folder.as_raw_handle(),
            null_mut(),
            0,
            &mut found_serial,
            null_mut(),
            null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if known_volume == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let filesystem = name.split(|digit| *digit == 0).next().unwrap_or(&[]);
    if Some(found_serial) != serial || !filesystem.iter().copied().eq("NTFS".encode_utf16()) {
        return Err(invalid(
            "휴지통에서 삭제한 파일을 현재 볼륨에서 확인할 수 없습니다.",
        ));
    }
    let descriptor = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
    };
    // A read-only lookup detects external renames without acting on the located file.
    let handle = unsafe {
        OpenFileById(
            folder.as_raw_handle(),
            &descriptor,
            0,
            sharing,
            std::ptr::null(),
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = std::io::Error::last_os_error();
        // NTFS can reject a retired file reference as an invalid parameter.
        // This only follows a checked local volume and a persisted removal intent.
        return if error.raw_os_error().is_some_and(|code| {
            matches!(code as u32, ERROR_FILE_NOT_FOUND | ERROR_INVALID_PARAMETER)
        }) {
            Ok(())
        } else {
            Err(error.into())
        };
    }
    // OpenFileById returned an owned handle, so Rust must close it on every successful lookup.
    let _located = unsafe { OwnedHandle::from_raw_handle(handle) };
    Err(invalid(
        "휴지통 파일이 다른 위치에 남아 있습니다. 현재 파일을 보존했습니다.",
    ))
}

fn mark_failure(
    db: &mut Connection,
    record: &Record,
    error: &LibraryError,
) -> Result<(), LibraryError> {
    let paused = record.paused
        || matches!(
            error,
            LibraryError::Invalid(_) | LibraryError::Catalog(CatalogError::InvalidInput(_))
        );
    let problem = error.to_string();
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute("UPDATE stored_archive_trash SET paused=?1,problem=?2 WHERE operation_id=?3 AND (paused<>?1 OR problem IS NOT ?2)",
        params![paused, problem, record.operation])? != 0 {
        curation_index::bump_without_metadata_change(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

fn moved(db: &mut Connection, record: &Record, file: &File) -> Result<(), LibraryError> {
    record.binding(db, "available")?;
    let stamp = paths::handle_identity(file)?.stamp;
    if !transfer::same_node(&stamp, &record.stamp) {
        return Err(invalid("휴지통에 옮긴 파일의 식별자가 다릅니다."));
    }
    let moved = now();
    let phase = if record.delete_now { "purging" } else { "held" };
    let expiry = (!record.delete_now).then_some(moved + KEEP_SECONDS);
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute("UPDATE stored_archive_trash SET phase=?,staged_stamp=?,moved_at=?,expires_at=?,paused=CASE WHEN delete_now=1 THEN paused ELSE 0 END,problem=NULL WHERE operation_id=?",
        params![phase, stamp, moved, expiry, record.operation])?;
    tx.execute(
        "UPDATE files SET file_state='trashed' WHERE id=?",
        [&record.id],
    )?;
    // The physical trash receipt and the staged review result share this commit.
    tx.execute(
        "UPDATE staged_review_results SET status='completed',error=NULL WHERE trash_operation_id=? AND status IN ('pending','failed')",
        [&record.operation],
    )?;
    curation_index::bump(&tx)?;
    tx.commit()?;
    Ok(())
}

fn purge(
    library: &Library,
    db: &mut Connection,
    record: &Record,
    receipt_token: &str,
) -> Result<(), LibraryError> {
    record.binding(db, "trashed")?;
    let stage = record.stage()?;
    let _guard = record.guard_stage(&stage)?;
    if exists(&stage)? {
        let file = record.verified(&stage, Some(record.staged_stamp()?), true)?;
        db.execute(
            "UPDATE stored_archive_trash SET phase='purging',removal_started=1,confirmation=?,problem=NULL WHERE operation_id=?",
            params![receipt_token, record.operation],
        )?;
        transfer::remove(file, &stage)?;
        if exists(&stage)? {
            return Err(invalid("휴지통 파일 제거를 확인하지 못했습니다."));
        }
    } else {
        verify_interrupted_removal(record, &stage)?;
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE files SET file_state='deleted' WHERE id=?",
        [&record.id],
    )?;
    tx.execute(
        "UPDATE stored_archive_trash SET phase='purged',paused=0,problem=NULL WHERE operation_id=?",
        [&record.operation],
    )?;
    tx.execute("UPDATE intake_items SET state='excluded',reason='보관 장서의 파일을 영구삭제했습니다.' WHERE file_id=? AND state='ready'", [&record.id])?;
    curation_index::bump(&tx)?;
    tx.commit()?;
    thumbnail_cache::remove(&library.catalog.database, &record.id);
    Ok(())
}

fn finish_restore(db: &mut Connection, record: &Record) -> Result<(), LibraryError> {
    record.binding(db, "trashed")?;
    let stage = record.stage()?;
    let _parent = record.guard_original()?;
    let _trash = record.guard_stage(&stage)?;
    let file = if exists(&stage)? {
        if exists(&record.original)? {
            return Err(invalid(
                "원래 경로에 다른 파일이 있습니다. 휴지통 파일을 보존했습니다.",
            ));
        }
        let file = record.verified(&stage, record.staged.as_deref(), true)?;
        transfer::publish(&file, &stage, &record.original)?;
        file
    } else {
        // A completed rename has the same file node, size, write time and archive bytes.
        record.verified(&record.original, None, false)?
    };
    let identity = paths::handle_identity(&file)?;
    if exists(&stage)? {
        return Err(invalid(
            "휴지통에 원본 파일이 남아 있어 복원을 확인할 수 없습니다.",
        ));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute("UPDATE files SET file_state='available',native_stamp=?,file_size=?,modified_ns=? WHERE id=?",
        params![identity.stamp, identity.size, identity.modified, record.id])?;
    tx.execute("UPDATE stored_archive_trash SET phase='restored',paused=0,problem=NULL WHERE operation_id=?", [&record.operation])?;
    curation_index::bump(&tx)?;
    tx.commit()?;
    Ok(())
}

fn resume_move(db: &mut Connection, record: &Record) -> Result<(), LibraryError> {
    record.binding(db, "available")?;
    let stage = record.stage()?;
    let _parent = record.guard_original()?;
    let _trash = record.guard_stage(&stage)?;
    let file = if exists(&stage)? {
        if exists(&record.original)?
            && paths::identity(&record.original)
                .is_ok_and(|id| transfer::same_node(&id.stamp, &record.stamp))
        {
            return Err(invalid(
                "원래 파일과 휴지통 파일이 함께 있습니다. 두 위치를 보존했습니다.",
            ));
        }
        record.verified(&stage, None, false)?
    } else {
        let file = record.verified(&record.original, Some(&record.stamp), true)?;
        transfer::publish(&file, &record.original, &stage)?;
        file
    };
    moved(db, record, &file)
}

impl Library {
    pub(crate) fn stop_unmoved_quick_trash(
        &self,
        db: &Connection,
        file_id: &str,
        token: &str,
    ) -> Result<(), LibraryError> {
        let Some(record) = Record::find(db, file_id)? else {
            return Ok(());
        };
        if record.phase == "restored" {
            return Ok(());
        }
        if record.phase != "moving" || record.confirmed != token {
            return Err(invalid(
                "휴지통 이동을 먼저 확인한 뒤 장서에서 복원해주세요.",
            ));
        }
        let staged = record.stage()?;
        let _stage_guard = record.guard_stage(&staged)?;
        let _original_guard = record.guard_original()?;
        record.binding(db, "available")?;
        let _original = record.verified(&record.original, Some(&record.stamp), false)?;
        if exists(&staged)? {
            return Err(invalid(
                "이미 이동한 파일이 있습니다. 작업을 이어서 파일을 확인해주세요.",
            ));
        }
        db.execute("UPDATE stored_archive_trash SET phase='restored',paused=0,problem=NULL WHERE operation_id=?",
            [&record.operation])?;
        Ok(())
    }

    pub fn prepare_stored_archive(
        &self,
        file_id: &str,
        action: StoredArchiveAction,
    ) -> Result<NewArchiveDeletion, LibraryError> {
        check_file_id(file_id)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        self.prepare_trash_locked(file_id, action, false)
    }
    pub(crate) fn prepare_trash_locked(
        &self,
        file_id: &str,
        action: StoredArchiveAction,
        quick: bool,
    ) -> Result<NewArchiveDeletion, LibraryError> {
        let db = self.catalog.database.read()?;
        if !quick {
            crate::quick_curation::available_for_other_work(&db, file_id)?;
        }
        let existing = Record::find(&db, file_id)?;
        let (entry, fingerprint) = match existing.as_ref() {
            Some(record) if record.may_confirm_purge() && action == StoredArchiveAction::Purge => {
                let (stage, _guard, file) = record.held(&db, false)?;
                let entry = record.binding(&db, "trashed")?;
                let stamp = paths::handle_identity(&file)?.stamp;
                let token = confirmation(
                    &db,
                    &entry,
                    &record.trash_parent,
                    &stamp,
                    "held",
                    &record.operation,
                    action,
                )?;
                debug_assert!(stage.starts_with(&record.root));
                (entry, token)
            }
            Some(record) if record.phase != "restored" => {
                return Err(invalid("휴지통에서 이 작품의 작업 상태를 확인해주세요."));
            }
            previous => {
                let entry = active_entry(
                    &db,
                    file_id,
                    quick,
                    quick && action == StoredArchiveAction::Purge,
                )?;
                let (_guard, _file, stamp, parent) = checked_file(&db, &entry, false)?;
                let prior = previous.map(|row| row.operation.as_str()).unwrap_or("");
                let token = confirmation(
                    &db,
                    &entry,
                    &parent,
                    &stamp,
                    if quick { "quick" } else { "active" },
                    prior,
                    action,
                )?;
                (entry, token)
            }
        };
        Ok(NewArchiveDeletion {
            file_id: entry.item.file_id,
            title: entry.item.title,
            path: entry.path,
            fingerprint,
        })
    }

    pub fn apply_stored_archive(
        &self,
        file_id: &str,
        action: StoredArchiveAction,
        confirmed: &str,
    ) -> Result<ArchiveDeletionReceipt, LibraryError> {
        check_file_id(file_id)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        self.apply_trash_locked(file_id, action, confirmed, None)
    }

    pub(crate) fn apply_trash_locked(
        &self,
        file_id: &str,
        action: StoredArchiveAction,
        confirmed: &str,
        quick_sha: Option<&str>,
    ) -> Result<ArchiveDeletionReceipt, LibraryError> {
        self.apply_planned_trash_locked(file_id, action, confirmed, quick_sha, None)
    }

    pub(crate) fn apply_planned_trash_locked(
        &self,
        file_id: &str,
        action: StoredArchiveAction,
        confirmed: &str,
        quick_sha: Option<&str>,
        planned_operation: Option<&str>,
    ) -> Result<ArchiveDeletionReceipt, LibraryError> {
        if confirmed.len() != 64 || !confirmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("파일 삭제 확인 정보를 다시 받아주세요."));
        }
        let mut db = self.catalog.database.write()?;
        let quick = quick_sha.is_some();
        if !quick {
            crate::quick_curation::available_for_other_work(&db, file_id)?;
        }
        let previous = revision(&db)?;
        let existing = Record::find(&db, file_id)?;
        let immediate = action == StoredArchiveAction::Purge;
        if let Some(record) = &existing {
            if (!record.paused
                || quick && (record.phase == "moving" || immediate && record.phase == "purging"))
                && planned_operation.is_none_or(|id| id == record.operation)
                && record.confirmed == confirmed
            {
                match (record.phase.as_str(), immediate, record.delete_now) {
                    ("held", false, false) => {
                        if let Some(expected) = quick_sha {
                            if record.sha != expected {
                                return Err(invalid(
                                    "휴지통에 기록된 파일과 승인한 파일이 다릅니다.",
                                ));
                            }
                            record.held(&db, false)?;
                        }
                        return receipt(&db, previous);
                    }
                    ("purged", true, _) => return receipt(&db, previous),
                    ("moving", _, mode) if mode == immediate => {
                        if let Err(error) = resume_move(&mut db, record) {
                            mark_failure(&mut db, record, &error)?;
                            return Err(error);
                        }
                        if immediate {
                            let record = Record::find(&db, file_id)?
                                .ok_or_else(|| invalid("휴지통 작업 기록이 없습니다."))?;
                            purge(self, &mut db, &record, confirmed)?;
                        }
                        return receipt(&db, previous);
                    }
                    ("purging", true, _) => {
                        purge(self, &mut db, record, confirmed)?;
                        return receipt(&db, previous);
                    }
                    _ => {}
                }
            }
            if record.may_confirm_purge() && immediate {
                let (_stage, _guard, file) = record.held(&db, false)?;
                let entry = record.binding(&db, "trashed")?;
                let stamp = paths::handle_identity(&file)?.stamp;
                if confirmation(
                    &db,
                    &entry,
                    &record.trash_parent,
                    &stamp,
                    "held",
                    &record.operation,
                    action,
                )? != confirmed
                {
                    return Err(invalid(
                        "휴지통 파일이 확인 당시와 다릅니다. 다시 확인해주세요.",
                    ));
                }
                drop(file);
                purge(self, &mut db, record, confirmed)?;
                return receipt(&db, previous);
            }
            if record.phase != "restored" {
                return Err(invalid("휴지통에서 이 작품의 작업 상태를 확인해주세요."));
            }
        }
        let entry = active_entry(&db, file_id, quick, quick && immediate)?;
        let (_original_guard, mut file, stamp, parent) = checked_file(&db, &entry, true)?;
        let prior = existing
            .as_ref()
            .map(|row| row.operation.as_str())
            .unwrap_or("");
        if confirmation(
            &db,
            &entry,
            &parent,
            &stamp,
            if quick { "quick" } else { "active" },
            prior,
            action,
        )? != confirmed
        {
            return Err(invalid(
                "확인한 파일과 현재 파일이 다릅니다. 다시 확인해주세요.",
            ));
        }
        let original = Path::new(&entry.path);
        let root = Path::new(
            entry
                .root_path
                .as_deref()
                .ok_or_else(|| invalid("등록된 관리 경로가 없습니다."))?,
        );
        let directory = root.join(TRASH_DIRECTORY);
        let _trash_guard = transfer::directories(&directory, true)?;
        let trash_parent = transfer::directory_stamp(&directory)?;
        let operation = match planned_operation {
            Some(id) if id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
                id.to_owned()
            }
            Some(_) => return Err(invalid("휴지통 작업 식별자가 올바르지 않습니다.")),
            None => db.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?,
        };
        let stage = directory.join(format!("{operation}.trash"));
        let _within_root = protected_parent(root, &stage)?;
        if exists(&stage)? {
            return Err(invalid("휴지통 저장 위치가 이미 사용 중입니다."));
        }
        let original_key = paths::key(original);
        let former: Option<String> = db.query_row(
            "SELECT original_path FROM files WHERE id=?",
            [file_id],
            |row| row.get(0),
        )?;
        let former_key = former
            .as_deref()
            .map(Path::new)
            .map(paths::key)
            .unwrap_or_else(|| original_key.clone());
        let sha = transfer::hash(&mut file)?;
        if quick_sha.is_some_and(|expected| expected != sha) {
            return Err(invalid(
                "비교한 압축 파일과 내용이 다릅니다. 파일을 보존했습니다.",
            ));
        }
        db.execute(
            "INSERT OR REPLACE INTO stored_archive_trash(file_id,operation_id,original_path,original_key,former_key,
                 root_path,original_parent_stamp,trash_parent_stamp,original_stamp,sha256,confirmation,phase,delete_now,paused)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,'moving',?,?)",
            params![file_id, operation, entry.path, original_key, former_key, entry.root_path, parent, trash_parent, stamp, sha, confirmed, immediate,(quick && immediate) || planned_operation.is_some()],
        )?;
        let record =
            Record::find(&db, file_id)?.ok_or_else(|| invalid("휴지통 작업 기록이 없습니다."))?;
        if paths::handle_identity(&file)?.stamp != stamp {
            return Err(invalid(
                "이동 직전에 파일이 변경되었습니다. 파일을 보존했습니다.",
            ));
        }
        transfer::publish(&file, original, &stage)?;
        moved(&mut db, &record, &file)?;
        drop(file);
        if immediate {
            let record = Record::find(&db, file_id)?
                .ok_or_else(|| invalid("휴지통 작업 기록이 없습니다."))?;
            purge(self, &mut db, &record, confirmed)?;
        }
        receipt(&db, previous)
    }

    pub fn restore_stored_archive(
        &self,
        file_id: &str,
        operation_id: &str,
    ) -> Result<ArchiveDeletionReceipt, LibraryError> {
        check_file_id(file_id)?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        crate::quick_curation::available_for_other_work(&db, file_id)?;
        let previous = revision(&db)?;
        let record = Record::find(&db, file_id)?
            .filter(|row| row.operation == operation_id)
            .ok_or_else(|| invalid("현재 항목의 휴지통 기록을 찾을 수 없습니다."))?;
        if record.phase == "restored" {
            return receipt(&db, previous);
        }
        if !matches!(
            record.phase.as_str(),
            "held" | "restoring" | "moving" | "purging"
        ) {
            return Err(invalid("이동이 확인된 휴지통 파일을 복원할 수 있습니다."));
        }
        let verify = || -> Result<(), LibraryError> {
            match record.phase.as_str() {
                "restoring" => {}
                "moving" => {
                    let state: String = db.query_row(
                        "SELECT file_state FROM files WHERE id=?",
                        [file_id],
                        |row| row.get(0),
                    )?;
                    let binding = if state == "available" {
                        "available"
                    } else {
                        "trashed"
                    };
                    record.binding(&db, binding)?;
                    let stage = record.stage()?;
                    let _origin = record.guard_original()?;
                    let _stage = record.guard_stage(&stage)?;
                    if exists(&stage)? {
                        record.verified(&stage, None, false)?;
                    } else {
                        record.verified(&record.original, Some(&record.stamp), false)?;
                    }
                }
                _ => {
                    // Missing staged files cannot be mistaken for interrupted restores.
                    record.held(&db, false)?;
                }
            }
            Ok(())
        };
        if let Err(error) = verify() {
            mark_failure(&mut db, &record, &error)?;
            return Err(error);
        }
        if record.phase != "restoring" {
            // Verify the staged file exists before recording a restore intent.
            // An interrupted move can also be cancelled at its verified original path.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "UPDATE stored_archive_trash SET phase='restoring',delete_now=0,removal_started=0,paused=0 WHERE operation_id=?",
                [&record.operation],
            )?;
            if tx.execute(
                "UPDATE files SET file_state='trashed' WHERE id=? AND file_state='available'",
                [file_id],
            )? != 0
            {
                curation_index::bump(&tx)?;
            }
            tx.commit()?;
        }
        if let Err(error) = finish_restore(&mut db, &record) {
            mark_failure(&mut db, &record, &error)?;
            return Err(error);
        }
        receipt(&db, previous)
    }

    pub fn maintain_stored_trash(&self) -> Result<u32, LibraryError> {
        let due = "paused=0 AND NOT EXISTS(SELECT 1 FROM quick_curation_file_locks q WHERE q.file_id=stored_archive_trash.file_id)
                   AND (phase IN ('moving','restoring','purging') OR (phase='held' AND expires_at<=?))";
        let db = self.catalog.database.read()?;
        let ids = db
            .prepare(&format!(
                "SELECT file_id FROM stored_archive_trash WHERE {due} ORDER BY moved_at,file_id"
            ))?
            .query_map([now()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(db);
        let mut changed = 0;
        for id in ids {
            let _lock = mutation::lock(&self.catalog.database)?;
            let mut db = self.catalog.database.write()?;
            let before = revision(&db)?;
            let is_due: bool = db.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM stored_archive_trash WHERE file_id=? AND {due})"
                ),
                params![id, now()],
                |row| row.get(0),
            )?;
            if !is_due {
                continue;
            }
            let Some(record) = Record::find(&db, &id)? else {
                continue;
            };
            let result = match record.phase.as_str() {
                "moving" => resume_move(&mut db, &record).and_then(|()| {
                    if record.delete_now {
                        let staged = Record::find(&db, &id)?
                            .ok_or_else(|| invalid("휴지통 작업 기록이 없습니다."))?;
                        purge(self, &mut db, &staged, &staged.confirmed)
                    } else {
                        Ok(())
                    }
                }),
                "restoring" => finish_restore(&mut db, &record),
                "held" | "purging" => purge(self, &mut db, &record, &record.confirmed),
                _ => Ok(()),
            };
            if let Err(error) = result {
                mark_failure(&mut db, &record, &error)?;
            }
            changed += u32::from(revision(&db)? != before);
        }
        Ok(changed)
    }
}
