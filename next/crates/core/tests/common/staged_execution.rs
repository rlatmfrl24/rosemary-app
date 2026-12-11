use super::*;
use rosemary_core::{DraftDecision, ReviewPhase, ReviewSession};

fn start(f: &Fixture, visible: &[&str], excluded: &[&str]) -> ReviewSession {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    let revision =
        f.db.query_row("SELECT revision FROM catalog_meta", [], |r| r.get(0))
            .unwrap();
    f.library
        .review_session_start(revision, &ids(excluded), &ids(visible))
        .unwrap()
}
fn decide(f: &Fixture, s: &ReviewSession, id: &str, d: DraftDecision) -> ReviewSession {
    let detail = f
        .library
        .review_session_detail(&s.id, s.version, id)
        .unwrap();
    f.library
        .review_session_decide(&s.id, s.version, id, &detail.token, d)
        .unwrap()
}
fn preview(f: &Fixture, s: &ReviewSession) -> rosemary_core::ReviewExecution {
    f.library
        .prepare_review_execution(&s.id, s.version)
        .unwrap()
}

#[test]
fn preview_digest_is_stamp_bound_and_approval_repairs_rejected_evidence_on_retry() {
    let f = Fixture::new();
    let path = f.book("new", "별빛", None, "new", "new.zip", &[(11, 3)]);
    let session = start(&f, &["new"], &[]);
    let stale_digest = "a".repeat(64);
    f.db.execute("INSERT OR REPLACE INTO quick_archive_hashes(file_id,stamp,sha256) VALUES('new','obsolete',?)", [&stale_digest]).unwrap();
    let first = preview(&f, &session);
    let digest = |id: &str| {
        f.db.query_row("SELECT json_extract(plan_json,'$.files.new.sha') FROM staged_review_executions WHERE id=?", [id], |row| row.get::<_,String>(0)).unwrap()
    };
    assert_ne!(digest(&first.id), stale_digest);
    // This fixture simulates a damaged persisted digest with an otherwise matching identity.
    f.db.execute("UPDATE staged_review_executions SET plan_json=json_set(plan_json,'$.files.new.sha',?) WHERE id=?", params![stale_digest,first.id]).unwrap();
    let reused = preview(&f, &session);
    assert_eq!(digest(&reused.id), stale_digest);
    let blocked = f.library.approve_review_execution(&reused.id).unwrap();
    assert_eq!(blocked.state, "prepared");
    assert!(blocked.items.iter().any(|row| row.status == "rereview"));
    assert!(path.exists() && !f.storage.join("new.zip").exists());
    let fresh = preview(&f, &session);
    assert_ne!(digest(&fresh.id), stale_digest);
    assert!(f.library.review_execution(&first.id).is_err());
    assert!(f.library.review_execution(&reused.id).is_err());
    let counts: (i64, i64) = f.db.query_row(
        "SELECT (SELECT count(*) FROM staged_review_executions),(SELECT count(*) FROM staged_review_results)",
        [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(counts, (1, 1));
    assert_eq!(
        f.library.approve_review_execution(&fresh.id).unwrap().state,
        "completed"
    );
}

#[test]
fn updating_screened_scope_preserves_other_decisions_and_stages_artist_storage() {
    let f = Fixture::new();
    let original = f.book(
        "fresh",
        "신작",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(12, 3)],
    );
    f.book("old", "원본", None, "store", "old.zip", &[(12, 3)]);
    f.book("other", "숨김", None, "new", "other.zip", &[(9, 7)]);
    f.identify_revision_source();
    let s = start(&f, &["fresh", "other"], &[]);
    let row = s
        .candidates
        .iter()
        .find(|c| c.books.iter().any(|b| b.file_id == "old"))
        .unwrap();
    let keep = DraftDecision::Keep {
        file_id: "fresh".into(),
    };
    let s = decide(&f, &s, &row.id, keep.clone());
    let first = preview(&f, &s);
    assert!(
        f.catalog
            .set_review_artist_destination("fresh", true)
            .is_err()
    );
    f.catalog.follow_artist("작가", true).unwrap();
    assert_eq!(
        f.catalog
            .set_review_artist_destination("fresh", true)
            .unwrap(),
        ["fresh"]
    );
    assert_eq!(
        f.catalog.review_screening().unwrap().artist_file_ids,
        ["fresh"]
    );
    let rev =
        f.db.query_row("SELECT revision FROM catalog_meta", [], |r| r.get(0))
            .unwrap();
    let next = f
        .library
        .review_session_screened(
            rev,
            &["other".into()],
            &["other".into(), "fresh".into()],
            Some((&s.id, s.version)),
        )
        .unwrap();
    assert_eq!(next.id, s.id);
    assert_eq!(next.scope.len(), 1);
    assert_eq!(next.artist_file_ids, ["fresh"]);
    assert!(
        next.candidates
            .iter()
            .any(|c| c.decision.as_ref() == Some(&keep))
    );
    assert!(f.library.approve_review_execution(&first.id).is_err());
    let p = preview(&f, &next);
    assert!(
        p.items
            .iter()
            .any(|row| row.file_id == "fresh" && row.detail.contains("작가 장서"))
    );
    assert!(original.exists() && f.storage.join("old.zip").exists());
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert_eq!(
        f.catalog.detail("fresh").unwrap().item.collection,
        "favorite-artist"
    );
    assert!(f.incoming.join("other.zip").exists());
    assert!(!original.exists() && !f.storage.join("old.zip").exists());
    assert!(
        f.catalog
            .review_screening()
            .unwrap()
            .artist_file_ids
            .is_empty()
    );
}

#[test]
fn screening_purge_retires_old_previews_and_preserves_other_decisions() {
    let f = Fixture::new();
    f.book("old", "기존", None, "store", "old.zip", &[(12, 3)]);
    f.book("fresh", "신작", None, "new", "fresh.zip", &[(12, 3)]);
    let path = f.book("remove", "삭제", None, "new", "remove.zip", &[(19, 9)]);
    f.identify_revision_source();
    let s = start(&f, &["fresh", "remove"], &[]);
    let row = s
        .candidates
        .iter()
        .find(|c| c.books.iter().any(|b| b.file_id == "old"))
        .unwrap();
    let chosen = DraftDecision::Keep {
        file_id: "fresh".into(),
    };
    let s = decide(&f, &s, &row.id, chosen.clone());
    let old_plan = preview(&f, &s);
    let purge = |id: &str| {
        let proof = f.library.prepare_new_archive_deletion(id).unwrap();
        f.library
            .delete_new_archive(id, &proof.fingerprint)
            .unwrap();
    };
    purge("remove");
    assert!(!path.exists());
    let next = f.library.review_session_active().unwrap().unwrap();
    assert_eq!(next.id, s.id);
    assert!(next.version > s.version);
    assert!(next.scope.iter().all(|b| b.file_id != "remove"));
    assert!(
        next.candidates
            .iter()
            .any(|c| c.decision.as_ref() == Some(&chosen))
    );
    assert!(f.library.approve_review_execution(&old_plan.id).is_err());
    let plan = preview(&f, &next);
    assert!(plan.items.iter().all(|step| step.file_id != "remove"));
    assert!(
        plan.items
            .iter()
            .any(|step| step.kind == "trash" && step.file_id == "old")
    );
    purge("fresh");
    assert!(f.library.review_session_active().unwrap().is_none());
    assert!(f.library.approve_review_execution(&plan.id).is_err());
    assert!(f.storage.join("old.zip").exists());
}

#[test]
fn excluded_and_changed_file_leave_healthy_judgments_untouched() {
    let f = Fixture::new();
    for (id, title) in [("a", "심해"), ("b", "하늘"), ("skip", "소나기")] {
        f.book(id, title, None, "new", &format!("{id}.zip"), &[(10, 3)]);
    }
    let s = start(&f, &["a", "b", "skip"], &["skip"]);
    let p = preview(&f, &s);
    assert_eq!(p.items.iter().filter(|r| r.kind == "retain").count(), 2);
    assert_eq!(p.items.iter().filter(|r| r.kind == "defer").count(), 1);
    fs::write(f.storage.join("b.zip"), b"occupant").unwrap();
    let refused = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(refused.state, "prepared");
    assert_eq!(
        refused
            .items
            .iter()
            .filter(|r| r.status == "rereview")
            .map(|r| r.file_id.as_str())
            .collect::<Vec<_>>(),
        ["b"]
    );
    assert!(f.incoming.join("a.zip").exists());
    fs::remove_file(f.storage.join("b.zip")).unwrap();
    let next = preview(&f, &s);
    assert!(f.library.approve_review_execution(&p.id).is_err());
    let done = f.library.approve_review_execution(&next.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert!(f.incoming.join("skip.zip").exists());
    assert!(f.storage.join("a.zip").exists() && f.storage.join("b.zip").exists());
}

#[test]
fn exact_keeper_precedes_trash_and_real_journal_recovers_publication() {
    let f = Fixture::new();
    let old = f.book("old", "이전 작품", None, "store", "old.zip", &[(12, 3)]);
    f.book("fresh", "새 장서", None, "new", "fresh.zip", &[(12, 3)]);
    f.identify_revision_source();
    let s = start(&f, &["fresh"], &[]);
    let candidate = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Revisions || c.phase == ReviewPhase::Duplicates)
        .unwrap();
    let s = decide(
        &f,
        &s,
        &candidate.id,
        DraftDecision::Keep {
            file_id: "fresh".into(),
        },
    );
    let p = preview(&f, &s);
    assert!(
        p.items.iter().all(|r| r.status == "pending"),
        "{:?}",
        p.items
    );
    let trash = p
        .items
        .iter()
        .find(|r| r.kind == "trash")
        .unwrap()
        .target_path
        .as_ref()
        .unwrap()
        .clone();
    assert!(old.is_file() && !Path::new(&trash).exists());
    // Simulate the interruption after a committed retention, before its wrapper can record success.
    f.db.execute_batch("CREATE TRIGGER interrupt_review BEFORE UPDATE OF status ON staged_review_results WHEN NEW.step=0 AND NEW.status='completed' BEGIN SELECT RAISE(ABORT,'interrupted'); END;").unwrap();
    let partial = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(partial.state, "partial");
    assert!(old.exists() && !Path::new(&trash).exists());
    let keeper = f.catalog.detail("fresh").unwrap().path;
    assert!(Path::new(&keeper).is_file() && keeper.contains("library"));
    f.db.execute_batch("DROP TRIGGER interrupt_review").unwrap();
    let reopened = Library::new(Catalog::open(f._directory.path().join("catalog.sqlite")).unwrap());
    let done = reopened.resume_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert!(Path::new(&trash).is_file() && !old.exists());
    let counts = || {
        f.db.query_row("SELECT (SELECT count(*) FROM retention_batches),(SELECT count(*) FROM relation_history),(SELECT count(*) FROM stored_archive_trash)",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))).unwrap()
    };
    assert_eq!(counts(), (1, 1, 1));
    assert_eq!(
        reopened.approve_review_execution(&p.id).unwrap().state,
        "completed"
    );
    assert_eq!(
        reopened.resume_review_execution(&p.id).unwrap().state,
        "completed"
    );
    assert_eq!(counts(), (1, 1, 1));
}

#[test]
fn series_enroll_only_selected_member_and_keep_other_independent() {
    let f = Fixture::new();
    for (id, n) in [("a", 1), ("b", 2)] {
        f.book(
            id,
            &format!("연속극 {n}화"),
            Some("같은 작가"),
            "new",
            &format!("{id}.zip"),
            &[(12, n)],
        );
    }
    let mut s = start(&f, &["a", "b"], &[]);
    let queued = s
        .candidates
        .iter()
        .find(|c| c.member_file_id.as_deref() == Some("a"))
        .unwrap();
    let details = f
        .library
        .review_session_detail(&s.id, s.version, &queued.id)
        .unwrap();
    let view = serde_json::to_value(details.details).unwrap();
    let after = view["plan"]["after"].as_array().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["book"]["fileId"], "a");

    for (member, decision) in [
        ("a", DraftDecision::Enroll),
        ("b", DraftDecision::SkipSeries),
    ] {
        let c = s
            .candidates
            .iter()
            .find(|c| c.member_file_id.as_deref() == Some(member))
            .unwrap()
            .id
            .clone();
        s = decide(&f, &s, &c, decision);
    }
    let p = preview(&f, &s);
    assert_eq!(p.items.iter().filter(|r| r.kind == "series").count(), 1);
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    let registered: (String, u32) =
        f.db.query_row("SELECT work_id,position FROM series_members", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(registered, ("a".into(), 1));
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM series_members", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(f.storage.join("b.zip").exists());
}

#[test]
fn changed_after_approval_is_isolated_and_does_not_occupy_the_next_review() {
    let f = Fixture::new();
    f.book("healthy", "바다", None, "new", "healthy.zip", &[(10, 3)]);
    f.book("changed", "꽃", None, "new", "changed.zip", &[(10, 2)]);
    let s = start(&f, &["healthy", "changed"], &[]);
    let p = preview(&f, &s);
    f.db.execute_batch("CREATE TRIGGER revise_file AFTER UPDATE OF status ON review_sessions WHEN NEW.status='approved' BEGIN UPDATE works SET manual_title='수정본' WHERE id='changed'; UPDATE files SET native_stamp='replaced' WHERE id='changed'; END;").unwrap();
    let partial = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(partial.state, "partial");
    assert!(
        partial
            .items
            .iter()
            .any(|r| r.file_id == "changed" && r.status == "rereview"),
        "{:?}",
        partial.items
    );
    assert!(f.storage.join("healthy.zip").exists() && f.incoming.join("changed.zip").exists());
    let receipt = f.library.review_session_active().unwrap().unwrap();
    assert_eq!(receipt.status, "complete");
    assert_eq!(receipt.execution_id.as_deref(), Some(p.id.as_str()));
    f.library
        .review_session_acknowledge(&receipt.id, receipt.version)
        .unwrap();
    assert!(f.library.review_session_active().unwrap().is_none());
    let next = start(&f, &["changed"], &[]);
    assert_ne!(next.id, s.id);
}

#[test]
fn keep_separate_preserves_both_archives_and_records_the_explicit_judgment() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "기존 단편",
        None,
        "store",
        "old.zip",
        &[(12, 3), (12, 8)],
    );
    f.book(
        "fresh",
        "개정 단편",
        None,
        "new",
        "old.zip",
        &[(12, 3), (12, 10)],
    );
    f.identify_revision_source();
    let s = start(&f, &["fresh"], &[]);
    let c = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Revisions)
        .unwrap();
    let target = f.storage.canonicalize().unwrap().join("old (새 판본).zip");
    let detail = f
        .library
        .review_session_detail(&s.id, s.version, &c.id)
        .unwrap();
    let editions = serde_json::to_value(detail.details).unwrap();
    let new = editions["editions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["book"]["fileId"] == "fresh")
        .unwrap();
    assert_eq!(new["finalPath"].as_str(), target.to_str());
    let ordinary = preview(&f, &s);
    let keep_path = |plan: &rosemary_core::ReviewExecution| {
        plan.items
            .iter()
            .find(|s| s.file_id == "fresh" && s.kind == "retain")
            .unwrap()
            .target_path
            .clone()
    };
    assert_eq!(keep_path(&ordinary).as_deref(), target.to_str());
    let s = f
        .library
        .review_session_decide(
            &s.id,
            s.version,
            &c.id,
            &detail.token,
            DraftDecision::KeepSeparate,
        )
        .unwrap();
    let p = preview(&f, &s);
    assert_eq!(keep_path(&ordinary), keep_path(&p));
    assert!(p.items.iter().all(|r| r.kind != "trash"));
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM relation_history", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert!(old.is_file() && target.is_file());
    assert_eq!(
        f.db.query_row(
            "SELECT count(*) FROM curation_relations WHERE state='rejected'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

fn mixed_review_fixture() -> (Fixture, ReviewSession) {
    let f = Fixture::new();
    for (id, title, collection, shade) in [
        ("dup-new", "중복 신작", "new", 11),
        ("dup-old", "이전 장서", "store", 11),
        ("revision-new", "수정 작품", "new", 32),
        ("revision-old", "다른 판본", "store", 64),
        ("series-a", "검토작 1권", "new", 91),
        ("series-b", "검토작 2권", "new", 107),
    ] {
        f.book(
            id,
            title,
            None,
            collection,
            &format!("{id}.zip"),
            &[(64, shade)],
        );
    }
    staged_pair(&f, "dup-new", "dup-old", "duplicate");
    staged_pair(&f, "revision-new", "revision-old", "revision");
    let s = start(
        &f,
        &["dup-new", "revision-new", "series-a", "series-b"],
        &[],
    );
    for phase in [
        ReviewPhase::Duplicates,
        ReviewPhase::Revisions,
        ReviewPhase::Series,
    ] {
        assert!(s.candidates.iter().any(|c| c.phase == phase), "{phase:?}");
    }
    (f, s)
}

#[test]
fn optional_review_defaults_to_storing_only_the_scoped_incoming_files() {
    let (f, s) = mixed_review_fixture();
    let s = f
        .library
        .review_session_cursor(&s.id, s.version, ReviewPhase::Summary, 0, None, 0, false)
        .unwrap();
    assert!(s.candidates.iter().all(|c| c.decision.is_none()));
    let p = preview(&f, &s);
    assert_eq!(p.items.len(), 4, "{:?}", p.items);
    assert!(
        p.items
            .iter()
            .all(|r| r.kind == "retain" && r.status == "pending")
    );
    // An unselected counterpart is outside the approved file operations.
    let old = f.storage.join("revision-old.zip");
    fs::write(&old, b"external edit after preview").unwrap();
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert_eq!(fs::read(&old).unwrap(), b"external edit after preview");
    for id in ["dup-new", "revision-new", "series-a", "series-b"] {
        assert_eq!(f.catalog.detail(id).unwrap().collection, "store");
    }
    assert!(f.storage.join("dup-old.zip").is_file());
    for table in ["relation_history", "series_members", "stored_archive_trash"] {
        assert_eq!(
            f.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
}

#[test]
fn optional_review_only_applies_explicit_pair_and_individual_series_choices() {
    let (f, s) = mixed_review_fixture();
    // Decide a later-phase series first, leaving a duplicate and revision unreviewed.
    let member = s
        .candidates
        .iter()
        .find(|c| c.member_file_id.as_deref() == Some("series-b"))
        .unwrap()
        .id
        .clone();
    let mut s = decide(&f, &s, &member, DraftDecision::Enroll);
    let pair = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Duplicates)
        .unwrap()
        .id
        .clone();
    s = decide(
        &f,
        &s,
        &pair,
        DraftDecision::Keep {
            file_id: "dup-old".to_string(),
        },
    );
    let p = preview(&f, &s);
    assert!(p.items.iter().all(|r| r.status == "pending"));
    assert_eq!(
        p.items
            .iter()
            .filter(|r| r.kind == "trash")
            .map(|r| r.file_id.as_str())
            .collect::<Vec<_>>(),
        ["dup-new"]
    );
    assert_eq!(
        p.items
            .iter()
            .filter(|r| r.kind == "series")
            .map(|r| r.file_id.as_str())
            .collect::<Vec<_>>(),
        ["series-b"]
    );
    assert!(!p.items.iter().any(|r| r.file_id == "revision-old"));
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert!(
        f.storage.join("revision-old.zip").exists() && f.storage.join("revision-new.zip").exists()
    );
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM relation_history", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        f.db.query_row("SELECT work_id FROM series_members", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "series-b"
    );
}

#[test]
fn clearing_changed_selected_evidence_preserves_other_effects_and_allows_ordinary_storage() {
    let (f, s) = mixed_review_fixture();
    let series = s
        .candidates
        .iter()
        .find(|c| c.member_file_id.as_deref() == Some("series-b"))
        .unwrap()
        .id
        .clone();
    let pair = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Duplicates)
        .unwrap()
        .id
        .clone();
    let s = decide(&f, &s, &series, DraftDecision::Enroll);
    let s = decide(
        &f,
        &s,
        &pair,
        DraftDecision::Keep {
            file_id: "dup-old".into(),
        },
    );
    let p = preview(&f, &s);
    fs::remove_file(f.storage.join("dup-old.zip")).unwrap();
    let rejected = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(rejected.state, "prepared");
    assert!(
        rejected
            .items
            .iter()
            .any(|i| i.candidate_id == pair && i.status == "rereview")
    );
    assert!(
        rejected
            .items
            .iter()
            .filter(|i| i.candidate_id == series)
            .all(|i| i.status == "pending")
    );
    let s = f
        .library
        .review_session_decide(&s.id, s.version, &pair, "", None)
        .unwrap();
    assert_eq!(
        s.candidates
            .iter()
            .find(|c| c.id == series)
            .unwrap()
            .decision,
        Some(DraftDecision::Enroll)
    );
    let p = preview(&f, &s);
    assert!(
        p.items
            .iter()
            .all(|r| r.status == "pending" && r.file_id != "dup-old" && r.kind != "trash")
    );
    let done = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert_eq!(f.catalog.detail("dup-new").unwrap().collection, "store");
}

#[test]
fn occupied_target_after_approval_releases_only_the_unstarted_item() {
    let f = Fixture::new();
    let source = f.book("fresh", "새 책", None, "new", "fresh.zip", &[(12, 3)]);
    f.book("healthy", "연못", None, "new", "healthy.zip", &[(12, 6)]);
    let s = start(&f, &["fresh", "healthy"], &[]);
    let p = preview(&f, &s);
    f.db.execute_batch(
        "CREATE TRIGGER stop_before_copy BEFORE UPDATE OF partial_path ON retention_items
         WHEN NEW.file_id='fresh' AND NEW.partial_path IS NOT NULL
         BEGIN SELECT RAISE(ABORT,'interrupted before copying'); END;",
    )
    .unwrap();
    let partial = f.library.approve_review_execution(&p.id).unwrap();
    assert_eq!(partial.state, "partial");
    assert_eq!(
        f.library.review_session_active().unwrap().unwrap().status,
        "approved"
    );
    assert_eq!(
        f.catalog.detail("fresh").unwrap().item.review_decision,
        "keep"
    );
    f.db.execute_batch("DROP TRIGGER stop_before_copy").unwrap();

    let occupied = f.storage.join("fresh.zip");
    fs::write(&occupied, b"outside file").unwrap();
    let receipt = f.library.resume_review_execution(&p.id).unwrap();
    assert_eq!(receipt.state, "partial");
    assert_eq!(
        receipt
            .items
            .iter()
            .map(|i| (i.file_id.as_str(), i.status.as_str()))
            .collect::<Vec<_>>(),
        [("fresh", "rereview"), ("healthy", "completed")]
    );
    assert_eq!(
        f.catalog.detail("fresh").unwrap().item.review_decision,
        "unreviewed"
    );
    assert!(source.exists() && f.storage.join("healthy.zip").exists());
    let active = f.library.review_session_active().unwrap().unwrap();
    assert_eq!(active.execution_id.as_deref(), Some(p.id.as_str()));
    f.library
        .review_session_acknowledge(&active.id, active.version)
        .unwrap();
    let next = start(&f, &["fresh"], &[]);
    let alternative = preview(&f, &next);
    assert_eq!(
        alternative.items[0].target_path.as_deref(),
        f.storage
            .canonicalize()
            .unwrap()
            .join("fresh (새 판본).zip")
            .to_str()
    );
    assert_eq!(
        f.library
            .approve_review_execution(&alternative.id)
            .unwrap()
            .state,
        "completed"
    );
    assert_eq!(fs::read(&occupied).unwrap(), b"outside file");
    assert_eq!(
        f.library.review_execution(&p.id).unwrap().items[1].status,
        "completed"
    );
}

#[test]
fn backup_restore_preserves_the_live_approved_review_until_it_finishes() {
    let f = Fixture::new();
    let source = f.book("fresh", "새 책", None, "new", "fresh.zip", &[(12, 3)]);
    let roots = [f.incoming.clone(), f.storage.clone()];
    let backup = f.library.create_backup().unwrap();
    let previous = f
        .library
        .prepare_recovery(Path::new(&backup.path), &roots)
        .unwrap();
    let s = start(&f, &["fresh"], &[]);
    let p = preview(&f, &s);
    f.db.execute_batch(
        "CREATE TRIGGER stop_after_approval BEFORE UPDATE OF partial_path ON retention_items
         WHEN NEW.partial_path IS NOT NULL
         BEGIN SELECT RAISE(ABORT,'interrupted before retention'); END;",
    )
    .unwrap();
    assert_eq!(
        f.library.approve_review_execution(&p.id).unwrap().state,
        "partial"
    );
    f.db.execute_batch("DROP TRIGGER stop_after_approval")
        .unwrap();
    assert!(
        f.library
            .prepare_recovery(Path::new(&backup.path), &roots)
            .unwrap_err()
            .to_string()
            .contains("승인된 보관 작업")
    );
    assert!(
        f.library
            .apply_recovery(&previous.id)
            .unwrap_err()
            .to_string()
            .contains("승인된 보관 작업")
    );
    assert!(source.exists());
    assert_eq!(
        f.library
            .review_session_active()
            .unwrap()
            .unwrap()
            .execution_id
            .as_deref(),
        Some(p.id.as_str())
    );
    assert_eq!(
        f.catalog.detail("fresh").unwrap().item.review_decision,
        "keep"
    );
    let interrupted_backup = f.library.create_backup().unwrap();
    assert_eq!(
        f.library.resume_review_execution(&p.id).unwrap().state,
        "completed"
    );
    let safe = f
        .library
        .prepare_recovery(Path::new(&interrupted_backup.path), &roots)
        .unwrap();
    assert_eq!(f.library.apply_recovery(&safe.id).unwrap().state, "applied");
    assert!(f.library.review_session_active().unwrap().is_none());
    assert_eq!(
        f.catalog.detail("fresh").unwrap().item.review_decision,
        "unreviewed"
    );
    assert!(f.storage.join("fresh.zip").is_file());
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM retention_batches", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    f.library.resume_review_execution(&p.id).unwrap();
    assert_eq!(
        f.db.query_row("SELECT count(*) FROM retention_batches", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn replaces_the_exact_series_slot_before_sending_its_old_file_to_trash() {
    let f = Fixture::new();
    let old = f.book(
        "old",
        "푸른 분수 3권",
        Some("작가"),
        "store",
        "old.zip",
        &[(12, 3)],
    );
    let fresh = f.book(
        "fresh",
        "푸른 분수 3권",
        Some("작가"),
        "new",
        "fresh.zip",
        &[(12, 3), (12, 8)],
    );
    f.identify_revision_source();
    f.db.execute_batch(
        "INSERT INTO book_series VALUES('fountain','푸른 분수','푸른 분수');
         INSERT INTO series_members VALUES('fountain','old',3);",
    )
    .unwrap();
    let mut s = start(&f, &["fresh"], &[]);
    let series_candidate = |s: &ReviewSession| {
        s.candidates
            .iter()
            .find(|r| r.phase == ReviewPhase::Series)
            .unwrap()
            .clone()
    };
    assert!(!series_candidate(&s).eligible);
    if let Some(c) = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Duplicates)
    {
        s = decide(&f, &s, &c.id, DraftDecision::ReferRevision);
    }
    let c = s
        .candidates
        .iter()
        .find(|c| c.phase == ReviewPhase::Revisions)
        .unwrap();
    let s = decide(
        &f,
        &s,
        &c.id,
        DraftDecision::Keep {
            file_id: "fresh".into(),
        },
    );
    let series = series_candidate(&s);
    assert!(series.eligible);
    let detail = f
        .library
        .review_session_detail(&s.id, s.version, &series.id)
        .unwrap();
    let detail = serde_json::to_value(detail.details).unwrap();
    assert_eq!(detail["plan"]["replaces"]["book"]["fileId"], "old");
    let after = detail["plan"]["after"].as_array().unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["book"]["fileId"], "fresh");
    let s = decide(&f, &s, &series.id, DraftDecision::Enroll);
    let p = preview(&f, &s);
    let membership = || {
        f.db.query_row(
            "SELECT work_id FROM series_members WHERE series_id='fountain' AND position=3",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(membership(), "old");
    assert!(
        p.items
            .iter()
            .any(|i| i.kind == "series" && i.replaced_title.is_some())
    );
    f.db.execute_batch(
        "CREATE TRIGGER interrupt_series BEFORE UPDATE OF work_id ON series_members
        BEGIN SELECT RAISE(ABORT,'interrupted series update'); END;",
    )
    .unwrap();
    assert_eq!(
        f.library.approve_review_execution(&p.id).unwrap().state,
        "partial"
    );
    assert!(!fresh.exists() && f.storage.join("fresh.zip").is_file());
    assert_eq!(membership(), "old");
    assert!(old.is_file());

    f.db.execute_batch("DROP TRIGGER interrupt_series").unwrap();
    let reopened = Library::new(Catalog::open(f._directory.path().join("catalog.sqlite")).unwrap());
    let done = reopened.resume_review_execution(&p.id).unwrap();
    assert_eq!(done.state, "completed", "{:?}", done.items);
    assert_eq!(membership(), "fresh");
    assert!(!old.exists());
    let moved = done.items.iter().find(|i| i.kind == "trash").unwrap();
    assert!(Path::new(moved.target_path.as_deref().unwrap()).is_file());
}
