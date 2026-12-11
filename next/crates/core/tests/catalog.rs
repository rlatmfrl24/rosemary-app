use rosemary_core::{Catalog, CatalogError, data_directory};
use rusqlite::Connection;
use std::fs;
use tempfile::tempdir;

#[test]
fn simultaneous_initializers_share_one_catalog_identity() {
    use std::sync::{Arc, Barrier};
    for _ in 0..12 {
        let directory = tempdir().unwrap();
        let path = directory.path().join("catalog.sqlite");
        let barrier = Arc::new(Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    Catalog::open(path).and_then(|catalog| catalog.overview())
                })
            })
            .collect();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        let ids: Vec<_> = results
            .into_iter()
            .map(|result| {
                result
                    .expect("concurrent open must not misclassify an owned catalog")
                    .catalog_id
            })
            .collect();
        assert!(ids.iter().all(|id| *id == ids[0]));
    }
}

#[test]
#[ignore = "fixture child invoked by the WAL preservation test"]
fn create_unclosed_foreign_wal_fixture() {
    let path = std::env::var_os("ROSEMARY_FOREIGN_WAL_FIXTURE").unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE private_data(value TEXT); INSERT INTO private_data VALUES('preserve');").unwrap();
    std::process::exit(73);
}

#[test]
fn refuses_foreign_wal_without_checkpointing_user_data() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite");
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "create_unclosed_foreign_wal_fixture",
        ])
        .env("ROSEMARY_FOREIGN_WAL_FIXTURE", &path)
        .output()
        .unwrap();
    assert_eq!(child.status.code(), Some(73));
    let wal = path.with_extension("sqlite-wal");
    let before_main = fs::read(&path).unwrap();
    let before_wal = fs::read(&wal).unwrap();
    assert!(Catalog::open(&path).is_err());
    assert!(
        fs::read(&path).unwrap() == before_main,
        "foreign main database changed"
    );
    assert!(fs::read(&wal).unwrap() == before_wal, "foreign WAL changed");
}

#[test]
fn creates_and_reopens_the_same_real_catalog() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("nested/catalog.sqlite");
    let first = Catalog::open(&path).unwrap().overview().unwrap();
    assert_eq!(first.schema_version, 26);
    assert_eq!(first.catalog_id.len(), 32);
    assert_eq!(first.works, 0);
    assert_eq!(first.editions, 0);
    assert_eq!(first.files, 0);
    assert_eq!(first.source_galleries, 0);
    let reopened = Catalog::open(&path).unwrap().overview().unwrap();
    assert_eq!(first, reopened);
    assert_eq!(
        serde_json::to_value(&first).unwrap()["catalogId"],
        first.catalog_id
    );
}

#[test]
fn refuses_a_foreign_sqlite_without_changing_its_bytes() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("legacy.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE private_data(value TEXT); INSERT INTO private_data VALUES('preserve');",
    )
    .unwrap();
    drop(db);
    let before = fs::read(&path).unwrap();
    assert!(matches!(
        Catalog::open(&path),
        Err(CatalogError::ForeignCatalog)
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!path.with_extension("sqlite-wal").exists());
}

#[test]
fn refuses_a_future_schema_without_modifying_it() {
    let directory = tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 999).unwrap();
    drop(db);
    let before = fs::read(&path).unwrap();
    assert!(matches!(
        Catalog::open(&path),
        Err(CatalogError::UnsupportedSchema { found: 999, .. })
    ));
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn rejects_relative_catalog_and_data_paths() {
    assert!(matches!(
        Catalog::open("relative.sqlite"),
        Err(CatalogError::InvalidPath)
    ));
    assert!(matches!(
        data_directory(Some("relative".into())),
        Err(CatalogError::InvalidPath)
    ));
    let directory = tempdir().unwrap();
    assert_eq!(
        data_directory(Some(directory.path().to_owned())).unwrap(),
        directory.path()
    );
}

#[test]
fn screening_position_migrates_existing_exclusions_and_keeps_writers_independent() {
    use rosemary_core::review_screening::ScreeningOrder;
    let directory = tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let original = Catalog::open(&path).unwrap().overview().unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "ALTER TABLE review_screening DROP COLUMN anchor_file_id;
        ALTER TABLE review_screening DROP COLUMN anchor_focused;
        ALTER TABLE review_screening DROP COLUMN sort_order;
        INSERT INTO review_screening VALUES(1,'[\"previously-excluded\",\"not-present\"]',2);
        PRAGMA user_version=24;",
    )
    .unwrap();
    drop(db);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.overview().unwrap().catalog_id, original.catalog_id);
    let legacy = catalog.review_screening().unwrap();
    assert_eq!(legacy.page, 2);
    assert_eq!(legacy.sort_order, ScreeningOrder::Personalized);
    assert_eq!(legacy.anchor_file_id, None);
    assert!(!legacy.anchor_focused);
    assert_eq!(
        legacy.excluded_file_ids,
        ["previously-excluded", "not-present"]
    );
    catalog
        .save_review_screening_position(Some("anchor"), true, ScreeningOrder::Title)
        .unwrap();
    let reopened = Catalog::open(&path).unwrap();
    let restored = reopened.review_screening().unwrap();
    assert_eq!(restored.excluded_file_ids, legacy.excluded_file_ids);
    assert_eq!(restored.page, 0);
    assert_eq!(restored.anchor_file_id.as_deref(), Some("anchor"));
    assert_eq!(restored.sort_order, ScreeningOrder::Title);
    assert!(restored.anchor_focused);
    reopened
        .save_review_screening(vec!["changed-exclusion".into()], 0)
        .unwrap();
    assert_eq!(
        reopened.review_screening().unwrap().anchor_file_id,
        restored.anchor_file_id
    );
    reopened
        .save_review_screening_position(Some("visible"), false, ScreeningOrder::Registered)
        .unwrap();
    let scrolled = reopened.review_screening().unwrap();
    assert_eq!(scrolled.excluded_file_ids, ["changed-exclusion"]);
    assert_eq!(scrolled.anchor_file_id.as_deref(), Some("visible"));
    assert!(!scrolled.anchor_focused);
    assert!(
        reopened
            .save_review_screening_position(None, true, ScreeningOrder::Title)
            .is_err()
    );
    assert!(
        reopened
            .save_review_screening_position(Some(""), false, ScreeningOrder::Title)
            .is_err()
    );
    assert_eq!(
        reopened.review_screening().unwrap().sort_order,
        ScreeningOrder::Registered
    );
}

#[test]
fn delayed_scroll_cannot_recreate_screening_during_a_session_or_terminal_receipt() {
    use rosemary_core::review_screening::ScreeningOrder;
    let directory = tempdir().unwrap();
    let path = directory.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    db.execute(
        "INSERT INTO review_sessions(id,version,status,draft_json) VALUES('review',1,'draft','{}')",
        [],
    )
    .unwrap();
    for status in ["draft", "approved", "complete"] {
        db.execute("UPDATE review_sessions SET status=?", [status])
            .unwrap();
        assert!(catalog.has_unfinished_review().unwrap());
        catalog
            .save_review_screening_position(Some("late"), false, ScreeningOrder::Title)
            .unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM review_screening", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    db.execute("UPDATE review_sessions SET dismissed=1", [])
        .unwrap();
    assert!(!catalog.has_unfinished_review().unwrap());
}
