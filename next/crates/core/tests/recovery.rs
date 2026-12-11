use rosemary_core::{Catalog, Library, ReviewDecision};
use rusqlite::{Connection, params};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
mod common;

fn setup() -> (TempDir, Catalog, Library, PathBuf, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let c = Catalog::open(d.path().join("data/catalog.sqlite")).unwrap();
    let books = d.path().join("books");
    let store = d.path().join("store");
    fs::create_dir(&books).unwrap();
    fs::create_dir(&store).unwrap();
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    for id in ["one", "two"] {
        let p = books.join(format!("{id}.zip"));
        fs::write(&p, format!("archive {id}")).unwrap();
        let stamp = common::stamp(&p);
        db.execute(
            "INSERT INTO works(id,display_title,manual_title,sort_title) VALUES(?1,'원제',?2,?2)",
            params![id, format!("수동 제목 {id}")],
        )
        .unwrap();
        db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_size,modified_ns,native_stamp,file_state,collection) VALUES(?1,?1,?2,?2,?2,?3,11,?4,?5,'available','new')",params![id,p.to_string_lossy(),books.to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
        db.execute(
            "INSERT INTO search_documents(file_id,text) VALUES(?1,?2)",
            params![id, format!("수동 제목 {id}")],
        )
        .unwrap();
    }
    let l = Library::new(c.clone());
    l.set_storage(&store).unwrap();
    (d, c, l, books, store)
}

#[test]
fn backup_restore_relinks_a_moved_archive_without_changing_identity_or_backup() {
    let (d, c, l, books, store) = setup();
    l.save_review("one", &ReviewDecision::Keep).unwrap();
    let backup = l.create_backup().unwrap();
    let backup_bytes = fs::read(&backup.path).unwrap();
    let identity = c.overview().unwrap().catalog_id;
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    assert_eq!(l.apply_retention(&plan.id).unwrap().completed, 1);
    let destination = c.detail("one").unwrap().path.clone();
    let preview = l
        .prepare_recovery(Path::new(&backup.path), &[books.clone(), store.clone()])
        .unwrap();
    assert_eq!(
        c.detail("one").unwrap().path,
        destination,
        "preview must preserve current catalog"
    );
    let page = l.recovery_page(&preview.id, 0, 50, false).unwrap();
    let item = page.items.iter().find(|r| r.file_id == "one").unwrap();
    assert_eq!(item.status, "verified");
    assert!(item.selected.is_some());
    let result = l.apply_recovery(&preview.id).unwrap();
    assert_eq!(result.state, "applied");
    assert_eq!(c.overview().unwrap().catalog_id, identity);
    assert_eq!(c.detail("one").unwrap().path, destination);
    assert_eq!(
        c.detail("one").unwrap().manual_title.as_deref(),
        Some("수동 제목 one")
    );
    assert_eq!(c.detail("one").unwrap().review_decision, "keep");
    assert_eq!(fs::read(backup.path).unwrap(), backup_bytes);
    assert!(Path::new(&destination).is_file());
    assert!(!books.join("one.zip").exists());
    assert_eq!(l.apply_recovery(&preview.id).unwrap().state, "applied");
    let reopened = Catalog::open(d.path().join("data/catalog.sqlite")).unwrap();
    assert_eq!(reopened.detail("one").unwrap().path, destination);
}

#[test]
fn unknown_candidates_require_confirmation_and_replacement_is_rejected() {
    let (d, _c, l, books, store) = setup();
    let backup = l.create_backup().unwrap();
    let moved = store.join("one.zip");
    fs::rename(books.join("one.zip"), &moved).unwrap();
    let preview = l
        .prepare_recovery(Path::new(&backup.path), &[books, store])
        .unwrap();
    let page = l.recovery_page(&preview.id, 0, 50, true).unwrap();
    let item = page.items.iter().find(|r| r.file_id == "one").unwrap();
    assert_eq!(item.status, "needs_confirmation");
    assert!(item.selected.is_none());
    let candidate = item
        .candidates
        .iter()
        .find(|c| Path::new(&c.path) == moved.canonicalize().unwrap())
        .unwrap();
    l.choose_recovery_candidate(&preview.id, "one", Some(&candidate.id))
        .unwrap();
    common::replace_preserving_size_and_mtime(&moved);
    assert!(l.apply_recovery(&preview.id).is_err());
    assert_eq!(
        Library::new(Catalog::open(d.path().join("data/catalog.sqlite")).unwrap())
            .review_queue()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn changed_active_catalog_or_foreign_backup_cannot_be_overwritten() {
    let (d, c, l, books, store) = setup();
    let backup = l.create_backup().unwrap();
    let preview = l
        .prepare_recovery(Path::new(&backup.path), &[books, store])
        .unwrap();
    l.save_review("two", &ReviewDecision::Discard).unwrap();
    assert!(l.apply_recovery(&preview.id).is_err());
    assert_eq!(c.detail("two").unwrap().review_decision, "discard");
    let other = Catalog::open(d.path().join("foreign-catalog/catalog.sqlite")).unwrap();
    let other_backup = Library::new(other).create_backup().unwrap();
    assert!(
        l.prepare_recovery(Path::new(&other_backup.path), &[d.path().to_owned()])
            .is_err()
    );
    let foreign = d.path().join("not-catalog.sqlite");
    let db = Connection::open(&foreign).unwrap();
    db.execute_batch("CREATE TABLE secrets(value);INSERT INTO secrets VALUES('keep');")
        .unwrap();
    drop(db);
    let before = fs::read(&foreign).unwrap();
    assert!(
        l.prepare_recovery(&foreign, &[d.path().to_owned()])
            .is_err()
    );
    assert_eq!(fs::read(foreign).unwrap(), before);
}

#[test]
fn empty_catalog_can_restore_known_hashes_and_keep_unknown_files_unresolved() {
    let (d, c, l, books, store) = setup();
    let backup = l.create_backup().unwrap();
    fs::rename(books.join("one.zip"), store.join("one.zip")).unwrap();
    fs::remove_file(books.join("two.zip")).unwrap();
    let empty = Catalog::open(d.path().join("empty/catalog.sqlite")).unwrap();
    let e = Library::new(empty.clone());
    let p = e
        .prepare_recovery(Path::new(&backup.path), &[store])
        .unwrap();
    let page = e.recovery_page(&p.id, 0, 50, false).unwrap();
    let one = page.items.iter().find(|r| r.file_id == "one").unwrap();
    assert!(one.selected.is_none());
    assert!(!one.candidates.is_empty());
    e.choose_recovery_candidate(&p.id, "one", Some(&one.candidates[0].id))
        .unwrap();
    e.apply_recovery(&p.id).unwrap();
    assert_eq!(
        empty.overview().unwrap().catalog_id,
        c.overview().unwrap().catalog_id
    );
    assert_eq!(empty.detail("one").unwrap().file_state, "available");
    assert_ne!(empty.detail("two").unwrap().file_state, "available");
}

#[test]
fn ambiguous_cleanup_is_relinked_without_claiming_source_removal() {
    let (d, _c, l, books, store) = setup();
    l.save_review("one", &ReviewDecision::Keep).unwrap();
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    let item = &plan.items[0];
    let target = Path::new(&item.target_path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::copy(books.join("one.zip"), target).unwrap();
    let stamp = common::stamp(target);
    // Hash is recorded by the normal copy stage; use SQLite fixture data only for the crash boundary.
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(fs::read(target).unwrap()));
    db.execute(
        "UPDATE retention_items SET phase='removing',sha256=?,target_stamp=? WHERE batch_id=?",
        params![digest, stamp, plan.id],
    )
    .unwrap();
    db.execute(
        "UPDATE retention_batches SET state='running',approved_at='2026-11-18' WHERE id=?",
        [&plan.id],
    )
    .unwrap();
    let external = store.join("externally-moved.zip");
    fs::rename(books.join("one.zip"), &external).unwrap();
    assert_eq!(l.apply_retention(&plan.id).unwrap().pending, 1);
    let backup = l.create_backup().unwrap();
    let preview = l
        .prepare_recovery(Path::new(&backup.path), &[books, store])
        .unwrap();
    let page = l.recovery_page(&preview.id, 0, 50, true).unwrap();
    let one = page.items.iter().find(|r| r.file_id == "one").unwrap();
    let candidate = one
        .candidates
        .iter()
        .find(|c| Path::new(&c.path) == target.canonicalize().unwrap())
        .unwrap();
    l.choose_recovery_candidate(&preview.id, "one", Some(&candidate.id))
        .unwrap();
    l.apply_recovery(&preview.id).unwrap();
    let result = l.apply_retention(&plan.id).unwrap();
    assert_eq!(result.state, "reconciled");
    assert_eq!(result.completed, 0);
    assert_eq!(result.relinked, 1);
    assert_eq!(result.pending, 0);
    assert!(
        result.items[0]
            .resolution
            .as_deref()
            .unwrap()
            .contains("미확정")
    );
    assert!(external.exists());
    assert!(target.exists());
}

#[test]
fn known_hash_mismatch_and_unproposed_candidates_cannot_be_selected() {
    use sha2::{Digest, Sha256};
    let (d, _c, l, books, store) = setup();
    let digest = format!(
        "{:x}",
        Sha256::digest(fs::read(books.join("one.zip")).unwrap())
    );
    Connection::open(d.path().join("data/catalog.sqlite"))
        .unwrap()
        .execute("UPDATE files SET sha256=? WHERE id='one'", [digest])
        .unwrap();
    let backup = l.create_backup().unwrap();
    fs::remove_file(books.join("one.zip")).unwrap();
    fs::write(store.join("one.zip"), b"wrong bytes").unwrap();
    let p = l
        .prepare_recovery(Path::new(&backup.path), &[books, store])
        .unwrap();
    let page = l.recovery_page(&p.id, 0, 50, true).unwrap();
    let one = page.items.iter().find(|r| r.file_id == "one").unwrap();
    assert!(one.candidates.is_empty());
    assert!(
        l.choose_recovery_candidate(&p.id, "one", Some("unproposed"))
            .is_err()
    );
}

#[test]
fn two_records_cannot_be_connected_to_the_same_file() {
    let (d, _c, l, books, store) = setup();
    let backup = l.create_backup().unwrap();
    let db = Connection::open(&backup.path).unwrap();
    db.execute("UPDATE files SET native_stamp=(SELECT native_stamp FROM files WHERE id='one'),current_path=?,file_size=11 WHERE id='two'",[store.join("one.zip").to_string_lossy()]).unwrap();
    drop(db);
    fs::rename(books.join("one.zip"), store.join("one.zip")).unwrap();
    fs::remove_file(books.join("two.zip")).unwrap();
    let p = l
        .prepare_recovery(Path::new(&backup.path), &[store])
        .unwrap();
    let page = l.recovery_page(&p.id, 0, 50, true).unwrap();
    let a = &page.items[0];
    let b = &page.items[1];
    assert!(!a.candidates.is_empty());
    assert!(!b.candidates.is_empty());
    l.choose_recovery_candidate(&p.id, &a.file_id, Some(&a.candidates[0].id))
        .unwrap();
    assert!(
        l.choose_recovery_candidate(&p.id, &b.file_id, Some(&b.candidates[0].id))
            .is_err()
    );
    assert!(d.path().exists());
}

#[test]
#[cfg(windows)]
fn linked_folders_are_excluded_and_replacing_a_scanned_root_is_rejected() {
    let (d, _c, l, books, store) = setup();
    let backup = l.create_backup().unwrap();
    let outside = d.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::rename(books.join("one.zip"), outside.join("one.zip")).unwrap();
    let link = store.join("link");
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    let p = l
        .prepare_recovery(Path::new(&backup.path), &[books.clone(), store.clone()])
        .unwrap();
    assert!(!p.scan_issues.is_empty());
    let page = l.recovery_page(&p.id, 0, 50, true).unwrap();
    assert!(
        page.items
            .iter()
            .find(|r| r.file_id == "one")
            .unwrap()
            .candidates
            .is_empty()
    );
    fs::rename(&books, d.path().join("old-books")).unwrap();
    fs::create_dir(&books).unwrap();
    assert!(l.apply_recovery(&p.id).is_err());
    assert!(outside.join("one.zip").exists());
    fs::remove_dir(link).unwrap();
}

#[test]
fn restoring_into_an_unconfigured_catalog_keeps_settings_absent() {
    let (d, _c, l, books, _store) = setup();
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    db.execute(
        "INSERT INTO app_settings(key,value) VALUES('viewer_path','C:/old-environment/viewer.exe')",
        [],
    )
    .unwrap();
    drop(db);
    let backup = l.create_backup().unwrap();
    let c = Catalog::open(d.path().join("empty/catalog.sqlite")).unwrap();
    let target = Library::new(c);
    let p = target
        .prepare_recovery(Path::new(&backup.path), &[books])
        .unwrap();
    target.apply_recovery(&p.id).unwrap();
    let db = Connection::open(d.path().join("empty/catalog.sqlite")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM app_settings WHERE key IN ('viewer_path','storage_path')",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn files_zero_does_not_mean_a_catalog_with_metadata_is_empty() {
    let (d, _c, l, books, _store) = setup();
    let backup = l.create_backup().unwrap();
    let c = Catalog::open(d.path().join("metadata/catalog.sqlite")).unwrap();
    let db = Connection::open(d.path().join("metadata/catalog.sqlite")).unwrap();
    db.execute(
        "INSERT INTO works(id,display_title) VALUES('pending','아직 파일 없는 작품')",
        [],
    )
    .unwrap();
    assert!(
        Library::new(c)
            .prepare_recovery(Path::new(&backup.path), &[books])
            .is_err()
    );
    assert_eq!(
        db.query_row(
            "SELECT display_title FROM works WHERE id='pending'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "아직 파일 없는 작품"
    );
}

#[test]
fn a_renamed_copy_can_be_proposed_manually_only_inside_scanned_roots_and_matching_hash() {
    use sha2::{Digest, Sha256};
    let (d, c, l, books, store) = setup();
    let original = books.join("one.zip");
    let digest = format!("{:x}", Sha256::digest(fs::read(&original).unwrap()));
    Connection::open(d.path().join("data/catalog.sqlite"))
        .unwrap()
        .execute("UPDATE files SET sha256=? WHERE id='one'", [digest])
        .unwrap();
    let backup = l.create_backup().unwrap();
    let renamed = store.join("바뀐 제목.cbz");
    fs::copy(&original, &renamed).unwrap();
    fs::remove_file(&original).unwrap();
    let p = l
        .prepare_recovery(Path::new(&backup.path), std::slice::from_ref(&store))
        .unwrap();
    let page = l.recovery_page(&p.id, 0, 50, true).unwrap();
    assert!(
        page.items
            .iter()
            .find(|r| r.file_id == "one")
            .unwrap()
            .candidates
            .is_empty()
    );
    let wrong = store.join("wrong.zip");
    fs::write(&wrong, b"wrong bytes").unwrap();
    assert!(l.offer_recovery_file(&p.id, "one", &wrong).is_err());
    let outside = d.path().join("outside.zip");
    fs::copy(&renamed, &outside).unwrap();
    assert!(l.offer_recovery_file(&p.id, "one", &outside).is_err());
    let item = l.offer_recovery_file(&p.id, "one", &renamed).unwrap();
    assert!(item.selected.is_none());
    let candidate = item
        .candidates
        .iter()
        .find(|x| x.path == renamed.canonicalize().unwrap().to_string_lossy())
        .unwrap();
    assert!(candidate.verified);
    l.choose_recovery_candidate(&p.id, "one", Some(&candidate.id))
        .unwrap();
    l.apply_recovery(&p.id).unwrap();
    assert_eq!(
        c.detail("one").unwrap().path,
        renamed.canonicalize().unwrap().to_string_lossy()
    );
    assert_eq!(
        c.detail("one").unwrap().manual_title.as_deref(),
        Some("수동 제목 one")
    );
}
