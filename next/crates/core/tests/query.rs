use rosemary_core::{Catalog, CatalogQuery};
use rusqlite::{Connection, params};
use tempfile::tempdir;

fn seed(db: &Connection, id: &str, title: &str) {
    db.execute(
        "INSERT INTO works(id,display_title,sort_title) VALUES(?1,?2,?2)",
        params![id, title],
    )
    .unwrap();
    db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
        .unwrap();
    db.execute(
        "INSERT INTO files(id,edition_id,current_path,path_key) VALUES(?1,?1,?1,?1)",
        [id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO search_documents(file_id,text) VALUES(?1,?2)",
        params![id, title.to_lowercase()],
    )
    .unwrap();
}

#[test]
fn browse_windows_share_filters_revision_and_visible_anchors() {
    use rosemary_core::{CatalogBrowseCache, CatalogBrowseOrder, CatalogBrowseQuery};
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let db = Connection::open(path).unwrap();
    for i in 0..65 {
        seed(&db, &format!("{i:03}"), &format!("한글 장서 {i:03}"));
    }
    let cache = CatalogBrowseCache::default();
    let mut request = CatalogBrowseQuery {
        filter: CatalogQuery {
            text: "한글".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let first = catalog.browse(&request, &cache).unwrap();
    assert_eq!(first.total, 65);
    assert_eq!(first.items.len(), 50);
    assert_eq!(first.items[0].entry.file_id, "000");
    request.hidden_file_ids.push("001".into());
    request.anchor_file_id = Some("052".into());
    let second = catalog.browse(&request, &cache).unwrap();
    assert_eq!(
        (second.total, second.offset, second.anchor_index),
        (64, 50, Some(51))
    );
    assert_eq!(second.revision, first.revision);
    assert_eq!(second.items[0].entry.file_id, "051");
    request.anchor_file_id = None;
    request.order = CatalogBrowseOrder::Registered;
    assert_eq!(
        catalog.browse(&request, &cache).unwrap().items[0]
            .entry
            .file_id,
        "064"
    );
    request.filter.text = "없음".into();
    assert_eq!(catalog.browse(&request, &cache).unwrap().total, 0);
}

#[test]
fn browse_rank_excludes_own_equivalent_editions_and_refreshes_after_follow() {
    use rosemary_core::{CatalogBrowseCache, CatalogBrowseOrder, CatalogBrowseQuery};
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let db = Connection::open(path).unwrap();
    for id in ["a", "b", "c", "d"] {
        seed(&db, id, id);
    }
    db.execute_batch(
        "UPDATE files SET collection='store',file_state='available';
         UPDATE files SET file_state='missing' WHERE id='d';
         INSERT INTO edition_groups VALUES('a','same'),('b','same');
         INSERT INTO edition_artists(edition_id,name) VALUES('a','A   B'),('b','A B'),('c','다른 작가'),('d','A B');
         INSERT INTO edition_tags VALUES('a','other','공통'),('b','other','공통'),('c','other','공통'),('a','other','본인만'),('b','other','본인만');
         INSERT INTO file_reviews(file_id,decision,version) VALUES('d','discard',1);",
    )
    .unwrap();
    let query = CatalogBrowseQuery {
        order: CatalogBrowseOrder::Personalized,
        ..Default::default()
    };
    let cache = CatalogBrowseCache::default();
    let page = catalog.browse(&query, &cache).unwrap();
    let reasons = &page
        .items
        .iter()
        .find(|i| i.entry.file_id == "a")
        .unwrap()
        .recommendation
        .as_ref()
        .unwrap()
        .reasons;
    assert_eq!(reasons.len(), 1);
    assert_eq!(
        (&reasons[0].value[..], reasons[0].works, reasons[0].points),
        ("other:공통", 1, 11)
    );
    assert_eq!(page.items.last().unwrap().entry.file_id, "d");
    catalog.follow_artist("A B", true).unwrap();
    let changed = catalog.browse(&query, &cache).unwrap();
    let first = changed.items.first().unwrap();
    assert_eq!(first.entry.file_id, "a");
    let recommendation = first.recommendation.as_ref().unwrap();
    assert_eq!(recommendation.score, 51);
    assert!(
        recommendation
            .reasons
            .iter()
            .any(|r| r.kind == "followed_artist")
    );
    assert!(changed.revision > page.revision);
}

#[test]
fn migrates_v1_without_losing_identity() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/migrations/0001_catalog.sql"))
        .unwrap();
    db.execute_batch("PRAGMA application_id=1381191001; PRAGMA user_version=1; INSERT INTO works(id,display_title) VALUES('w','old'); INSERT INTO editions(id,work_id) VALUES('e','w'); INSERT INTO files(id,edition_id,current_path,path_key) VALUES('f','e','C:/book.zip','c:/book.zip');").unwrap();
    let id: String = db
        .query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))
        .unwrap();
    drop(db);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.overview().unwrap().catalog_id, id);
    assert_eq!(catalog.overview().unwrap().schema_version, 25);
    assert_eq!(catalog.detail("f").unwrap().file_id, "f");
    let backup = Connection::open_with_flags(
        dir.path().join("backups/schema-1.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        backup
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn searches_korean_and_literal_symbols() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let db = Connection::open(path).unwrap();
    seed(&db, "1", "가나다 작가 100% [2] \"blue\"");
    seed(&db, "2", "다른 책");
    for term in [
        "가나다",
        "작가",
        "100%",
        "[2]",
        "\"blue\"",
        "가나다 작가",
        "１００％",
    ] {
        assert_eq!(
            catalog
                .query(&CatalogQuery {
                    text: term.into(),
                    ..Default::default()
                })
                .unwrap()
                .total,
            1,
            "{term}"
        );
    }
    assert_eq!(
        catalog
            .query(&CatalogQuery {
                text: "NOT OR *".into(),
                ..Default::default()
            })
            .unwrap()
            .total,
        0
    );
}

#[test]
fn keeps_unlinked_files_visible() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    seed(&Connection::open(path).unwrap(), "unlinked", "원문 없는 책");
    assert_eq!(
        catalog.query(&CatalogQuery::default()).unwrap().items[0].file_id,
        "unlinked"
    );
    assert!(catalog.detail("unlinked").unwrap().sources.is_empty());
}

#[test]
fn pagination_has_no_duplicates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    let db = Connection::open(path).unwrap();
    for id in ["1", "2", "3"] {
        seed(&db, id, "same");
    }
    let a = catalog
        .query(&CatalogQuery {
            limit: 2,
            ..Default::default()
        })
        .unwrap();
    let b = catalog
        .query(&CatalogQuery {
            offset: 2,
            limit: 2,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(a.total, 3);
    assert_eq!(a.items.len(), 2);
    assert_eq!(b.items.len(), 1);
    assert!(!a.items.iter().any(|x| x.file_id == b.items[0].file_id));
    assert!(
        catalog
            .query(&CatalogQuery {
                limit: 201,
                ..Default::default()
            })
            .is_err()
    );
}

#[test]
fn schema_three_files_require_identity_revalidation() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../src/migrations/0001_catalog.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/migrations/0002_library_catalog.sql"))
        .unwrap();
    db.execute_batch(include_str!("../src/migrations/0003_legacy_import.sql"))
        .unwrap();
    db.execute_batch("PRAGMA application_id=1381191001; PRAGMA user_version=3; INSERT INTO works(id,display_title) VALUES('w','old'); INSERT INTO editions(id,work_id) VALUES('e','w'); INSERT INTO files(id,edition_id,current_path,path_key,file_state) VALUES('f','e','C:/old.zip','c:/old.zip','available'),('g','e','C:/moved.zip','c:/moved.zip','available'); INSERT INTO legacy_imports(id,profile_key,profile_dir,snapshot_path,snapshot_hash,settings_json,retention_json,preview_json) VALUES('i','p','p','C:/snapshot','hash','{}','[]','{}'); INSERT INTO file_path_history(file_id,previous_path,current_path,import_id) VALUES('g','C:/original.zip','C:/moved.zip','i');").unwrap();
    drop(db);
    let catalog = Catalog::open(&path).unwrap();
    assert_eq!(catalog.detail("f").unwrap().file_state, "unverified");
    assert_eq!(catalog.detail("g").unwrap().file_state, "conflict");
    assert_eq!(catalog.overview().unwrap().files, 2);
}
