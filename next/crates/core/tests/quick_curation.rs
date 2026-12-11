#![cfg(windows)]

use rosemary_core::{
    Catalog, CatalogQuery, Library, QuickAction, QuickCandidate, QuickKind, QuickState,
};
use rusqlite::{Connection, params};
use std::{
    fs,
    io::{Cursor, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use tempfile::{TempDir, tempdir};

mod common;

#[test]
fn new_review_finds_page_overlap_and_comparisons_across_different_titles() {
    let f = Fixture::new();
    for (id, title, role) in [
        ("base", "기존 단편", "store"),
        ("expanded", "다른 제목의 증보판", "new"),
        ("credits", "공통 광고만 있는 작품", "new"),
        ("recorded", "비교 기록이 있는 작품", "new"),
    ] {
        f.book(id, title, None, role, &format!("{id}.zip"), &[(32, 9)]);
        f.db.execute(
            "INSERT INTO file_manifests(file_id,stamp,archive_sha,digest,page_count)
            SELECT id,native_stamp,id,id,6 FROM files WHERE id=?",
            [id],
        )
        .unwrap();
        for n in 0..6 {
            let matches =
                id == "base" || (id == "expanded" && n < 4) || (id == "credits" && n == 0);
            let sha = format!("{:064x}", if matches { n } else { id.len() * 100 + n });
            f.db.execute(
                "INSERT INTO archive_pages VALUES(?,?,?,?)",
                params![id, n as i64, format!("{n}.png"), sha],
            )
            .unwrap();
        }
    }
    let stamp = |id: &str| common::stamp(Path::new(&f.catalog.detail(id).unwrap().path));
    assert!(
        f.library
            .record_overlap_hint(
                "recorded",
                "old",
                "base",
                &stamp("base"),
                "표지 다음 4쪽의 그림과 순서가 일치"
            )
            .is_err()
    );
    f.library
        .record_overlap_hint(
            "recorded",
            &stamp("recorded"),
            "base",
            &stamp("base"),
            "표지 다음 4쪽의 그림과 순서가 일치",
        )
        .unwrap();
    let read = || {
        f.catalog
            .reading_queue(&rosemary_core::ReadingQueueQuery {
                group_candidates: true,
                ..Default::default()
            })
            .unwrap()
    };
    let page = read();
    let mut revised = page
        .review_cases
        .iter()
        .filter(|r| r.candidate.kind == QuickKind::Revision)
        .flat_map(|r| r.file_ids.clone())
        .collect::<Vec<_>>();
    revised.sort();
    assert_eq!(revised, ["expanded", "recorded"]);
    assert_eq!(page.items[0].entry.file_id, "credits");
    f.db.execute(
        "UPDATE file_manifests SET stamp='old file' WHERE file_id='expanded'",
        [],
    )
    .unwrap();
    f.db.execute(
        "UPDATE quick_pair_evidence SET b_stamp='old file' WHERE b='recorded'",
        [],
    )
    .unwrap();
    assert!(read().review_cases.is_empty());
}

#[test]
fn pending_new_series_is_visible_on_the_higher_priority_review() {
    let f = Fixture::new();
    for (id, title, role) in [
        ("a", "연속극 1화", "new"),
        ("b", "연속극 2화", "new"),
        ("c", "수록집", "store"),
    ] {
        f.book(
            id,
            title,
            Some("같은 작가"),
            role,
            &format!("{id}.zip"),
            &[(32, 9)],
        );
    }
    let stamp = |id: &str| common::stamp(Path::new(&f.catalog.detail(id).unwrap().path));
    f.library
        .record_overlap_hint(
            "a",
            &stamp("a"),
            "c",
            &stamp("c"),
            "본문에 같은 그림이 수록됨",
        )
        .unwrap();
    let page = f
        .catalog
        .reading_queue(&rosemary_core::ReadingQueueQuery {
            group_candidates: true,
            ..Default::default()
        })
        .unwrap();
    let pair = page
        .review_cases
        .iter()
        .find(|r| r.candidate.kind == QuickKind::Revision)
        .unwrap();
    assert_eq!(pair.file_ids, ["a"]);
    assert_eq!(pair.pending_new_series, ["연속극"]);
}

#[test]
fn dismissing_a_series_proposal_returns_its_books_to_ordinary_review() {
    let f = Fixture::new();
    for (id, title) in [("a", "연속극 1화"), ("b", "연속극 2화")] {
        f.book(
            id,
            title,
            Some("같은 작가"),
            "new",
            &format!("{id}.zip"),
            &[(32, 9)],
        );
    }
    let read = || {
        f.catalog
            .reading_queue(&rosemary_core::ReadingQueueQuery {
                group_candidates: true,
                ..Default::default()
            })
            .unwrap()
    };
    let page = read();
    let row = &page.review_cases[0];
    assert!(row.new_series);
    let p = f
        .library
        .quick_preview_scoped(
            &row.candidate.id,
            QuickKind::Series,
            "a",
            None,
            Some(&row.eligible_file_ids),
        )
        .unwrap();
    f.library
        .quick_approve(&row.candidate.id, &p.token, QuickAction::DismissSeries)
        .unwrap();
    let page = read();
    assert!(page.review_cases.is_empty());
    assert_eq!(page.total, 2);
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM series_members", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn series_review_uses_only_survivors_and_dismisses_only_that_composition() {
    let f = Fixture::new();
    for (id, n) in [("one", 1), ("hidden", 2), ("three", 3), ("later", 4)] {
        f.book(
            id,
            &format!("연속극 {n}화"),
            Some("같은 작가"),
            "new",
            &format!("{id}.zip"),
            &[(32, 9)],
        );
    }
    let read = |scope: Option<Vec<String>>, hidden: Vec<String>| {
        f.catalog
            .reading_queue(&rosemary_core::ReadingQueueQuery {
                group_candidates: true,
                all: true,
                series_review_file_ids: scope,
                hidden_file_ids: hidden,
                ..Default::default()
            })
            .unwrap()
    };
    let survivors = vec!["one".to_string(), "three".to_string()];
    let page = read(Some(survivors.clone()), vec!["hidden".into()]);
    let row = page
        .review_cases
        .iter()
        .find(|row| row.candidate.kind == QuickKind::Series)
        .unwrap();
    let mut members: Vec<_> = row
        .candidate
        .books
        .iter()
        .map(|book| book.file_id.clone())
        .collect();
    members.sort();
    assert_eq!(members, survivors);
    let preview = f
        .library
        .quick_review_preview(
            &row.candidate.id,
            QuickKind::Series,
            "one",
            None,
            Some(&row.eligible_file_ids),
            Some(&members),
        )
        .unwrap();
    f.library
        .quick_approve(
            &row.candidate.id,
            &preview.token,
            QuickAction::DismissSeries,
        )
        .unwrap();
    assert!(
        read(Some(survivors), vec!["hidden".into()])
            .review_cases
            .is_empty()
    );
    let all = read(None, Vec::new());
    assert_eq!(all.total, 4);
    assert!(
        all.review_cases
            .iter()
            .any(|case| case.eligible_file_ids.contains(&"hidden".into())
                && case.eligible_file_ids.contains(&"later".into()))
    );
}

#[test]
fn bulk_retention_remembers_hidden_books_and_rechecks_series_with_new_arrivals() {
    let f = Fixture::new();
    let add = |id: &str, name: &str, color| {
        let path = f.book(
            id,
            &format!("[A] {name} (Garden)"),
            Some("A"),
            "new",
            &format!("{id}.zip"),
            &[(35, color)],
        );
        f.db.execute(
            "INSERT INTO edition_tags VALUES(?1,'parody','garden'),(?1,'character',?2)",
            params![id, name.to_lowercase()],
        )
        .unwrap();
        path
    };
    let iris = add("iris", "Iris", 4);
    let rose = add("rose", "Rose", 24);
    let page = f
        .catalog
        .reading_queue(&rosemary_core::ReadingQueueQuery::default())
        .unwrap();
    let plan = f
        .library
        .prepare_displayed_retention(page.revision, &["rose".into()], Some(&["iris".into()]))
        .unwrap();
    let lily = add("lily", "Lily", 44);
    let library = Library::new(Catalog::open(f.db.path().unwrap()).unwrap());
    assert!(library.apply_retention(&plan.id).is_err());
    assert!(iris.exists() && rose.exists() && lily.exists());
    f.db.execute(
        "DELETE FROM edition_tags WHERE edition_id='lily' AND namespace='character'",
        [],
    )
    .unwrap();
    assert_eq!(
        library.apply_retention(&plan.id).unwrap().state,
        "completed"
    );
    assert_eq!(f.catalog.detail("iris").unwrap().collection, "store");
    assert!(rose.exists() && lily.exists());
}

#[test]
fn ordinary_review_includes_series_books_and_bulk_retention_preserves_them() {
    let f = Fixture::new();
    let mut files = Vec::new();
    for (id, title, role) in [
        ("first", "연작 1권", "store"),
        ("copy", "연작 1권", "new"),
        ("second", "연작 2권", "store"),
        ("revised", "연작 2권", "new"),
        ("third", "연작 3권", "new"),
        ("regular", "단편", "new"),
    ] {
        files.push(f.book(
            id,
            title,
            Some("작가"),
            role,
            &format!("{id}.zip"),
            &[(32, 87)],
        ));
    }
    let series = f.catalog.save_series(None, "연작").unwrap();
    for (file, n) in [("first", 1), ("second", 2)] {
        f.catalog
            .assign_series(file, &series.id, Some(n), false)
            .unwrap();
    }
    f.db.execute("INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind) SELECT a.id,b.id,a.native_stamp,b.native_stamp,?3 FROM files a,files b WHERE a.id=?1 AND b.id=?2",["copy","first","duplicate"]).unwrap();
    f.db.execute("INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind) SELECT a.id,b.id,a.native_stamp,b.native_stamp,?3 FROM files a,files b WHERE a.id=?1 AND b.id=?2",["revised","second","revision"]).unwrap();
    let read = || {
        f.catalog
            .reading_queue(&rosemary_core::ReadingQueueQuery {
                group_candidates: true,
                all: true,
                ..Default::default()
            })
            .unwrap()
    };
    let page = read();
    let ordinary = |page: &rosemary_core::ReadingQueuePage| {
        let mut ids: Vec<_> = page.items.iter().map(|r| r.entry.file_id.clone()).collect();
        ids.sort();
        ids
    };
    assert_eq!(ordinary(&page), ["regular", "third"]);
    assert_eq!(page.review_cases.len(), 3);
    for (kind, id) in [
        (QuickKind::Duplicate, "copy"),
        (QuickKind::Revision, "revised"),
        (QuickKind::Series, "third"),
    ] {
        let row = page
            .review_cases
            .iter()
            .find(|r| r.candidate.kind == kind)
            .unwrap();
        assert_eq!(row.file_ids, [id]);
        assert_eq!(row.eligible_file_ids, [id]);
        if kind == QuickKind::Series {
            assert_eq!(row.blocked_count, 2);
            assert_eq!(row.credits, ["작가"]);
        }
    }
    let prepare = |ids: &[String]| {
        f.library
            .prepare_displayed_retention(page.revision, &[], Some(ids))
    };
    assert!(prepare(&["regular".into(), "copy".into()]).is_err());
    let plan = prepare(&["regular".into()]).unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].file_id, "regular");
    f.db.execute("INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind) SELECT a.id,b.id,a.native_stamp,b.native_stamp,'duplicate' FROM files a,files b WHERE a.id='first' AND b.id='regular'",[]).unwrap();
    assert!(f.library.apply_retention(&plan.id).is_err());
    assert!(prepare(&["regular".into()]).is_err());
    assert_eq!(ordinary(&read()), ["third"]);
    assert!(files.iter().all(|p| p.is_file()));
    assert_eq!(f.catalog.detail("regular").unwrap().collection, "new");
}

#[test]
fn keeping_two_works_separate_persists_for_both_queues_until_reset() {
    let f = Fixture::new();
    let pages = [(80, 10), (80, 60), (80, 100), (80, 180), (80, 255)];
    let mut other_pages = pages;
    other_pages[4].1 = 0;
    let a = f.book(
        "a",
        "같은 제목",
        Some("공통 작가"),
        "favorite",
        "a.zip",
        &pages,
    );
    let b = f.book(
        "b",
        "같은 제목",
        Some("공통 작가"),
        "store",
        "b.zip",
        &other_pages,
    );
    let c = f.book(
        "c",
        "같은 제목",
        Some("공통 작가"),
        "store",
        "c.zip",
        &[(99, 44)],
    );
    let originals = [&a, &b, &c].map(|path| (fs::read(path).unwrap(), common::stamp(path)));
    let is_pair = |item: &QuickCandidate| {
        ["a", "b"]
            .iter()
            .all(|id| item.books.iter().any(|book| book.file_id == *id))
    };
    f.library.organize_preview("Editions").unwrap();
    let report = f.library.held_revisions().unwrap().unwrap();
    let row = report
        .rows
        .iter()
        .find(|row| row.candidate.as_ref().is_some_and(is_pair))
        .unwrap();
    let case = row.candidate.as_ref().unwrap();
    let source = rosemary_core::HeldRevisionSource {
        run: report.run,
        index: row.index,
    };
    let duplicate = f
        .catalog
        .quick_queue(QuickKind::Duplicate, QuickState::Pending, 0)
        .unwrap()
        .items
        .into_iter()
        .find(is_pair)
        .unwrap();
    let hold = f.preview(&duplicate, "b");
    f.library
        .quick_approve(&duplicate.id, &hold.token, QuickAction::Hold)
        .unwrap();
    let preview = f
        .library
        .quick_preview_from(&case.id, QuickKind::Revision, "b", Some(&source))
        .unwrap();
    let separate: QuickAction = serde_json::from_str(r#"{"type":"keepSeparate"}"#).unwrap();
    let result = f
        .library
        .quick_approve(&case.id, &preview.token, separate.clone())
        .unwrap();
    assert_eq!(result.state, QuickState::Done);
    assert!(result.removed_from_review.is_empty() && result.keeper_path.is_none());
    let reopened = Catalog::open(f._directory.path().join("catalog.sqlite")).unwrap();
    let library = Library::new(reopened.clone());
    let repeated = library
        .quick_approve(&case.id, &preview.token, separate.clone())
        .unwrap();
    assert_eq!(result.revision, repeated.revision);
    for kind in [QuickKind::Duplicate, QuickKind::Revision] {
        for state in [QuickState::Pending, QuickState::Held] {
            assert!(
                !reopened
                    .quick_queue(kind, state, 0)
                    .unwrap()
                    .items
                    .iter()
                    .any(is_pair)
            );
        }
    }
    assert!(
        !reopened
            .quick_for_files(&["b".into()])
            .unwrap()
            .iter()
            .any(is_pair)
    );
    let refreshed = library.held_revisions().unwrap().unwrap();
    assert!(
        refreshed
            .rows
            .iter()
            .find(|r| r.index == source.index)
            .unwrap()
            .candidate
            .is_none()
    );
    assert!(refreshed.rows.iter().any(|r| r.candidate.is_some()));
    assert_eq!(
        [&a, &b, &c].map(|p| (fs::read(p).unwrap(), common::stamp(p))),
        originals
    );
    assert_eq!(reopened.detail("a").unwrap().collection, "favorite");
    assert_eq!(reopened.detail("b").unwrap().collection, "store");
    assert_eq!(f.db.query_row("SELECT (SELECT count(*) FROM stored_archive_trash) + (SELECT count(*) FROM file_reviews)", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    let relation = reopened
        .relation_page("rejected", 0)
        .unwrap()
        .items
        .pop()
        .unwrap();
    assert_eq!(
        f.db.query_row(
            "SELECT count(*) FROM relation_history WHERE relation_id=?",
            [&relation.id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    library
        .decide_relation(
            &relation.id,
            relation.version,
            &rosemary_core::RelationDecision::Reset,
        )
        .unwrap();
    assert!(
        library
            .quick_approve(&case.id, &preview.token, separate)
            .is_err()
    );
    assert!(
        library
            .held_revisions()
            .unwrap()
            .unwrap()
            .rows
            .iter()
            .any(|r| r.candidate.as_ref().is_some_and(is_pair))
    );
}

#[test]
fn separate_decision_survives_exact_hash_evidence_and_older_cleanup_plans() {
    let f = Fixture::new();
    let old = f.book("old", "표본", Some("작가"), "store", "old.zip", &[(80, 11)]);
    let fresh = f.book(
        "fresh",
        "표본",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(80, 22)],
    );
    fs::copy(&old, &fresh).unwrap();
    f.register_file_change("fresh", &fresh);
    f.identify_revision_source();
    let plan = f.library.organize_preview("Hash").unwrap();
    assert_eq!(plan.planned, 1);
    let case = f.candidate("fresh", QuickKind::Revision);
    let preview = f.preview(&case, "old");
    let duplicate = f.candidate("fresh", QuickKind::Duplicate);
    let other_preview = f.preview(&duplicate, "fresh");
    f.library
        .quick_approve(&case.id, &preview.token, QuickAction::KeepSeparate)
        .unwrap();
    assert!(
        f.library
            .quick_approve(
                &duplicate.id,
                &other_preview.token,
                QuickAction::Keep {
                    file_id: "old".into()
                }
            )
            .is_err()
    );
    assert_eq!(f.library.organize_preview("Hash").unwrap().planned, 0);
    assert_eq!(f.library.organize_preview("Editions").unwrap().pairs, 0);
    assert_eq!(f.library.organize_apply(&plan.id).unwrap().deleted, 0);
    f.catalog
        .set_book_artists("fresh", Some(vec!["새 표기".into()]))
        .unwrap();
    assert_eq!(f.catalog.relation_page("pending", 0).unwrap().total, 0);
    assert_eq!(
        f.catalog
            .quick_queue(QuickKind::Duplicate, QuickState::Pending, 0)
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        f.catalog
            .quick_queue(QuickKind::Revision, QuickState::Pending, 0)
            .unwrap()
            .total,
        0
    );
    assert_eq!(f.catalog.detail("fresh").unwrap().collection, "new");
    assert_eq!(fs::read(&fresh).unwrap(), fs::read(&old).unwrap());
}

#[test]
fn separate_requires_current_files_but_can_keep_both_when_pages_cannot_be_compared() {
    let f = Fixture::new();
    let old = f.book("old", "표본", Some("작가"), "store", "old.zip", &[(80, 11)]);
    let fresh = f.book(
        "fresh",
        "별도 표본",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(80, 22)],
    );
    f.identify_revision_source();
    let case = f.candidate("old", QuickKind::Revision);
    let original = f.preview(&case, "fresh");
    fs::write(&fresh, b"unreadable archive").unwrap();
    assert!(
        f.library
            .quick_approve(&case.id, &original.token, QuickAction::KeepSeparate)
            .is_err()
    );
    assert!(
        f.library
            .quick_preview(&case.id, QuickKind::Revision, "fresh")
            .is_err()
    );
    f.register_file_change("fresh", &fresh);
    let case = f.candidate("old", QuickKind::Revision);
    let preview = f.preview(&case, "old");
    let details = serde_json::to_value(&preview.details).unwrap();
    assert!(details["comparisonIssue"].is_string() && details["diff"].is_null());
    assert!(
        f.library
            .quick_approve(
                &case.id,
                &preview.token,
                QuickAction::Keep {
                    file_id: "old".into()
                }
            )
            .is_err()
    );
    f.library
        .quick_approve(&case.id, &preview.token, QuickAction::KeepSeparate)
        .unwrap();
    assert!(old.is_file());
    assert_eq!(fs::read(fresh).unwrap(), b"unreadable archive");
}

#[test]
fn held_report_binds_the_original_pair_and_only_approval_trashes_a_copy() {
    let f = Fixture::new();
    let old = f.book(
        "held-a",
        "보류 표본",
        None,
        "store",
        "a.zip",
        &[(80, 10), (80, 60), (80, 100), (80, 180), (80, 255)],
    );
    let other = f.book(
        "held-b",
        "보류 표본",
        None,
        "store",
        "b.zip",
        &[(80, 10), (80, 60), (80, 100), (80, 180), (80, 0)],
    );
    let third = f.book(
        "unrelated",
        "독립 작품",
        None,
        "store",
        "c.zip",
        &[(81, 99)],
    );
    let preview = f.library.organize_preview("Editions").unwrap();
    let report = f.library.held_revisions().unwrap().unwrap();
    assert_eq!(report.run, preview.id);
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert_eq!(
        (row.available, row.priority, row.ordered_matches),
        (2, "높음", 4)
    );
    let candidate = row.candidate.as_ref().unwrap();
    let source = rosemary_core::HeldRevisionSource {
        run: report.run,
        index: row.index,
    };
    assert!(
        f.library
            .quick_preview_from(
                &candidate.id,
                QuickKind::Revision,
                "unrelated",
                Some(&source)
            )
            .is_err()
    );
    let comparison = f
        .library
        .quick_preview_from(&candidate.id, QuickKind::Revision, "held-a", Some(&source))
        .unwrap();
    let data = serde_json::to_value(&comparison).unwrap();
    let rows = data["details"]["diff"]["rows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["left"]["width"] == 80 && r["right"]["height"] == 80)
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM quick_curation_operations", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
    assert!(old.exists() && other.exists() && third.exists());
    f.library
        .quick_approve(
            &candidate.id,
            &comparison.token,
            QuickAction::Keep {
                file_id: "held-a".into(),
            },
        )
        .unwrap();
    assert!(old.exists() && !other.exists() && third.exists());
    assert_eq!(
        f.db.query_row(
            "SELECT phase FROM stored_archive_trash WHERE file_id='held-b'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "held"
    );
    let refreshed = f.library.held_revisions().unwrap().unwrap();
    assert_eq!(refreshed.rows[0].available, 1);
    assert_eq!(refreshed.rows[0].status, "처리 완료");
    let saved = f
        .library
        .quick_preview_from(&candidate.id, QuickKind::Revision, "held-a", Some(&source))
        .unwrap();
    assert_eq!(saved.result.unwrap().state, QuickState::Done);
}

#[test]
fn historical_held_paths_require_snapshot_identity_even_after_a_file_is_replaced() {
    let f = Fixture::new();
    let a = f.book(
        "a",
        "역사 표본",
        None,
        "store",
        "a.zip",
        &[(80, 4), (80, 220)],
    );
    let b = f.book(
        "b",
        "역사 표본",
        None,
        "store",
        "b.zip",
        &[(80, 4), (80, 0)],
    );
    let plan = f.library.organize_preview("Editions").unwrap();
    let journal = Connection::open(f._directory.path().join("organize-runs/runs.sqlite")).unwrap();
    journal
        .execute(
            "UPDATE runs SET plan=json_remove(plan,'$.held_files') WHERE id=?",
            [&plan.id],
        )
        .unwrap();
    assert!(
        f.library.held_revisions().unwrap().unwrap().rows[0]
            .candidate
            .is_none()
    );
    let backup = f.library.create_backup().unwrap();
    journal
        .execute(
            "INSERT INTO steps VALUES(?,'backup','done',?)",
            params![plan.id, backup.path],
        )
        .unwrap();
    let row = f.library.held_revisions().unwrap().unwrap().rows.remove(0);
    let id = row.candidate.unwrap().id;
    let source = rosemary_core::HeldRevisionSource {
        run: plan.id,
        index: row.index,
    };
    fs::remove_file(&a).unwrap();
    fs::copy(b, &a).unwrap();
    assert!(
        f.library
            .quick_preview_from(&id, QuickKind::Revision, "b", Some(&source))
            .is_err()
    );
    assert_eq!(
        f.library.held_revisions().unwrap().unwrap().rows[0].available,
        1
    );
}

#[test]
fn organizer_new_folder_registration_preserves_intake_source_and_readback() {
    let f = Fixture::new();
    let a = f.book("seed", "seed", None, "new", "seed.zip", &[(80, 111)]);
    let new = f.incoming.join("local (4788212).zip");
    fs::rename(&a, &new).unwrap();
    f.db.execute(
        "INSERT INTO app_settings VALUES('intake',?)",
        [serde_json::json!({"downloadRoot": f.incoming}).to_string()],
    )
    .unwrap();
    f.db.execute(
        "UPDATE files SET native_stamp=NULL,file_state='missing' WHERE id='seed'",
        [],
    )
    .unwrap();
    f.db.execute_batch("INSERT INTO intake_runs(id,stop_url,state) VALUES('r','u','complete');
        INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state) VALUES('r','4788212','0123456789','https://e-hentai.org/g/4788212/0123456789/','실제 제목','{\"title_jpn\":\"원제\",\"filecount\":\"1\"}','r','pending');").unwrap();
    let p = f.library.organize_preview("Hash").unwrap();
    let done = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(done.registered, 1);
    assert_eq!(f.db.query_row("SELECT count(*) FROM intake_items i JOIN files f ON f.id=i.file_id JOIN edition_sources s ON s.edition_id=f.edition_id JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE i.state='ready' AND w.display_title='실제 제목' AND s.native_id='4788212'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}

#[test]
fn organizer_holds_output_reserved_after_preview_and_uses_configured_store() {
    let f = Fixture::new();
    let a = f.book("a", "A", None, "store", "a.zip", &[(82, 1)]);
    let b = f.book("b", "B", None, "favorite", "b.zip", &[(82, 2)]);
    fs::copy(&a, &b).unwrap();
    let s = common::stamp(&b);
    f.db.execute(
        "UPDATE files SET native_stamp=?,file_size=?,modified_ns=? WHERE id='b'",
        params![
            s,
            fs::metadata(&b).unwrap().len() as i64,
            s.split(':').nth(3).unwrap()
        ],
    )
    .unwrap();
    let p = f.library.organize_preview("Hash").unwrap();
    assert_eq!(p.planned, 1);
    let settings = serde_json::json!({"downloadRoot":f.storage,"downloaderDir":f.storage});
    f.db.execute(
        "INSERT OR REPLACE INTO app_settings VALUES('intake',?)",
        [settings.to_string()],
    )
    .unwrap();
    f.db.execute_batch("INSERT INTO intake_runs(id,stop_url,state) VALUES('r','u','complete');
        INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state,engine_json) VALUES('r','4788212','t','u','x','{}','r','downloading','{\"name_zip\":\"a.zip\"}')").unwrap();
    assert_eq!(f.library.organize_apply(&p.id).unwrap().deleted, 0);
    assert!(a.exists() && b.exists());
    let unrelated = f.storage.join("unregistered.zip");
    fs::copy(&b, &unrelated).unwrap();
    let p = f.library.organize_preview("Hash").unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(p.report).unwrap()).unwrap();
    assert_eq!(report["plan"]["additions"][0]["book"]["role"], "store");
}

#[test]
fn organizer_keeps_duplicate_zip_entry_names() {
    let f = Fixture::new();
    let a = f.book(
        "multi",
        "같은 제목",
        None,
        "store",
        "multi.zip",
        &[(80, 1), (80, 2)],
    );
    let _b = f.book(
        "single",
        "같은 제목",
        None,
        "store",
        "smaller.zip",
        &[(80, 2)],
    );
    let mut zip = fs::read(&a).unwrap();
    let mut changed = 0;
    for i in 0..zip.len() - 5 {
        if &zip[i..i + 5] == b"2.png" {
            zip[i] = b'1';
            changed += 1;
        }
    }
    assert_eq!(changed, 2);
    fs::write(&a, zip).unwrap();
    let s = common::stamp(&a);
    f.db.execute(
        "UPDATE files SET modified_ns=?,native_stamp=? WHERE id='multi'",
        params![s.split(':').nth(3).unwrap(), s],
    )
    .unwrap();
    let run = f.library.organize_preview("Editions").unwrap();
    assert_eq!(run.planned, 0);
}

fn raw_pages(f: &Fixture, id: &str, path: &Path, pages: &[Vec<u8>]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (i, bytes) in pages.iter().enumerate() {
        zip.start_file(format!("{i}.png"), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    let s = common::stamp(path);
    f.db.execute(
        "UPDATE files SET file_size=?,modified_ns=?,native_stamp=? WHERE id=?",
        params![
            fs::metadata(path).unwrap().len() as i64,
            s.split(':').nth(3).unwrap(),
            s,
            id
        ],
    )
    .unwrap();
}
fn sensitive_png(value: u16, animation: bool) -> Vec<u8> {
    let mut buf = vec![];
    {
        let mut e = png::Encoder::new(&mut buf, 4, 4);
        e.set_color(png::ColorType::Grayscale);
        if animation {
            e.set_animated(2, 0).unwrap();
            e.add_text_chunk("Description".into(), "x".repeat(5000))
                .unwrap();
        } else {
            e.set_depth(png::BitDepth::Sixteen);
        }
        let mut w = e.write_header().unwrap();
        if animation {
            w.write_image_data(&[10; 16]).unwrap();
            w.write_image_data(&[value as u8; 16]).unwrap();
        } else {
            w.write_image_data(&value.to_be_bytes().repeat(16)).unwrap();
        }
    }
    if animation {
        let mut pos = 8;
        let mut chunks = vec![];
        while pos < buf.len() {
            let n = u32::from_be_bytes(buf[pos..pos + 4].try_into().unwrap()) as usize;
            chunks.push(buf[pos..pos + 12 + n].to_vec());
            pos += 12 + n;
        }
        let index = chunks.iter().position(|c| &c[4..8] == b"tEXt").unwrap();
        let text = chunks.remove(index);
        chunks.insert(1, text);
        buf.truncate(8);
        for c in chunks {
            buf.extend(c);
        }
        assert!(buf.windows(4).position(|w| w == b"acTL").unwrap() > 2048);
    }
    buf
}
#[test]
fn organizer_compares_large_bright_16bit_originals_without_thumbnail_overflow() {
    let f = Fixture::new();
    for (id, size) in [("low", 32u32), ("high", 2304)] {
        let path = f.book(
            id,
            "대형 원화",
            None,
            "store",
            &format!("{id}.zip"),
            &[(80, 8)],
        );
        let mut data = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut data, size, size);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::Sixteen);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&vec![255; size as usize * size as usize * 2])
                .unwrap();
        }
        raw_pages(&f, id, &path, &[data]);
    }
    let preview = f.library.organize_preview("Editions").unwrap();
    assert_eq!(preview.planned, 1);
    assert_eq!(f.library.organize_apply(&preview.id).unwrap().deleted, 1);
    assert!(f.storage.join("high.zip").is_file());
}

#[test]
fn organizer_preserves_distinct_16bit_samples_and_later_animation_frames() {
    let f = Fixture::new();
    for (i, animated) in [false, true].into_iter().enumerate() {
        let n = format!("s{i}");
        let m = format!("l{i}");
        let title = format!("보존{i}");
        let a = f.book(&n, &title, None, "store", &format!("{n}.zip"), &[(80, 1)]);
        let b = f.book(&m, &title, None, "store", &format!("{m}.zip"), &[(80, 1)]);
        raw_pages(&f, &n, &a, &[sensitive_png(30000, animated)]);
        raw_pages(
            &f,
            &m,
            &b,
            &[sensitive_png(30001, animated), sensitive_png(1000, false)],
        );
    }
    let p = f.library.organize_preview("Editions").unwrap();
    assert_eq!(p.planned, 0);
}
#[test]
fn organizer_three_copies_inherit_manual_title_and_effective_preferences() {
    let f = Fixture::new();
    let a = f.book("a", "old a", None, "favorite", "a.zip", &[(80, 1)]);
    for id in ["b", "c"] {
        let p = f.book(id, id, None, "store", &format!("{id}.zip"), &[(80, 1)]);
        fs::copy(&a, &p).unwrap();
        let s = common::stamp(&p);
        f.db.execute(
            "UPDATE files SET native_stamp=?,file_size=?,modified_ns=? WHERE id=?",
            params![
                s,
                fs::metadata(&p).unwrap().len() as i64,
                s.split(':').nth(3).unwrap(),
                id
            ],
        )
        .unwrap();
    }
    f.db.execute_batch("UPDATE works SET manual_title='수동 제목' WHERE id='b';
        INSERT INTO file_reviews(file_id,decision,version) VALUES('b','keep',1);
        INSERT INTO edition_artist_overrides VALUES('b'); INSERT INTO edition_manual_artists VALUES('b','Author','author');
        INSERT INTO edition_tag_overrides VALUES('b'); INSERT INTO edition_manual_tags VALUES('b','other','chosen');").unwrap();
    let p = f.library.organize_preview("Hash").unwrap();
    assert_eq!(p.planned, 2);
    let r = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(r.deleted, 2);
    for sql in [
        "SELECT count(*) FROM works WHERE id='a' AND manual_title='수동 제목'",
        "SELECT count(*) FROM file_reviews WHERE file_id='a' AND decision='keep'",
        "SELECT count(*) FROM edition_manual_artists WHERE edition_id='a' AND name='Author'",
        "SELECT count(*) FROM visible_edition_tags WHERE edition_id='a' AND value='chosen'",
    ] {
        assert_eq!(
            f.db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap(),
            1,
            "{sql}"
        );
    }
}

#[test]
fn organizer_keeps_both_files_on_conflicting_manual_edits_or_review() {
    for edits in [
        "INSERT INTO edition_artist_overrides VALUES('a'),('b'); INSERT INTO edition_manual_artists VALUES('a','First','first'),('b','Second','second');",
        "INSERT INTO edition_tag_overrides VALUES('a'),('b'); INSERT INTO edition_manual_tags VALUES('b','other','chosen');",
        "INSERT INTO file_reviews(file_id,decision,version) VALUES('a','keep',1),('b','discard',1);",
    ] {
        let f = Fixture::new();
        let a = f.book("a", "같은 제목", None, "store", "a.zip", &[(80, 2)]);
        let b = f.book(
            "b",
            "같은 제목",
            None,
            "store",
            "b.zip",
            &[(80, 2), (80, 4)],
        );
        f.db.execute_batch(edits).unwrap();
        let plan = f.library.organize_preview("Editions").unwrap();
        let applied = f.library.organize_apply(&plan.id).unwrap();
        assert_eq!(applied.deleted, 0, "{edits}");
        assert!(applied.held > 0 && a.is_file() && b.is_file(), "{edits}");
    }
}

#[test]
fn organizer_prefers_pages_places_winner_and_preserves_personal_history() {
    let f = Fixture::new();
    let older = f.book(
        "old",
        "같은 제목",
        None,
        "favorite",
        "shared.zip",
        &[(96, 11)],
    );
    let newer = f.book(
        "new",
        "같은 제목",
        None,
        "new",
        "shared.zip",
        &[(80, 11), (80, 31)],
    );
    let bytes = fs::read(&newer).unwrap();
    f.db.execute_batch(
        "INSERT INTO work_favorites VALUES('old'); UPDATE files SET retained=1 WHERE id='old';
        INSERT INTO review_history(file_id,version,decision) VALUES('old',1,'keep');",
    )
    .unwrap();
    let p = f.library.organize_preview("Editions").unwrap();
    assert_eq!(p.planned, 1);
    let d = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(d.deleted, 1, "{}", fs::read_to_string(&d.report).unwrap());
    assert!(!older.exists() && !newer.exists());
    let (path, role, retained): (String, String, bool) =
        f.db.query_row(
            "SELECT current_path,collection,retained FROM files WHERE id='new'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((role.as_str(), retained), ("favorite", true));
    assert_eq!(Path::new(&path).parent().unwrap(), f.storage);
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(
        f.db.query_row(
            "SELECT count(*) FROM file_reconnections WHERE file_id='new' AND sha256 IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    for sql in [
        "SELECT count(*) FROM work_favorites WHERE work_id='new'",
        "SELECT count(*) FROM review_history WHERE file_id='old'",
    ] {
        assert_eq!(f.db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
}

#[test]
fn organizer_compares_resolution_and_repacked_files_without_guessing_on_ties() {
    let f = Fixture::new();
    let low = f.book(
        "low",
        "해상도",
        None,
        "store",
        "low.zip",
        &[(80, 3), (80, 12)],
    );
    let high = f.book(
        "high",
        "해상도",
        None,
        "store",
        "high.zip",
        &[(96, 3), (96, 12)],
    );
    let small = f.book("x", "동급", None, "store", "s.zip", &[(82, 66)]);
    let large = f.book("longerid", "동급", None, "store", "l.zip", &[(82, 66)]);
    let tied = f.book("aaa", "같은 크기", None, "store", "ta.zip", &[(84, 21)]);
    let other = f.book("bbb", "같은 크기", None, "store", "tb.zip", &[(84, 21)]);
    let p = f.library.organize_preview("Editions").unwrap();
    assert_eq!(p.planned, 2);
    let r = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(r.deleted, 2);
    assert!(high.exists() && small.exists() && tied.exists() && other.exists());
    assert!(!low.exists() && !large.exists());
}

#[test]
fn organizer_registers_or_reconnects_by_identity_and_skips_inflight_and_damaged() {
    let f = Fixture::new();
    let a = f.book("lost", "원래 제목", None, "store", "prior.zip", &[(88, 82)]);
    let b = f.storage.join("rediscovered.zip");
    fs::rename(&a, &b).unwrap();
    let copy = f.storage.join("new addition.zip");
    fs::copy(&b, &copy).unwrap();
    let damaged = f.storage.join("damaged.zip");
    fs::write(&damaged, b"not zip").unwrap();
    let downloading = f.storage.join("작업 (4829418).zip");
    fs::copy(&b, &downloading).unwrap();
    f.db.execute_batch("INSERT INTO intake_runs(id,stop_url,state) VALUES('r','u','complete');
        INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state) VALUES('i','4829418','x','u','t','{}','r','downloading');").unwrap();
    let p = f.library.organize_preview("Hash").unwrap();
    let r = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(
        (r.registered, r.relinked),
        (1, 1),
        "{}",
        fs::read_to_string(&r.report).unwrap()
    );
    assert_eq!(r.deleted, 1);
    assert!(damaged.exists() && downloading.exists());
    let path: String =
        f.db.query_row("SELECT current_path FROM files WHERE id='lost'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(path.trim_start_matches(r"\\?\"), b.to_string_lossy());
    assert_eq!(
        f.db.query_row(
            "SELECT count(*) FROM file_reconnections WHERE file_id='lost' AND old_path<>new_path",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn organizer_hash_removes_only_verified_copy_and_resume_is_idempotent() {
    let f = Fixture::new();
    let a = f.book("keeper", "aaa", None, "favorite", "a.zip", &[(80, 8)]);
    let b = f.book("other", "bbb", None, "store", "b.zip", &[(80, 8)]);
    fs::copy(&a, &b).unwrap();
    let stamp = common::stamp(&b);
    f.db.execute(
        "UPDATE files SET native_stamp=?,file_size=?,modified_ns=? WHERE id='other'",
        params![
            stamp,
            fs::metadata(&b).unwrap().len() as i64,
            stamp.split(':').nth(3).unwrap()
        ],
    )
    .unwrap();
    let run = f.library.organize_preview("Hash").unwrap();
    assert_eq!(run.planned, 1);
    assert_eq!(f.library.organize_resume(&run.id).unwrap().deleted, 0);
    assert!(a.is_file() && b.is_file());
    let done = f.library.organize_apply(&run.id).unwrap();
    assert_eq!(done.deleted, 1, "{done:?}");
    assert!(a.is_file() && !b.exists());
    assert_eq!(f.library.organize_apply(&run.id).unwrap().deleted, 1);
}

#[test]
fn organizer_rejects_an_old_edition_proof_and_resumes_an_interrupted_preview() {
    let f = Fixture::new();
    let a = f.book("older", "제목", None, "store", "a.zip", &[(80, 2)]);
    let b = f.book("newer", "제목", None, "store", "b.zip", &[(80, 2), (80, 4)]);
    let p = f.library.organize_preview("Editions").unwrap();
    let aux = Connection::open(p.report.parent().unwrap().join("runs.sqlite")).unwrap();
    aux.execute(
        "UPDATE runs SET plan=json_set(plan,'$.proof_version',0) WHERE id=?",
        [&p.id],
    )
    .unwrap();
    assert!(f.library.organize_apply(&p.id).is_err());
    aux.execute(
        "UPDATE steps SET state='scanning' WHERE run=? AND key='preview'",
        [&p.id],
    )
    .unwrap();
    assert_eq!(f.library.organize_resume(&p.id).unwrap().planned, 1);
    assert!(a.exists() && b.exists());
}

#[test]
fn organizer_rechecks_cached_edition_evidence_before_deletion() {
    let f = Fixture::new();
    let a = f.book(
        "a",
        "같은 제목",
        None,
        "store",
        "a.zip",
        &[(80, 9), (80, 20)],
    );
    let b = f.book("b", "같은 제목", None, "store", "b.zip", &[(80, 45)]);
    let p = f.library.organize_preview("Editions").unwrap();
    assert_eq!(p.planned, 0);
    let cache = Connection::open(p.report.parent().unwrap().join("runs.sqlite")).unwrap();
    let stamps = [common::stamp(&a), common::stamp(&b)];
    for (i, j, keep_left) in [(0, 1, true), (1, 0, false)] {
        let verdict = serde_json::json!({"Ok":[keep_left,"Pages","오래된 검사 결과"]});
        cache
            .execute(
                "INSERT OR REPLACE INTO comparisons_v2 VALUES(?,?,?,?)",
                params![stamps[i], stamps[j], r#"["",""]"#, verdict.to_string()],
            )
            .unwrap();
    }
    let p = f.library.organize_preview("Editions").unwrap();
    assert_eq!(p.planned, 1);
    let r = f.library.organize_apply(&p.id).unwrap();
    assert_eq!(r.deleted, 0);
    assert!(r.held > 0 && a.exists() && b.exists());
}

#[test]
fn organizer_editions_protects_distinct_pages_and_changed_file() {
    let f = Fixture::new();
    let a = f.book("older", "첫 작품", None, "store", "a.zip", &[(96, 12)]);
    let b = f.book(
        "newer",
        "첫 작품",
        None,
        "store",
        "b.zip",
        &[(80, 12), (80, 42)],
    );
    let c = f.book("separate", "첫 작품", None, "store", "c.zip", &[(80, 55)]);
    let run = f.library.organize_preview("Editions").unwrap();
    assert_eq!(run.planned, 1, "{run:?}");
    fs::write(&a, b"replacement").unwrap();
    let done = f.library.organize_apply(&run.id).unwrap();
    assert_eq!(done.deleted, 0);
    assert_eq!(fs::read(a).unwrap(), b"replacement");
    assert!(b.exists() && c.exists());
}

struct Fixture {
    _directory: TempDir,
    catalog: Catalog,
    library: Library,
    db: Connection,
    storage: PathBuf,
    incoming: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempdir().unwrap();
        let storage = directory.path().join("library");
        let incoming = directory.path().join("new");
        fs::create_dir(&storage).unwrap();
        fs::create_dir(&incoming).unwrap();
        let file = directory.path().join("catalog.sqlite");
        let catalog = Catalog::open(&file).unwrap();
        let library = Library::new(catalog.clone());
        library.set_storage(&storage).unwrap();
        Self {
            _directory: directory,
            catalog,
            library,
            db: Connection::open(file).unwrap(),
            storage,
            incoming,
        }
    }

    fn book(
        &self,
        id: &str,
        title: &str,
        artist: Option<&str>,
        role: &str,
        name: &str,
        pages: &[(u32, u8)],
    ) -> PathBuf {
        let root = if role == "new" {
            &self.incoming
        } else {
            &self.storage
        };
        let path = root.join(name);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        zip.set_comment(format!("fixture {id}")).unwrap();
        for (index, (size, value)) in pages.iter().enumerate() {
            let mut png = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                *size,
                *size,
                image::Rgb([*value, 0, 0]),
            ))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
            zip.start_file(
                format!("{}.png", index + 1),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(png.get_ref()).unwrap();
        }
        zip.finish().unwrap();
        let stamp = common::stamp(&path);
        self.db
            .execute(
                "INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)",
                params![id, title, title],
            )
            .unwrap();
        self.db
            .execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        self.db.execute("INSERT INTO files(id,edition_id,current_path,path_key,original_path,root_path,file_state,file_size,modified_ns,native_stamp,collection)
            VALUES(?1,?1,?2,?3,?2,?4,'available',?5,?6,?7,?8)",params![id,path.to_string_lossy(),path.to_string_lossy().to_lowercase(),
            root.to_string_lossy(),fs::metadata(&path).unwrap().len() as i64,stamp.split(':').nth(3),stamp,role]).unwrap();
        if let Some(artist) = artist {
            self.db
                .execute(
                    "INSERT INTO edition_artists(edition_id,name) VALUES(?,?)",
                    params![id, artist],
                )
                .unwrap();
        }
        path
    }

    fn candidate(&self, file: &str, kind: QuickKind) -> QuickCandidate {
        let candidates = self.catalog.quick_for_files(&[file.into()]).unwrap();
        let candidate = candidates.into_iter().find(|c| c.kind == kind).unwrap();
        let queue = self
            .catalog
            .quick_queue(kind, QuickState::Pending, 0)
            .unwrap();
        assert!(queue.items.iter().any(|item| item.id == candidate.id));
        candidate
    }

    fn preview(&self, candidate: &QuickCandidate, file: &str) -> rosemary_core::QuickPreview {
        self.library
            .quick_preview(&candidate.id, candidate.kind, file)
            .unwrap()
    }

    fn register_file_change(&self, id: &str, file: &Path) {
        let stamp = common::stamp(file);
        self.db
            .execute(
                "UPDATE files SET native_stamp=?,file_size=?,modified_ns=? WHERE id=?",
                params![
                    stamp,
                    fs::metadata(file).unwrap().len() as i64,
                    stamp.split(':').nth(3),
                    id
                ],
            )
            .unwrap();
    }

    fn identify_revision_source(&self) {
        self.db.execute_batch(
            "INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES
             ('e-hentai','10','aaaaaaaaaa','{}'), ('e-hentai','11','bbbbbbbbbb','{\"parent_gid\":\"10\",\"parent_key\":\"aaaaaaaaaa\"}');
             INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('old','e-hentai','10'),('fresh','e-hentai','11');"
        ).unwrap();
    }
}

#[test]
fn manual_metadata_is_searchable_and_does_not_overwrite_source() {
    let f = Fixture::new();
    let path = f.book(
        "fresh",
        "미수집",
        Some("N/A"),
        "new",
        "[Oreco] [Manga] Title.zip",
        &[(128, 11)],
    );
    f.db.execute_batch(
        "INSERT INTO source_galleries(provider,native_id,original_title,metadata_json) VALUES('e-hentai','10','원제','{}');
         INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('fresh','e-hentai','10');
         INSERT INTO edition_tags VALUES('fresh','language','korean');"
    ).unwrap();
    let c = f.candidate("fresh", QuickKind::Metadata);
    let preview = f.preview(&c, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["current"]["suggestedArtists"][0], "Oreco");
    assert!(
        json["details"]["current"]["artists"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let action = QuickAction::SaveMetadata {
        title: Some("정리한 한글 제목".into()),
        artists: Some(vec!["Oreco".into()]),
        tags: Some(vec!["other:고유검증태그".into()]),
    };
    assert_eq!(
        f.library
            .quick_approve(&c.id, &preview.token, action.clone())
            .unwrap()
            .state,
        QuickState::Done
    );
    assert_eq!(
        f.library
            .quick_approve(&c.id, &preview.token, action)
            .unwrap()
            .state,
        QuickState::Done
    );
    let catalog = Library::new(f.catalog.clone());
    let entry = f.catalog.detail("fresh").unwrap();
    assert_eq!(entry.tags, ["other:고유검증태그"]);
    assert_eq!(entry.artists, ["Oreco"]);
    assert_eq!(entry.sources[0].original_title.as_deref(), Some("원제"));
    assert_eq!(entry.collection, "new");
    assert_eq!(entry.path, path.to_string_lossy());
    assert_eq!(
        f.db.query_row(
            "SELECT value FROM edition_tags WHERE edition_id='fresh'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "korean"
    );
    let results = f
        .catalog
        .query(&CatalogQuery {
            text: "한글 고유검증태그".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(results.total, 1);
    assert_eq!(
        catalog
            .quick_preview(&c.id, c.kind, "fresh")
            .unwrap()
            .result
            .unwrap()
            .state,
        QuickState::Done
    );
}

#[test]
fn confirming_uncredited_metadata_completes_the_queue_without_masking_source_updates() {
    let f = Fixture::new();
    f.book(
        "fresh",
        "검토한 작품",
        Some("N／A"),
        "store",
        "uncredited.zip",
        &[(128, 12)],
    );
    let c = f.candidate("fresh", QuickKind::Metadata);
    let preview = f.preview(&c, "fresh");
    assert_eq!(
        f.library
            .quick_approve(&c.id, &preview.token, QuickAction::ConfirmMissingMetadata)
            .unwrap()
            .state,
        QuickState::Done
    );
    assert_eq!(
        f.catalog
            .quick_queue(QuickKind::Metadata, QuickState::Pending, 0)
            .unwrap()
            .total,
        0
    );
    assert_eq!(f.db.query_row("SELECT (SELECT count(*) FROM edition_artist_overrides)+(SELECT count(*) FROM edition_tag_overrides)",[],|r| r.get::<_,i64>(0)).unwrap(),0);
    f.db.execute(
        "INSERT INTO edition_tags VALUES ('fresh','language','korean')",
        [],
    )
    .unwrap();
    assert_ne!(f.candidate("fresh", QuickKind::Metadata).id, c.id);
}

#[test]
fn saving_only_tags_leaves_a_new_candidate_for_the_missing_artist() {
    let f = Fixture::new();
    f.book(
        "fresh",
        "작가 확인",
        Some("N／A"),
        "new",
        "[Oreco] [Manga] sample.zip",
        &[(128, 11)],
    );
    f.db.execute("INSERT INTO edition_tags VALUES('fresh','other','old')", [])
        .unwrap();
    let first = f.candidate("fresh", QuickKind::Metadata);
    f.book(
        "uncategorized",
        "분류 가져오기",
        Some("기타"),
        "store",
        "uncategorized.zip",
        &[(132, 17)],
    );
    let imported = f.candidate("uncategorized", QuickKind::Metadata);
    assert_eq!(imported.reason, "작가·태그 정보 확인");
    let preview = f.preview(&first, "fresh");
    let action = QuickAction::SaveMetadata {
        title: None,
        artists: None,
        tags: Some(vec!["other:updated".into()]),
    };
    assert_eq!(
        f.library
            .quick_approve(&first.id, &preview.token, action)
            .unwrap()
            .state,
        QuickState::Done
    );
    let next = f.candidate("fresh", QuickKind::Metadata);
    assert_ne!(first.id, next.id);
    assert!(
        f.catalog
            .quick_for_files(&["fresh".into()])
            .unwrap()
            .iter()
            .any(|c| c.id == first.id && c.state == QuickState::Done)
    );
}

#[test]
fn existing_series_shows_gaps_and_blocks_a_number_collision() {
    let f = Fixture::new();
    f.book(
        "one",
        "연재 1권",
        Some("공통작가"),
        "store",
        "first.zip",
        &[(128, 1)],
    );
    let new = f.book(
        "three",
        "연재 3권",
        Some("공통작가"),
        "new",
        "third.zip",
        &[(128, 2)],
    );
    let series = f.catalog.save_series(None, "연재").unwrap();
    f.catalog
        .assign_series("one", &series.id, Some(1), false)
        .unwrap();
    let c = f.candidate("three", QuickKind::Series);
    let preview = f.preview(&c, "three");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["plan"]["before"][0]["position"], 1);
    assert_eq!(json["details"]["plan"]["after"][1]["position"], 3);
    assert_eq!(
        json["details"]["plan"]["gaps"][0],
        serde_json::json!([2, 2])
    );
    assert_eq!(
        f.library
            .quick_approve(&c.id, &preview.token, QuickAction::Enroll)
            .unwrap()
            .state,
        QuickState::Done
    );
    assert!(new.is_file());
    assert_eq!(f.catalog.detail("three").unwrap().collection, "new");
    f.book(
        "collision",
        "연재 3권",
        Some("공통작가"),
        "new",
        "third variant.zip",
        &[(128, 2), (128, 3)],
    );
    let c = f.candidate("collision", QuickKind::Series);
    let preview = f.preview(&c, "collision");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["plan"]["conflicts"][0]["kind"], "revision");
    assert!(
        f.library
            .quick_approve(&c.id, &preview.token, QuickAction::Enroll)
            .is_err()
    );
    f.db.execute("UPDATE files SET file_state='missing' WHERE id='three'", [])
        .unwrap();
    let preview = f.preview(&c, "collision");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["plan"]["before"][1]["available"], false);
    assert!(
        json["details"]["plan"]["conflicts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        f.library
            .quick_approve(&c.id, &preview.token, QuickAction::Enroll)
            .is_err()
    );
}

#[test]
fn scoped_series_enrolls_confirmed_new_books_and_keeps_other_archives_in_review() {
    let f = Fixture::new();
    let mut paths = Vec::new();
    for (id, n, role) in [
        ("old", 1, "store"),
        ("collision", 1, "new"),
        ("two", 2, "new"),
        ("three", 3, "new"),
        ("stored", 4, "store"),
        ("decided", 5, "new"),
    ] {
        let path = f.book(
            id,
            &format!("연재 {n}권"),
            Some("공통작가"),
            role,
            &format!("{id}.zip"),
            &[(32, n)],
        );
        paths.push((id, path));
    }
    let series = f.catalog.save_series(None, "연재").unwrap();
    f.catalog
        .assign_series("old", &series.id, Some(1), false)
        .unwrap();
    f.db.execute(
        "INSERT INTO file_reviews(file_id,decision,version) VALUES('decided','keep',1)",
        [],
    )
    .unwrap();
    let case = f.candidate("two", QuickKind::Series);
    let ids = ["three".to_string(), "two".to_string()];
    let preview = |ids: &[String]| {
        f.library
            .quick_preview_scoped(&case.id, case.kind, "two", None, Some(ids))
    };
    for blocked in ["old", "collision", "stored", "decided"] {
        assert!(preview(&[blocked.into()]).is_err(), "{blocked}");
    }
    let p = preview(&ids).unwrap();
    let json = serde_json::to_value(&p).unwrap();
    let plan = &json["details"]["plan"];
    assert_eq!(plan["eligibleFileIds"], serde_json::json!(ids));
    assert_eq!(
        plan["after"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slot| slot["book"]["fileId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["old", "two", "three"]
    );
    assert_eq!(plan["deferred"].as_array().unwrap().len(), 3);
    assert!(
        f.library
            .quick_approve(&case.id, &p.token, QuickAction::Enroll)
            .is_err()
    );
    let enroll = |ids: &[String]| {
        f.library.quick_approve(
            &case.id,
            &p.token,
            QuickAction::EnrollNew {
                file_ids: ids.to_vec(),
            },
        )
    };
    assert!(enroll(&["two".into()]).is_err());
    assert!(enroll(&["collision".into(), "two".into()]).is_err());
    assert_eq!(enroll(&ids).unwrap().state, QuickState::Done);
    assert_eq!(enroll(&ids).unwrap().state, QuickState::Done);
    let registered =
        f.db.prepare("SELECT work_id FROM series_members WHERE series_id=? ORDER BY position")
            .unwrap()
            .query_map([&series.id], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
    assert_eq!(registered, ["old", "two", "three"]);
    assert!(
        f.catalog
            .quick_for_files(&["collision".into()])
            .unwrap()
            .iter()
            .any(|candidate| candidate.kind == QuickKind::Revision
                && candidate.state == QuickState::Pending)
    );
    for (id, path) in paths {
        assert!(path.is_file());
        assert_eq!(f.catalog.detail(id).unwrap().path, path.to_string_lossy());
    }
}

#[test]
fn scoped_series_rechecks_positions_pair_evidence_and_file_identity_atomically() {
    let f = Fixture::new();
    for (id, n, role) in [("old", 1, "store"), ("two", 2, "new"), ("three", 3, "new")] {
        f.book(
            id,
            &format!("달 기록 {n}권"),
            Some("달작가"),
            role,
            &format!("{id}.zip"),
            &[(32, n)],
        );
    }
    let series = f.catalog.save_series(None, "달 기록").unwrap();
    f.catalog
        .assign_series("old", &series.id, Some(1), false)
        .unwrap();
    let candidate = f.candidate("two", QuickKind::Series);
    let ids = vec!["three".to_owned(), "two".to_owned()];
    let preview = || {
        f.library
            .quick_preview_scoped(&candidate.id, candidate.kind, "two", None, Some(&ids))
    };
    let p = preview().unwrap();
    let approve = || {
        f.library.quick_approve(
            &candidate.id,
            &p.token,
            QuickAction::EnrollNew {
                file_ids: ids.clone(),
            },
        )
    };
    f.db.execute(
        "UPDATE series_members SET position=8 WHERE work_id='old'",
        [],
    )
    .unwrap();
    assert!(approve().is_err());
    f.db.execute(
        "UPDATE series_members SET position=1 WHERE work_id='old'",
        [],
    )
    .unwrap();
    f.db.execute(
        "INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind)
        SELECT a.id,b.id,a.native_stamp,b.native_stamp,'duplicate' FROM files a JOIN files b
        WHERE a.id='old' AND b.id='two'",
        [],
    )
    .unwrap();
    assert!(approve().is_err());
    assert!(preview().is_err());
    f.db.execute("DELETE FROM quick_pair_evidence", []).unwrap();
    common::replace_preserving_size_and_mtime(&f.incoming.join("two.zip"));
    assert!(approve().is_err());
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM series_members", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM quick_curation_operations", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        0
    );
}

#[test]
fn scoped_series_combines_registered_title_aliases_before_resolving_open_slots() {
    let f = Fixture::new();
    for (id, title, role) in [
        ("one", "원제 1권", "store"),
        ("two", "번역 2권", "store"),
        ("three-a", "원제 3권", "new"),
        ("three-b", "번역 3권", "new"),
        ("four", "번역 4권", "new"),
    ] {
        f.book(
            id,
            title,
            Some("공통작가"),
            role,
            &format!("{id}.zip"),
            &[(32, 1)],
        );
    }
    let series = f.catalog.save_series(None, "공식 시리즈명").unwrap();
    f.catalog
        .assign_series("one", &series.id, Some(1), false)
        .unwrap();
    f.catalog
        .assign_series("two", &series.id, Some(2), false)
        .unwrap();
    let c = f.candidate("four", QuickKind::Series);
    assert_eq!(f.candidate("three-a", QuickKind::Series).id, c.id);
    assert_eq!(c.books.len(), 3);
    let preview = |ids: &[String]| {
        f.library
            .quick_preview_scoped(&c.id, c.kind, "four", None, Some(ids))
    };
    assert!(preview(&["three-a".into(), "four".into()]).is_err());
    let p = preview(&["four".into()]).unwrap();
    assert_eq!(
        f.library
            .quick_approve(
                &c.id,
                &p.token,
                QuickAction::EnrollNew {
                    file_ids: vec!["four".into()]
                }
            )
            .unwrap()
            .state,
        QuickState::Done
    );
    assert_eq!(
        f.catalog.book_organization("four").unwrap().series[0].id,
        series.id
    );
    assert!(
        f.catalog
            .book_organization("three-a")
            .unwrap()
            .series
            .is_empty()
    );
    assert!(
        f.catalog
            .book_organization("three-b")
            .unwrap()
            .series
            .is_empty()
    );
}

#[test]
fn scoped_series_does_not_override_ambiguous_series_identity() {
    let f = Fixture::new();
    for (id, title) in [
        ("one", "기록 1권"),
        ("two", "기록 2편"),
        ("three", "기록 3권"),
    ] {
        f.book(
            id,
            title,
            Some("공통작가"),
            "new",
            &format!("{id}.zip"),
            &[(32, 1)],
        );
    }
    let c = f.candidate("three", QuickKind::Series);
    assert_eq!(c.books.len(), 3);
    let preview = |ids: &[String]| {
        f.library
            .quick_preview_scoped(&c.id, c.kind, "three", None, Some(ids))
    };
    assert!(preview(&["three".into()]).is_err());
    let p = preview(&[]).unwrap();
    let plan = &serde_json::to_value(&p).unwrap()["details"]["plan"];
    assert!(plan["groupIssue"].is_string());
    assert!(plan["after"].as_array().unwrap().is_empty());
    assert!(
        f.library
            .quick_approve(&c.id, &p.token, QuickAction::EnrollNew { file_ids: vec![] })
            .is_err()
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM book_series", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn duplicate_loser_is_restorable_to_incoming_location_and_role() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "같은 작품",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    let new = f.book(
        "fresh",
        "같은 작품",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11)],
    );
    let c = f.candidate("fresh", QuickKind::Duplicate);
    let preview = f.preview(&c, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["diff"]["exact"], true);
    assert_eq!(json["details"]["identicalArchive"], false);
    assert_eq!(json["details"]["suggestedKeeper"], "old");
    let receipt = f
        .library
        .quick_approve(
            &c.id,
            &preview.token,
            QuickAction::Keep {
                file_id: "old".into(),
            },
        )
        .unwrap();
    assert_eq!(receipt.state, QuickState::Done, "{:?}", receipt.message);
    assert!(old.is_file());
    assert!(!new.exists());
    assert_eq!(receipt.removed_from_review, ["fresh"]);
    let trash = f.library.stored_trash_page(0).unwrap();
    assert_eq!(trash.items[0].original_path, new.to_string_lossy());
    f.library
        .restore_stored_archive("fresh", &trash.items[0].operation_id)
        .unwrap();
    assert_eq!(f.catalog.detail("fresh").unwrap().collection, "new");
    assert!(new.is_file());
    assert_ne!(f.candidate("fresh", QuickKind::Duplicate).id, c.id);
}

#[test]
fn incomplete_page_comparison_cannot_authorize_duplicate_removal() {
    let f = Fixture::new();
    let a = f.book(
        "old",
        "별도 이미지",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 1)],
    );
    let b = f.book(
        "fresh",
        "별도 이미지",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 1)],
    );
    let file = fs::File::options().read(true).write(true).open(&b).unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    zip.start_file("2.bmp", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"comparison must account for this page")
        .unwrap();
    drop(zip.finish().unwrap());
    let stamp = common::stamp(&b);
    f.db.execute(
        "UPDATE files SET native_stamp=?1,file_size=?2,modified_ns=?3 WHERE id='fresh'",
        params![
            stamp,
            fs::metadata(&b).unwrap().len() as i64,
            stamp.split(':').nth(3)
        ],
    )
    .unwrap();
    let candidate = f.candidate("fresh", QuickKind::Duplicate);
    let preview = f.preview(&candidate, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["diff"]["complete"], false);
    assert_eq!(json["details"]["diff"]["exact"], false);
    assert!(
        f.library
            .quick_approve(
                &candidate.id,
                &preview.token,
                QuickAction::Keep {
                    file_id: "old".into()
                }
            )
            .is_err()
    );
    assert!(a.exists() && b.exists());
}

#[test]
fn hash_scan_discovers_unrelated_titles_and_reuses_verified_hashes() {
    let f = Fixture::new();
    let old = f.book("old", "달빛 도서관", None, "store", "old.zip", &[(128, 1)]);
    let copy = f.book("copy", "숲길 일기", None, "store", "copy.zip", &[(128, 2)]);
    let other = f.book(
        "other",
        "바람 소리",
        None,
        "store",
        "other.zip",
        &[(128, 3)],
    );
    fs::copy(&old, &copy).unwrap();
    let mut different = fs::read(&old).unwrap();
    *different.last_mut().unwrap() ^= 1;
    fs::write(&other, different).unwrap();
    f.register_file_change("copy", &copy);
    f.register_file_change("other", &other);
    assert!(
        f.catalog
            .quick_queue(QuickKind::Duplicate, QuickState::Pending, 0)
            .unwrap()
            .items
            .is_empty()
    );
    let mut scanned = Vec::new();
    let report = f
        .library
        .scan_duplicate_hashes(|step| scanned.push(step.completed))
        .unwrap();
    assert_eq!(scanned, vec![0, 1, 2, 3]);
    assert_eq!(
        (
            report.hashed,
            report.reused,
            report.skipped,
            report.groups,
            report.copies
        ),
        (3, 0, 0, 1, 1)
    );
    let candidate = f.candidate("old", QuickKind::Duplicate);
    assert_eq!(candidate.reason, "파일 SHA-256 일치");
    assert_eq!(
        candidate
            .books
            .iter()
            .map(|book| book.file_id.as_str())
            .collect::<Vec<_>>(),
        ["copy", "old"]
    );
    let report = f.library.scan_duplicate_hashes(|_| {}).unwrap();
    assert_eq!((report.hashed, report.reused, report.groups), (0, 3, 1));

    let mut replaced = fs::read(&copy).unwrap();
    *replaced.last_mut().unwrap() ^= 2;
    fs::write(&copy, replaced).unwrap();
    let report = f.library.scan_duplicate_hashes(|_| {}).unwrap();
    assert_eq!((report.reused, report.skipped, report.groups), (2, 1, 0));
    assert!(
        f.catalog
            .quick_queue(QuickKind::Duplicate, QuickState::Pending, 0)
            .unwrap()
            .items
            .is_empty()
    );
    assert!(old.is_file() && copy.is_file() && other.is_file());
}

#[test]
fn hash_match_moves_a_candidate_from_revision_to_duplicate_review() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "여행 기록",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 1)],
    );
    let new = f.book(
        "fresh",
        "여행 기록 새 판본",
        Some("작가"),
        "new",
        "new.zip",
        &[(128, 2)],
    );
    fs::copy(&old, &new).unwrap();
    f.register_file_change("fresh", &new);
    f.identify_revision_source();
    let original = f.candidate("fresh", QuickKind::Revision);
    f.library.scan_duplicate_hashes(|_| {}).unwrap();
    assert!(
        f.catalog
            .quick_queue(QuickKind::Revision, QuickState::Pending, 0)
            .unwrap()
            .items
            .is_empty()
    );
    assert!(
        f.library
            .quick_preview(&original.id, original.kind, "fresh")
            .is_err()
    );
    let candidate = f.candidate("fresh", QuickKind::Duplicate);
    let preview = f.preview(&candidate, "fresh");
    assert_eq!(
        serde_json::to_value(&preview).unwrap()["details"]["identicalArchive"],
        true
    );
    assert!(old.is_file() && new.is_file());
    f.library
        .quick_approve(
            &candidate.id,
            &preview.token,
            QuickAction::Keep {
                file_id: "old".into(),
            },
        )
        .unwrap();
    assert!(old.is_file() && !new.exists());
    assert_eq!(f.library.stored_trash_page(0).unwrap().total, 1);
}

#[test]
fn compared_title_match_can_be_opened_as_a_revision() {
    let f = Fixture::new();
    f.book(
        "old",
        "같은 이름",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 1)],
    );
    f.book(
        "fresh",
        "같은 이름",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 1), (128, 2)],
    );
    let candidate = f.candidate("fresh", QuickKind::Duplicate);
    let diff = f.preview(&candidate, "fresh");
    let alt = f.candidate("fresh", QuickKind::Revision);
    assert_eq!(
        serde_json::to_value(diff).unwrap()["details"]["alternative"]["id"],
        alt.id
    );
    assert!(f.preview(&alt, "fresh").result.is_none());
}

#[test]
fn an_exact_revision_moves_to_duplicate_review_before_approval() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "궤도 기록",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11), (128, 22)],
    );
    let new = f.book(
        "fresh",
        "궤도 기록 새 판본",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11), (128, 22)],
    );
    f.db.execute_batch(
        "INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES
         ('e-hentai','10','aaaaaaaaaa','{}'), ('e-hentai','11','bbbbbbbbbb','{\"parent_gid\":\"10\",\"parent_key\":\"aaaaaaaaaa\"}');
         INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('old','e-hentai','10'),('fresh','e-hentai','11');"
    ).unwrap();

    let revision = f.candidate("fresh", QuickKind::Revision);
    let preview = f.preview(&revision, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["diff"]["exact"], true);
    assert_eq!(json["details"]["alternative"]["kind"], "duplicate");
    let duplicate = f.candidate("fresh", QuickKind::Duplicate);
    assert_eq!(json["details"]["alternative"]["id"], duplicate.id);
    assert!(
        f.catalog
            .quick_for_files(&["fresh".into()])
            .unwrap()
            .iter()
            .all(|candidate| candidate.id != revision.id)
    );

    let keep = QuickAction::Keep {
        file_id: "old".into(),
    };
    assert!(
        f.library
            .quick_approve(&revision.id, &preview.token, keep.clone())
            .is_err()
    );
    assert!(old.is_file() && new.is_file());
    assert_eq!(f.library.stored_trash_page(0).unwrap().total, 0);

    let preview = f.preview(&duplicate, "fresh");
    let receipt = f
        .library
        .quick_approve(&duplicate.id, &preview.token, keep)
        .unwrap();
    assert_eq!(receipt.state, QuickState::Done, "{:?}", receipt.message);
    assert!(old.is_file());
    assert!(!new.exists());
}

#[test]
fn identical_series_number_conflict_reuses_the_verified_duplicate() {
    let f = Fixture::new();
    f.book(
        "old",
        "다리 1권",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    f.book(
        "fresh",
        "다리 1권",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11)],
    );
    let series = f.catalog.save_series(None, "다리").unwrap();
    f.catalog
        .assign_series("old", &series.id, Some(1), false)
        .unwrap();
    let candidate = f.candidate("fresh", QuickKind::Series);
    let before = serde_json::to_value(f.preview(&candidate, "fresh")).unwrap();
    let conflict = &before["details"]["plan"]["conflicts"][0];
    let preview = f
        .library
        .quick_preview(
            conflict["id"].as_str().unwrap(),
            QuickKind::Revision,
            "fresh",
        )
        .unwrap();
    let duplicate = f.candidate("fresh", QuickKind::Duplicate);
    let json = serde_json::to_value(preview).unwrap();
    assert_eq!(json["details"]["alternative"]["id"], duplicate.id);
    let after = serde_json::to_value(f.preview(&candidate, "fresh")).unwrap();
    let conflict = &after["details"]["plan"]["conflicts"][0];
    assert_eq!(conflict["kind"], "duplicate");
    assert_eq!(conflict["id"], duplicate.id);
    assert!(
        f.catalog
            .quick_queue(QuickKind::Revision, QuickState::Pending, 0)
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn a_settled_series_collision_does_not_offer_an_unreachable_duplicate() {
    let f = Fixture::new();
    f.book(
        "old",
        "만조 1권",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    f.book(
        "fresh",
        "만조 1권",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11)],
    );
    let series = f.catalog.save_series(None, "만조").unwrap();
    f.catalog
        .assign_series("old", &series.id, Some(1), false)
        .unwrap();
    let candidate = f.candidate("fresh", QuickKind::Series);
    assert_eq!(
        serde_json::to_value(f.preview(&candidate, "fresh")).unwrap()["details"]["plan"]["conflicts"]
            [0]["kind"],
        "revision"
    );
    for (state, kind) in [("rejected", None), ("accepted", Some("sequel"))] {
        assert_eq!(
            f.db.execute(
                "UPDATE curation_relations SET state=?,chosen_kind=? WHERE
                 min(left_edition,right_edition)='fresh' AND max(left_edition,right_edition)='old'",
                params![state, kind],
            )
            .unwrap(),
            1
        );
        let preview = serde_json::to_value(f.preview(&candidate, "fresh")).unwrap();
        assert!(preview["details"]["plan"]["issue"].is_string());
        assert!(
            preview["details"]["plan"]["conflicts"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(
            f.catalog
                .quick_for_files(&["fresh".into()])
                .unwrap()
                .iter()
                .all(|item| { !matches!(item.kind, QuickKind::Revision | QuickKind::Duplicate) })
        );
    }
}

#[test]
fn exact_archives_still_route_to_duplicates_above_the_page_comparison_limit() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "긴 기록",
        Some("작가"),
        "store",
        "old.zip",
        &vec![(1, 11); 5001],
    );
    let new = f.book(
        "fresh",
        "긴 기록 재게시",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(1, 11)],
    );
    fs::copy(&old, &new).unwrap();
    f.register_file_change("fresh", &new);
    f.identify_revision_source();
    let revision = f.candidate("fresh", QuickKind::Revision);
    let preview = serde_json::to_value(f.preview(&revision, "fresh")).unwrap();
    assert_eq!(preview["details"]["identicalArchive"], true);
    assert!(preview["details"]["diff"].is_null());
    let duplicate = f.candidate("fresh", QuickKind::Duplicate);
    assert_eq!(preview["details"]["alternative"]["id"], duplicate.id);
    assert_eq!(
        serde_json::to_value(f.preview(&duplicate, "fresh")).unwrap()["details"]["identicalArchive"],
        true
    );
    assert!(old.is_file() && new.is_file());
}

#[test]
fn unreadable_added_page_cannot_recommend_or_authorize_replacement() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "창가 기록",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    let new = f.book(
        "fresh",
        "창가 기록 확장판",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11)],
    );
    let file = fs::File::options()
        .read(true)
        .write(true)
        .open(&new)
        .unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    let mut page = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(128, 128)
        .write_to(&mut page, image::ImageFormat::Png)
        .unwrap();
    let mut page = page.into_inner();
    let data = page.windows(4).position(|chunk| chunk == b"IDAT").unwrap() + 4;
    page[data..data + 2].fill(0);
    assert!(
        image::ImageReader::with_format(Cursor::new(&page), image::ImageFormat::Png)
            .into_decoder()
            .is_ok()
    );
    assert!(image::load_from_memory(&page).is_err());
    zip.start_file("2.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&page).unwrap();
    drop(zip.finish().unwrap());
    f.register_file_change("fresh", &new);
    f.identify_revision_source();

    let candidate = f.candidate("fresh", QuickKind::Revision);
    let preview = f.preview(&candidate, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["diff"]["rightOnly"], 1);
    assert_eq!(json["details"]["diff"]["rows"][0]["left"]["width"], 128);
    assert_eq!(json["details"]["diff"]["rows"][0]["right"]["width"], 128);
    assert_eq!(json["details"]["diff"]["complete"], false);
    assert!(json["details"]["suggestedKeeper"].is_null());
    assert!(
        f.library
            .quick_approve(
                &candidate.id,
                &preview.token,
                QuickAction::Keep {
                    file_id: "fresh".into()
                }
            )
            .is_err()
    );
    assert!(old.is_file() && new.is_file());
    assert_eq!(f.library.stored_trash_page(0).unwrap().total, 0);
}

#[test]
fn revision_promotion_is_durable_before_retrying_trash() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "개정 작품",
        Some("작가"),
        "favorite",
        "old.zip",
        &[(256, 11)],
    );
    let new = f.book(
        "fresh",
        "개정 작품",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11), (128, 22)],
    );
    f.db.execute_batch(
        "INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES
         ('e-hentai','10','aaaaaaaaaa','{}'), ('e-hentai','11','bbbbbbbbbb','{\"parent_gid\":\"10\",\"parent_key\":\"aaaaaaaaaa\"}');
         INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('old','e-hentai','10'),('fresh','e-hentai','11');"
    ).unwrap();
    f.catalog.set_favorite("old", true).unwrap();
    let series = f.catalog.save_series(None, "시리즈").unwrap();
    f.catalog
        .assign_series("old", &series.id, Some(1), false)
        .unwrap();
    let c = f.candidate("fresh", QuickKind::Revision);
    let preview = f.preview(&c, "fresh");
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(json["details"]["suggestedKeeper"], "fresh");
    let old_guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&old)
        .unwrap();
    let action = QuickAction::Keep {
        file_id: "fresh".into(),
    };
    let partial = f
        .library
        .quick_approve(&c.id, &preview.token, action.clone())
        .unwrap();
    assert_eq!(partial.state, QuickState::Running);
    assert!(old.is_file());
    let kept_path = partial.keeper_path.unwrap();
    assert!(Path::new(&kept_path).is_file());
    assert!(!new.exists(), "{:?}", partial.message);
    drop(old_guard);
    let other_instance =
        Library::new(Catalog::open(f._directory.path().join("catalog.sqlite")).unwrap());
    let done = other_instance.quick_resume(&c.id).unwrap();
    assert_eq!(done.state, QuickState::Done, "{:?}", done.message);
    assert_eq!(done.keeper_path.as_deref(), Some(kept_path.as_str()));
    assert!(!old.exists());
    assert_eq!(f.catalog.detail("fresh").unwrap().collection, "favorite");
    assert!(f.catalog.personal_state("fresh").unwrap().favorite);
    assert_eq!(
        f.catalog.book_organization("fresh").unwrap().series[0].id,
        series.id
    );
    assert_eq!(
        other_instance
            .quick_approve(&c.id, &preview.token, action)
            .unwrap()
            .state,
        QuickState::Done
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM retention_items", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn changing_a_comparison_file_after_preview_does_not_move_either_archive() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "중복 제목",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    let new = f.book(
        "fresh",
        "중복 제목",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11)],
    );
    let c = f.candidate("fresh", QuickKind::Duplicate);
    let preview = f.preview(&c, "fresh");
    common::replace_preserving_size_and_mtime(&new);
    assert!(
        f.library
            .quick_approve(
                &c.id,
                &preview.token,
                QuickAction::Keep {
                    file_id: "old".into()
                }
            )
            .is_err()
    );
    assert!(old.is_file() && new.is_file());
    assert_eq!(f.library.stored_trash_page(0).unwrap().total, 0);
}

#[test]
fn changing_storage_after_revision_preview_requires_a_new_plan() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "철도 기록",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 11)],
    );
    let new = f.book(
        "fresh",
        "철도 기록",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 11), (128, 22)],
    );
    f.preview(&f.candidate("fresh", QuickKind::Duplicate), "fresh");
    let candidate = f.candidate("fresh", QuickKind::Revision);
    let preview = f.preview(&candidate, "fresh");
    let storage = f._directory.path().join("other-library");
    fs::create_dir(&storage).unwrap();
    f.library.set_storage(&storage).unwrap();

    assert!(
        f.library
            .quick_approve(
                &candidate.id,
                &preview.token,
                QuickAction::Keep {
                    file_id: "fresh".into(),
                },
            )
            .is_err()
    );
    assert!(old.is_file() && new.is_file());
    assert_eq!(fs::read_dir(&storage).unwrap().count(), 0);
    assert_eq!(f.library.stored_trash_page(0).unwrap().total, 0);
    let current = serde_json::to_value(f.preview(&candidate, "fresh")).unwrap();
    let final_path = current["details"]["editions"][1]["finalPath"]
        .as_str()
        .unwrap();
    assert!(Path::new(final_path).starts_with(fs::canonicalize(storage).unwrap()));
}

#[test]
fn keeping_both_unmoved_files_releases_the_approval_and_allows_a_new_preview() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "보류 검증",
        Some("작가"),
        "store",
        "old.zip",
        &[(128, 1)],
    );
    let new = f.book(
        "fresh",
        "보류 검증",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(128, 1)],
    );
    let candidate = f.candidate("fresh", QuickKind::Duplicate);
    let preview = f.preview(&candidate, "fresh");
    let guard = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(&new)
        .unwrap();
    let action = QuickAction::Keep {
        file_id: "old".into(),
    };
    assert_eq!(
        f.library
            .quick_approve(&candidate.id, &preview.token, action.clone())
            .unwrap()
            .state,
        QuickState::Running
    );
    let held = f.library.quick_stop(&candidate.id).unwrap();
    assert_eq!(held.state, QuickState::Held);
    assert!(old.exists() && new.exists());
    drop(guard);
    let next = f.preview(&candidate, "fresh");
    assert!(
        next.result
            .as_ref()
            .is_some_and(|result| result.message.is_none())
    );
    assert_ne!(preview.token, next.token);
    assert_eq!(
        f.library
            .quick_approve(&candidate.id, &next.token, action)
            .unwrap()
            .state,
        QuickState::Done
    );
}

#[test]
fn intake_series_matches_numbered_and_plain_aliases_without_guessing_the_first_position() {
    let f = Fixture::new();
    for (id, title, role, filename) in [
        (
            "first",
            "[A] Night Notes | 밤의 기록 [Korean]",
            "new",
            "first.zip",
        ),
        ("later", "밤의 기록 2", "store", "later.zip"),
        ("range", "밤의 기록 1~2화", "store", "range.zip"),
        (
            "mag",
            "[A] 독립 단편 (COMIC Spring Vol. 12) [Korean]",
            "new",
            "mag.zip",
        ),
        ("date", "[A] 2026-11 [Decensored]", "new", "date.zip"),
        (
            "filename",
            "N/A",
            "new",
            "[A][Category] River Walk Vol.3 (1234567).zip",
        ),
    ] {
        f.book(id, title, Some("A"), role, filename, &[(29, 1)]);
    }
    let c = f.candidate("first", QuickKind::Series);
    let p = f.preview(&c, "first");
    let details = serde_json::to_value(p).unwrap();
    let slots = details["details"]["plan"]["after"].as_array().unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0]["book"]["fileId"], "later");
    assert_eq!(slots[0]["position"], 2);
    assert_eq!(slots[1]["book"]["fileId"], "first");
    assert!(slots[1]["position"].is_null());
    assert!(
        f.candidate("filename", QuickKind::Series)
            .reason
            .contains("River Walk")
    );
    for id in ["range", "mag", "date"] {
        assert!(
            !f.catalog
                .quick_for_files(&[id.into()])
                .unwrap()
                .iter()
                .any(|c| c.kind == QuickKind::Series && c.books.iter().any(|b| b.file_id == id)),
            "{id}"
        );
    }
}

#[test]
fn conflicting_source_numbers_and_character_sets_enroll_only_on_explicit_confirmation() {
    let f = Fixture::new();
    for (id, title) in [
        ("a", "[A] Iris (Garden)"),
        ("b", "[A] Rose (Garden)"),
        ("other", "[A] Garden Party (Garden)"),
        ("later", "[A] River Vol. 006 [Korean][Translation]"),
        ("episode", "[A] 설원 -피크닉 편- [Korean]"),
        ("sequel", "[A] 続続月光 [Korean]"),
    ] {
        f.book(
            id,
            title,
            Some("A"),
            "new",
            &format!("{id}.zip"),
            &[(35, 4)],
        );
    }
    for (id, who) in [
        ("a", "iris black"),
        ("b", "rose reed"),
        ("other", "iris black"),
    ] {
        f.db.execute(
            "INSERT INTO edition_tags VALUES(?1,'parody','garden'),(?1,'character',?2)",
            params![id, who],
        )
        .unwrap();
    }
    f.db.execute("INSERT INTO source_galleries(provider,native_id,original_title,japanese_title,metadata_json) VALUES('hitomi','1','River Vol. 006','River Vol.004','{}')", []).unwrap();
    f.db.execute(
        "INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('later','hitomi','1')",
        [],
    )
    .unwrap();
    let later = f.candidate("later", QuickKind::Series);
    assert!(later.reason.contains("4, 6"));
    assert!(serde_json::to_value(f.preview(&later,"later")).unwrap()["details"]["plan"]["after"][0]["position"].is_null());
    assert!(
        f.candidate("episode", QuickKind::Series)
            .reason
            .starts_with("설원")
    );
    assert!(
        f.candidate("sequel", QuickKind::Series)
            .reason
            .starts_with("月光")
    );
    let c = f.candidate("a", QuickKind::Series);
    assert_eq!(c.books.len(), 2);
    let ids = vec!["a".into(), "b".into()];
    let p = f
        .library
        .quick_preview_scoped(&c.id, c.kind, "a", None, Some(&ids))
        .unwrap();
    assert!(f.catalog.book_organization("a").unwrap().series.is_empty());
    f.library
        .quick_approve(&c.id, &p.token, QuickAction::EnrollNew { file_ids: ids })
        .unwrap();
    for id in ["a", "b"] {
        let saved = f.catalog.book_organization(id).unwrap();
        assert_eq!(saved.series.len(), 1);
        assert_eq!(saved.series[0].position, None);
        assert!(
            !f.catalog
                .quick_for_files(&[id.into()])
                .unwrap()
                .iter()
                .any(|c| c.kind == QuickKind::Series && c.state == QuickState::Pending)
        );
    }
    assert!(
        f.catalog
            .book_organization("other")
            .unwrap()
            .series
            .is_empty()
    );
}

#[test]
fn verified_series_names_link_stored_episodes_and_override_only_the_stamped_source() {
    let f = Fixture::new();
    let a = f.book(
        "first",
        "Garden Memories",
        Some("A"),
        "store",
        "garden.zip",
        &[(23, 1)],
    );
    let b = f.book(
        "next",
        "[A] The Last Picnic Vol. 4",
        Some("A"),
        "new",
        "picnic.zip",
        &[(27, 2)],
    );
    for (file, path, n) in [("first", &a, None), ("next", &b, Some(6))] {
        f.library
            .record_series_hint(
                file,
                &common::stamp(path),
                "Garden Tales",
                n,
                "표지와 판권에서 확인",
            )
            .unwrap();
    }
    let c = f.candidate("next", QuickKind::Series);
    assert!(c.reason.contains("표지와 판권에서 확인"));
    assert_eq!(c.books.len(), 2);
    let p = f
        .library
        .quick_preview_scoped(&c.id, c.kind, "next", None, Some(&["next".into()]))
        .unwrap();
    let plan = &serde_json::to_value(p).unwrap()["details"]["plan"];
    assert_eq!(plan["after"][0]["position"], 6);
    assert_eq!(plan["deferred"][0]["book"]["fileId"], "first");
    assert!(plan["deferred"][0]["position"].is_null());
    f.db.execute(
        "UPDATE quick_series_hints SET native_stamp='outdated' WHERE file_id='next'",
        [],
    )
    .unwrap();
    let changed = f.candidate("next", QuickKind::Series);
    assert_ne!(c.id, changed.id);
    assert!(changed.reason.starts_with("The Last Picnic"));
}

#[test]
fn intake_series_recovers_the_registered_target_from_a_stored_source_title() {
    let f = Fixture::new();
    f.book(
        "catalog",
        "도서관 소장본",
        Some("작가"),
        "store",
        "archive.zip",
        &[(13, 1)],
    );
    f.book(
        "new",
        "[작가] Spring Flowers Vol. 2 [Korean]",
        Some("작가"),
        "new",
        "new.zip",
        &[(29, 2)],
    );
    f.db.execute("INSERT INTO source_galleries(provider,native_id,original_title,metadata_json) VALUES('hitomi','99','[Artist] Spring Flowers Vol. 1 [Korean]','{}')",[]).unwrap();
    f.db.execute("INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('catalog','hitomi','99')",[]).unwrap();
    let s = f.catalog.save_series(None, "화집 연작").unwrap();
    f.catalog
        .assign_series("catalog", &s.id, Some(1), false)
        .unwrap();
    let c = f.candidate("new", QuickKind::Series);
    assert_eq!(c.books.len(), 1);
    let plan = &serde_json::to_value(f.preview(&c, "new")).unwrap()["details"]["plan"];
    assert_eq!(plan["seriesId"].as_str().unwrap(), s.id);
    assert_eq!(plan["after"][1]["position"], 2);
}

#[path = "common/staged_execution.rs"]
mod staged_execution;

fn staged_pair(f: &Fixture, a: &str, b: &str, kind: &str) {
    f.db.execute(
        "INSERT INTO quick_pair_evidence(a,b,a_stamp,b_stamp,kind)
         SELECT x.id,y.id,x.native_stamp,y.native_stamp,?3 FROM files x,files y WHERE x.id=min(?1,?2) AND y.id=max(?1,?2)",
        params![a,b,kind],
    ).unwrap();
}

fn start_staged(f: &Fixture, excluded: &[String]) -> rosemary_core::ReviewSession {
    let page = f
        .catalog
        .reading_queue(&rosemary_core::ReadingQueueQuery {
            all: true,
            ..Default::default()
        })
        .unwrap();
    let displayed = page
        .items
        .into_iter()
        .map(|r| r.entry.file_id)
        .collect::<Vec<_>>();
    f.library
        .review_session_start(page.revision, excluded, &displayed)
        .unwrap()
}

fn staged_decide(
    f: &Fixture,
    s: &rosemary_core::ReviewSession,
    c: &rosemary_core::ReviewCandidate,
    choice: rosemary_core::DraftDecision,
) -> rosemary_core::ReviewSession {
    let detail = f
        .library
        .review_session_detail(&s.id, s.version, &c.id)
        .unwrap();
    f.library
        .review_session_decide(&s.id, s.version, &c.id, &detail.token, choice)
        .unwrap()
}

#[test]
fn staged_session_scope_is_bound_to_screen_and_survives_restart_without_live_changes() {
    use rosemary_core::{DraftDecision, ReviewPhase};
    let f = Fixture::new();
    let a = f.book("first", "첫 작품", None, "new", "first.zip", &[(32, 7)]);
    let b = f.book("second", "다음 작품", None, "new", "second.zip", &[(32, 7)]);
    let excluded = f.book(
        "hidden",
        "이번에 제외",
        None,
        "new",
        "hidden.zip",
        &[(32, 7)],
    );
    staged_pair(&f, "first", "second", "duplicate");
    staged_pair(&f, "first", "hidden", "duplicate");
    let page = f.catalog.reading_queue(&Default::default()).unwrap();
    assert!(
        f.library
            .review_session_start(page.revision, &[], &["first".into()])
            .is_err()
    );
    let draft = start_staged(&f, &["hidden".into()]);
    assert_eq!(draft.scope.len(), 2);
    assert_eq!(draft.candidates.len(), 1);
    assert_eq!(draft.candidates[0].filenames["first"], "first.zip");
    let id = &draft.candidates[0].id;
    let draft = f
        .library
        .review_session_cursor(
            &draft.id,
            draft.version,
            ReviewPhase::Duplicates,
            0,
            Some(id),
            3,
            true,
        )
        .unwrap();
    let reopened = Library::new(f.catalog.clone())
        .review_session_active()
        .unwrap()
        .unwrap();
    assert_eq!(reopened.candidate_id.as_ref(), Some(id));
    assert_eq!(reopened.page_index, 3);
    assert!(reopened.differences_only);
    let done = staged_decide(
        &f,
        &draft,
        &draft.candidates[0],
        DraftDecision::Keep {
            file_id: "first".into(),
        },
    );
    assert_eq!(
        done.candidates[0].decision,
        Some(DraftDecision::Keep {
            file_id: "first".into()
        })
    );
    assert!(
        f.library
            .review_session_cancel(&done.id, draft.version)
            .is_err()
    );
    for table in [
        "curation_relations",
        "relation_history",
        "file_reviews",
        "series_members",
        "retention_batches",
        "stored_archive_trash",
    ] {
        assert_eq!(
            f.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
    assert!(a.exists() && b.exists() && excluded.exists());
    f.library
        .review_session_cancel(&done.id, done.version)
        .unwrap();
    assert!(f.library.review_session_active().unwrap().is_none());
}

#[test]
fn staged_partial_duplicate_needs_referral_and_keeps_independent_judgments() {
    use rosemary_core::{DraftDecision, ReviewPhase};
    let f = Fixture::new();
    for (id, role, pages) in [
        ("a", "new", vec![(48, 10), (48, 100)]),
        ("b", "store", vec![(48, 10), (48, 100), (48, 180)]),
        ("x", "new", vec![(64, 80)]),
        ("y", "store", vec![(64, 80)]),
    ] {
        f.book(id, id, None, role, &format!("{id}.zip"), &pages);
    }
    staged_pair(&f, "a", "b", "duplicate");
    staged_pair(&f, "x", "y", "duplicate");
    let s = start_staged(&f, &[]);
    let a = s
        .candidates
        .iter()
        .find(|c| c.books.iter().any(|b| b.file_id == "a"))
        .unwrap()
        .clone();
    let x = s
        .candidates
        .iter()
        .find(|c| c.books.iter().any(|b| b.file_id == "x"))
        .unwrap()
        .clone();
    let d = f
        .library
        .review_session_detail(&s.id, s.version, &a.id)
        .unwrap();
    assert!(
        f.library
            .review_session_decide(
                &s.id,
                s.version,
                &a.id,
                &d.token,
                DraftDecision::Keep {
                    file_id: "a".into()
                }
            )
            .is_err()
    );
    let s = staged_decide(&f, &s, &x, DraftDecision::Hold);
    let s = staged_decide(&f, &s, &a, DraftDecision::ReferRevision);
    let revision = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Revisions)
        .unwrap()
        .clone();
    let s = staged_decide(&f, &s, &revision, DraftDecision::KeepSeparate);
    let s = f
        .library
        .review_session_decide(&s.id, s.version, &a.id, "", None)
        .unwrap();
    assert!(
        s.candidates
            .iter()
            .find(|c| c.id == a.id)
            .unwrap()
            .decision
            .is_none()
    );
    assert!(
        s.candidates
            .iter()
            .all(|c| c.phase != ReviewPhase::Revisions)
    );
    assert_eq!(
        s.candidates.iter().find(|c| c.id == x.id).unwrap().decision,
        Some(DraftDecision::Hold)
    );
    let s = staged_decide(&f, &s, &a, DraftDecision::ReferRevision);
    assert!(
        s.candidates
            .iter()
            .find(|c| c.phase == ReviewPhase::Revisions)
            .unwrap()
            .decision
            .is_none()
    );
    fs::write(f.incoming.join("a.zip"), b"changed").unwrap();
    let s = f.library.review_session_refresh(&s.id, s.version).unwrap();
    assert!(
        s.candidates
            .iter()
            .find(|c| c.id == a.id)
            .unwrap()
            .decision
            .is_none()
    );
    assert_eq!(
        s.candidates.iter().find(|c| c.id == x.id).unwrap().decision,
        Some(DraftDecision::Hold)
    );
}

#[test]
fn staged_series_members_are_individually_decided_with_scoped_slot_conflicts() {
    use rosemary_core::{DraftDecision, ReviewPhase};
    let f = Fixture::new();
    for (id, n) in [("a", 1), ("b", 1), ("c", 2)] {
        f.book(
            id,
            id,
            Some("창작자"),
            "new",
            &format!("{id}.zip"),
            &[(32, 2)],
        );
        f.db.execute("INSERT INTO quick_series_hints SELECT id,native_stamp,'테스트 연작',?,'확인된 자료' FROM files WHERE id=?",params![n,id]).unwrap();
    }
    let mut s = start_staged(&f, &[]);
    for c in s
        .candidates
        .clone()
        .into_iter()
        .filter(|c| c.phase != ReviewPhase::Series)
    {
        s = staged_decide(&f, &s, &c, DraftDecision::KeepSeparate);
    }
    let member = |s: &rosemary_core::ReviewSession, id: &str| {
        s.candidates
            .iter()
            .find(|c| c.member_file_id.as_deref() == Some(id))
            .unwrap()
            .clone()
    };
    let a = member(&s, "a");
    assert!(!a.eligible);
    let d = f
        .library
        .review_session_detail(&s.id, s.version, &a.id)
        .unwrap();
    assert!(
        f.library
            .review_session_decide(&s.id, s.version, &a.id, &d.token, DraftDecision::Enroll)
            .is_err()
    );
    s = staged_decide(&f, &s, &a, DraftDecision::SkipSeries);
    assert!(member(&s, "b").eligible);
    s = staged_decide(&f, &s, &member(&s, "b"), DraftDecision::Enroll);
    s = staged_decide(&f, &s, &member(&s, "c"), DraftDecision::SkipSeries);
    assert_eq!(
        s.candidates
            .iter()
            .filter(|c| c.decision == Some(DraftDecision::Enroll))
            .count(),
        1
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM series_members", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn staged_first_screen_freezes_all_pages_and_ignores_later_arrivals() {
    let f = Fixture::new();
    let ids: Vec<_> = (0..15).map(|i| format!("unreviewed-{i:02}")).collect();
    for (i, id) in ids.iter().enumerate() {
        f.book(
            id,
            &format!("단편 {}", char::from_u32(0xac00 + i as u32).unwrap()),
            None,
            "new",
            &format!("{id}.zip"),
            &[(16, i as u8)],
        );
    }
    let query = rosemary_core::ReadingQueueQuery {
        limit: 5,
        ..Default::default()
    };
    let first = f.catalog.reading_queue(&query).unwrap();
    let first_ids: Vec<_> = first.items.into_iter().map(|r| r.entry.file_id).collect();
    assert!(
        f.library
            .review_session_start(first.revision, &[], &first_ids)
            .is_err()
    );
    let omitted = ids.last().unwrap().clone();
    let s = f
        .library
        .review_session_start(first.revision, std::slice::from_ref(&omitted), &ids)
        .unwrap();
    assert_eq!(s.scope.len(), 14);
    assert!(s.scope.iter().all(|b| b.file_id != omitted));
    f.book(
        "arrival",
        "새로 들어온 책",
        None,
        "new",
        "arrival.zip",
        &[(16, 1)],
    );
    let refreshed = f.library.review_session_refresh(&s.id, s.version).unwrap();
    assert_eq!(refreshed.scope.len(), 14);
    assert!(refreshed.scope.iter().all(|b| b.file_id != "arrival"));
}

#[test]
fn staged_identical_archives_with_unreadable_pages_cannot_authorize_removal() {
    use rosemary_core::DraftDecision;
    let f = Fixture::new();
    let a = f.book("a", "A", None, "new", "a.zip", &[(16, 4)]);
    let b = f.book("b", "B", None, "store", "b.zip", &[(16, 8)]);
    let mut zip = zip::ZipWriter::new(fs::File::create(&a).unwrap());
    zip.start_file("1.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"damaged image data").unwrap();
    zip.finish().unwrap();
    fs::copy(&a, &b).unwrap();
    f.register_file_change("a", &a);
    f.register_file_change("b", &b);
    staged_pair(&f, "a", "b", "duplicate");
    let s = start_staged(&f, &[]);
    let item = &s.candidates[0];
    let d = f
        .library
        .review_session_detail(&s.id, s.version, &item.id)
        .unwrap();
    assert!(
        f.library
            .review_session_decide(
                &s.id,
                s.version,
                &item.id,
                &d.token,
                DraftDecision::Keep {
                    file_id: "b".into()
                }
            )
            .is_err()
    );
    let updated = staged_decide(&f, &s, item, DraftDecision::KeepSeparate);
    assert_eq!(
        updated.candidates[0].decision,
        Some(DraftDecision::KeepSeparate)
    );
}

#[test]
fn staged_new_to_new_keeper_protects_excluded_and_discards_only_the_named_copy() {
    let f = Fixture::new();
    let mut paths = std::collections::BTreeMap::new();
    for id in ["first", "second", "excluded"] {
        paths.insert(
            id,
            f.book(id, id, None, "new", &format!("{id}.zip"), &[(32, 11)]),
        );
    }
    staged_pair(&f, "first", "second", "duplicate");
    staged_pair(&f, "first", "excluded", "duplicate");
    staged_pair(&f, "second", "excluded", "duplicate");
    let s = start_staged(&f, &["excluded".into()]);
    assert_eq!(s.candidates.len(), 1);
    let s = staged_decide(
        &f,
        &s,
        &s.candidates[0],
        rosemary_core::DraftDecision::Keep {
            file_id: "second".into(),
        },
    );
    let p = f
        .library
        .prepare_review_execution(&s.id, s.version)
        .unwrap();
    assert_eq!(
        p.items
            .iter()
            .filter(|i| i.file_id == "excluded")
            .map(|i| (&*i.kind, &*i.status))
            .collect::<Vec<_>>(),
        vec![("defer", "deferred")]
    );
    let result = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(result.state, "completed", "{:?}", result.items);
    assert_eq!(
        result
            .items
            .iter()
            .filter(|i| i.kind == "trash")
            .map(|i| i.file_id.as_str())
            .collect::<Vec<_>>(),
        vec!["first"]
    );
    assert!(f.storage.join("second.zip").is_file());
    assert!(paths["excluded"].is_file());
    assert_eq!(f.catalog.detail("excluded").unwrap().collection, "new");
}
