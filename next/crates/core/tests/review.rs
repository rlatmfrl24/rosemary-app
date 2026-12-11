use rosemary_core::{Catalog, CatalogQuery, Library, ReviewDecision};
use rusqlite::{Connection, params};
use std::{fs, path::Path};
use tempfile::tempdir;
mod common;

fn seed(dir: &Path) -> Catalog {
    let c = Catalog::open(dir.join("data/catalog.sqlite")).unwrap();
    fs::create_dir_all(dir.join("books")).unwrap();
    let db = Connection::open(dir.join("data/catalog.sqlite")).unwrap();
    for id in ["one", "two"] {
        let p = dir.join(format!("books/{id}.zip"));
        fs::write(&p, b"archive bytes").unwrap();
        db.execute(
            "INSERT INTO works(id,display_title,sort_title) VALUES(?1,'한글 책','한글 책')",
            [id],
        )
        .unwrap();
        db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state,collection) VALUES(?1,?1,?2,?2,?3,13,?4,?5,'available','new')",params![id,p.to_string_lossy(),dir.join("books").to_string_lossy(),common::stamp(&p).split(':').nth(3).unwrap(),common::stamp(&p)]).unwrap();
        db.execute(
            "INSERT INTO search_documents(file_id,text) VALUES(?,'한글 책')",
            [id],
        )
        .unwrap();
    }
    c
}

#[test]
fn decisions_persist_without_changing_files_and_clear_is_versioned() {
    let dir = tempdir().unwrap();
    let c = seed(dir.path());
    let l = Library::new(c.clone());
    let p = dir.path().join("books/one.zip");
    let before = common::stamp(&p);
    assert!(l.review_queue().unwrap().is_empty());
    let saved = l.save_review("one", &ReviewDecision::Keep).unwrap();
    assert_eq!(saved.version, 1);
    assert!(!saved.applied);
    l.save_review("two", &ReviewDecision::Discard).unwrap();
    assert_eq!(common::stamp(&p), before);
    assert!(dir.path().join("books/two.zip").is_file());
    let reopened = Catalog::open(dir.path().join("data/catalog.sqlite")).unwrap();
    assert_eq!(Library::new(reopened).review_queue().unwrap().len(), 2);
    let changed = l.save_review("one", &ReviewDecision::Discard).unwrap();
    assert_eq!(changed.version, 2);
    let cleared = l.save_review("one", &ReviewDecision::Clear).unwrap();
    assert_eq!(cleared.version, 3);
    assert_eq!(l.review_queue().unwrap().len(), 1);
    let db = Connection::open(dir.path().join("data/catalog.sqlite")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM review_history WHERE file_id='one'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        3
    );
}

#[test]
fn rejects_changed_or_unverified_files_without_saving_a_decision() {
    let dir = tempdir().unwrap();
    let c = seed(dir.path());
    let l = Library::new(c);
    common::replace_preserving_size_and_mtime(&dir.path().join("books/one.zip"));
    assert!(l.save_review("one", &ReviewDecision::Keep).is_err());
    let db = Connection::open(dir.path().join("data/catalog.sqlite")).unwrap();
    db.execute(
        "UPDATE files SET file_state='unverified' WHERE id='two'",
        [],
    )
    .unwrap();
    assert!(l.save_review("two", &ReviewDecision::Discard).is_err());
    assert!(l.save_review("unknown", &ReviewDecision::Keep).is_err());
    assert!(l.review_queue().unwrap().is_empty());
}

#[test]
fn filters_review_decisions_without_treating_existing_store_as_reviewed() {
    let dir = tempdir().unwrap();
    let c = seed(dir.path());
    let l = Library::new(c.clone());
    l.save_review("one", &ReviewDecision::Keep).unwrap();
    for (review, total) in [
        ("all", 2),
        ("unreviewed", 1),
        ("keep", 1),
        ("discard", 0),
        ("applied", 0),
    ] {
        assert_eq!(
            c.query(&CatalogQuery {
                review: review.into(),
                ..Default::default()
            })
            .unwrap()
            .total,
            total
        );
    }
    assert_eq!(c.detail("one").unwrap().review_decision, "keep");
    assert!(
        c.query(&CatalogQuery {
            review: "invalid".into(),
            ..Default::default()
        })
        .is_err()
    );
}

#[test]
fn queue_does_not_hide_keep_decisions_behind_two_hundred_discard_records() {
    let d = tempdir().unwrap();
    let c = seed(d.path());
    let l = Library::new(c);
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    db.execute_batch("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<201) INSERT INTO works(id,display_title) SELECT 'extra'||x,printf('기록 %03d',x) FROM n; INSERT INTO editions(id,work_id) SELECT id,id FROM works WHERE id LIKE 'extra%'; INSERT INTO files(id,edition_id,current_path,path_key) SELECT id,id,id,id FROM works WHERE id LIKE 'extra%'; INSERT INTO file_reviews(file_id,decision,version) SELECT id,CASE WHEN id='extra201' THEN 'keep' ELSE 'discard' END,1 FROM works WHERE id LIKE 'extra%';").unwrap();
    let queue = l.review_queue().unwrap();
    assert_eq!(queue.len(), 201);
    assert_eq!(queue.iter().filter(|r| r.decision == "keep").count(), 1);
}
