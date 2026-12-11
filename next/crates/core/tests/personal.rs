use rosemary_core::{Catalog, CatalogQuery, Library, ReviewDecision};
use rusqlite::{Connection, params};
use tempfile::tempdir;
mod common;
fn seed(db: &Connection, id: &str, role: &str, state: &str) {
    db.execute(
        "INSERT INTO works(id,display_title,sort_title) VALUES(?1,?1,?1)",
        [id],
    )
    .unwrap();
    db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
        .unwrap();
    db.execute("INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state) VALUES(?1,?1,?1||'.zip',?1,?2,?3)",params![id,role,state]).unwrap();
    db.execute(
        "INSERT INTO edition_artists(edition_id,name) VALUES(?,'Old Name')",
        [id],
    )
    .unwrap();
}
#[test]
fn personal_marks_persist_and_aliases_do_not_orphan_follows() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    seed(&db, "a", "favorite", "available");
    assert!(!c.personal_state("a").unwrap().favorite);
    c.set_favorite("a", true).unwrap();
    c.follow_artist("  Old Name  ", true).unwrap();
    c.set_artist_alias("old name", Some("New Name")).unwrap();
    let c = Catalog::open_existing(&path).unwrap();
    let s = c.personal_state("a").unwrap();
    assert!(s.favorite);
    assert!(s.artists[0].following);
    assert_eq!(s.artists[0].name, "New Name");
    assert_eq!(
        c.followed_artists()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>(),
        vec!["New Name"]
    );
    assert_eq!(
        c.query(&CatalogQuery {
            favorites_only: true,
            ..Default::default()
        })
        .unwrap()
        .total,
        1
    );
    c.follow_artist("new name", false).unwrap();
    c.set_favorite("a", false).unwrap();
    assert!(c.followed_artists().unwrap().is_empty());
    assert!(!c.personal_state("a").unwrap().favorite);
    assert_eq!(c.detail("a").unwrap().collection, "favorite");
    assert!(c.set_favorite("missing", true).is_err());
    assert!(c.follow_artist(" ", true).is_err());
}
#[test]
fn followed_artist_shelves_count_active_works_and_bound_real_previews() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for n in 0..10 {
        let role = ["store", "favorite", "favorite-artist"][n % 3];
        seed(&db, &format!("book{n:02}"), role, "available");
    }
    for (id, role, state) in [
        ("missing", "store", "missing"),
        ("new", "new", "available"),
        ("trashed", "store", "trashed"),
        ("removed", "store", "source_removed"),
        ("moved", "store", "source_moved"),
        ("deleted", "store", "deleted"),
    ] {
        seed(&db, id, role, state);
    }
    db.execute(
        "INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state)
         VALUES('a-copy','book00','copy.rar','a-copy','favorite','available')",
        [],
    )
    .unwrap();
    c.follow_artist("Old Name", true).unwrap();
    c.set_artist_alias("Old Name", Some("New Name")).unwrap();
    c.follow_artist("작품 없는 작가", true).unwrap();

    let shelves = c.followed_artist_shelves().unwrap();
    assert_eq!(shelves.len(), 2);
    assert_eq!(shelves[0].artist.name, "New Name");
    assert_eq!(shelves[0].artist.key, "new name");
    assert_eq!(shelves[0].work_count, 11);
    assert_eq!(
        shelves[0]
            .previews
            .iter()
            .map(|book| (book.file_id.clone(), book.title.clone(), book.can_preview))
            .collect::<Vec<_>>(),
        (0..8)
            .map(|n| (format!("book{n:02}"), format!("book{n:02}"), true))
            .collect::<Vec<_>>()
    );
    assert_eq!(shelves[1].work_count, 0);
    assert!(shelves[1].previews.is_empty());
}

#[test]
fn creator_shelves_keep_typed_follows_series_membership_and_edition_credits_separate() {
    use rosemary_core::{CreatorKind, CreatorPlacement};
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for id in ["one", "two", "loose", "trash"] {
        seed(
            &db,
            id,
            "store",
            if id == "trash" {
                "trashed"
            } else {
                "available"
            },
        );
    }
    db.execute("DELETE FROM edition_artists WHERE edition_id='two'", [])
        .unwrap();
    db.execute("UPDATE files SET collection='new' WHERE id='one'", [])
        .unwrap();
    db.execute("INSERT INTO edition_tags VALUES('one','group','OLD NAME'),('loose','group','old name'),('two','게시처','게시 전용')",[]).unwrap();
    assert!(
        c.create_series_for_book("시리즈", "trash", Some(2))
            .is_err()
    );
    let sid = c
        .create_series_for_book("시리즈", "one", Some(2))
        .unwrap()
        .id;
    assert!(
        c.create_series_for_book("시리즈", "loose", Some(3))
            .is_err()
    );
    assert!(c.book_organization("loose").unwrap().series.is_empty());
    assert_eq!(c.detail("one").unwrap().collection, "new");
    c.assign_series("two", &sid, Some(1), false).unwrap();
    let mut browse = rosemary_core::CatalogBrowseQuery {
        selected_file_id: Some("one".into()),
        ..Default::default()
    };
    let cache = rosemary_core::CatalogBrowseCache::default();
    assert!(c.browse(&browse, &cache).unwrap().selected_index.is_none());
    browse.filter.series = Some(sid.clone());
    let page = c.browse(&browse, &cache).unwrap();
    assert_eq!((page.total, page.selected_index), (2, Some(1)));
    let catalog = c.overview().unwrap().catalog_id;
    let placement = serde_json::from_value::<CreatorPlacement>(
        serde_json::json!({"seriesId":sid,"role":"joint","name":"공동 서가","label":"별도 표시명"}),
    )
    .unwrap();
    assert_eq!(
        c.set_creator_placements(&catalog, std::slice::from_ref(&placement))
            .unwrap(),
        1
    );
    assert_eq!(c.set_creator_placements(&catalog, &[placement]).unwrap(), 0);
    use rosemary_core::SeriesShelfFilter;
    for query in ["시리즈", "별도 표시명", "공동 서가"] {
        let index = c
            .filtered_series_shelves(query, 0, SeriesShelfFilter::Joint)
            .unwrap();
        assert_eq!(index.total, 1);
        assert_eq!(index.items[0].id, sid);
        assert_eq!(index.items[0].name, "시리즈");
        assert_eq!(index.items[0].label.as_deref(), Some("별도 표시명"));
    }
    assert_eq!(
        c.filtered_series_shelves("", 0, SeriesShelfFilter::Circle)
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        c.filtered_series_shelves("", 0, SeriesShelfFilter::Uncredited)
            .unwrap()
            .total,
        1
    );
    c.follow_artist("작품 없는 관심 작가", true).unwrap();
    c.follow_creator(CreatorKind::Circle, "OLD NAME", true)
        .unwrap();
    let c = Catalog::open_existing(&path).unwrap();
    let dirs = c.creator_directory().unwrap();
    assert!(dirs[..2].iter().all(|r| r.following));
    assert!(dirs[2..].iter().all(|r| !r.following));
    assert_eq!(dirs.iter().filter(|r| r.key == "old name").count(), 2);
    assert!(!dirs.iter().any(|r| r.name == "게시 전용"));
    let circle = c.creator_shelf(CreatorKind::Circle, "Old Name", 0).unwrap();
    assert_eq!(
        (circle.series[0].matched, circle.series[0].work_count),
        (1, 2)
    );
    assert_eq!(circle.singles.items[0].file_id, "loose");
    let joint = c.creator_shelf(CreatorKind::Joint, "공동 서가", 0).unwrap();
    assert_eq!(joint.series[0].work_count, 2);
    assert_eq!(joint.singles.total, 0);
    let volumes = c.creator_series_books(&sid, 0).unwrap();
    assert_eq!(
        volumes
            .items
            .iter()
            .map(|b| b.file_id.as_str())
            .collect::<Vec<_>>(),
        ["two", "one"]
    );
    assert!(volumes.items[0].artists.is_empty());
    assert_eq!(volumes.items[1].circles, ["OLD NAME"]);
    c.follow_creator(CreatorKind::Circle, "old name", false)
        .unwrap();
    assert!(
        !c.creator_directory()
            .unwrap()
            .iter()
            .find(|x| x.kind == CreatorKind::Circle)
            .unwrap()
            .following
    );
}

#[test]
fn uncredited_shelf_keeps_each_active_file_including_new_and_circle_only_works() {
    use rosemary_core::CreatorKind;
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for (id, role, state) in [
        ("circle", "store", "available"),
        ("new", "new", "available"),
        ("known", "store", "available"),
        ("gone", "store", "trashed"),
    ] {
        seed(&db, id, role, state);
    }
    db.execute_batch("UPDATE edition_artists SET name='N／A' WHERE edition_id<>'known';
        INSERT INTO edition_tags VALUES('circle','group','Named Circle');
        INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state) VALUES('other-copy','circle','copy.zip','copy','favorite','available')").unwrap();
    let dir = c.creator_directory().unwrap();
    let entry = dir
        .iter()
        .find(|e| e.kind == CreatorKind::Uncredited)
        .unwrap();
    assert_eq!(entry.work_count, 3);
    assert!(!entry.following);
    let shelf = c.creator_shelf(entry.kind, &entry.key, 0).unwrap();
    let mut ids: Vec<_> = shelf
        .singles
        .items
        .iter()
        .map(|b| b.file_id.as_str())
        .collect();
    ids.sort();
    assert_eq!(ids, ["circle", "new", "other-copy"]);
    assert!(c.follow_creator(entry.kind, &entry.key, true).is_err());
}

#[test]
fn random_review_prioritizes_unseen_and_excludes_previous_judgments() {
    let d = tempdir().unwrap();
    let c = Catalog::open(d.path().join("catalog.sqlite")).unwrap();
    let db = Connection::open(d.path().join("catalog.sqlite")).unwrap();
    for (id, role, state) in [
        ("a", "store", "available"),
        ("b", "favorite", "available"),
        ("c", "favorite-artist", "available"),
        ("new", "new", "available"),
        ("missing", "store", "missing"),
        ("discard", "store", "available"),
    ] {
        seed(&db, id, role, state);
    }
    db.execute(
        "INSERT INTO file_reviews(file_id,decision,version) VALUES('discard','discard',1)",
        [],
    )
    .unwrap();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let reopened = Catalog::open_existing(d.path().join("catalog.sqlite")).unwrap();
        let p = reopened.random_review(&[]).unwrap();
        assert_eq!(p.total, 3);
        assert_eq!(p.remaining, 3);
        let i = p.item.unwrap();
        assert!(["a", "b", "c"].contains(&i.entry.file_id.as_str()));
        assert!(!seen.contains(&i.work_id));
        assert_eq!(serde_json::to_value(&i).unwrap()["presentations"], 1);
        seen.push(i.work_id);
    }
    let repeated = c.random_review(&[]).unwrap().item.unwrap();
    assert_eq!(serde_json::to_value(&repeated).unwrap()["presentations"], 2);
    let p = c.random_review(&seen).unwrap();
    assert!(p.item.is_none());
    assert_eq!(p.remaining, 0);
    assert_eq!(
        db.query_row("SELECT count(*) FROM review_history", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert!(c.random_review(&[String::new()]).is_err());
}
#[test]
fn reading_a_presentation_is_free_and_completing_it_skips_equivalent_editions() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for id in ["a", "b", "other"] {
        seed(&db, id, "store", "available");
    }
    db.execute("INSERT INTO edition_groups VALUES('a','a'),('b','a')", [])
        .unwrap();
    assert!(c.complete_random_review("other").is_err());

    let shown = c.random_review(&["other".into()]).unwrap().item.unwrap();
    assert_eq!(shown.presentations, 1);
    let again = c
        .current_random_review(&shown.entry.file_id)
        .unwrap()
        .unwrap();
    assert_eq!(again.item.unwrap().presentations, 1);
    c.complete_random_review(&shown.entry.file_id).unwrap();
    c.complete_random_review(&shown.entry.file_id).unwrap();

    let reopened = Catalog::open_existing(&path).unwrap();
    assert!(
        reopened
            .current_random_review(&shown.entry.file_id)
            .unwrap()
            .is_none()
    );
    let next = reopened.random_review(&[]).unwrap();
    assert_eq!(next.total, 1);
    assert_eq!(next.item.unwrap().entry.file_id, "other");
    assert_eq!(
        db.query_row("SELECT count(*) FROM file_reviews", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn random_review_scores_compare_other_favorites_separately_from_catalog_history() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for id in ["sample", "favorite", "regular"] {
        seed(&db, id, "store", "available");
    }
    c.set_favorite("sample", true).unwrap();
    c.set_favorite("favorite", true).unwrap();
    c.follow_artist("Old Name", true).unwrap();
    let scores = c.random_review_scores("sample").unwrap();
    assert_eq!(scores.catalog.score, 72);
    assert_eq!(scores.favorites.score, 31);
    assert_eq!(scores.favorites.reasons[0].works, 1);
    c.set_favorite("favorite", false).unwrap();
    assert_eq!(c.random_review_scores("sample").unwrap().favorites.score, 0);
}
#[test]
fn stored_keep_does_not_create_another_retention_job_and_discard_never_deletes() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    seed(&db, "a", "store", "available");
    let book = d.path().join("a.zip");
    std::fs::write(&book, b"archive").unwrap();
    let stamp = common::stamp(&book);
    db.execute("UPDATE files SET current_path=?,root_path=?,file_size=7,modified_ns=?,native_stamp=? WHERE id='a'",params![book.to_string_lossy(),d.path().to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
    let l = Library::new(c);
    assert!(
        l.save_stored_review("a", &ReviewDecision::Keep)
            .unwrap()
            .applied
    );
    assert!(l.review_queue().unwrap().is_empty());
    assert!(
        !l.save_stored_review("a", &ReviewDecision::Discard)
            .unwrap()
            .applied
    );
    assert_eq!(l.review_queue().unwrap().len(), 1);
    assert_eq!(std::fs::read(&book).unwrap(), b"archive");
    l.save_stored_review("a", &ReviewDecision::Clear).unwrap();
    assert!(l.review_queue().unwrap().is_empty());
    assert_eq!(common::stamp(&book), stamp);
}

#[test]
fn favorites_and_random_sampling_follow_confirmed_work_groups() {
    use rosemary_core::{RelationDecision, RelationKind};
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for id in ["a", "b"] {
        seed(&db, id, "store", "available");
        let p = d.path().join(format!("{id}.zip"));
        std::fs::write(&p, b"archive").unwrap();
        let stamp = common::stamp(&p);
        db.execute("UPDATE files SET current_path=?,root_path=?,file_size=7,modified_ns=?,native_stamp=? WHERE id=?",params![p.to_string_lossy(),d.path().to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp,id]).unwrap();
    }
    c.set_favorite("a", true).unwrap();
    c.follow_artist("Old Name", true).unwrap();
    let r = c.propose_relation("a", "b").unwrap();
    let l = Library::new(c.clone());
    let r = l
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Edition,
                reverse: false,
                series_id: None,
            },
        )
        .unwrap();
    assert!(c.personal_state("b").unwrap().favorite);
    assert_eq!(
        c.query(&CatalogQuery {
            favorites_only: true,
            ..Default::default()
        })
        .unwrap()
        .total,
        2
    );
    assert_eq!(c.random_review(&[]).unwrap().total, 1);
    let shelves = c.followed_artist_shelves().unwrap();
    assert_eq!(shelves[0].work_count, 1);
    assert_eq!(shelves[0].previews.len(), 1);
    l.decide_relation(&r.id, r.version, &RelationDecision::Reset)
        .unwrap();
    assert!(c.personal_state("a").unwrap().favorite);
    assert!(!c.personal_state("b").unwrap().favorite);
    assert_eq!(c.random_review(&[]).unwrap().total, 2);
    assert_eq!(c.followed_artist_shelves().unwrap()[0].work_count, 2);
    common::replace_preserving_size_and_mtime(&d.path().join("a.zip"));
    assert!(l.save_stored_review("a", &ReviewDecision::Clear).is_err());
    assert!(l.save_stored_review("a", &ReviewDecision::Keep).is_err());
}

#[test]
fn migrates_v9_with_consistent_backup_and_preserves_file_and_review_identity() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    db.execute(
        "INSERT INTO file_reviews(file_id,decision,version) VALUES('a','discard',3)",
        [],
    )
    .unwrap();
    let catalog_id = c.overview().unwrap().catalog_id;
    db.execute_batch(include_str!("common/rollback_quick.sql"))
        .unwrap();
    db.execute_batch(
        "DROP TABLE random_review_progress;ALTER TABLE edition_artists DROP COLUMN inferred_from;DROP TABLE stored_archive_trash;ALTER TABLE retention_batches DROP COLUMN from_reading_queue;DROP TABLE new_archive_deletions;DROP VIEW visible_intake_items;DROP TABLE intake_dismissals;DROP TABLE work_favorites;DROP TABLE followed_artists;PRAGMA user_version=9;",
    )
    .unwrap();
    drop(db);
    let c = Catalog::open(&p).unwrap();
    assert_eq!(c.overview().unwrap().catalog_id, catalog_id);
    assert_eq!(c.detail("a").unwrap().review_decision, "discard");
    let b = Connection::open(d.path().join("backups/schema-9.sqlite")).unwrap();
    assert_eq!(
        b.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        9
    );
    assert_eq!(
        b.query_row("SELECT id FROM files", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "a"
    );
}

#[test]
fn followed_source_artist_with_outer_whitespace_uses_the_canonical_shelf() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    db.execute("UPDATE edition_artists SET name='  Old Name  '", [])
        .unwrap();
    c.follow_artist("Old Name", true).unwrap();
    c.set_artist_alias("Old Name", Some("New Name")).unwrap();
    assert!(c.personal_state("a").unwrap().artists[0].following);
    assert_eq!(c.personal_state("a").unwrap().artists[0].name, "New Name");
    assert_eq!(
        c.query(&CatalogQuery {
            artist: Some("new name".into()),
            ..Default::default()
        })
        .unwrap()
        .total,
        1
    );
}

#[test]
fn marking_interest_does_not_invalidate_the_entire_relationship_index() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    c.refresh_curation().unwrap();
    c.follow_artist("작가", true).unwrap();
    let (epoch, revision): (i64, i64) = db
        .query_row(
            "SELECT (SELECT revision FROM curation_epoch),revision FROM catalog_meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(epoch, revision);
    db.execute("UPDATE curation_epoch SET revision=-1", [])
        .unwrap();
    c.follow_artist("작가", false).unwrap();
    assert_eq!(
        db.query_row("SELECT revision FROM curation_epoch", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        -1
    );
}

#[test]
fn a_seen_work_stays_excluded_when_its_relationship_group_changes() {
    use rosemary_core::{RelationDecision, RelationKind};
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    for id in ["a", "z"] {
        seed(&db, id, "store", "available");
        let p = d.path().join(format!("{id}.zip"));
        std::fs::write(&p, b"archive").unwrap();
        let stamp = common::stamp(&p);
        db.execute("UPDATE files SET current_path=?,root_path=?,file_size=7,modified_ns=?,native_stamp=? WHERE id=?",params![p.to_string_lossy(),d.path().to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp,id]).unwrap();
    }
    let r = c.propose_relation("a", "z").unwrap();
    Library::new(c.clone())
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Edition,
                reverse: false,
                series_id: None,
            },
        )
        .unwrap();
    for seen in ["a", "z"] {
        assert!(
            c.random_review(&[seen.into()]).unwrap().item.is_none(),
            "previously seen member must exclude the new combined work"
        );
    }
}

#[test]
fn a_round_can_continue_past_one_thousand_works_without_reset() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    db.execute_batch("BEGIN").unwrap();
    for n in 0..1050 {
        seed(&db, &format!("w{n}"), "store", "available");
    }
    db.execute_batch("COMMIT").unwrap();
    let excluded = (0..1001).map(|n| format!("w{n}")).collect::<Vec<_>>();
    let page = c.random_review(&excluded).unwrap();
    assert_eq!(page.remaining, 49);
    assert!(!excluded.contains(&page.item.unwrap().work_id));
}
#[test]
fn following_an_existing_alias_tracks_its_source_when_retargeted_or_reset() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    c.set_artist_alias("Old Name", Some("Name B")).unwrap();
    c.follow_artist("Old Name", true).unwrap();
    c.set_artist_alias("Old Name", Some("Name C")).unwrap();
    assert!(c.personal_state("a").unwrap().artists[0].following);
    assert_eq!(
        serde_json::to_value(c.followed_artists().unwrap()).unwrap()[0]
            .as_object()
            .map(|v| v["name"].as_str().unwrap())
            .unwrap_or(""),
        "Name C"
    );
    c.set_artist_alias("Old Name", None).unwrap();
    assert!(c.personal_state("a").unwrap().artists[0].following);
}
#[test]
fn personal_reads_and_marks_do_not_build_relationship_candidates() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    c.personal_state("a").unwrap();
    c.set_favorite("a", true).unwrap();
    c.random_review(&[]).unwrap();
    c.query(&CatalogQuery {
        favorites_only: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM curation_books", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn invalid_source_artist_does_not_disable_favorites_or_valid_artists() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    db.execute(
        "INSERT INTO edition_artists(edition_id,name) VALUES('a',?)",
        ["x".repeat(201)],
    )
    .unwrap();
    let state = c.set_favorite("a", true).unwrap();
    assert!(state.favorite);
    assert_eq!(state.artists.len(), 1);
    assert!(c.personal_state("a").unwrap().favorite);
}
#[test]
fn an_incomplete_old_migration_backup_is_preserved_and_does_not_block_retry() {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(&p).unwrap();
    seed(&db, "a", "store", "available");
    db.execute_batch(include_str!("common/rollback_quick.sql"))
        .unwrap();
    db.execute_batch(
        "DROP TABLE random_review_progress;ALTER TABLE edition_artists DROP COLUMN inferred_from;DROP TABLE stored_archive_trash;ALTER TABLE retention_batches DROP COLUMN from_reading_queue;DROP TABLE new_archive_deletions;DROP VIEW visible_intake_items;DROP TABLE intake_dismissals;DROP TABLE work_favorites;DROP TABLE followed_artists;PRAGMA user_version=9;",
    )
    .unwrap();
    drop(db);
    drop(c);
    std::fs::create_dir(d.path().join("backups")).unwrap();
    let old = d.path().join("backups/schema-9.sqlite");
    std::fs::write(&old, b"incomplete").unwrap();
    let c = Catalog::open(&p).unwrap();
    assert_eq!(c.overview().unwrap().files, 1);
    assert_eq!(std::fs::read(old).unwrap(), b"incomplete");
}
