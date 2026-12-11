use rosemary_core::{Catalog, ReadingQueueQuery};
use rusqlite::{Connection, params};
use std::process::Command;
use tempfile::tempdir;
#[test]
fn reading_cli_matches_core_and_preserves_judgments() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for (id, collection) in [("kept", "store"), ("new", "new")] {
        db.execute("INSERT INTO works(id,display_title) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state) VALUES(?1,?1,?1,?1,?2,'available')",params![id,collection]).unwrap();
        db.execute(
            "INSERT INTO edition_artists(edition_id,name) VALUES(?,'작가')",
            [id],
        )
        .unwrap();
    }
    let expected =
        serde_json::to_value(c.reading_queue(&ReadingQueueQuery::default()).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["reading", "--data-dir", d.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let actual: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(actual, expected);
    let bad = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args([
            "reading",
            "--order",
            "auto_keep",
            "--data-dir",
            d.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert_eq!(
        db.query_row("SELECT count(*) FROM file_reviews", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn reading_does_not_migrate_an_old_catalog() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let db = Connection::open(&p).unwrap();
    db.execute_batch(include_str!("../../core/src/migrations/0001_catalog.sql"))
        .unwrap();
    db.execute_batch("PRAGMA application_id=1381191001;PRAGMA user_version=1;")
        .unwrap();
    drop(db);
    let before = std::fs::read(&p).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["reading", "--data-dir", d.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        std::fs::read(&p).unwrap() == before,
        "reading must not migrate a supplied catalog"
    );
    assert!(!r.status.success());
    assert!(!d.path().join("backups").exists());
}
#[test]
fn reading_does_not_initialize_a_missing_location() {
    let d = tempdir().unwrap();
    let missing = d.path().join("not-created");
    let r = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["reading", "--data-dir", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !missing.exists(),
        "reading must not create directories or catalog"
    );
    assert!(!r.status.success());
}
