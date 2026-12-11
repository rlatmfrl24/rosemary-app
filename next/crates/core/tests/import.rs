use rosemary_core::{Catalog, CatalogQuery};
use rusqlite::{Connection, params};
use serde_json::json;
use std::{fs, path::Path};
use tempfile::tempdir;
mod common;

fn profile(root: &Path) -> Connection {
    fs::create_dir_all(root.join("books")).unwrap();
    fs::write(root.join("settings.json"),json!({"storePath":root.join("books"),"keepPath":root.join("books"),"favoriteArtistPath":root.join("books")}).to_string()).unwrap();
    let db = Connection::open(root.join("crawler.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE managed_library_files(path_key TEXT PRIMARY KEY,path TEXT,stamp TEXT,record_json TEXT,source_json TEXT,observed_at TEXT,moved_to TEXT,removed_at TEXT); CREATE TABLE managed_library_moves(id INTEGER PRIMARY KEY,source_path TEXT,target_path TEXT,action TEXT,completed_at TEXT); CREATE TABLE managed_library_file_reviews(path_key TEXT PRIMARY KEY,path TEXT,stamp TEXT,decision_json TEXT,reviewed_at TEXT);").unwrap();
    db
}
fn insert(db: &Connection, root: &Path, n: i64, role: &str, provider: Option<&str>) {
    let p = root.join(format!("books/{n}.zip"));
    fs::write(&p, b"test archive").unwrap();
    let source=provider.map(|kind|json!({"galleryId":"123","sourceKind":kind,"title":"原題","titleJapanese":"日本語","tags":[{"namespace":"artist","value":"작가 가나다","position":0},{"namespace":"language","value":"korean","position":1}]}).to_string());
    let stamp = common::stamp(&p);
    db.execute("INSERT INTO managed_library_files VALUES(?1,?1,?4,?2,?3,'2026',NULL,NULL)",params![p.to_string_lossy(),json!({"path":p,"role":role,"local":{"title":format!("책 {n}"),"artist":"로컬 작가"},"retained":n==1,"sourceState":"unlinked"}).to_string(),source,stamp]).unwrap();
}
#[test]
fn imports_all_roles_and_missing_metadata() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    for (i, role) in ["store", "new", "favorite", "favorite-artist"]
        .iter()
        .enumerate()
    {
        insert(
            &db,
            &legacy,
            i as i64,
            role,
            if i == 0 {
                Some("hitomi-catalog")
            } else if i == 1 {
                Some("ehentai-api")
            } else {
                None
            },
        );
    }
    let c = Catalog::open(dir.path().join("new/catalog.sqlite")).unwrap();
    let preview = c.prepare_legacy_import(&legacy).unwrap();
    assert_eq!(preview.total, 4);
    assert_eq!(c.overview().unwrap().files, 0);
    let report = c.apply_legacy_import(&preview.import_id).unwrap();
    assert_eq!(report.added, 4);
    for role in ["store", "new", "favorite", "favorite-artist"] {
        assert_eq!(
            c.query(&CatalogQuery {
                collection: role.into(),
                ..Default::default()
            })
            .unwrap()
            .total,
            1
        );
    }
    assert_eq!(c.overview().unwrap().source_galleries, 2);
    assert!(
        c.query(&CatalogQuery::default())
            .unwrap()
            .items
            .iter()
            .all(|i| i.file_state == "available")
    );
    let d = c
        .detail(&c.query(&CatalogQuery::default()).unwrap().items[0].file_id)
        .unwrap();
    assert!(!d.path.is_empty());
    assert_eq!(
        c.query(&CatalogQuery {
            text: "작가 가나다".into(),
            ..Default::default()
        })
        .unwrap()
        .total,
        2
    );
}

#[cfg(windows)]
#[test]
fn stored_trash_moves_restores_and_expires_only_verified_archives() {
    use rosemary_core::{Library, StoredArchiveAction as Action};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "store", None);
    insert(&source, &legacy, 2, "new", None);
    insert(&source, &legacy, 3, "favorite", None);
    let catalog_path = dir.path().join("next/catalog.sqlite");
    let catalog = Catalog::open(&catalog_path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let entries = catalog.query(&CatalogQuery::default()).unwrap().items;
    let (id, new, other) = (
        &entries[0].file_id,
        &entries[1].file_id,
        &entries[2].file_id,
    );
    let library = Library::new(catalog.clone());
    let original = legacy.join("books/1.zip");
    let db = Connection::open(catalog_path).unwrap();
    assert!(library.prepare_stored_archive(new, Action::Trash).is_err());
    let confirmation = library.prepare_stored_archive(id, Action::Trash).unwrap();
    assert!(
        library
            .apply_stored_archive(id, Action::Purge, &confirmation.fingerprint)
            .is_err()
    );
    let receipt = library
        .apply_stored_archive(id, Action::Trash, &confirmation.fingerprint)
        .unwrap();
    assert_eq!(receipt.previous_revision + 1, receipt.revision);
    assert!(!original.exists());
    let row = library.stored_trash_page(0).unwrap().items.pop().unwrap();
    assert_eq!(row.file_id, *id);
    assert_eq!(
        row.expires_at.unwrap() - row.moved_at.unwrap(),
        30 * 24 * 60 * 60
    );
    assert_eq!(catalog.query(&CatalogQuery::default()).unwrap().total, 2);
    assert_eq!(catalog.detail(id).unwrap().file_state, "trashed");
    assert!(library.open_file(id).is_err());
    assert_eq!(library.maintain_stored_trash().unwrap(), 0);
    fs::write(&original, b"replacement").unwrap();
    assert!(
        library
            .restore_stored_archive(id, &row.operation_id)
            .is_err()
    );
    db.execute(
        "UPDATE stored_archive_trash SET expires_at=0 WHERE file_id=?",
        [id],
    )
    .unwrap();
    assert_eq!(library.maintain_stored_trash().unwrap(), 0);
    assert_eq!(fs::read(&original).unwrap(), b"replacement");
    fs::remove_file(&original).unwrap();
    library
        .restore_stored_archive(id, &row.operation_id)
        .unwrap();
    assert_eq!(fs::read(&original).unwrap(), b"test archive");
    assert_eq!(catalog.detail(id).unwrap().file_state, "available");
    let confirmation = library.prepare_stored_archive(id, Action::Trash).unwrap();
    library
        .apply_stored_archive(id, Action::Trash, &confirmation.fingerprint)
        .unwrap();
    db.execute(
        "UPDATE stored_archive_trash SET expires_at=0 WHERE file_id=?",
        [id],
    )
    .unwrap();
    assert_eq!(library.maintain_stored_trash().unwrap(), 1);
    assert!(library.stored_trash_page(0).unwrap().items.is_empty());
    assert_eq!(catalog.detail(id).unwrap().file_state, "deleted");
    assert!(legacy.join("books/3.zip").is_file());
    let confirmation = library
        .prepare_stored_archive(other, Action::Purge)
        .unwrap();
    library
        .apply_stored_archive(other, Action::Purge, &confirmation.fingerprint)
        .unwrap();
    assert!(!legacy.join("books/3.zip").exists());
    assert!(legacy.join("books/2.zip").exists());
}

#[cfg(windows)]
#[test]
fn interrupted_purge_checks_file_identity_before_recording_completion() {
    use rosemary_core::{Library, StoredArchiveAction as Action};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "store", None);
    insert(&source, &legacy, 2, "store", None);
    let path = dir.path().join("next/catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let library = Library::new(catalog.clone());
    let db = Connection::open(path).unwrap();
    let entries = catalog.query(&CatalogQuery::default()).unwrap().items;
    for entry in &entries {
        let id = &entry.file_id;
        let prepared = library.prepare_stored_archive(id, Action::Trash).unwrap();
        library
            .apply_stored_archive(id, Action::Trash, &prepared.fingerprint)
            .unwrap();
        db.execute(
            "UPDATE stored_archive_trash SET phase='purging',removal_started=1 WHERE file_id=?",
            [id],
        )
        .unwrap();
    }
    let trash = library.stored_trash_page(0).unwrap().items;
    let stage = |id| {
        let row = trash.iter().find(|row| &row.file_id == id).unwrap();
        legacy.join(format!("books/.rosemary-trash/{}.trash", row.operation_id))
    };
    let removed = &entries[0].file_id;
    let displaced = &entries[1].file_id;
    fs::remove_file(stage(removed)).unwrap();
    let moved = legacy.join("books/externally-moved.zip");
    fs::rename(stage(displaced), &moved).unwrap();
    library.maintain_stored_trash().unwrap();
    assert_eq!(
        catalog.detail(removed).unwrap().file_state,
        "deleted",
        "{:?}",
        library.stored_trash_page(0).unwrap().items
    );
    assert_eq!(catalog.detail(displaced).unwrap().file_state, "trashed");
    assert_eq!(fs::read(moved).unwrap(), b"test archive");
    assert!(library.stored_trash_page(0).unwrap().items[0].held);
}

#[cfg(windows)]
#[test]
fn backup_restore_preserves_a_live_trash_entry_newer_than_the_backup() {
    use rosemary_core::{Library, StoredArchiveAction as Action};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "store", None);
    let catalog = Catalog::open(dir.path().join("next/catalog.sqlite")).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let library = Library::new(catalog.clone());
    let backup = library.create_backup().unwrap();
    insert(&source, &legacy, 2, "favorite", None);
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let id = catalog.query(&CatalogQuery::default()).unwrap().items[1]
        .file_id
        .clone();
    catalog.set_favorite(&id, true).unwrap();
    library
        .save_stored_review(&id, &rosemary_core::ReviewDecision::Discard)
        .unwrap();
    let confirmation = library.prepare_stored_archive(&id, Action::Trash).unwrap();
    library
        .apply_stored_archive(&id, Action::Trash, &confirmation.fingerprint)
        .unwrap();
    let recovery = library
        .prepare_recovery(Path::new(&backup.path), &[legacy.join("books")])
        .unwrap();
    library.apply_recovery(&recovery.id).unwrap();
    let row = library.stored_trash_page(0).unwrap().items.pop().unwrap();
    assert_eq!(row.file_id, id);
    assert!(!row.held);
    assert!(catalog.personal_state(&id).unwrap().favorite);
    assert_eq!(catalog.detail(&id).unwrap().review_decision, "discard");
    library
        .restore_stored_archive(&id, &row.operation_id)
        .unwrap();
    assert_eq!(
        fs::read(legacy.join("books/2.zip")).unwrap(),
        b"test archive"
    );
}

#[cfg(windows)]
#[test]
fn backup_only_interrupted_move_can_be_restored_without_authorizing_expiry() {
    use rosemary_core::{Library, StoredArchiveAction as Action};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "store", None);
    let live_path = dir.path().join("next/catalog.sqlite");
    let catalog = Catalog::open(&live_path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let id = catalog.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let library = Library::new(catalog.clone());
    let confirmation = library.prepare_stored_archive(&id, Action::Trash).unwrap();
    library
        .apply_stored_archive(&id, Action::Trash, &confirmation.fingerprint)
        .unwrap();
    let live = Connection::open(&live_path).unwrap();
    // The archive was renamed just before the saved transaction could record the move.
    live.execute("UPDATE stored_archive_trash SET phase='moving',staged_stamp=NULL,expires_at=NULL,moved_at=NULL,delete_now=1", []).unwrap();
    live.execute("UPDATE files SET file_state='available' WHERE id=?", [&id])
        .unwrap();
    let backup = library.create_backup().unwrap();
    live.execute("DELETE FROM stored_archive_trash", [])
        .unwrap();
    live.execute("UPDATE files SET file_state='missing' WHERE id=?", [&id])
        .unwrap();
    let recovery = library
        .prepare_recovery(Path::new(&backup.path), &[legacy.join("books")])
        .unwrap();
    library.apply_recovery(&recovery.id).unwrap();
    assert_eq!(library.maintain_stored_trash().unwrap(), 0);
    let row = library.stored_trash_page(0).unwrap().items.pop().unwrap();
    assert!(row.held);
    assert!(library.prepare_stored_archive(&id, Action::Purge).is_err());
    library
        .restore_stored_archive(&id, &row.operation_id)
        .unwrap();
    assert_eq!(
        fs::read(legacy.join("books/1.zip")).unwrap(),
        b"test archive"
    );
    assert_eq!(catalog.detail(&id).unwrap().file_state, "available");
}
#[test]
fn repeat_import_preserves_ids_and_manual_title() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "store", None);
    let path = dir.path().join("new/catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE works SET manual_title='수동 제목'", [])
        .unwrap();
    rosemary_core::Library::new(c.clone())
        .save_review(&id, &rosemary_core::ReviewDecision::Keep)
        .unwrap();
    let second = c.prepare_legacy_import(&legacy).unwrap();
    assert_eq!(c.apply_legacy_import(&second.import_id).unwrap().added, 0);
    assert_eq!(
        c.detail(&id).unwrap().manual_title.as_deref(),
        Some("수동 제목")
    );
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().added, 1);
    assert_eq!(c.detail(&id).unwrap().review_decision, "keep");
}

#[cfg(windows)]
#[test]
fn deleting_last_eligible_file_leaves_no_screening_to_resume() {
    use rosemary_core::review_screening::ScreeningOrder;
    let dir = tempdir().unwrap();
    let source_path = dir.path().join("old");
    fs::create_dir(&source_path).unwrap();
    let source = profile(&source_path);
    insert(&source, &source_path, 1, "new", None);
    insert(&source, &source_path, 2, "store", None);
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let import = catalog.prepare_legacy_import(&source_path).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let incoming = catalog.reading_queue(&Default::default()).unwrap();
    let id = &incoming.items[0].entry.file_id;
    assert_eq!(incoming.total, 1);
    assert!(!catalog.has_unfinished_review().unwrap());
    catalog.save_review_screening(vec![id.clone()], 0).unwrap();
    catalog
        .save_review_screening_position(Some(id), true, ScreeningOrder::Title)
        .unwrap();
    // A user can reopen the screening view to restore a hidden book.
    assert!(catalog.has_unfinished_review().unwrap());
    let library = rosemary_core::Library::new(catalog);
    let deletion = library.prepare_new_archive_deletion(id).unwrap();
    library
        .delete_new_archive(id, &deletion.fingerprint)
        .unwrap();
    let reopened = Catalog::open(&path).unwrap();
    assert!(!reopened.has_unfinished_review().unwrap());
    let saved = reopened.review_screening().unwrap();
    assert_eq!(saved.anchor_file_id.as_ref(), Some(id));
    assert_eq!(&saved.excluded_file_ids, std::slice::from_ref(id));
    assert!(source_path.join("books/2.zip").is_file());
}

#[cfg(windows)]
#[test]
fn deletes_only_the_confirmed_new_archive_and_preserves_its_inactive_record() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "new", Some("ehentai-api"));
    insert(&source, &legacy, 2, "new", None);
    insert(&source, &legacy, 3, "store", None);
    let catalog = Catalog::open(dir.path().join("catalog.sqlite")).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let before = catalog.query(&CatalogQuery::default()).unwrap();
    let selected = &before.items[0].file_id;
    let next = &before.items[1].file_id;
    let stored = &before.items[2].file_id;
    let library = rosemary_core::Library::new(catalog.clone());
    let intake = rosemary_core::Intake::new(catalog.clone());
    let work_queue = rosemary_core::Intake::for_work_queue(catalog.clone());
    let intake_db = Connection::open(dir.path().join("catalog.sqlite")).unwrap();
    intake_db
        .execute(
            "INSERT INTO intake_runs(id,stop_url,state) VALUES('run','','complete')",
            [],
        )
        .unwrap();
    intake_db.execute("INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state,file_id) VALUES('item','123','token','','책 1','{}','run','ready',?)", [selected]).unwrap();
    assert_eq!(intake.status(0).unwrap().ready, 1);
    catalog.set_favorite(selected, true).unwrap();
    catalog.set_favorite(stored, true).unwrap();
    library
        .save_stored_review(stored, &rosemary_core::ReviewDecision::Keep)
        .unwrap();
    assert!(library.prepare_new_archive_deletion(stored).is_err());

    let preview = library.prepare_new_archive_deletion(selected).unwrap();
    let original = legacy.join("books/1.zip");
    assert_eq!(preview.file_id, *selected);
    assert_eq!(preview.title, "책 1");
    assert_eq!(Path::new(&preview.path), original);
    assert!(original.is_file());
    assert!(
        library
            .delete_new_archive(next, &preview.fingerprint)
            .is_err()
    );
    library
        .delete_new_archive(selected, &preview.fingerprint)
        .unwrap();
    library
        .delete_new_archive(selected, &preview.fingerprint)
        .unwrap();

    assert!(!original.try_exists().unwrap());
    assert!(legacy.join("books/2.zip").is_file());
    assert!(legacy.join("books/3.zip").is_file());
    assert!(catalog.personal_state(stored).unwrap().favorite);
    assert!(catalog.personal_state(selected).unwrap().favorite);
    assert_eq!(catalog.detail(stored).unwrap().review_decision, "keep");
    let active = catalog.query(&CatalogQuery::default()).unwrap();
    assert_eq!(active.total, 2);
    assert_eq!(catalog.overview().unwrap().files, 2);
    assert!(active.revision > before.revision);
    let queue = catalog.reading_queue(&Default::default()).unwrap();
    assert_eq!(queue.total, 1);
    assert_eq!(queue.items[0].entry.file_id, *next);
    let intake_after = intake.status(0).unwrap();
    assert_eq!(intake_after.ready, 0);
    assert_eq!(intake_after.items[0].state, "excluded");
    assert_eq!(intake_after.items[0].file_id.as_ref(), Some(selected));
    let remaining = work_queue.status(50).unwrap();
    assert_eq!(
        remaining.total, 0,
        "completed review deletions leave the work queue"
    );
    assert_eq!(remaining.offset, 0);
    assert!(remaining.items.is_empty());
    intake
        .set_tag_preference("other:space", "preferred")
        .unwrap();
    let after_preference = intake.status(0).unwrap();
    assert_eq!(after_preference.items[0].state, "excluded");
    assert_eq!(after_preference.pending, 0);

    fs::write(&original, b"replacement belongs to somebody else").unwrap();
    source
        .execute(
            "UPDATE managed_library_files SET stamp=? WHERE path=?",
            params![common::stamp(&original), original.to_string_lossy()],
        )
        .unwrap();
    let reimport = catalog.prepare_legacy_import(&legacy).unwrap();
    assert_eq!(
        catalog
            .apply_legacy_import(&reimport.import_id)
            .unwrap()
            .added,
        0
    );
    let inactive = catalog
        .query(&CatalogQuery {
            collection: "inactive".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(inactive.total, 1);
    assert_eq!(inactive.items[0].file_id, *selected);
    assert_eq!(inactive.items[0].file_state, "deleted");
    assert_eq!(
        catalog.detail(selected).unwrap().sources[0].native_id,
        "123"
    );
    assert_eq!(
        fs::read(&original).unwrap(),
        b"replacement belongs to somebody else"
    );
}

#[cfg(windows)]
#[test]
fn refuses_replacement_and_approved_pending_retention_after_preview() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "new", None);
    insert(&source, &legacy, 2, "new", None);
    let catalog_path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&catalog_path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let items = catalog.query(&CatalogQuery::default()).unwrap().items;
    let replaced = &items[0].file_id;
    let pending = &items[1].file_id;
    let library = rosemary_core::Library::new(catalog.clone());

    let preview = library.prepare_new_archive_deletion(replaced).unwrap();
    let path = legacy.join("books/1.zip");
    common::replace_preserving_size_and_mtime(&path);
    assert!(
        library
            .delete_new_archive(replaced, &preview.fingerprint)
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"XXXXXXXXXXXX");

    let preview = library.prepare_new_archive_deletion(pending).unwrap();
    let storage = dir.path().join("store");
    fs::create_dir(&storage).unwrap();
    library.set_storage(&storage).unwrap();
    library
        .save_review(pending, &rosemary_core::ReviewDecision::Keep)
        .unwrap();
    assert!(
        library
            .delete_new_archive(pending, &preview.fingerprint)
            .is_err()
    );
    let batch = library
        .prepare_retention(std::slice::from_ref(pending))
        .unwrap();
    let db = Connection::open(catalog_path).unwrap();
    db.execute(
        "UPDATE retention_batches SET approved_at='2026' WHERE id=?",
        [&batch.id],
    )
    .unwrap();
    library
        .save_review(pending, &rosemary_core::ReviewDecision::Clear)
        .unwrap();
    assert!(library.prepare_new_archive_deletion(pending).is_err());
    assert!(
        library
            .delete_new_archive(pending, &preview.fingerprint)
            .is_err()
    );
    assert!(legacy.join("books/2.zip").is_file());
    assert_eq!(
        catalog
            .query(&CatalogQuery {
                collection: "inactive".into(),
                ..Default::default()
            })
            .unwrap()
            .total,
        0
    );
}

#[cfg(windows)]
#[test]
fn resumes_verified_staged_deletion_after_the_catalog_write_is_interrupted() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "new", None);
    let catalog_path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&catalog_path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let id = catalog
        .query(&CatalogQuery::default())
        .unwrap()
        .items
        .remove(0)
        .file_id;
    let library = rosemary_core::Library::new(catalog.clone());
    let preview = library.prepare_new_archive_deletion(&id).unwrap();
    let db = Connection::open(&catalog_path).unwrap();
    db.execute_batch("CREATE TRIGGER interrupt_delete BEFORE UPDATE OF file_state ON files WHEN new.file_state='deleted' BEGIN SELECT raise(ABORT, 'interrupted'); END;").unwrap();
    assert!(
        library
            .delete_new_archive(&id, &preview.fingerprint)
            .is_err()
    );
    let books = legacy.join("books");
    let staged = fs::read_dir(&books)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_ne!(staged, books.join("1.zip"));
    assert_eq!(fs::read(&staged).unwrap(), b"test archive");
    assert_eq!(catalog.detail(&id).unwrap().file_state, "available");
    db.execute_batch("DROP TRIGGER interrupt_delete").unwrap();
    let held = staged.with_extension("held");
    fs::rename(&staged, &held).unwrap();
    fs::copy(&held, &staged).unwrap();
    assert!(library.reconcile_new_archive_deletions().is_err());
    assert_eq!(catalog.detail(&id).unwrap().file_state, "available");
    assert_eq!(fs::read(&staged).unwrap(), b"test archive");
    fs::remove_file(&staged).unwrap();
    fs::rename(held, staged).unwrap();
    drop(db);
    let reopened = Catalog::open(&catalog_path).unwrap();
    rosemary_core::Library::new(reopened.clone())
        .reconcile_new_archive_deletions()
        .unwrap();
    assert_eq!(reopened.detail(&id).unwrap().file_state, "deleted");
    assert!(fs::read_dir(books).unwrap().next().is_none());
}

#[cfg(windows)]
#[test]
fn missing_original_without_verified_staging_does_not_create_a_tombstone() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "new", None);
    let catalog_path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&catalog_path).unwrap();
    let import = catalog.prepare_legacy_import(&legacy).unwrap();
    catalog.apply_legacy_import(&import.import_id).unwrap();
    let id = catalog
        .query(&CatalogQuery::default())
        .unwrap()
        .items
        .remove(0)
        .file_id;
    let library = rosemary_core::Library::new(catalog.clone());
    let preview = library.prepare_new_archive_deletion(&id).unwrap();
    let db = Connection::open(&catalog_path).unwrap();
    db.execute_batch("CREATE TRIGGER collide_with_stage AFTER INSERT ON new_archive_deletions BEGIN UPDATE new_archive_deletions SET nonce='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE file_id=new.file_id; END;").unwrap();
    let blocked_stage =
        legacy.join("books/.rosemary-delete-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.pending");
    fs::write(&blocked_stage, b"unrelated file").unwrap();
    assert!(
        library
            .delete_new_archive(&id, &preview.fingerprint)
            .is_err()
    );
    assert_eq!(fs::read(&blocked_stage).unwrap(), b"unrelated file");
    assert_eq!(fs::read(&preview.path).unwrap(), b"test archive");

    fs::rename(blocked_stage, dir.path().join("unrelated.pending")).unwrap();
    fs::remove_file(&preview.path).unwrap();
    library.reconcile_new_archive_deletions().unwrap();
    assert_eq!(catalog.detail(&id).unwrap().file_state, "available");
    assert_eq!(
        fs::read(dir.path().join("unrelated.pending")).unwrap(),
        b"unrelated file"
    );
    let journal_count: i64 = db
        .query_row("SELECT count(*) FROM new_archive_deletions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(journal_count, 0);
}

#[test]
fn manual_source_relation_survives_refresh() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "store", None);
    let path = dir.path().join("new/catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let target = Connection::open(&path).unwrap();
    target.execute_batch("INSERT INTO source_galleries(provider,native_id,metadata_json) VALUES('e-hentai','manual','{}'); INSERT INTO edition_sources(edition_id,provider,native_id) SELECT id,'e-hentai','manual' FROM editions;").unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    assert_eq!(
        target
            .query_row(
                "SELECT COUNT(*) FROM edition_sources WHERE native_id='manual'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

#[test]
#[cfg(windows)]
fn legacy_reimport_keeps_the_file_found_by_the_organizer() {
    use std::io::{Cursor, Write};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "store", None);
    let original = legacy.join("books/1.zip");
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(12, 12)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(&original).unwrap());
    zip.start_file("01.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(png.get_ref()).unwrap();
    drop(zip.finish().unwrap());
    source
        .execute(
            "UPDATE managed_library_files SET stamp=?",
            [common::stamp(&original)],
        )
        .unwrap();
    let bytes = fs::read(&original).unwrap();
    let catalog = Catalog::open(dir.path().join("next/catalog.sqlite")).unwrap();
    let import = || {
        catalog
            .apply_legacy_import(&catalog.prepare_legacy_import(&legacy).unwrap().import_id)
            .unwrap()
    };
    assert_eq!(import().added, 1);
    let id = catalog.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let library = rosemary_core::Library::new(catalog.clone());
    let rediscovered = original.with_file_name("다시 찾은 책.zip");
    fs::rename(&original, &rediscovered).unwrap();
    let preview = library.organize_preview("Hash").unwrap();
    let result = library.organize_apply(&preview.id).unwrap();
    assert_eq!(
        (result.registered, result.relinked, result.deleted),
        (0, 1, 0),
        "{result:?}"
    );
    assert_eq!(import().added, 0);
    let entry = catalog.detail(&id).unwrap();
    assert_eq!(
        (entry.file_state.as_str(), entry.collection.as_str()),
        ("available", "store")
    );
    assert_eq!(
        fs::canonicalize(entry.path).unwrap(),
        fs::canonicalize(&rediscovered).unwrap()
    );
    assert_eq!(fs::read(rediscovered).unwrap(), bytes);
}

#[test]
fn reimport_preserves_local_storage_and_review_while_refreshing_source_title() {
    use rosemary_core::{Library, ReviewDecision};
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let source = profile(&legacy);
    insert(&source, &legacy, 1, "new", None);
    let c = Catalog::open(dir.path().join("new/catalog.sqlite")).unwrap();
    c.apply_legacy_import(&c.prepare_legacy_import(&legacy).unwrap().import_id)
        .unwrap();
    let file_id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let l = Library::new(c.clone());
    let store = dir.path().join("store");
    fs::create_dir(&store).unwrap();
    l.set_storage(&store).unwrap();
    l.save_review(&file_id, &ReviewDecision::Keep).unwrap();
    let plan = l.prepare_retention(std::slice::from_ref(&file_id)).unwrap();
    assert_eq!(l.apply_retention(&plan.id).unwrap().completed, 1);
    let saved = c.detail(&file_id).unwrap().path.clone();
    source.execute("UPDATE managed_library_files SET record_json=json_set(record_json,'$.local.title','원본 제목 수정','$.retained',json('false'))",[]).unwrap();
    let report = c
        .apply_legacy_import(&c.prepare_legacy_import(&legacy).unwrap().import_id)
        .unwrap();
    assert_eq!(report.added, 0);
    assert_eq!(report.conflicts, 0);
    let entry = c.detail(&file_id).unwrap();
    assert_eq!(entry.path, saved);
    assert_eq!(entry.collection, "store");
    assert_eq!(entry.file_state, "available");
    assert_eq!(entry.title, "원본 제목 수정");
    assert_eq!(entry.review_decision, "keep");
    assert!(entry.review_applied);
    assert!(!entry.retained);
    assert!(!legacy.join("books/1.zip").exists());
    assert!(Path::new(&saved).is_file());
}
#[test]
fn source_writes_do_not_mix_snapshots() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "new", None);
    let c = Catalog::open(dir.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    insert(&db, &legacy, 2, "store", None);
    c.apply_legacy_import(&p.import_id).unwrap();
    assert_eq!(c.overview().unwrap().files, 1);
    let p = c.prepare_legacy_import(&legacy).unwrap();
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().added, 1);
    assert_eq!(c.overview().unwrap().files, 2);
}

#[test]
fn source_writes_during_capture_stay_transactionally_consistent() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let source = profile(&old);
    insert(&source, &old, 1, "store", None);
    insert(&source, &old, 2, "store", None);
    source.execute_batch("CREATE TABLE padding(value BLOB); WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<2048) INSERT INTO padding SELECT zeroblob(1024) FROM n;").unwrap();
    drop(source);
    let path = d.path().join("new/catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let (stop, receive) = mpsc::channel::<()>();
    let counter = Arc::new(AtomicUsize::new(0));
    let observed = counter.clone();
    let source_path = old.join("crawler.sqlite");
    let writer = std::thread::spawn(move || {
        let db = Connection::open(source_path).unwrap();
        db.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
        let mut generation = 0;
        while matches!(receive.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            generation += 1;
            db.execute_batch("BEGIN IMMEDIATE").unwrap();
            db.execute("UPDATE managed_library_files SET record_json=json_set(record_json,'$.local.title',?)",[format!("generation-{generation}")]).unwrap();
            db.execute_batch("COMMIT").unwrap();
            observed.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    while counter.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    let before = counter.load(Ordering::SeqCst);
    let result = (|| -> Result<Vec<i64>, Box<dyn std::error::Error>> {
        let mut values = Vec::new();
        for _ in 0..3 {
            let p = catalog.prepare_legacy_import(&old)?;
            let db = Connection::open(&path)?;
            let snapshot: String = db.query_row(
                "SELECT snapshot_path FROM legacy_imports WHERE id=?",
                [p.import_id],
                |r| r.get(0),
            )?;
            let captured =
                Connection::open_with_flags(snapshot, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            values.push(captured.query_row("SELECT COUNT(DISTINCT json_extract(record_json,'$.local.title')) FROM managed_library_files",[],|r|r.get(0))?);
        }
        Ok(values)
    })();
    let after = counter.load(Ordering::SeqCst);
    drop(stop);
    writer.join().unwrap();
    assert!(
        after > before,
        "source must write while captures are being prepared"
    );
    assert_eq!(result.unwrap(), vec![1, 1, 1]);
}
#[test]
fn interrupted_import_is_retryable() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "new", None);
    let path = dir.path().join("new/catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    drop(c);
    let c = Catalog::open(path).unwrap();
    assert_eq!(
        c.legacy_import_status(&p.import_id).unwrap().state,
        "prepared"
    );
    c.apply_legacy_import(&p.import_id).unwrap();
    assert_eq!(
        c.legacy_import_status(&p.import_id).unwrap().state,
        "completed"
    );
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().added, 1);
    assert_eq!(c.overview().unwrap().files, 1);
}

#[test]
fn completed_move_chain_preserves_file_identity() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "store", None);
    let path = dir.path().join("new/catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    move_existing(&db, &legacy, 1, 2, true);
    move_existing(&db, &legacy, 2, 3, true);
    let p = c.prepare_legacy_import(&legacy).unwrap();
    let report = c.apply_legacy_import(&p.import_id).unwrap();
    assert_eq!(report.added, 0);
    assert_eq!(report.conflicts, 0);
    assert_eq!(
        c.detail(&id).unwrap().path,
        legacy.join("books/3.zip").to_string_lossy()
    );
    assert_eq!(c.detail(&id).unwrap().file_state, "available");
    assert_eq!(c.query(&CatalogQuery::default()).unwrap().total, 1);
}

#[test]
fn changed_source_stamp_is_conflict_and_missing_is_not_deletion() {
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    insert(&db, &legacy, 1, "store", None);
    let c = Catalog::open(dir.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    fs::remove_file(legacy.join("books/1.zip")).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    assert_eq!(c.detail(&id).unwrap().file_state, "missing");
    assert_eq!(c.query(&CatalogQuery::default()).unwrap().total, 1);
    db.execute("UPDATE managed_library_files SET stamp='replacement'", [])
        .unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().conflicts, 1);
    assert_eq!(c.detail(&id).unwrap().file_state, "conflict");
}

#[test]
#[ignore = "child invoked by killed_import_rolls_back_and_resumes"]
fn import_child() {
    let path = std::env::var_os("ROSEMARY_TEST_IMPORT_DB").unwrap();
    let id = std::env::var("ROSEMARY_TEST_IMPORT_ID").unwrap();
    Catalog::open(std::path::PathBuf::from(path))
        .unwrap()
        .apply_legacy_import(&id)
        .unwrap();
}

#[test]
fn killed_import_rolls_back_and_resumes() {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let dir = tempdir().unwrap();
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    let db = profile(&legacy);
    db.execute_batch("BEGIN").unwrap();
    for n in 0..12000 {
        let p = legacy.join(format!("books/{n}.zip"));
        db.execute("INSERT INTO managed_library_files VALUES(?1,?1,'1:1:0:1:1',?2,NULL,'2026',NULL,NULL)",params![p.to_string_lossy(),json!({"role":"store","local":{"title":format!("Book number {n} cancellation rollback"),"artist":"A"}}).to_string()]).unwrap();
    }
    db.execute_batch("COMMIT").unwrap();
    drop(db);
    let path = dir.path().join("new/catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let p = c.prepare_legacy_import(&legacy).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "import_child"])
        .env("ROSEMARY_TEST_IMPORT_DB", &path)
        .env("ROSEMARY_TEST_IMPORT_ID", &p.import_id)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let wal = path.with_extension("sqlite-wal");
    loop {
        if fs::metadata(&wal).is_ok_and(|m| m.len() > 1_000_000) {
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "child finished before transaction spill"
        );
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let c = Catalog::open(&path).unwrap();
    assert_eq!(c.overview().unwrap().files, 0);
    assert_eq!(
        c.legacy_import_status(&p.import_id).unwrap().state,
        "prepared"
    );
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().added, 12000);
    assert_eq!(c.overview().unwrap().files, 12000);
}

#[test]
fn replacement_with_same_size_and_mtime_is_a_conflict() {
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let db = profile(&old);
    insert(&db, &old, 1, "store", None);
    let c = Catalog::open(d.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&old).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let file = old.join("books/1.zip");
    let before = common::stamp(&file);
    common::replace_preserving_size_and_mtime(&file);
    let after = common::stamp(&file);
    assert_ne!(before.split(':').nth(1), after.split(':').nth(1));
    assert_eq!(before.split(':').nth(2), after.split(':').nth(2));
    assert_eq!(before.split(':').nth(3), after.split(':').nth(3));
    let p = c.prepare_legacy_import(&old).unwrap();
    assert_eq!(c.apply_legacy_import(&p.import_id).unwrap().conflicts, 1);
    assert_eq!(c.detail(&id).unwrap().file_state, "conflict");
}

#[test]
fn viewer_rejects_same_stat_replacement_before_reimport() {
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let db = profile(&old);
    insert(&db, &old, 1, "store", None);
    let c = Catalog::open(d.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&old).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let library = rosemary_core::Library::new(c);
    library
        .set_viewer(&std::env::current_exe().unwrap())
        .unwrap();
    common::replace_preserving_size_and_mtime(&old.join("books/1.zip"));
    assert!(library.open_file(&id).is_err());
}

fn move_existing(db: &Connection, root: &Path, from: i64, to: i64, proof: bool) {
    let a = root.join(format!("books/{from}.zip"));
    let b = root.join(format!("books/{to}.zip"));
    let source = common::stamp(&a);
    let digest = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(fs::read(&a).unwrap()))
    };
    fs::rename(&a, &b).unwrap();
    let target = common::stamp(&b);
    db.execute(
        "UPDATE managed_library_files SET moved_to=? WHERE path=?",
        params![b.to_string_lossy(), a.to_string_lossy()],
    )
    .unwrap();
    let mut record: serde_json::Value = serde_json::from_str(
        &db.query_row(
            "SELECT record_json FROM managed_library_files WHERE path=?",
            [a.to_string_lossy()],
            |r| r.get::<_, String>(0),
        )
        .unwrap(),
    )
    .unwrap();
    record["path"] = json!(b);
    record["role"] = json!("favorite");
    db.execute(
        "INSERT INTO managed_library_files VALUES(?1,?1,?2,?3,NULL,'2026',NULL,NULL)",
        params![b.to_string_lossy(), target, record.to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO managed_library_moves(source_path,target_path,action,completed_at) VALUES(?,?,'move','2026')",params![a.to_string_lossy(),b.to_string_lossy()]).unwrap();
    if proof {
        db.execute_batch("CREATE TABLE IF NOT EXISTS managed_library_move_intents(source_key TEXT PRIMARY KEY,source_path TEXT,target_path TEXT,source_stamp TEXT,target_stamp TEXT,sha256 TEXT,status TEXT)").unwrap();
        db.execute(
            "INSERT INTO managed_library_move_intents VALUES(?,?,?,?,?,?,'completed')",
            params![
                a.to_string_lossy().to_lowercase(),
                a.to_string_lossy(),
                b.to_string_lossy(),
                source,
                target,
                digest
            ],
        )
        .unwrap();
    }
}

#[test]
fn replacement_before_move_does_not_inherit_original_id() {
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let db = profile(&old);
    insert(&db, &old, 1, "store", None);
    let c = Catalog::open(d.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&old).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    let a = old.join("books/1.zip");
    common::replace_preserving_size_and_mtime(&a);
    db.execute(
        "UPDATE managed_library_files SET stamp=? WHERE path=?",
        params![common::stamp(&a), a.to_string_lossy()],
    )
    .unwrap();
    move_existing(&db, &old, 1, 2, true);
    let p = c.prepare_legacy_import(&old).unwrap();
    let report = c.apply_legacy_import(&p.import_id).unwrap();
    assert!(report.conflicts > 0);
    let original = c.detail(&id).unwrap();
    assert_eq!(original.path, a.to_string_lossy());
    assert_eq!(original.file_state, "conflict");
}

#[test]
fn replacement_after_completed_move_does_not_inherit_original_id() {
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let db = profile(&old);
    insert(&db, &old, 1, "store", None);
    let c = Catalog::open(d.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&old).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    move_existing(&db, &old, 1, 2, true);
    common::replace_preserving_size_and_mtime(&old.join("books/2.zip"));
    let p = c.prepare_legacy_import(&old).unwrap();
    let report = c.apply_legacy_import(&p.import_id).unwrap();
    assert!(report.conflicts > 0);
    assert_eq!(
        c.detail(&id).unwrap().path,
        old.join("books/1.zip").to_string_lossy()
    );
    assert_eq!(c.detail(&id).unwrap().file_state, "conflict");
}

#[test]
fn path_only_move_does_not_inherit_original_id() {
    let d = tempdir().unwrap();
    let old = d.path().join("old");
    fs::create_dir(&old).unwrap();
    let db = profile(&old);
    insert(&db, &old, 1, "store", None);
    let c = Catalog::open(d.path().join("new/catalog.sqlite")).unwrap();
    let p = c.prepare_legacy_import(&old).unwrap();
    c.apply_legacy_import(&p.import_id).unwrap();
    let id = c.query(&CatalogQuery::default()).unwrap().items[0]
        .file_id
        .clone();
    move_existing(&db, &old, 1, 2, false);
    let p = c.prepare_legacy_import(&old).unwrap();
    assert!(c.apply_legacy_import(&p.import_id).unwrap().conflicts > 0);
    assert_eq!(
        c.detail(&id).unwrap().path,
        old.join("books/1.zip").to_string_lossy()
    );
}
