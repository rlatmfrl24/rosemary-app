use rosemary_core::{
    Catalog, Intake, IntakeSettings, Library, ReadingQueueQuery, RelationDecision, RelationKind,
};
use rusqlite::{Connection, params};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::{TempDir, tempdir};

fn setup() -> (TempDir, Catalog, Connection) {
    let d = tempdir().unwrap();
    let p = d.path().join("catalog.sqlite");
    let c = Catalog::open(&p).unwrap();
    let db = Connection::open(p).unwrap();
    (d, c, db)
}
fn archive_path(db: &Connection, id: &str) -> PathBuf {
    Path::new(db.path().unwrap()).with_file_name(format!("{id}.zip"))
}
fn seed(db: &Connection, id: &str, collection: &str, artist: &str, tags: &[&str]) {
    db.execute(
        "INSERT INTO works(id,display_title,sort_title) VALUES(?1,?1,?1)",
        [id],
    )
    .unwrap();
    db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
        .unwrap();
    let path = archive_path(db, id);
    fs::write(&path, b"archive test data").unwrap();
    db.execute("INSERT INTO files(id,edition_id,current_path,path_key,collection,file_state) VALUES(?1,?1,?3,?1,?2,'available')",params![id,collection,path.to_string_lossy()]).unwrap();
    if !artist.is_empty() {
        db.execute(
            "INSERT INTO edition_artists(edition_id,name) VALUES(?,?)",
            params![id, artist],
        )
        .unwrap();
    }
    for tag in tags {
        let (ns, v) = tag.split_once(':').unwrap();
        db.execute("INSERT INTO edition_tags VALUES(?,?,?)", params![id, ns, v])
            .unwrap();
    }
}
fn decision(db: &Connection, id: &str, choice: &str) {
    db.execute("INSERT INTO file_reviews(file_id,decision,version) VALUES(?,?,1) ON CONFLICT(file_id) DO UPDATE SET decision=excluded.decision,version=version+1",params![id,choice]).unwrap();
}
fn preferred(db: &Connection, tags: &[&str]) {
    let s = IntakeSettings {
        preferred: tags.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    };
    db.execute("INSERT INTO app_settings VALUES('intake',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[serde_json::to_string(&s).unwrap()]).unwrap();
}

#[test]
fn hidden_books_leave_the_queue_counts_and_focus_but_keep_their_preference_history() {
    let (_dir, catalog, db) = setup();
    seed(&db, "skipped", "new", "작가", &[]);
    seed(&db, "missing", "new", "작가", &[]);
    seed(&db, "kept", "store", "작가", &[]);
    seed(&db, "remaining", "new", "작가", &[]);
    db.execute(
        "UPDATE files SET file_state='unverified' WHERE id='missing'",
        [],
    )
    .unwrap();
    let query = serde_json::from_value(serde_json::json!({
        "focusFileId": "skipped",
        "hiddenFileIds": ["skipped", "missing", "kept"],
    }))
    .unwrap();
    let page = catalog.reading_queue(&query).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.unavailable, 0);
    assert!(page.focused.is_none());
    assert_eq!(page.items[0].entry.file_id, "remaining");
    assert_eq!(page.items[0].score, 31);
    assert_eq!(page.profile.kept_works, 1);
    assert_eq!(
        catalog
            .reading_queue(&ReadingQueueQuery::default())
            .unwrap()
            .total,
        2,
    );
}

#[test]
fn a_preferred_detail_tag_rescores_reading_before_intake_is_configured() {
    let (_d, catalog, db) = setup();
    seed(&db, "plain", "new", "", &[]);
    seed(&db, "tagged", "new", "", &["ＴＨＥＭＥ :  Space\t Travel "]);
    let query = ReadingQueueQuery::default();
    let before = catalog.reading_queue(&query).unwrap();
    assert_eq!(before.items[0].entry.file_id, "plain");
    let tag = &catalog.detail("tagged").unwrap().tags[0];
    assert_eq!(
        before
            .items
            .iter()
            .find(|i| i.entry.file_id == "tagged")
            .unwrap()
            .tags,
        std::slice::from_ref(tag)
    );
    let intake = Intake::new(catalog.clone());
    let settings = intake.set_tag_preference(tag, "preferred").unwrap();
    assert_eq!(settings.preferred, ["theme:space travel"]);
    assert!(!intake.status(0).unwrap().configured);

    let ranked = catalog.reading_queue(&query).unwrap();
    assert_eq!(ranked.revision, before.revision + 1);
    assert_eq!(ranked.items[0].entry.file_id, "tagged");
    assert_eq!(ranked.items[0].score, 40);
    assert_eq!(ranked.items[0].reasons[0].value, "theme:space travel");

    intake.set_tag_preference(tag, "preferred").unwrap();
    assert_eq!(
        catalog.reading_queue(&query).unwrap().revision,
        ranked.revision
    );
    assert!(intake.set_tag_preference(tag, "unknown").is_err());
    assert!(
        intake
            .set_tag_preference("no namespace", "excluded")
            .is_err()
    );
    assert_eq!(intake.settings().unwrap().preferred, ["theme:space travel"]);
}

#[test]
fn new_does_not_train_and_discard_is_not_negative() {
    let (_d, c, db) = setup();
    seed(&db, "kept", "store", "보관 작가", &["other:space"]);
    seed(&db, "new-keep", "new", "판단 작가", &["other:adventure"]);
    decision(&db, "new-keep", "keep");
    seed(&db, "discard", "favorite", "삭제 작가", &["other:space"]);
    decision(&db, "discard", "discard");
    seed(&db, "unread", "new", "신작 작가", &["other:space"]);
    seed(&db, "other-unread", "new", "신작 작가", &["other:new"]);
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(p.profile.kept_works, 2);
    assert_eq!(p.profile.explicit_keeps, 1);
    assert_eq!(p.profile.legacy_kept_works, 1);
    assert_eq!(p.total, 2);
    let item = p
        .items
        .iter()
        .find(|i| i.entry.file_id == "unread")
        .unwrap();
    assert!(item.reasons.iter().all(|r| r.value != "신작 작가"));
    assert_eq!(
        item.reasons
            .iter()
            .find(|r| r.value == "other:space")
            .unwrap()
            .works,
        1
    );
    decision(&db, "discard", "clear");
    let newer = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(newer.profile.kept_works, 3);
    assert!(
        newer
            .items
            .iter()
            .find(|i| i.entry.file_id == "unread")
            .unwrap()
            .score
            >= item.score
    );
}
#[test]
fn ranks_preferred_artists_and_saved_tags_with_real_reasons() {
    let (_d, c, db) = setup();
    seed(
        &db,
        "stored",
        "store",
        "작가",
        &["other:adventure", "language:korean"],
    );
    seed(&db, "plain", "new", "", &[]);
    seed(&db, "tagged", "new", "", &["other:adventure"]);
    seed(&db, "artist", "new", "작가", &[]);
    seed(
        &db,
        "preferred",
        "new",
        "",
        &["other:space", "other:travel"],
    );
    preferred(&db, &["other:space", "other:travel"]);
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(
        p.items
            .iter()
            .map(|i| i.entry.file_id.as_str())
            .collect::<Vec<_>>(),
        ["preferred", "artist", "tagged", "plain"]
    );
    assert_eq!(p.items[0].score, 80);
    assert_eq!(p.items[1].score, 31);
    assert_eq!(p.items[2].score, 11);
    assert_eq!(p.items[1].reasons[0].value, "작가");
    assert_eq!(p.items[1].reasons[0].works, 1);
    assert!(
        p.items
            .iter()
            .flat_map(|i| &i.reasons)
            .all(|r| r.value != "language:korean")
    );
}
#[test]
fn deduplicates_work_and_resolves_artist_overrides() {
    let (_d, c, db) = setup();
    seed(&db, "a", "store", "Ａｕｔｈｏｒ", &["other:space"]);
    seed(&db, "b", "store", "author", &["other:space"]);
    seed(&db, "candidate", "new", "canonical", &["other:space"]);
    c.set_artist_alias("Author", Some("canonical")).unwrap();
    let r = c.propose_relation("a", "b").unwrap();
    Library::new(c.clone())
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Duplicate,
                series_id: None,
                reverse: false,
            },
        )
        .unwrap();
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(p.profile.kept_works, 1);
    assert_eq!(
        p.items[0]
            .reasons
            .iter()
            .find(|r| r.kind == "saved_artist")
            .unwrap()
            .works,
        1
    );
    c.set_book_artists("candidate", Some(vec!["다른 작가".into()]))
        .unwrap();
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(p.items[0].entry.artists, ["다른 작가"]);
    assert!(p.items[0].reasons.iter().all(|r| r.kind != "saved_artist"));
}
#[test]
fn missing_files_leave_the_queue_while_existing_unlinked_files_remain_visible() {
    let (d, c, db) = setup();
    seed(&db, "missing", "new", "", &["other:space"]);
    fs::remove_file(archive_path(&db, "missing")).unwrap();
    db.execute(
        "UPDATE files SET file_state='missing' WHERE id='missing'",
        [],
    )
    .unwrap();
    seed(&db, "unlinked", "new", "", &[]);
    seed(&db, "moved", "new", "", &[]);
    let original = archive_path(&db, "moved");
    let moved = d.path().join("another-path.zip");
    fs::rename(&original, &moved).unwrap();
    let query = ReadingQueueQuery {
        focus_file_id: Some("moved".into()),
        ..Default::default()
    };
    let p = c.reading_queue(&query).unwrap();
    assert_eq!(p.profile.kept_works, 0);
    assert_eq!(p.total, 1);
    assert_eq!(p.unavailable, 0);
    assert_eq!(p.items[0].entry.file_id, "unlinked");
    assert!(p.focused.is_none());
    assert_eq!(c.detail("missing").unwrap().file_state, "missing");
    assert_eq!(c.detail("moved").unwrap().file_state, "available");
    decision(&db, "unlinked", "keep");
    assert_eq!(c.reading_queue(&query).unwrap().total, 0);
    fs::rename(moved, original).unwrap();
    let restored = c.reading_queue(&query).unwrap();
    assert_eq!(restored.total, 1);
    assert_eq!(restored.focused.unwrap().entry.file_id, "moved");
}
#[test]
fn stable_pages_and_literal_korean_search() {
    let (_d, c, db) = setup();
    for n in 0..107 {
        seed(&db, &format!("책{n:03} １００％ [2]"), "new", "작가", &[]);
    }
    let mut ids = Vec::new();
    for offset in [0, 50, 100] {
        let p = c
            .reading_queue(&ReadingQueueQuery {
                offset,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(p.total, 107);
        ids.extend(p.items.into_iter().map(|i| i.entry.file_id));
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 107);
    assert_eq!(ids[0], "책000 １００％ [2]");
    for text in ["책000 100% [2]", "작가 책000"] {
        assert_eq!(
            c.reading_queue(&ReadingQueueQuery {
                text: text.into(),
                ..Default::default()
            })
            .unwrap()
            .total,
            1
        );
    }
    assert!(
        c.reading_queue(&ReadingQueueQuery {
            limit: 201,
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        c.reading_queue(&ReadingQueueQuery {
            order: "auto_keep".into(),
            ..Default::default()
        })
        .is_err()
    );
}
#[test]
fn reading_is_read_only_and_does_not_warm_curation() {
    let (d, c, db) = setup();
    seed(&db, "one", "store", "작가", &["other:space"]);
    seed(&db, "new", "new", "작가", &["other:space"]);
    let changes: i64 = db
        .query_row("SELECT total_changes()", [], |r| r.get(0))
        .unwrap();
    let dirty: i64 = db
        .query_row("SELECT count(*) FROM curation_dirty", [], |r| r.get(0))
        .unwrap();
    let before = ["catalog.sqlite", "catalog.sqlite-wal"]
        .map(|f| std::fs::read(d.path().join(f)).unwrap_or_default());
    for _ in 0..2 {
        assert_eq!(
            c.reading_queue(&ReadingQueueQuery::default())
                .unwrap()
                .items[0]
                .score,
            42
        );
    }
    assert_eq!(
        before,
        ["catalog.sqlite", "catalog.sqlite-wal"]
            .map(|f| std::fs::read(d.path().join(f)).unwrap_or_default())
    );
    assert_eq!(
        changes,
        db.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0))
            .unwrap()
    );
    assert_eq!(
        dirty,
        db.query_row("SELECT count(*) FROM curation_dirty", [], |r| r
            .get::<_, i64>(0))
            .unwrap()
    );
}
#[test]
fn discarded_duplicate_is_not_a_negative_vote_against_other_kept_editions() {
    let (_d, c, db) = setup();
    seed(&db, "a", "store", "작가", &["other:kept"]);
    seed(&db, "b", "store", "작가", &["other:discarded-copy-only"]);
    seed(
        &db,
        "c",
        "new",
        "작가",
        &["other:kept", "other:discarded-copy-only"],
    );
    let r = c.propose_relation("a", "b").unwrap();
    Library::new(c.clone())
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Duplicate,
                series_id: None,
                reverse: false,
            },
        )
        .unwrap();
    decision(&db, "b", "discard");
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(p.profile.kept_works, 1);
    assert!(p.items[0].reasons.iter().any(|r| r.value == "other:kept"));
    assert!(
        p.items[0]
            .reasons
            .iter()
            .all(|r| r.value != "other:discarded-copy-only")
    );
}
#[test]
fn explicit_artist_preferences_follow_alias_and_manual_author_overrides() {
    let (_d, c, db) = setup();
    seed(&db, "new", "new", "Old", &["artist:Old"]);
    c.set_artist_alias("Old", Some("Canonical")).unwrap();
    preferred(&db, &["artist:old", "artist:canonical"]);
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    assert_eq!(p.profile.preferred_tags, 1);
    assert_eq!(p.items[0].score, 40);
    assert_eq!(p.items[0].reasons[0].value, "artist:canonical");
    c.set_book_artists("new", Some(vec!["Other".into()]))
        .unwrap();
    assert_eq!(
        c.reading_queue(&ReadingQueueQuery::default())
            .unwrap()
            .items[0]
            .score,
        0
    );
}
#[test]
fn author_keys_ignore_outer_whitespace_and_blank_names_do_not_train() {
    let (_d, c, db) = setup();
    seed(&db, "saved", "store", " Author ", &[]);
    seed(&db, "new", "new", "Ａｕｔｈｏｒ", &[]);
    seed(&db, "blank-kept", "store", "   ", &[]);
    seed(&db, "blank-new", "new", "   ", &[]);
    preferred(&db, &["artist:author"]);
    let p = c.reading_queue(&ReadingQueueQuery::default()).unwrap();
    let new = p.items.iter().find(|r| r.entry.file_id == "new").unwrap();
    assert_eq!(new.score, 71);
    let blank = p
        .items
        .iter()
        .find(|r| r.entry.file_id == "blank-new")
        .unwrap();
    assert_eq!(blank.score, 0);
    assert!(blank.entry.artists.is_empty());
    assert_eq!(
        db.query_row(
            "SELECT name FROM edition_artists WHERE edition_id='saved'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        " Author "
    );
}
#[test]
fn full_review_snapshot_includes_more_than_the_normal_page_limit() {
    let (_dir, catalog, db) = setup();
    for number in 0..205 {
        seed(&db, &format!("archive-{number:03}"), "new", "", &[]);
    }
    let query = ReadingQueueQuery {
        all: true,
        hidden_file_ids: vec!["archive-000".into()],
        focus_file_id: Some("archive-204".into()),
        ..Default::default()
    };
    let result = catalog.reading_queue(&query).unwrap();
    assert_eq!(result.total, 204);
    assert_eq!(result.items.len(), 204);
    assert_eq!(result.items[0].entry.file_id, "archive-001");
    assert_eq!(result.items[203].entry.file_id, "archive-204");
    assert_eq!(result.focused.unwrap().entry.file_id, "archive-204");
    assert!(
        catalog
            .reading_queue(&ReadingQueueQuery { offset: 1, ..query })
            .is_err()
    );
}

#[test]
fn focused_unreviewed_book_keeps_fresh_reasons_when_rank_moves_to_another_page() {
    let (_d, c, db) = setup();
    seed(&db, "saved", "store", "작가", &[]);
    for n in 0..64 {
        seed(
            &db,
            &format!("new{n:02}"),
            "new",
            "작가",
            if n == 0 { &[] } else { &["other:promoted"] },
        );
    }
    preferred(&db, &["other:promoted"]);
    let q = ReadingQueueQuery {
        focus_file_id: Some("new00".into()),
        ..Default::default()
    };
    let p = c.reading_queue(&q).unwrap();
    assert!(p.items.iter().all(|i| i.entry.file_id != "new00"));
    assert_eq!(p.focused.as_ref().unwrap().entry.file_id, "new00");
    assert_eq!(p.focused.as_ref().unwrap().score, 31);
    decision(&db, "new00", "keep");
    assert!(c.reading_queue(&q).unwrap().focused.is_none());
    assert!(
        c.reading_queue(&ReadingQueueQuery {
            focus_file_id: Some("saved".into()),
            ..Default::default()
        })
        .unwrap()
        .focused
        .is_none()
    );
}

#[test]
fn review_cache_reads_external_edits_and_file_presence_before_reusing_ranking() {
    let (_dir, catalog, db) = setup();
    seed(&db, "one", "new", "artist", &["theme:night"]);
    seed(&db, "two", "new", "other", &["theme:day"]);
    preferred(&db, &["theme:day"]);
    let mut cache = rosemary_core::ReadingQueueCache::default();
    let mut q = ReadingQueueQuery {
        all: true,
        ..Default::default()
    };
    let read = |cache: &mut rosemary_core::ReadingQueueCache, q: &ReadingQueueQuery| {
        cache.read(&catalog, q).unwrap()
    };
    let first = read(&mut cache, &q);
    assert_eq!(first.items[0].entry.file_id, "two");
    q.order = "registered".into();
    q.text = "night".into();
    q.focus_file_id = Some("two".into());
    let filtered = read(&mut cache, &q);
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.items[0].entry.file_id, "one");
    assert_eq!(filtered.focused.unwrap().entry.file_id, "two");

    db.execute(
        "UPDATE edition_tags SET value='dawn' WHERE edition_id='one'",
        [],
    )
    .unwrap();
    let changed = read(&mut cache, &q);
    assert_eq!(changed.revision, first.revision);
    assert_eq!(changed.total, 0);
    q.text.clear();
    fs::remove_file(archive_path(&db, "two")).unwrap();
    let missing = read(&mut cache, &q);
    assert_eq!(missing.total, 1);
    assert!(missing.focused.is_none());
    fs::write(archive_path(&db, "two"), b"restored").unwrap();
    assert_eq!(read(&mut cache, &q).total, 2);
    q.hidden_file_ids = vec!["one".into()];
    assert_eq!(read(&mut cache, &q).items[0].entry.file_id, "two");
    assert_eq!(read(&mut cache, &q).total, 1);
}

#[test]
fn reused_review_connection_checks_catalog_format_after_an_external_change() {
    let (_dir, catalog, db) = setup();
    let mut cache = rosemary_core::ReadingQueueCache::default();
    let query = ReadingQueueQuery::default();
    cache.read(&catalog, &query).unwrap();
    db.pragma_update(None, "user_version", 999).unwrap();
    assert!(matches!(
        cache.read(&catalog, &query),
        Err(rosemary_core::CatalogError::UnsupportedSchema { found: 999, .. })
    ));
}
