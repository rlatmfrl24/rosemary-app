use rosemary_core::{Catalog, CatalogQuery, Library, RelationDecision, RelationKind};
use rusqlite::{Connection, params};
use std::{fs, io::Write, path::Path};
use tempfile::{TempDir, tempdir};

mod common;
struct Fixture {
    catalog: Catalog,
    path: std::path::PathBuf,
}
impl std::ops::Deref for Fixture {
    type Target = Catalog;
    fn deref(&self) -> &Catalog {
        &self.catalog
    }
}
fn setup() -> (TempDir, Fixture) {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let catalog = Catalog::open(&path).unwrap();
    (d, Fixture { catalog, path })
}
fn book(
    c: &Fixture,
    id: &str,
    title: &str,
    artist: &str,
    meta: Option<(&str, &str, &str, serde_json::Value)>,
) {
    let db = Connection::open(catalog_path(c)).unwrap();
    db.execute(
        "INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)",
        params![id, title, title],
    )
    .unwrap();
    db.execute(
        "INSERT INTO editions(id,work_id,language) VALUES(?1,?1,'korean')",
        [id],
    )
    .unwrap();
    if !artist.is_empty() {
        db.execute(
            "INSERT INTO edition_artists(edition_id,name) VALUES(?,?)",
            params![id, artist],
        )
        .unwrap();
    }
    if let Some((provider, gid, token, raw)) = meta {
        db.execute(
            "INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES(?,?,?,?)",
            params![provider, gid, token, raw.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO edition_sources(edition_id,provider,native_id) VALUES(?,?,?)",
            params![id, provider, gid],
        )
        .unwrap();
    }
}
fn catalog_path(c: &Fixture) -> &Path {
    &c.path
}

#[test]
fn relation_kind_filter_counts_before_pagination_and_uses_the_approved_kind() {
    let (d, c) = setup();
    for (id, title) in [("a", "연작 1"), ("b", "연작 2"), ("c", "별도 작품")] {
        book(&c, id, title, "한 작가", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    let suggested = c.propose_relation("a", "b").unwrap();
    c.propose_relation("a", "c").unwrap();
    let page = c
        .relation_page_by_kind("pending", Some(RelationKind::Sequel), 1)
        .unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items.is_empty());
    let l = Library::new(c.catalog.clone());
    l.decide_relation(
        &suggested.id,
        suggested.version,
        &RelationDecision::Approve {
            kind: RelationKind::Related,
            series_id: None,
            reverse: false,
        },
    )
    .unwrap();
    let page = c
        .relation_page_by_kind("accepted", Some(RelationKind::Related), 0)
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, suggested.id);
    assert_eq!(
        c.relation_page_by_kind("accepted", Some(RelationKind::Sequel), 0)
            .unwrap()
            .total,
        0
    );
}

#[test]
fn source_revision_wins_over_volume_and_never_crosses_provider_or_token() {
    let (_d, c) = setup();
    book(
        &c,
        "a",
        "작품 1",
        "작가",
        Some((
            "e-hentai",
            "100",
            "aaaaaaaaaa",
            serde_json::json!({"filecount":"2"}),
        )),
    );
    book(
        &c,
        "b",
        "작품 2",
        "작가",
        Some((
            "e-hentai",
            "101",
            "bbbbbbbbbb",
            serde_json::json!({"parent_gid":"100","parent_key":"aaaaaaaaaa","filecount":"3"}),
        )),
    );
    book(
        &c,
        "hitomi",
        "다른 책",
        "다른 작가",
        Some(("hitomi", "100", "", serde_json::json!({}))),
    );
    c.refresh_curation().unwrap();
    let p = c.relation_page("pending", 0).unwrap();
    let r = p
        .items
        .iter()
        .find(|r| r.left.edition_id == "a" && r.right.edition_id == "b")
        .unwrap();
    assert_eq!(r.suggested_kind, RelationKind::Revision);
    assert_eq!(r.confidence, "source");
    assert!(
        p.items
            .iter()
            .all(|r| r.left.edition_id != "hitomi" && r.right.edition_id != "hitomi")
    );
    let db = Connection::open(catalog_path(&c)).unwrap();
    db.execute(
        "UPDATE source_galleries SET metadata_json=? WHERE native_id='101'",
        [serde_json::json!({"parent_gid":"100","parent_key":"cccccccccc"}).to_string()],
    )
    .unwrap();
    c.refresh_curation().unwrap();
    assert!(
        c.relation_page("pending", 0)
            .unwrap()
            .items
            .iter()
            .all(|r| r.confidence != "source")
    );
}

#[test]
fn restores_legacy_revision_tokens_for_previously_indexed_editions() {
    let (_d, c) = setup();
    for (id, title, gid, token) in [
        ("original", "원본 제목", "1001", "aaaaaaaaaa"),
        ("parent", "다시 쓴 작품", "1002", "bbbbbbbbbb"),
        ("first", "독립 표지", "1003", "cccccccccc"),
        ("current", "최종 편집", "1004", "dddddddddd"),
    ] {
        book(
            &c,
            id,
            title,
            "",
            Some(("e-hentai", gid, token, serde_json::json!({}))),
        );
    }
    c.refresh_curation().unwrap();
    assert_eq!(c.relation_page("pending", 0).unwrap().total, 0);

    let db = Connection::open(&c.path).unwrap();
    for (gid, metadata) in [
        (
            "1001",
            serde_json::json!({"current_gid":"1004","current_token":"dddddddddd"}),
        ),
        (
            "1002",
            serde_json::json!({"parent_gid":"1001","parent_token":"AAAAAAAAAA"}),
        ),
        (
            "1003",
            serde_json::json!({"first_gid":"1001","first_token":"aaaaaaaaaa"}),
        ),
    ] {
        db.execute(
            "UPDATE source_galleries SET metadata_json=? WHERE native_id=?",
            params![metadata.to_string(), gid],
        )
        .unwrap();
    }
    // Simulate a version-25 catalog whose index already skipped the legacy token fields.
    db.execute("DELETE FROM curation_dirty", []).unwrap();
    db.pragma_update(None, "user_version", 25).unwrap();
    drop(db);

    let upgraded = Catalog::open(&c.path).unwrap();
    upgraded.refresh_curation().unwrap();
    let relations = upgraded.relation_page("pending", 0).unwrap();
    assert_eq!(relations.total, 3);
    for revision in ["parent", "first", "current"] {
        assert!(relations.items.iter().any(|r| {
            r.left.edition_id == "original"
                && r.right.edition_id == revision
                && r.suggested_kind == RelationKind::Revision
                && r.confidence == "source"
        }));
    }
}

#[test]
fn manual_rejection_and_series_survive_refresh_and_stale_approval_is_refused() {
    let (_d, c) = setup();
    book(&c, "a", "[작가] 연작 1 [Korean]", "작가", None);
    book(&c, "b", "연작 2", "작가", None);
    c.refresh_curation().unwrap();
    let r = c.relation_page("pending", 0).unwrap().items.remove(0);
    assert_eq!(r.suggested_kind, RelationKind::Sequel);
    let l = Library::new(c.catalog.clone());
    l.decide_relation(&r.id, r.version, &RelationDecision::Reject)
        .unwrap();
    c.refresh_curation().unwrap();
    assert_eq!(c.relation_page("rejected", 0).unwrap().total, 1);
    assert!(
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Sequel,
                series_id: None,
                reverse: false
            }
        )
        .is_err()
    );
}

fn archive(c: &Fixture, root: &Path, id: &str, pages: &[&[u8]]) {
    let path = root.join(format!("{id}.zip"));
    let mut z = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    z.set_comment(format!("container for {id}")).unwrap();
    for (n, bytes) in pages.iter().enumerate() {
        z.start_file(
            format!("{}.jpg", n + 1),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
    let st = fs::metadata(&path).unwrap();
    let stamp = common::stamp(&path);
    let db = Connection::open(catalog_path(c)).unwrap();
    db.execute("INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_state,file_size,modified_ns,native_stamp) VALUES(?1,?1,?2,?2,?2,?3,'available',?4,?5,?6)",params![id,path.to_string_lossy(),root.to_string_lossy(),st.len() as i64,stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
    db.execute(
        "INSERT INTO search_documents(file_id,text) VALUES(?,?)",
        params![id, id],
    )
    .unwrap();
}

#[test]
fn shelves_keep_manual_names_and_series_order_without_changing_original_records() {
    let (d, c) = setup();
    for (id, title) in [("a", "연작 1"), ("b", "연작 2")] {
        book(&c, id, title, "Ａｕｔｈｏｒ", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    c.refresh_curation().unwrap();
    assert_eq!(
        c.group_page("artist", "author", 0).unwrap().items[0].files,
        2
    );
    c.set_artist_alias("Author", Some("정리한 작가")).unwrap();
    let g = c.group_page("artist", "정리한", 0).unwrap();
    assert_eq!(g.items[0].files, 2);
    let q = CatalogQuery {
        artist: Some(g.items[0].id.clone()),
        ..Default::default()
    };
    assert_eq!(c.query(&q).unwrap().total, 2);
    assert_eq!(c.detail("a").unwrap().artists, vec!["정리한 작가"]);
    assert!(c.set_artist_alias("정리한 작가", Some("author")).is_err());
    c.set_book_artists("b", Some(vec!["수동 작가".into()]))
        .unwrap();
    c.refresh_curation().unwrap();
    assert_eq!(c.detail("b").unwrap().artists, vec!["수동 작가"]);
    let series = c.save_series(None, "연작").unwrap();
    c.assign_series("a", &series.id, Some(2), false).unwrap();
    c.assign_series("b", &series.id, Some(1), false).unwrap();
    let page = c
        .query(&CatalogQuery {
            series: Some(series.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|i| i.file_id.as_str())
            .collect::<Vec<_>>(),
        vec!["b", "a"]
    );
    assert_eq!(
        c.save_series(Some(&series.id), "연작 이름 변경")
            .unwrap()
            .files,
        2
    );
    c.assign_series("a", &series.id, None, true).unwrap();
    assert_eq!(
        c.query(&CatalogQuery {
            series: Some(series.id),
            ..Default::default()
        })
        .unwrap()
        .total,
        1
    );
    let db = Connection::open(&c.path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT name FROM edition_artists WHERE edition_id='b'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "Ａｕｔｈｏｒ"
    );
}
#[test]
fn explicit_relations_reject_cycles_and_transitive_negative_conflicts() {
    let (d, c) = setup();
    for id in ["a", "b", "c"] {
        book(&c, id, "같은 제목", "작가", None);
        archive(&c, d.path(), id, &[b"same"]);
    }
    let l = Library::new(c.catalog.clone());
    let ab = l.compare_files("a", "b").unwrap();
    l.decide_relation(
        &ab.id,
        ab.version,
        &RelationDecision::Approve {
            kind: RelationKind::Revision,
            series_id: None,
            reverse: false,
        },
    )
    .unwrap();
    let bc = l.compare_files("b", "c").unwrap();
    l.decide_relation(
        &bc.id,
        bc.version,
        &RelationDecision::Approve {
            kind: RelationKind::Revision,
            series_id: None,
            reverse: false,
        },
    )
    .unwrap();
    let ca = l.compare_files("c", "a").unwrap();
    assert!(
        l.decide_relation(
            &ca.id,
            ca.version,
            &RelationDecision::Approve {
                kind: RelationKind::Revision,
                series_id: None,
                reverse: false
            }
        )
        .is_err()
    );
    let ca = c
        .relation_page("pending", 0)
        .unwrap()
        .items
        .into_iter()
        .find(|r| r.id == ca.id)
        .unwrap();
    assert!(
        l.decide_relation(&ca.id, ca.version, &RelationDecision::Reject)
            .is_err()
    );
    assert_eq!(c.book_organization("a").unwrap().editions.len(), 3);
}
#[test]
fn reversing_manual_direction_reverses_page_counts_and_does_not_become_stale_on_refresh() {
    let (d, c) = setup();
    for id in ["a", "b"] {
        book(&c, id, "책", "작가", None);
    }
    archive(&c, d.path(), "a", &[b"one", b"two"]);
    archive(&c, d.path(), "b", &[b"one", b"two", b"extra"]);
    let l = Library::new(c.catalog.clone());
    let r = l.compare_files("a", "b").unwrap();
    let changed = l
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Revision,
                series_id: None,
                reverse: true,
            },
        )
        .unwrap();
    assert_eq!(changed.left.edition_id, "b");
    assert_eq!(changed.comparison.as_ref().unwrap().left_pages, 3);
    assert_eq!(changed.comparison.as_ref().unwrap().removed, 1);
    let db = Connection::open(&c.path).unwrap();
    db.execute("UPDATE catalog_meta SET revision=revision+1", [])
        .unwrap();
    c.refresh_curation().unwrap();
    assert!(!c.book_organization("b").unwrap().relations[0].stale);
}
#[test]
fn changed_or_missing_files_cannot_use_old_content_proof() {
    let (d, c) = setup();
    for id in ["a", "b"] {
        book(&c, id, "책", "작가", None);
        archive(&c, d.path(), id, &[b"same"]);
    }
    let l = Library::new(c.catalog.clone());
    let r = l.compare_files("a", "b").unwrap();
    common::replace_preserving_size_and_mtime(&d.path().join("b.zip"));
    assert!(
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Duplicate,
                series_id: None,
                reverse: false
            }
        )
        .is_err()
    );
    assert!(l.compare_files("a", "b").is_err());
    assert_eq!(c.book_organization("a").unwrap().editions.len(), 1);
    fs::remove_file(d.path().join("b.zip")).unwrap();
    assert!(l.compare_files("a", "b").is_err());
}
#[test]
fn hitomi_reference_fields_never_become_ehentai_revision_proof() {
    let (_d, c) = setup();
    book(
        &c,
        "a",
        "연작 1",
        "작가",
        Some((
            "hitomi",
            "100",
            "",
            serde_json::json!({"currentGalleryId":"101","currentToken":"bbbbbbbbbb"}),
        )),
    );
    book(
        &c,
        "b",
        "연작 2",
        "작가",
        Some(("e-hentai", "101", "bbbbbbbbbb", serde_json::json!({}))),
    );
    c.refresh_curation().unwrap();
    assert!(
        c.relation_page("pending", 0)
            .unwrap()
            .items
            .iter()
            .all(|r| r.confidence != "source")
    );
}
#[test]
fn page_comparison_distinguishes_repacking_insertions_modifications_and_unrelated_books() {
    let (d, c) = setup();
    for (id, title) in [
        ("a", "본편"),
        ("same", "본편"),
        ("added", "본편"),
        ("changed", "본편"),
        ("other", "다른책"),
    ] {
        book(&c, id, title, "작가", None);
    }
    archive(&c, d.path(), "a", &[b"one", b"two", b"three"]);
    archive(&c, d.path(), "same", &[b"one", b"two", b"three"]);
    archive(
        &c,
        d.path(),
        "added",
        &[b"one", b"insert", b"two", b"three"],
    );
    archive(&c, d.path(), "changed", &[b"one", b"new", b"three"]);
    archive(&c, d.path(), "other", &[b"x", b"y", b"z"]);
    let l = Library::new(c.catalog.clone());
    assert_eq!(
        l.compare_files("a", "same").unwrap().suggested_kind,
        RelationKind::Duplicate
    );
    let r = l.compare_files("a", "added").unwrap();
    assert_eq!(r.suggested_kind, RelationKind::PagesAdded);
    assert_eq!(r.comparison.unwrap().added, 1);
    assert_eq!(
        l.compare_files("a", "changed").unwrap().suggested_kind,
        RelationKind::Revised
    );
    assert_ne!(l.compare_files("a", "other").unwrap().confidence, "content");
}
#[test]
fn every_changed_evidence_invalidates_versions_even_without_candidate_or_with_cached_pages() {
    let (d, c) = setup();
    for id in ["a", "b"] {
        book(&c, id, "같은 제목", "작가", None);
        archive(&c, d.path(), id, &[b"one"]);
    }
    let l = Library::new(c.catalog.clone());
    let r = l.compare_files("a", "b").unwrap();
    let rejected = l
        .decide_relation(&r.id, r.version, &RelationDecision::Reject)
        .unwrap();
    let mut previous = rejected.version;
    for author in ["다른 작가", "또 다른 작가"] {
        c.set_book_artists("b", Some(vec![author.into()])).unwrap();
        let r = c
            .book_organization("a")
            .unwrap()
            .relations
            .into_iter()
            .find(|r| r.id == rejected.id)
            .unwrap();
        assert!(r.stale);
        assert!(
            r.version > previous,
            "distinct changed evidence must invalidate old display"
        );
        assert!(
            l.decide_relation(&r.id, previous, &RelationDecision::Reject)
                .is_err()
        );
        previous = r.version;
    }
    let r = l.compare_files("a", "b").unwrap();
    let pending = l
        .decide_relation(&r.id, r.version, &RelationDecision::Reset)
        .unwrap();
    c.set_book_artists("a", Some(vec!["갱신 작가".into()]))
        .unwrap();
    let latest = c
        .book_organization("a")
        .unwrap()
        .relations
        .into_iter()
        .find(|r| r.id == pending.id)
        .unwrap();
    assert!(latest.version > pending.version);
}
#[test]
fn recomparison_preserves_manual_direction_and_renews_proof_even_when_page_counts_match() {
    let (d, c) = setup();
    book(
        &c,
        "a",
        "이전",
        "작가",
        Some((
            "e-hentai",
            "100",
            "aaaaaaaaaa",
            serde_json::json!({"current_gid":101,"current_key":"bbbbbbbbbb"}),
        )),
    );
    book(
        &c,
        "b",
        "이후",
        "작가",
        Some(("e-hentai", "101", "bbbbbbbbbb", serde_json::json!({}))),
    );
    archive(&c, d.path(), "a", &[b"one"]);
    archive(&c, d.path(), "b", &[b"one", b"two"]);
    let l = Library::new(c.catalog.clone());
    let r = l.compare_files("a", "b").unwrap();
    let approved = l
        .decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Revision,
                series_id: None,
                reverse: true,
            },
        )
        .unwrap();
    let compared = l.compare_files("a", "b").unwrap();
    assert_eq!(compared.left.edition_id, approved.left.edition_id);
    assert_eq!(compared.comparison.as_ref().unwrap().left_pages, 2);
    let file = d.path().join("b.zip");
    let replacement = d.path().join("replacement.zip");
    fs::copy(&file, &replacement).unwrap();
    fs::remove_file(&file).unwrap();
    fs::rename(replacement, &file).unwrap();
    let stamp = common::stamp(&file);
    let db = Connection::open(&c.path).unwrap();
    db.execute(
        "UPDATE files SET native_stamp=?,modified_ns=? WHERE id='b'",
        params![stamp, stamp.split(':').nth(3).unwrap()],
    )
    .unwrap();
    drop(db);
    let renewed = l.compare_files("a", "b").unwrap();
    assert!(renewed.version > compared.version);
    l.decide_relation(
        &renewed.id,
        renewed.version,
        &RelationDecision::Approve {
            kind: RelationKind::Revision,
            series_id: None,
            reverse: false,
        },
    )
    .unwrap();
}
#[test]
fn previews_explicit_series_positions_and_commits_only_the_approved_candidate() {
    let (d, c) = setup();
    let db = Connection::open(catalog_path(&c)).unwrap();
    for (id, title, collection) in [
        ("one", "달빛 지도 제1권", "store"),
        ("two", "달빛 지도 [Vol. 02]", "favorite"),
        ("ten", "달빛 지도（第１０巻）", "favorite-artist"),
        ("incoming", "달빛 지도 3권", "new"),
        ("other-a", "파도 Part 1", "store"),
        ("other-b", "파도 2편", "store"),
        ("bare-a", "연습장 1", "store"),
        ("bare-b", "연습장 2", "store"),
    ] {
        book(&c, id, title, "한 작가", None);
        archive(&c, d.path(), id, &[b"original"]);
        db.execute(
            "UPDATE files SET collection=?2 WHERE id=?1",
            params![id, collection],
        )
        .unwrap();
    }
    let original = fs::read(d.path().join("one.zip")).unwrap();
    let preview = c.series_candidates().unwrap();
    assert_eq!(preview.examined, 7);
    assert_eq!(preview.items.len(), 2);
    let moon = preview
        .items
        .iter()
        .find(|item| item.name == "달빛 지도")
        .unwrap();
    assert!(moon.issue.is_none());
    assert_eq!(
        moon.works
            .iter()
            .map(|work| (work.file_id.as_str(), work.position))
            .collect::<Vec<_>>(),
        vec![("one", 1), ("two", 2), ("ten", 10)]
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM book_series", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let library_series = c.approve_series_candidate(&moon.id).unwrap();
    assert_eq!(library_series.name, "달빛 지도");
    assert_eq!(library_series.works, 3);
    assert_eq!(c.series_shelves("", 0).unwrap().total, 1);
    assert_eq!(
        c.book_organization("ten").unwrap().series[0].position,
        Some(10)
    );
    assert!(c.book_organization("other-b").unwrap().series.is_empty());
    assert!(c.approve_series_candidate(&moon.id).is_err());
    assert_eq!(fs::read(d.path().join("one.zip")).unwrap(), original);
}

#[test]
fn blocks_conflicting_and_stale_series_approvals_without_partial_memberships() {
    let (d, c) = setup();
    let db = Connection::open(catalog_path(&c)).unwrap();
    for (id, title, artist) in [
        ("a", "시냇물 1화", "한 작가"),
        ("b", "시냇물 01화", "한 작가"),
        ("c", "시냇물 2화", "한 작가"),
        ("d", "작업실 Vol. 1", "한 작가"),
        ("e", "작업실 Ch. 2", "한 작가"),
        ("f", "기차 1편", "한 작가"),
        ("g", "기차 2편", "다른 작가"),
        ("h", "숲 1화", "한 작가"),
        ("i", "숲 2화", "한 작가"),
        ("range", "숲 1-2화", "한 작가"),
    ] {
        book(&c, id, title, artist, None);
        archive(&c, d.path(), id, &[b"original"]);
        db.execute("UPDATE files SET collection='store' WHERE id=?", [id])
            .unwrap();
    }
    let preview = c.series_candidates().unwrap();
    assert_eq!(
        preview
            .items
            .iter()
            .filter(|entry| entry.issue.is_some())
            .count(),
        3
    );
    assert!(
        preview
            .items
            .iter()
            .filter(|entry| entry.issue.is_some())
            .all(|entry| c.approve_series_candidate(&entry.id).is_err())
    );
    let woods = preview.items.iter().find(|item| item.name == "숲").unwrap();
    assert_eq!(woods.works.len(), 2);
    db.execute("UPDATE works SET manual_title='숲 3화' WHERE id='i'", [])
        .unwrap();
    assert!(c.approve_series_candidate(&woods.id).is_err());
    assert_eq!(
        db.query_row("SELECT count(*) FROM series_members", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM book_series", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn series_shelves_use_positions_and_keep_unassigned_works_last() {
    let (d, c) = setup();
    let s = c.save_series(None, "한빛 시리즈").unwrap();
    let db = Connection::open(catalog_path(&c)).unwrap();
    for (id, title, position, collection, state) in [
        ("ten", "가나다", Some(10), "store", "available"),
        ("two", "나란히", Some(2), "favorite", "available"),
        ("one", "하늘", Some(1), "favorite-artist", "available"),
        ("unknown", "가장 먼저인 제목", None, "store", "available"),
        ("missing", "표지 없음", Some(0), "store", "missing"),
        ("new", "미보관", Some(0), "new", "available"),
        ("trashed", "휴지통", Some(0), "store", "trashed"),
    ] {
        book(&c, id, title, "작가", None);
        archive(&c, d.path(), id, &[b"page"]);
        db.execute(
            "UPDATE files SET collection=?,file_state=? WHERE id=?",
            params![collection, state, id],
        )
        .unwrap();
        c.assign_series(id, &s.id, position, false).unwrap();
    }
    c.save_series(None, "빈 시리즈").unwrap();

    let page = c.series_shelves("한빛", 0).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, s.id);
    assert_eq!(page.items[0].work_count, 6);
    assert_eq!(
        page.items[0]
            .previews
            .iter()
            .map(|work| (work.file_id.as_str(), work.can_preview))
            .collect::<Vec<_>>(),
        vec![
            ("new", true),
            ("missing", false),
            ("one", true),
            ("two", true),
            ("ten", true),
            ("unknown", true),
        ],
    );
    let empty = c.series_shelves("빈 시리즈", 50).unwrap();
    assert_eq!(empty.offset, 0);
    assert_eq!(empty.items[0].work_count, 0);
    assert!(empty.items[0].previews.is_empty());
}

#[test]
fn grouped_series_order_edits_change_effective_order_for_every_edition() {
    let (d, c) = setup();
    for id in ["a", "b"] {
        book(&c, id, "같은 책", "작가", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    Connection::open(catalog_path(&c))
        .unwrap()
        .execute("UPDATE files SET collection='store'", [])
        .unwrap();
    let s = c.save_series(None, "시리즈").unwrap();
    c.assign_series("a", &s.id, Some(1), false).unwrap();
    let l = Library::new(c.catalog.clone());
    let r = l.compare_files("a", "b").unwrap();
    l.decide_relation(
        &r.id,
        r.version,
        &RelationDecision::Approve {
            kind: RelationKind::Duplicate,
            series_id: None,
            reverse: false,
        },
    )
    .unwrap();
    c.assign_series("b", &s.id, Some(5), false).unwrap();
    for id in ["a", "b"] {
        assert_eq!(c.book_organization(id).unwrap().series[0].position, Some(5));
    }
    let page = c.series_shelves("시리즈", 0).unwrap();
    assert_eq!(page.items[0].work_count, 1);
    assert_eq!(page.items[0].previews.len(), 1);
}
#[test]
fn sequel_cycles_are_checked_between_final_work_groups() {
    let (d, c) = setup();
    for id in ["a", "a2", "b", "b2"] {
        book(&c, id, "같은 책", "작가", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    let l = Library::new(c.catalog.clone());
    let s = c.save_series(None, "시리즈").unwrap();
    for (a, b) in [("a", "a2"), ("b", "b2")] {
        let r = l.compare_files(a, b).unwrap();
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Duplicate,
                series_id: None,
                reverse: false,
            },
        )
        .unwrap();
    }
    let r = l.compare_files("a", "b").unwrap();
    l.decide_relation(
        &r.id,
        r.version,
        &RelationDecision::Approve {
            kind: RelationKind::Sequel,
            series_id: Some(s.id.clone()),
            reverse: false,
        },
    )
    .unwrap();
    let r = l.compare_files("b2", "a2").unwrap();
    assert!(
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Sequel,
                series_id: Some(s.id),
                reverse: false
            }
        )
        .is_err()
    );
}
#[test]
fn manual_pair_is_available_without_archive_inspection_and_keeps_ids_and_decisions() {
    let (d, c) = setup();
    for (id, title) in [("a", "전혀 다른 첫 제목"), ("b", "후속편 다른 제목")] {
        book(&c, id, title, "", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    let db = Connection::open(&c.path).unwrap();
    db.execute(
        "UPDATE files SET current_path=current_path||'.7z',file_state='missing'",
        [],
    )
    .unwrap();
    drop(db);
    let proposed = c.propose_relation("a", "b").unwrap();
    assert_eq!(proposed.state, "pending");
    assert_eq!(proposed.confidence, "hint");
    assert!(proposed.comparison.is_none());
    let s = c.save_series(None, "직접 정리한 연작").unwrap();
    let l = Library::new(c.catalog.clone());
    let r = l
        .decide_relation(
            &proposed.id,
            proposed.version,
            &RelationDecision::Approve {
                kind: RelationKind::Sequel,
                series_id: Some(s.id),
                reverse: false,
            },
        )
        .unwrap();
    let repeated = c.propose_relation("b", "a").unwrap();
    assert_eq!(repeated.state, "accepted");
    assert_eq!(repeated.left.edition_id, r.left.edition_id);
    assert_eq!(c.overview().unwrap().works, 2);
}
#[test]
fn later_equivalence_cannot_close_an_existing_sequel_cycle() {
    let (d, c) = setup();
    for id in ["a", "a2", "b", "b2"] {
        book(&c, id, "책", "작가", None);
        archive(&c, d.path(), id, &[b"page"]);
    }
    let l = Library::new(c.catalog.clone());
    let series = c.save_series(None, "시리즈").unwrap();
    for (a, b, kind) in [
        ("a", "b", RelationKind::Sequel),
        ("b2", "a2", RelationKind::Sequel),
        ("a", "a2", RelationKind::Duplicate),
    ] {
        let r = c.propose_relation(a, b).unwrap();
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind,
                series_id: Some(series.id.clone()),
                reverse: r.left.edition_id != a,
            },
        )
        .unwrap();
    }
    let r = c.propose_relation("b", "b2").unwrap();
    assert!(
        l.decide_relation(
            &r.id,
            r.version,
            &RelationDecision::Approve {
                kind: RelationKind::Duplicate,
                series_id: None,
                reverse: false
            }
        )
        .is_err()
    );
}
