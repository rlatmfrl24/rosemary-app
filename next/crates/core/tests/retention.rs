use rosemary_core::{Catalog, Library, ReadingQueueQuery, ReviewDecision};
use rusqlite::{Connection, params};
use std::{fs, path::Path};
use tempfile::tempdir;
mod common;

fn setup(dir: &Path) -> (Catalog, Library) {
    let c = Catalog::open(dir.join("data/catalog.sqlite")).unwrap();
    fs::create_dir_all(dir.join("books")).unwrap();
    fs::create_dir_all(dir.join("store")).unwrap();
    let db = Connection::open(dir.join("data/catalog.sqlite")).unwrap();
    for id in ["one", "two"] {
        let p = dir.join(format!("books/{id}.zip"));
        fs::write(&p, b"complete archive").unwrap();
        let stamp = common::stamp(&p);
        let title = if id == "one" {
            "한글 책:제목?"
        } else {
            "다른 단편"
        };
        db.execute(
            "INSERT INTO works(id,display_title,sort_title) VALUES(?1,?2,?2)",
            [id, title],
        )
        .unwrap();
        db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state,collection) VALUES(?1,?1,?2,?2,?3,16,?4,?5,'available','new')",params![id,p.to_string_lossy(),dir.join("books").to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
        db.execute(
            "INSERT INTO search_documents(file_id,text) VALUES(?,'한글 책 제목')",
            [id],
        )
        .unwrap();
    }
    let l = Library::new(c.clone());
    l.set_storage(&dir.join("store")).unwrap();
    (c, l)
}
fn keep(l: &Library, id: &str) {
    l.save_review(id, &ReviewDecision::Keep).unwrap();
}

#[test]
fn artist_retention_checks_current_preferences_and_commits_only_the_approved_file() {
    let d = tempdir().unwrap();
    let (catalog, library) = setup(d.path());
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    db.execute(
        "INSERT INTO edition_artists(edition_id,name) VALUES('one','Artist')",
        [],
    )
    .unwrap();
    assert!(library.prepare_artist_retention("one").is_err());
    catalog.follow_artist("Artist", true).unwrap();
    let stale = library.prepare_artist_retention("one").unwrap();
    assert!(stale.artist_retention);
    assert_eq!(stale.items.len(), 1);
    assert_eq!(catalog.detail("one").unwrap().collection, "new");
    catalog.follow_artist("Artist", false).unwrap();
    let denied = library.apply_retention(&stale.id).unwrap();
    assert_eq!(denied.completed, 0);
    assert_eq!(denied.issues.len(), 1);
    db.execute("INSERT INTO app_settings(key,value) VALUES('intake',?)", [r#"{"cursorUrl":"","downloadRoot":"","preferred":["artist:artist"],"excluded":[],"autoStart":false}"#]).unwrap();
    let reading = catalog
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap();
    assert_eq!(
        reading
            .items
            .iter()
            .find(|i| i.entry.file_id == "one")
            .unwrap()
            .preferred_artists,
        ["Artist"]
    );
    assert!(library.prepare_artist_retention("two").is_err());
    let plan = library.prepare_artist_retention("one").unwrap();
    let reopened = Library::new(Catalog::open(d.path().join("data/catalog.sqlite")).unwrap());
    assert_eq!(reopened.apply_retention(&plan.id).unwrap().completed, 1);
    assert_eq!(reopened.apply_retention(&plan.id).unwrap().completed, 1);
    let stored = catalog.detail("one").unwrap();
    assert_eq!(stored.collection, "favorite-artist");
    assert_eq!(stored.path, plan.items[0].target_path);
    assert!(stored.review_applied);
    assert!(Path::new(&stored.path).is_file());
    assert!(!d.path().join("books/one.zip").exists());
    assert_eq!(catalog.detail("two").unwrap().collection, "new");
}

#[test]
fn remaining_retention_previews_the_whole_queue_and_preserves_hidden_files() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    for n in 1..=201 {
        let id = format!("unverified-{n}");
        let path = d.path().join("books").join(format!("{id}.zip"));
        fs::write(&path, b"archive fixture").unwrap();
        db.execute(
            "INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state)
             VALUES(?,'one',?2,?2,'new','available')",
            params![id, path.to_string_lossy()],
        )
        .unwrap();
    }
    for (id, state) in [("missing", "missing"), ("moved-away", "available")] {
        let path = d.path().join("books").join(format!("{id}.zip"));
        db.execute(
            "INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state)
             VALUES(?,'one',?2,?2,'new',?)",
            params![id, path.to_string_lossy(), state],
        )
        .unwrap();
    }
    let page = c
        .reading_queue(&ReadingQueueQuery {
            limit: 1,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.items[0].entry.file_id, "one");
    assert_eq!(page.total, 203);

    let plan = l
        .prepare_remaining_retention(page.revision, &["one".into()])
        .unwrap();
    assert_eq!(plan.state, "prepared");
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].file_id, "two");
    assert_eq!(plan.issues.len(), 201);
    assert_eq!(c.detail("two").unwrap().review_decision, "unreviewed");
    assert_eq!(fs::read_dir(d.path().join("store")).unwrap().count(), 0);
    assert!(l.recent_retention().unwrap().is_empty());

    let reopened = Library::new(Catalog::open(d.path().join("data/catalog.sqlite")).unwrap());
    let result = reopened.apply_retention(&plan.id).unwrap();
    assert_eq!(result.completed, 1, "{:?}", result.items);
    assert_eq!(result.issues.len(), 201);
    assert_eq!(
        fs::read(&result.items[0].target_path).unwrap(),
        b"complete archive"
    );
    assert!(!d.path().join("books/two.zip").exists());
    assert_eq!(c.detail("two").unwrap().path, result.items[0].target_path);
    assert_eq!(c.detail("two").unwrap().collection, "store");
    assert!(c.detail("two").unwrap().review_applied);
    assert_eq!(c.detail("one").unwrap().review_decision, "unreviewed");
    assert!(d.path().join("books/one.zip").is_file());
    assert_eq!(reopened.recent_retention().unwrap()[0].id, plan.id);
    assert_eq!(reopened.apply_retention(&plan.id).unwrap().completed, 1);
    assert_eq!(
        db.query_row(
            "SELECT file_id,decision,version FROM review_history",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            }
        )
        .unwrap(),
        ("two".into(), "keep".into(), 1),
    );
}

#[test]
fn remaining_retention_rechecks_review_versions_and_rejects_stale_queue_revisions() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    let revision = c
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .revision;
    l.save_review("two", &ReviewDecision::Clear).unwrap();
    assert!(l.prepare_remaining_retention(revision, &[]).is_err());
    let revision = c
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .revision;
    let plan = l.prepare_remaining_retention(revision, &[]).unwrap();
    l.save_review("one", &ReviewDecision::Discard).unwrap();
    l.save_review("one", &ReviewDecision::Clear).unwrap();
    let result = l.apply_retention(&plan.id).unwrap();
    assert_eq!(result.completed, 1);
    assert_eq!(result.items[0].file_id, "two");
    assert_eq!(result.issues.len(), 1);
    assert_eq!(result.issues[0].file_id, "one");
    assert_eq!(c.detail("one").unwrap().review_decision, "unreviewed");
    assert!(d.path().join("books/one.zip").is_file());
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    let versions = db
        .prepare("SELECT decision,version FROM review_history WHERE file_id='two' ORDER BY version")
        .unwrap()
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(versions, [("clear".into(), 1), ("keep".into(), 2)]);
}

#[test]
fn remaining_retention_never_records_keep_for_a_new_destination_conflict() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    let revision = c
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .revision;
    let plan = l
        .prepare_remaining_retention(revision, &["two".into()])
        .unwrap();
    let target = Path::new(&plan.items[0].target_path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, b"existing book").unwrap();
    let result = l.apply_retention(&plan.id).unwrap();
    assert!(result.items.is_empty());
    assert_eq!(result.issues[0].file_id, "one");
    assert_eq!(c.detail("one").unwrap().review_decision, "unreviewed");
    assert!(d.path().join("books/one.zip").is_file());
    assert_eq!(fs::read(target).unwrap(), b"existing book");
    assert!(l.recent_retention().unwrap().is_empty());
}

#[test]
fn remaining_retention_rejects_changed_storage_and_replaced_sources() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    let revision = c
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .revision;
    let plan = l
        .prepare_remaining_retention(revision, &["two".into()])
        .unwrap();
    let other = d.path().join("other-store");
    fs::create_dir(&other).unwrap();
    l.set_storage(&other).unwrap();
    assert!(l.apply_retention(&plan.id).is_err());
    assert_eq!(l.retention_status(&plan.id).unwrap().items.len(), 1);
    assert_eq!(c.detail("one").unwrap().review_decision, "unreviewed");
    assert_eq!(fs::read_dir(other).unwrap().count(), 0);

    l.set_storage(&d.path().join("store")).unwrap();
    let source = d.path().join("books/one.zip");
    common::replace_preserving_size_and_mtime(&source);
    let result = l.apply_retention(&plan.id).unwrap();
    assert!(result.items.is_empty());
    assert_eq!(result.issues[0].file_id, "one");
    assert_eq!(fs::read(source).unwrap(), vec![b'X'; 16]);
    assert_eq!(c.detail("one").unwrap().review_decision, "unreviewed");
}

#[test]
fn schema_twelve_preview_keeps_its_explicit_review_after_upgrade() {
    let d = tempdir().unwrap();
    let (_, l) = setup(d.path());
    keep(&l, "one");
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    let path = d.path().join("data/catalog.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("common/rollback_quick.sql"))
        .unwrap();
    db.execute_batch(
        "DROP TABLE random_review_progress; ALTER TABLE edition_artists DROP COLUMN inferred_from; DROP TABLE stored_archive_trash; ALTER TABLE retention_batches DROP COLUMN from_reading_queue; PRAGMA user_version=12;",
    )
    .unwrap();
    drop(db);

    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.overview().unwrap().schema_version, 25);
    assert!(
        path.parent()
            .unwrap()
            .join("backups/schema-12.sqlite")
            .is_file()
    );
    let library = Library::new(catalog.clone());
    assert_eq!(library.recent_retention().unwrap()[0].id, plan.id);
    assert_eq!(library.apply_retention(&plan.id).unwrap().completed, 1);
    assert!(catalog.detail("one").unwrap().review_applied);
    assert!(d.path().join("books/two.zip").is_file());
}

#[test]
fn an_approved_pending_plan_with_a_cleared_review_does_not_block_a_fresh_preview() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    keep(&l, "one");
    let previous = l.prepare_retention(&["one".into()]).unwrap();
    let target = Path::new(&previous.items[0].target_path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, b"existing book").unwrap();
    assert_eq!(l.apply_retention(&previous.id).unwrap().state, "partial");
    l.save_review("one", &ReviewDecision::Clear).unwrap();
    fs::remove_file(target).unwrap();
    let revision = c
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .revision;
    let preview = l
        .prepare_remaining_retention(revision, &["two".into()])
        .unwrap();
    assert_eq!(preview.items.len(), 1);
    assert_eq!(l.apply_retention(&preview.id).unwrap().completed, 1);
}

#[test]
fn preview_preserves_archive_names_and_approval_moves_once() {
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    keep(&l, "one");
    keep(&l, "two");
    let before = common::stamp(&d.path().join("books/one.zip"));
    let plan = l.prepare_retention(&["one".into(), "two".into()]).unwrap();
    assert_eq!(plan.state, "prepared");
    assert_eq!(plan.items.len(), 2);
    assert_eq!(common::stamp(&d.path().join("books/one.zip")), before);
    assert_eq!(fs::read_dir(d.path().join("store")).unwrap().count(), 0);
    assert_ne!(plan.items[0].target_path, plan.items[1].target_path);
    assert_eq!(
        Path::new(&plan.items[0].target_path).file_name().unwrap(),
        "one.zip"
    );
    let done = l.apply_retention(&plan.id).unwrap();
    assert_eq!(done.completed, 2);
    assert_eq!(done.pending, 0);
    assert_eq!(done.state, "completed");
    assert!(!d.path().join("books/one.zip").exists());
    for item in &done.items {
        assert_eq!(fs::read(&item.target_path).unwrap(), b"complete archive");
        assert_eq!(c.detail(&item.file_id).unwrap().path, item.target_path);
        assert_eq!(c.detail(&item.file_id).unwrap().collection, "store");
    }
    assert_eq!(l.apply_retention(&plan.id).unwrap().completed, 2);
    let reopened = Library::new(Catalog::open(d.path().join("data/catalog.sqlite")).unwrap());
    assert_eq!(reopened.retention_status(&plan.id).unwrap().completed, 2);
    assert!(reopened.review_queue().unwrap().is_empty());
}

#[test]
fn refuses_stale_decisions_replacement_and_destination_collision() {
    let d = tempdir().unwrap();
    let (_, l) = setup(d.path());
    keep(&l, "one");
    keep(&l, "two");
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    l.save_review("one", &ReviewDecision::Discard).unwrap();
    assert!(l.apply_retention(&plan.id).is_err());
    assert_eq!(l.retention_status(&plan.id).unwrap().state, "prepared");
    assert!(d.path().join("books/one.zip").is_file());
    keep(&l, "one");
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    common::replace_preserving_size_and_mtime(&d.path().join("books/one.zip"));
    assert!(l.apply_retention(&plan.id).is_err());
    assert_eq!(l.retention_status(&plan.id).unwrap().state, "prepared");
    let plan = l.prepare_retention(&["two".into()]).unwrap();
    let target = Path::new(&plan.items[0].target_path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(target, b"do not overwrite").unwrap();
    assert_eq!(l.apply_retention(&plan.id).unwrap().completed, 0);
    assert_eq!(fs::read(target).unwrap(), b"do not overwrite");
    assert!(d.path().join("books/two.zip").exists());
}

#[test]
fn discard_has_no_file_effect_and_invalid_or_duplicate_selections_are_rejected() {
    let d = tempdir().unwrap();
    let (_, l) = setup(d.path());
    l.save_review("one", &ReviewDecision::Discard).unwrap();
    assert!(l.prepare_retention(&["one".into()]).is_err());
    assert!(l.prepare_retention(&[]).is_err());
    keep(&l, "two");
    assert!(l.prepare_retention(&["two".into(), "two".into()]).is_err());
    assert!(d.path().join("books/one.zip").is_file());
    assert!(l.set_storage(Path::new("relative")).is_err());
}

#[cfg(windows)]
#[test]
fn rejects_destination_junction_introduced_after_preview() {
    let d = tempdir().unwrap();
    let (_, l) = setup(d.path());
    let registered = d.path().join("books/new");
    let source = registered.join("Doujinshi/원작/one.zip");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::rename(d.path().join("books/one.zip"), &source).unwrap();
    let stamp = common::stamp(&source);
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    db.execute(
        "UPDATE files SET current_path=?1,path_key=?1,root_path=?2,native_stamp=?3 WHERE id='one'",
        params![
            source.to_string_lossy(),
            registered.to_string_lossy(),
            stamp
        ],
    )
    .unwrap();
    keep(&l, "one");
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    assert!(Path::new(&plan.items[0].target_path).ends_with("store/Doujinshi/원작/one.zip"));
    let outside = d.path().join("outside");
    fs::create_dir(&outside).unwrap();
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(d.path().join("store").join("Doujinshi"))
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(l.apply_retention(&plan.id).unwrap().completed, 0);
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    assert!(source.exists());
}

#[cfg(windows)]
#[test]
#[ignore = "run explicitly with ROSEMARY_CROSS_VOLUME_TEST_ROOT pointing to another volume"]
fn copies_to_a_different_volume_before_removing_the_source() {
    let target_root =
        std::env::var_os("ROSEMARY_CROSS_VOLUME_TEST_ROOT").expect("explicit test volume required");
    let target = tempfile::tempdir_in(target_root).unwrap();
    let d = tempdir().unwrap();
    let (c, l) = setup(d.path());
    let source = d.path().join("books/one.zip");
    let original = common::stamp(&source);
    keep(&l, "one");
    l.set_storage(target.path()).unwrap();
    let plan = l.prepare_retention(&["one".into()]).unwrap();
    let result = l.apply_retention(&plan.id).unwrap();
    assert_eq!(result.completed, 1, "{:?}", result.items);
    let saved = Path::new(&result.items[0].target_path);
    assert_ne!(
        original.split(':').next(),
        common::stamp(saved).split(':').next()
    );
    assert_eq!(fs::read(saved).unwrap(), b"complete archive");
    assert!(!source.exists());
    assert_eq!(c.detail("one").unwrap().path, result.items[0].target_path);
}
