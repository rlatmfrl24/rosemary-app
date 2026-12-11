use super::*;
use std::{cell::RefCell, collections::VecDeque, time::Duration};
use tempfile::tempdir;

struct Replay(RefCell<VecDeque<Result<Value, String>>>);
impl Transport for Replay {
    fn request(&self, _url: &str, _body: Option<&Value>) -> Result<Value, CatalogError> {
        self.0
            .borrow_mut()
            .pop_front()
            .expect("unexpected external request")
            .map_err(CatalogError::InvalidInput)
    }
}
fn replay(values: Vec<Value>) -> Replay {
    Replay(RefCell::new(values.into_iter().map(Ok).collect()))
}
fn setup(root: &Path) -> Intake {
    let i = Intake::new(Catalog::open(root.join("catalog.sqlite")).unwrap());
    i.configure(IntakeSettings {
        cursor_url: "https://e-hentai.org/g/100/aaaaaaaaaa/".into(),
        download_root: root.to_string_lossy().into(),
        downloader_dir: root.to_string_lossy().into(),
        preferred: vec!["artist:Favorite".into()],
        excluded: vec!["other:exclude".into()],
        auto_start: false,
    })
    .unwrap();
    i.start().unwrap();
    i
}
fn meta(id: u64, tags: Vec<&str>) -> Value {
    serde_json::json!({"gid":id,"token":"aaaaaaaaaa","title":format!("한국어 책 {id}"),"title_jpn":"原題","filecount":"2","tags":tags})
}
fn page(ids: &[u64], next: Option<u64>) -> Value {
    let links=ids.iter().map(|id|format!("<tr><td><a href='https://e-hentai.org/g/{id}/aaaaaaaaaa/'><div class='glink'>book</div></a></td></tr>")).collect::<String>();
    Value::String(format!(
        "<table class='itg'>{links}</table>{}",
        next.map(|n| format!("<a id='dnext' href='?f_search=korean&amp;next={n}'>Next</a>"))
            .unwrap_or_default()
    ))
}

#[test]
fn discovery_lists_survive_empty_runs_and_roll_forward_once_per_new_discovery() {
    let root = tempdir().unwrap();
    let intake = setup(root.path());
    let catalog = intake.catalog.clone();
    let recent = Intake::for_work_queue(catalog.clone());
    let list = |kind| {
        Intake::for_work_queue(catalog.clone())
            .with_list(kind)
            .status(0)
            .unwrap()
    };
    intake
        .crawl_with(&replay(vec![
            page(&[102, 101, 100], None),
            json!({"gmetadata":[meta(102, vec!["other:exclude"]),meta(101, vec![])]}),
        ]))
        .unwrap();
    intake.start().unwrap();
    intake
        .crawl_with(&replay(vec![page(&[102], None)]))
        .unwrap();
    assert_eq!(recent.status(0).unwrap().items[0].gid, "101");
    let excluded = list(IntakeList::RecentExcluded);
    assert_eq!(excluded.items[0].reason.as_deref(), Some("other:exclude"));
    assert_eq!(excluded.pending, 1);
    intake.start().unwrap();
    intake
        .crawl_with(&replay(vec![
            page(&[103, 102], None),
            json!({"gmetadata":[meta(103, vec![])]}),
        ]))
        .unwrap();
    let current = recent.status(0).unwrap();
    assert_eq!(current.items.len(), 1);
    assert_eq!(current.items[0].gid, "103");
    assert_eq!(current.pending, 2);
    assert_eq!(list(IntakeList::HistoryDownloads).items[0].gid, "101");
    assert_eq!(list(IntakeList::HistoryExcluded).items[0].gid, "102");
    recent.dismiss(&current.items[0].source_key, 0).unwrap();
    let reopened =
        Intake::for_work_queue(Catalog::open(root.path().join("catalog.sqlite")).unwrap());
    let after = reopened.status(50).unwrap();
    assert!(after.items.is_empty());
    assert_eq!(after.counts.history_downloads, 1);
    assert_eq!(after.counts.history_excluded, 1);
    assert_eq!(after.offset, 0);
}

#[test]
fn interrupted_collection_resumes_its_saved_stage_after_reopening_the_catalog() {
    let root = tempdir().unwrap();
    let path = root.path().join("catalog.sqlite");
    let open = || Intake::for_work_queue(Catalog::open(&path).unwrap());
    let intake = open();
    assert_eq!(intake.status(0).unwrap().resume_phase, None);
    let settings = IntakeSettings {
        cursor_url: "https://e-hentai.org/g/100/aaaaaaaaaa/".into(),
        download_root: root.path().to_string_lossy().into(),
        ..Default::default()
    };
    intake.configure(settings.clone()).unwrap();
    intake.begin_cycle().unwrap();
    assert_eq!(open().status(0).unwrap().resume_phase, Some("collection"));
    let started = intake.start().unwrap().run.unwrap();
    assert_eq!(open().start().unwrap().run.unwrap().id, started.id);
    collected(&intake);
    assert_eq!(open().status(0).unwrap().resume_phase, Some("downloads"));
    assert_eq!(intake.finish_cycle().unwrap().resume_phase, None);
    intake.begin_cycle().unwrap();
    intake
        .configure(IntakeSettings {
            cursor_url: "https://e-hentai.org/g/99/aaaaaaaaaa/".into(),
            ..settings
        })
        .unwrap();
    assert_eq!(open().status(0).unwrap().resume_phase, None);
}

#[test]
fn legacy_suggestion_reads_committed_wal_without_writing_source() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join("기존 프로필 #1");
    fs::create_dir(&profile).unwrap();
    let settings_file = profile.join("settings.json");
    let settings = json!({
        "storePath": profile,
        "hitomiDownloaderPath": profile.join("hitomi_downloader_GUI.exe"),
    });
    let original_settings = settings.to_string();
    fs::write(&settings_file, &original_settings).unwrap();
    let source = profile.join("crawler.sqlite");
    let writer = Connection::open(&source).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             CREATE TABLE crawl_items(code TEXT, link TEXT);
             CREATE TABLE user_tag_preferences(namespace TEXT, value TEXT, kind TEXT);
             INSERT INTO crawl_items VALUES('100', 'https://e-hentai.org/g/100/aaaaaaaaaa/');
             PRAGMA wal_checkpoint(TRUNCATE);
             BEGIN;
             INSERT INTO crawl_items VALUES('200', 'https://e-hentai.org/g/200/bbbbbbbbbb/');
             INSERT INTO user_tag_preferences VALUES('other', 'preferred', 'preferred');
             INSERT INTO user_tag_preferences VALUES('other', 'excluded', 'excluded');
             COMMIT;",
        )
        .unwrap();
    let intake = Intake::new(Catalog::open(temp.path().join("catalog.sqlite")).unwrap());
    let wal = profile.join("crawler.sqlite-wal");
    let shm = profile.join("crawler.sqlite-shm");
    let files = [&source, &wal, &shm];
    let original_files = files.map(|file| fs::read(file).unwrap());
    let suggested = intake.legacy_suggestion(&profile).unwrap();
    assert_eq!(
        suggested.cursor_url,
        "https://e-hentai.org/g/200/bbbbbbbbbb/"
    );
    assert_eq!(suggested.preferred, ["other:preferred"]);
    assert_eq!(suggested.excluded, ["other:excluded"]);
    assert!(!suggested.auto_start);
    for (file, bytes) in files.into_iter().zip(original_files) {
        assert!(fs::read(file).unwrap() == bytes, "source changed: {file:?}");
    }
    drop(writer);

    assert!(!wal.exists() && !shm.exists());
    let closed_source = fs::read(&source).unwrap();
    assert_eq!(
        intake.legacy_suggestion(&profile).unwrap().cursor_url,
        suggested.cursor_url
    );
    assert!(
        !wal.exists() && !shm.exists(),
        "source sidecars were created"
    );
    assert!(fs::read(&source).unwrap() == closed_source);
    assert_eq!(
        fs::read_to_string(settings_file).unwrap(),
        original_settings
    );
}

#[test]
fn changing_one_tag_reclassifies_only_unsent_items_and_preserves_intake_settings() {
    let root = tempdir().unwrap();
    let intake = setup(root.path());
    intake
        .configure(IntakeSettings {
            preferred: vec!["artist:favorite".into(), "other:space".into()],
            excluded: vec!["other:exclude".into(), "other:space".into()],
            auto_start: true,
            ..intake.settings().unwrap()
        })
        .unwrap();
    intake
        .crawl_with(&replay(vec![
            page(&[103, 102, 101, 100], None),
            json!({"gmetadata":[
                meta(103, vec!["space"]),
                meta(102, vec!["space"]),
                meta(101, vec!["other:exclude"])
            ]}),
        ]))
        .unwrap();
    intake
        .set_tag_preference("other:space", "preferred")
        .unwrap();
    intake
        .dispatch_one(
            &replay(vec![
                json!({"list":[]}),
                json!({"type":["e-hentai"]}),
                json!({"status":"ok"}),
            ]),
            Some("e-hentai:103:aaaaaaaaaa"),
        )
        .unwrap();
    let before = intake.status(0).unwrap();
    assert_eq!(before.pending, 1);
    assert_eq!(before.settings.excluded, ["other:exclude"]);
    assert_eq!(
        before.settings.preferred,
        ["artist:favorite", "other:space"]
    );
    assert_eq!(
        before
            .items
            .iter()
            .find(|i| i.gid == "102")
            .unwrap()
            .priority,
        1
    );

    intake
        .set_tag_preference("other:space", "excluded")
        .unwrap();
    let after = intake.status(0).unwrap();
    assert_eq!(after.pending, 0);
    assert_eq!(after.waiting, 1);
    assert_eq!(
        after.items.iter().find(|i| i.gid == "103").unwrap().state,
        "sent"
    );
    let excluded = after.items.iter().find(|i| i.gid == "102").unwrap();
    assert_eq!(excluded.state, "excluded");
    assert_eq!(excluded.reason.as_deref(), Some("other:space"));

    intake.set_tag_preference("other:space", "neutral").unwrap();
    let saved = Intake::new(Catalog::open_existing(root.path().join("catalog.sqlite")).unwrap())
        .status(0)
        .unwrap();
    assert_eq!(saved.pending, 1);
    assert_eq!(
        saved
            .items
            .iter()
            .find(|i| i.gid == "102")
            .unwrap()
            .priority,
        0
    );
    assert_eq!(saved.settings.cursor_url, before.settings.cursor_url);
    assert_eq!(saved.settings.download_root, before.settings.download_root);
    assert_eq!(
        saved.settings.downloader_dir,
        before.settings.downloader_dir
    );
    assert!(saved.settings.auto_start);
    assert_eq!(saved.settings.preferred, ["artist:favorite"]);
    assert_eq!(saved.settings.excluded, ["other:exclude"]);
    assert_eq!(saved.run.unwrap().id, before.run.unwrap().id);
}

#[test]
fn rejected_source_leaves_the_next_work_available_for_dispatch() {
    let root = tempdir().unwrap();
    let intake = setup(root.path());
    intake
        .crawl_with(&replay(vec![
            page(&[103, 102, 101, 100], None),
            json!({"gmetadata":[
                meta(103, vec!["artist:Favorite"]),
                meta(102, vec![]),
                meta(101, vec!["other:exclude"])
            ]}),
        ]))
        .unwrap();

    let rejected = intake
        .dispatch_with(&replay(vec![
            json!({"list":[]}),
            json!({"error":"not_valid"}),
        ]))
        .unwrap();
    assert_eq!(rejected.pending, 1);
    assert_eq!(rejected.items[0].state, "conflict");
    assert!(
        rejected.items[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("지원하지")
    );

    let sent = intake
        .dispatch_with(&replay(vec![
            json!({"list":[]}),
            json!({"type":["e-hentai"]}),
            json!({"status":"ok"}),
        ]))
        .unwrap();
    assert_eq!(sent.pending, 0);
    assert_eq!(sent.active_downloads, 1);
    assert_eq!(
        sent.items
            .iter()
            .find(|item| item.gid == "102")
            .unwrap()
            .state,
        "sent"
    );
    assert_eq!(
        sent.items
            .iter()
            .find(|item| item.gid == "101")
            .unwrap()
            .state,
        "excluded"
    );
}
#[test]
fn start_waits_for_a_finishing_catalog_mutation_without_losing_the_run() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let run = i.status(0).unwrap().run.unwrap().id;
    let lock = crate::mutation::lock(&i.catalog.database).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(lock);
        });
        let status = i
            .start()
            .expect("a finishing settings write must not fail collection");
        assert_eq!(status.run.unwrap().id, run);
    });
    assert_eq!(
        i.catalog
            .database
            .read()
            .unwrap()
            .query_row("SELECT count(*) FROM intake_runs", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn crawl_resumes_committed_page_and_advances_only_at_exact_cursor() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let run = i.status(0).unwrap().run.unwrap().id;
    i.crawl_with(&replay(vec![page(&[104,103],Some(102)),serde_json::json!({"gmetadata":[meta(104,vec!["language:korean"]),meta(103,vec!["artist:favorite"])]})])).unwrap();
    assert!(i.settings().unwrap().cursor_url.contains("/100/"));
    let i = Intake::new(Catalog::open(d.path().join("catalog.sqlite")).unwrap());
    assert_eq!(i.start().unwrap().run.unwrap().id, run);
    i.crawl_with(&replay(vec![
        page(&[102, 100, 99], None),
        serde_json::json!({"gmetadata":[meta(102,vec!["other:exclude"])]}),
    ]))
    .unwrap();
    let s = i.status(0).unwrap();
    assert_eq!(s.run.unwrap().state, "complete");
    assert_eq!(s.total, 3);
    assert!(i.settings().unwrap().cursor_url.contains("/104/"));
    assert_eq!(
        s.items.iter().find(|x| x.gid == "102").unwrap().state,
        "excluded"
    );
    assert_eq!(s.items[0].gid, "103");
}
#[test]
fn crawl_blocks_at_a_missing_anchor_without_collecting_older_galleries() {
    struct MissingAnchor;
    impl Transport for MissingAnchor {
        fn request(&self, url: &str, body: Option<&Value>) -> Result<Value, CatalogError> {
            if url == LISTING {
                return Ok(page(&[104, 103, 99, 98], Some(98)));
            }
            assert_eq!(url, API);
            let metadata: Vec<_> = body.unwrap()["gidlist"]
                .as_array()
                .unwrap()
                .iter()
                .map(|gallery| meta(gallery[0].as_u64().unwrap(), vec![]))
                .collect();
            Ok(json!({"gmetadata":metadata}))
        }
    }

    let d = tempdir().unwrap();
    let i = setup(d.path());
    let result = i.crawl_with(&MissingAnchor);
    let status = i.status(0).unwrap();
    assert_eq!(status.pending, 2);
    assert!(
        status
            .items
            .iter()
            .all(|item| item.gid == "104" || item.gid == "103")
    );
    assert!(result.is_err());
    let run = status.run.unwrap();
    assert_eq!(run.state, "blocked");
    assert_eq!(run.next_cursor, None);
    assert_eq!(
        status.settings.cursor_url,
        "https://e-hentai.org/g/100/aaaaaaaaaa/"
    );

    // The same page can be checked again if the exact anchor returns.
    assert_eq!(i.start().unwrap().run.unwrap().id, run.id);
    let recovered = i
        .crawl_with(&replay(vec![
            page(&[104, 103, 100, 99], Some(99)),
            json!({"gmetadata":[meta(104, vec![]), meta(103, vec![])]}),
        ]))
        .unwrap();
    assert_eq!(recovered.run.unwrap().state, "complete");
    assert_eq!(recovered.pending, 2);
    assert!(recovered.settings.cursor_url.contains("/104/"));
}

#[test]
fn crawl_recovers_legacy_overcollection_without_removing_download_evidence() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let old_run = i.status(0).unwrap().run.unwrap().id;
    let db = i.catalog.database.write().unwrap();
    db.execute(
        "UPDATE intake_runs SET next_cursor='95',pages=13 WHERE id=?",
        [&old_run],
    )
    .unwrap();
    for (id, state) in [
        ("99", "pending"),
        ("98", "excluded"),
        ("97", "unknown"),
        ("101", "pending"),
    ] {
        db.execute(
            "INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,state)
             VALUES(?,?,'aaaaaaaaaa',?,'수집 기록','{}',?,?)",
            params![
                format!("e-hentai:{id}:aaaaaaaaaa"),
                id,
                format!("https://e-hentai.org/g/{id}/aaaaaaaaaa/"),
                old_run,
                state
            ],
        )
        .unwrap();
    }

    let before = i.status(0).unwrap();
    assert_eq!((before.total, before.pending, before.waiting), (2, 1, 1));
    assert!(
        i.dispatch_one(
            &replay(vec![json!({"list":[]})]),
            Some("e-hentai:99:aaaaaaaaaa"),
        )
        .is_err()
    );
    let restarted = i.start().unwrap().run.unwrap();
    assert_ne!(restarted.id, old_run);
    assert_eq!(restarted.next_cursor, None);
    assert_eq!(
        db.query_row(
            "SELECT state FROM intake_runs WHERE id=?",
            [&old_run],
            |row| { row.get::<_, String>(0) }
        )
        .unwrap(),
        "stopped"
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM intake_items", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        4
    );

    // An explicit earlier anchor can make previously out-of-range records eligible.
    let mut settings = i.settings().unwrap();
    settings.cursor_url = "https://e-hentai.org/g/97/aaaaaaaaaa/".into();
    i.configure(settings).unwrap();
    i.start().unwrap();
    let collected = i
        .crawl_with(&replay(vec![
            page(&[101, 99, 98, 97], None),
            json!({"gmetadata":[meta(101, vec![]), meta(99, vec![]), meta(98, vec![])]}),
        ]))
        .unwrap();
    assert_eq!(collected.run.unwrap().state, "complete");
    assert_eq!(
        (collected.total, collected.pending, collected.waiting),
        (4, 3, 1)
    );
}

#[test]
fn metadata_failure_and_missing_or_repeated_cursor_never_skip_pages() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    assert!(
        i.crawl_with(&replay(vec![
            page(&[105], Some(104)),
            serde_json::json!({"gmetadata":[]})
        ]))
        .is_err()
    );
    assert_eq!(i.status(0).unwrap().total, 0);
    assert!(
        i.crawl_with(&replay(vec![
            page(&[105], Some(104)),
            serde_json::json!({"gmetadata":[meta(105,vec![])]})
        ]))
        .is_ok()
    );
    assert!(
        i.crawl_with(&replay(vec![
            page(&[104], Some(104)),
            serde_json::json!({"gmetadata":[meta(104,vec![])]})
        ]))
        .is_err()
    );
    assert!(i.settings().unwrap().cursor_url.contains("/100/"));
}
#[test]
fn changed_policy_is_applied_before_unsent_items_are_dispatched() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[101, 100], None),
        serde_json::json!({"gmetadata":[meta(101,vec!["artist:favorite"])]}),
    ]))
    .unwrap();
    let mut s = i.settings().unwrap();
    s.excluded.push("ARTIST:ＦＡＶＯＲＩＴＥ".into());
    i.configure(s).unwrap();
    i.dispatch_with(&replay(vec![serde_json::json!({"list":[]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "excluded");
}
fn collected(i: &Intake) {
    i.crawl_with(&replay(vec![
        page(&[101, 100], None),
        serde_json::json!({"gmetadata":[meta(101,vec!["artist:favorite"])]}),
    ]))
    .unwrap();
}

#[test]
fn saving_intake_paths_and_conditions_updates_only_the_selected_fields() {
    let d = tempdir().unwrap();
    let i = Intake::new(Catalog::open(d.path().join("catalog.sqlite")).unwrap());
    let paths = i
        .configure_section(IntakeSettingsUpdate::Paths {
            download_root: d.path().to_string_lossy().into(),
            downloader_dir: String::new(),
        })
        .unwrap();
    assert!(!paths.configured);
    assert!(paths.settings.cursor_url.is_empty());
    let cursor = "https://e-hentai.org/g/100/aaaaaaaaaa/";
    let rules = i
        .configure_section(IntakeSettingsUpdate::Conditions {
            cursor_url: Some(cursor.into()),
            preferred: vec!["artist:Favorite".into()],
            excluded: vec![],
            auto_start: true,
        })
        .unwrap();
    assert!(rules.configured);
    assert_eq!(rules.settings.download_root, paths.settings.download_root);
    let run = i.start().unwrap().run.unwrap();
    let second = d.path().join("incoming");
    fs::create_dir(&second).unwrap();
    let edited_paths = i
        .configure_section(IntakeSettingsUpdate::Paths {
            download_root: second.to_string_lossy().into(),
            downloader_dir: String::new(),
        })
        .unwrap();
    assert_eq!(edited_paths.settings.cursor_url, cursor);
    assert_eq!(edited_paths.settings.preferred, ["artist:favorite"]);
    assert!(edited_paths.settings.auto_start);
    let still_running = edited_paths.run.unwrap();
    assert_eq!(still_running.id, run.id);
    assert_eq!(still_running.state, "collecting");
    let revised = i
        .configure_section(IntakeSettingsUpdate::Conditions {
            cursor_url: None,
            preferred: vec![],
            excluded: vec!["other:exclude".into()],
            auto_start: false,
        })
        .unwrap();
    assert_eq!(revised.settings.cursor_url, cursor);
    assert_eq!(
        revised.settings.download_root,
        edited_paths.settings.download_root
    );
    assert_eq!(revised.settings.excluded, ["other:exclude"]);
}

#[test]
fn download_sound_preference_defaults_to_enabled_and_survives_reopen() {
    let d = tempdir().unwrap();
    let catalog = d.path().join("catalog.sqlite");
    let intake = Intake::new(Catalog::open(&catalog).unwrap());
    assert!(intake.download_sound_enabled().unwrap());
    assert!(!intake.set_download_sound_enabled(false).unwrap());
    let reopened = Intake::new(Catalog::open_existing(catalog).unwrap());
    assert!(!reopened.download_sound_enabled().unwrap());
    assert!(reopened.set_download_sound_enabled(true).unwrap());
}

#[test]
fn download_sound_options_validate_volume_and_preserve_an_existing_mute() {
    let d = tempdir().unwrap();
    let path = d.path().join("catalog.sqlite");
    let intake = Intake::new(Catalog::open(&path).unwrap());
    intake.set_download_sound_enabled(false).unwrap();
    assert_eq!(
        intake.download_sound_options().unwrap(),
        DownloadSoundOptions {
            sound: DownloadSound::System,
            volume: 100,
        }
    );
    let selected = DownloadSoundOptions {
        sound: DownloadSound::Chime,
        volume: 35,
    };
    assert_eq!(
        intake.set_download_sound_options(selected).unwrap(),
        selected
    );
    assert!(
        intake
            .set_download_sound_options(DownloadSoundOptions {
                volume: 101,
                ..selected
            })
            .is_err()
    );
    let reopened = Intake::new(Catalog::open_existing(&path).unwrap());
    assert_eq!(reopened.download_sound_options().unwrap(), selected);
    assert!(!reopened.download_sound_enabled().unwrap());
}

#[test]
fn signals_once_when_the_last_download_is_verified_across_checks() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[102, 101, 100], None),
        json!({"gmetadata":[meta(101, vec![]), meta(102, vec![])]}),
    ]))
    .unwrap();
    i.catalog
        .database
        .write()
        .unwrap()
        .execute("UPDATE intake_items SET state='sent'", [])
        .unwrap();
    let paths = [
        d.path().join("완료 작품 101.zip"),
        d.path().join("완료 작품 102.zip"),
    ];
    let tasks: Vec<_> = paths
        .iter()
        .zip([101, 102])
        .map(|(path, gid)| {
            json!({
                "url": format!("https://e-hentai.org/g/{gid}/aaaaaaaaaa/"),
                "uid": gid.to_string(),
                "done": true,
                "name_zip": path
            })
        })
        .collect();
    let list = json!({"list": tasks});
    let mut notifications = 0;
    let missing = i
        .sync_with_completion(&replay(vec![list.clone()]), || notifications += 1)
        .unwrap();
    assert_eq!(missing.output_needed, 2);
    assert_eq!(notifications, 0);
    write_download_zip(&paths[0], 2);
    let partial = i
        .sync_with_completion(&replay(vec![list.clone()]), || notifications += 1)
        .unwrap();
    assert_eq!(partial.ready, 1);
    assert_eq!(partial.output_needed, 1);
    assert_eq!(notifications, 0);
    write_download_zip(&paths[1], 2);
    let ready = i
        .sync_with_completion(&replay(vec![list]), || notifications += 1)
        .unwrap();
    assert_eq!(ready.ready, 2);
    assert_eq!(notifications, 1);
    i.sync_with_completion(&replay(vec![]), || notifications += 1)
        .unwrap();
    assert_eq!(notifications, 1);
}

#[test]
fn only_the_path_registering_the_last_download_signals_completion() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[1102, 1101, 100], None),
        json!({"gmetadata":[meta(1102, vec![]), meta(1101, vec![])]}),
    ]))
    .unwrap();
    let folder = d.path().join("new");
    fs::create_dir(&folder).unwrap();
    write_download_zip(&folder.join("직접 넣은 책.zip"), 1);
    let untracked = i.sync_review_folder(None).unwrap();
    assert_eq!(untracked.registered, 1);
    assert!(!untracked.download_queue_completed);

    i.catalog
        .database
        .write()
        .unwrap()
        .execute("UPDATE intake_items SET state='sent'", [])
        .unwrap();
    write_download_zip(&folder.join("한국어 책 1101 (1101).zip"), 2);
    let completed = i.sync_review_folder(None).unwrap();
    assert_eq!(i.status(0).unwrap().ready, 1);
    assert!(!completed.download_queue_completed);

    let last = folder.join("한국어 책 1102 (1102).zip");
    write_download_zip(&last, 2);
    let last_key = "e-hentai:1102:aaaaaaaaaa";
    let mut notifications = 0;
    for _ in 0..2 {
        i.connect_archive_with_completion(last_key, &last, || notifications += 1)
            .unwrap();
    }
    assert_eq!(notifications, 1);
    assert!(!i.sync_review_folder(None).unwrap().download_queue_completed);
}

#[test]
fn dismissed_pending_work_stays_excluded_after_restore_recrawl_and_restart() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let old_settings = i.settings().unwrap();
    collected(&i);
    let library = crate::Library::new(i.catalog.clone());
    let backup = library.create_backup().unwrap();
    let key = "e-hentai:101:aaaaaaaaaa";
    assert_eq!(i.status(0).unwrap().pending, 1);
    assert_eq!(i.dismiss(key, 50).unwrap().offset, 0);
    assert_eq!(i.dismiss(key, 0).unwrap().pending, 0);
    assert!(i.dismiss("absent-source", 0).is_err());
    assert_eq!(
        i.dispatch_with(&replay(vec![json!({"list":[]})]))
            .unwrap()
            .pending,
        0
    );
    assert!(
        i.dispatch_one(&replay(vec![json!({"list":[]})]), Some(key))
            .is_err()
    );
    let recovery = library
        .prepare_recovery(Path::new(&backup.path), &[d.path().to_owned()])
        .unwrap();
    library.apply_recovery(&recovery.id).unwrap();
    i.configure(old_settings).unwrap();
    i.start().unwrap();
    collected(&i);
    let reopened = Intake::new(Catalog::open(d.path().join("catalog.sqlite")).unwrap());
    let status = reopened.status(0).unwrap();
    assert_eq!(status.total, 0);
    assert_eq!(status.pending, 0);
    assert_eq!(status.run.unwrap().state, "complete");
}

#[test]
fn dismissed_download_cannot_be_registered_by_file_sync_or_manual_link() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let key = "e-hentai:101:aaaaaaaaaa";
    let task = json!({"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"engine1","done":false});
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().active_downloads, 1);
    let status = i.dismiss(key, 0).unwrap();
    assert_eq!(
        (status.total, status.waiting, status.active_downloads),
        (0, 0, 0)
    );
    let file = d.path().join("신작.zip");
    let mut zip = zip::ZipWriter::new(File::create(&file).unwrap());
    for name in ["1.jpg", "2.png"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
    }
    zip.finish().unwrap();
    let task = json!({"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"engine1","done":true,"filenames":[file]});
    i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap();
    assert!(i.connect_archive(key, &file).is_err());
    assert_eq!(i.catalog.overview().unwrap().files, 0);
    assert!(file.is_file());
    let journal = Connection::open_with_flags(
        d.path().join("intake-dispatch.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        journal
            .query_row("SELECT count(*) FROM claims", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn lost_submission_response_and_catalog_restore_do_not_resubmit() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let http = Replay(RefCell::new(VecDeque::from([
        Ok(json!({"list":[]})),
        Ok(json!({"type":["ehentai"]})),
        Err("response lost".into()),
    ])));
    i.dispatch_with(&http).unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "unknown");
    let db = i.catalog.database.write().unwrap();
    db.execute("UPDATE intake_items SET state='pending'", [])
        .unwrap();
    i.dispatch_with(&replay(vec![json!({"list":[]})])).unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "unknown");
}
#[test]
fn external_existing_task_prevents_post_and_output_enters_unreviewed_catalog_once() {
    use std::io::Write;
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"engine1","done":false,"filenames":[]});
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "downloading");
    let p = d.path().join("[파일명 작가] [원작] 신작.zip");
    let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
    for name in ["1.jpg", "2.png"] {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"image data").unwrap();
    }
    z.finish().unwrap();
    let task = json!({"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"engine1","done":true,"filenames":[p]});
    i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap();
    assert_eq!(i.catalog.overview().unwrap().files, 1);
    let q = i
        .catalog
        .query(&crate::CatalogQuery {
            collection: "new".into(),
            review: "unreviewed".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(q.total, 1);
    assert_eq!(q.items[0].artists, vec!["favorite"]);
    assert_eq!(i.dismiss("e-hentai:101:aaaaaaaaaa", 0).unwrap().ready, 0);
    assert_eq!(
        i.catalog
            .query(&crate::CatalogQuery {
                collection: "new".into(),
                review: "unreviewed".into(),
                ..Default::default()
            })
            .unwrap()
            .total,
        1
    );
    assert!(p.is_file());
    assert!(
        crate::Library::new(i.catalog.clone())
            .review_queue()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn completed_download_fills_missing_artists_during_registration() {
    for (filename, source_title, japanese_title, tags, expected) in [
        (
            "[파일명 작가, Second] [원작] 수집한 작품.zip",
            "[원제 작가] 수집한 작품",
            "原題",
            vec![],
            vec!["Second", "파일명 작가"],
        ),
        (
            "[N／A][N／A] 수집한 작품.cbz",
            "[Oreco] 수집한 작품 / 첫 편",
            "原題",
            vec!["artist:N/A", "language:korean"],
            vec!["Oreco"],
        ),
        (
            "[N／A][N／A] 수집한 작품.zip",
            "[Oreco] 수집한 작품",
            "[다른 작가] 原題",
            vec![],
            vec![],
        ),
    ] {
        let root = tempdir().unwrap();
        let intake = setup(root.path());
        let mut metadata = meta(101, tags);
        metadata["title"] = json!(source_title);
        metadata["title_jpn"] = json!(japanese_title);
        intake
            .crawl_with(&replay(vec![
                page(&[101, 100], None),
                json!({"gmetadata": [metadata]}),
            ]))
            .unwrap();
        let archive = root.path().join(filename);
        write_download_zip(&archive, 2);
        let receipt = json!({"list": [{
            "url": "https://e-hentai.org/g/101/aaaaaaaaaa/",
            "uid": "completed-artist",
            "done": true,
            "name_zip": archive,
        }]});
        intake
            .dispatch_with(&replay(vec![receipt.clone()]))
            .unwrap();
        let status = intake.sync_with(&replay(vec![receipt])).unwrap();
        assert_eq!(status.ready, 1);
        let id = status.items[0].file_id.as_deref().unwrap();
        let reopened = Catalog::open(root.path().join("catalog.sqlite")).unwrap();
        let detail = reopened.detail(id).unwrap();
        assert_eq!(detail.artists, expected);
        assert_eq!(
            detail.sources[0].original_title.as_deref(),
            Some(source_title)
        );
        assert_eq!(detail.review_decision, "unreviewed");
    }
}
#[test]
fn invalid_or_outside_archive_never_registers() {
    let d = tempdir().unwrap();
    let other = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    i.catalog
        .database
        .write()
        .unwrap()
        .execute("UPDATE intake_items SET state='sent'", [])
        .unwrap();
    let key = "e-hentai:101:aaaaaaaaaa";
    let p = other.path().join("outside.zip");
    fs::write(&p, b"not zip").unwrap();
    assert!(i.connect_archive(key, &p).is_err());
    let p = d.path().join("partial.zip");
    fs::write(&p, b"not zip").unwrap();
    assert!(i.connect_archive(key, &p).is_err());
    assert_eq!(i.catalog.overview().unwrap().files, 0);
}

#[test]
fn stopping_during_source_validation_does_not_submit_or_claim_the_work() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct StopWhileValidating(Arc<AtomicBool>);
    impl Transport for StopWhileValidating {
        fn request(&self, url: &str, _: Option<&Value>) -> Result<Value, CatalogError> {
            if url.ends_with("/list") {
                return Ok(json!({"list":[]}));
            }
            assert!(
                url.ends_with("/valid_url"),
                "stopped work sent a new download"
            );
            self.0.store(true, Ordering::Release);
            Ok(json!({"type":["e-hentai"]}))
        }
    }

    let root = tempdir().unwrap();
    let stopped = Arc::new(AtomicBool::new(false));
    let signal = stopped.clone();
    let intake = setup(root.path()).with_stop_check(move || signal.load(Ordering::Acquire));
    collected(&intake);
    let pending = intake
        .dispatch_with(&StopWhileValidating(stopped.clone()))
        .unwrap();
    assert_eq!(pending.pending, 1);
    stopped.store(false, Ordering::Release);
    let resumed = intake
        .dispatch_with(&replay(vec![
            json!({"list":[]}),
            json!({"type":["e-hentai"]}),
            json!({"status":"ok"}),
        ]))
        .unwrap();
    assert_eq!(resumed.items[0].state, "sent");
}

#[test]
fn a_new_receipt_gets_another_list_check_before_being_held() {
    let root = tempdir().unwrap();
    let intake = setup(root.path());
    collected(&intake);
    intake
        .dispatch_with(&replay(vec![
            json!({"list":[]}),
            json!({"type":["e-hentai"]}),
            json!({"status":"ok"}),
        ]))
        .unwrap();
    let first = intake.sync_with(&replay(vec![json!({"list":[]})])).unwrap();
    assert_eq!(first.items[0].state, "sent");
    assert_eq!(first.active_downloads, 1);
    let second = intake.sync_with(&replay(vec![json!({"list":[]})])).unwrap();
    assert_eq!(second.items[0].state, "unknown");
    assert_eq!(second.active_downloads, 0);
}

#[test]
fn bare_metadata_tag_does_not_disable_other_exclusions() {
    let s = IntakeSettings {
        excluded: vec!["other:exclude".into()],
        ..Default::default()
    };
    assert!(policy(&meta(101, vec!["uncensored", "other:exclude"]), &s).0);
}
#[test]
fn intake_lock_rejects_concurrent_worker_and_releases_after_drop() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let held = i.lock().unwrap();
    assert!(i.start().is_err());
    drop(held);
    assert!(i.start().is_ok());
}
#[test]
fn source_with_unknown_or_other_token_never_dispatches_as_new() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.catalog.database.write().unwrap().execute("INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES('e-hentai','101',NULL,'{}')",[]).unwrap();
    collected(&i);
    assert_eq!(i.status(0).unwrap().items[0].state, "conflict");
}
#[test]
fn removing_exclusion_makes_items_pending_without_contacting_engine() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[101, 100], None),
        json!({"gmetadata":[meta(101,vec!["other:exclude"])]}),
    ]))
    .unwrap();
    assert_eq!(i.status(0).unwrap().pending, 0);
    let mut s = i.settings().unwrap();
    s.excluded.clear();
    let result = i.configure(s).unwrap();
    assert_eq!(result.pending, 1);
}
#[test]
fn existing_engine_alias_with_query_prevents_duplicate_submission() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({"url":"https://exhentai.org/g/101/aaaaaaaaaa/?nw=always","done":false});
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "downloading");
}
#[test]
fn engine_observation_does_not_persist_unrelated_private_fields() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","done":false,"cookies":"private-cookie","error":"download failed"});
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    let raw: String = i
        .catalog
        .database
        .read()
        .unwrap()
        .query_row("SELECT engine_json FROM intake_items", [], |r| r.get(0))
        .unwrap();
    assert!(!raw.contains("private-cookie"));
    assert_eq!(i.status(0).unwrap().items[0].state, "engine_failed");
}
#[test]
#[ignore = "fixture child invoked by submission_crash_is_resumable_without_second_post"]
fn submission_process_crash_fixture() {
    struct Crash(std::cell::Cell<u8>);
    impl Transport for Crash {
        fn request(&self, _url: &str, _body: Option<&Value>) -> Result<Value, CatalogError> {
            let n = self.0.get();
            self.0.set(n + 1);
            match n {
                0 => Ok(json!({"list":[]})),
                1 => Ok(json!({"type":["ehentai"]})),
                _ => {
                    fs::write(
                        std::env::var_os("ROSEMARY_INTAKE_POST_MARKER").unwrap(),
                        b"posted once",
                    )
                    .unwrap();
                    std::process::exit(73)
                }
            }
        }
    }
    let root = std::env::var_os("ROSEMARY_INTAKE_CRASH_ROOT").unwrap();
    let i = setup(Path::new(&root));
    collected(&i);
    let _ = i.dispatch_with(&Crash(std::cell::Cell::new(0)));
}
#[test]
fn submission_crash_is_resumable_without_second_post() {
    let d = tempdir().unwrap();
    let marker = d.path().join("posted.txt");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "intake::tests::submission_process_crash_fixture",
        ])
        .env("ROSEMARY_INTAKE_CRASH_ROOT", d.path())
        .env("ROSEMARY_INTAKE_POST_MARKER", &marker)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(73));
    assert_eq!(fs::read(marker).unwrap(), b"posted once");
    let i = Intake::new(Catalog::open(d.path().join("catalog.sqlite")).unwrap());
    assert_eq!(i.status(0).unwrap().items[0].state, "submitting");
    i.sync_with(&replay(vec![json!({"list":[]})])).unwrap();
    i.dispatch_with(&replay(vec![json!({"list":[]})])).unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "unknown");
}
#[test]
fn status_counts_share_one_snapshot_during_queue_transitions() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let path = d.path().join("catalog.sqlite");
    let writer = std::thread::spawn(move || {
        let db = Connection::open(path).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        while !stop.load(Ordering::Relaxed) {
            db.execute("UPDATE intake_items SET state=CASE state WHEN 'pending' THEN 'sent' ELSE 'pending' END",[]).unwrap();
        }
    });
    let mut inconsistent = false;
    for _ in 0..200 {
        let s = i.status(0).unwrap();
        inconsistent |= s.pending + s.waiting + s.ready > s.total;
    }
    done.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    assert!(!inconsistent, "status mixed two queue snapshots");
}
#[test]
fn installed_engine_relative_name_zip_registers_the_completed_archive() {
    use std::io::Write;
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let p = d.path().join("completed.zip");
    let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
    for name in ["1.jpg", "2.jpg"] {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"image").unwrap();
    }
    z.finish().unwrap();
    let task = json!({"ver":"1.0","url":"https://e-hentai.org/g/101/aaaaaaaaaa","uid":"real-shape","done":true,"valid":true,"name_zip":"completed.zip","dir":"completed","names":["completed/1.jpg","completed/2.jpg"],"pbar":[2,2,"%v / %m"]});
    i.dispatch_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap();
    assert_eq!(i.status(0).unwrap().ready, 1);
    let db = i.catalog.database.read().unwrap();
    let pages: i64 = db
        .query_row("SELECT count(*) FROM archive_pages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(pages, 2);
    let manifest:i64=db.query_row("SELECT count(*) FROM file_manifests WHERE page_count=2 AND length(digest)=64 AND length(archive_sha)=64",[],|r|r.get(0)).unwrap();
    assert_eq!(manifest, 1);
}

#[test]
fn completed_output_links_the_existing_verified_review_file() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let folder = d.path().join("new").join("completed");
    fs::create_dir_all(&folder).unwrap();
    let archive = folder.join("[파일명 작가] [원작] 받은 파일.zip");
    write_download_zip(&archive, 2);
    let original = fs::read(&archive).unwrap();
    assert_eq!(i.sync_review_folder(None).unwrap().registered, 1);
    let db = i.catalog.database.read().unwrap();
    let old_id: String = db
        .query_row("SELECT id FROM files", [], |row| row.get(0))
        .unwrap();
    drop(db);
    assert_eq!(i.catalog.detail(&old_id).unwrap().artists, ["파일명 작가"]);
    let task = json!({
        "url": "https://e-hentai.org/g/101/aaaaaaaaaa/",
        "uid": "existing-review-file",
        "done": true,
        "name_zip": archive
    });
    let receipt = json!({"list": [task]});
    i.dispatch_with(&replay(vec![receipt.clone()])).unwrap();
    let status = i.sync_with(&replay(vec![receipt])).unwrap();
    assert_eq!(status.ready, 1);
    assert_eq!(status.items[0].file_id.as_deref(), Some(old_id.as_str()));
    assert_eq!(i.catalog.detail(&old_id).unwrap().artists, ["favorite"]);
    // Rechecking a fully reconciled queue works even after the downloader closes.
    let rechecked = i.sync_with(&replay(vec![])).unwrap();
    assert_eq!(rechecked.ready, 1);
    assert_eq!(i.catalog.overview().unwrap().files, 1);
    let db = i.catalog.database.read().unwrap();
    assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM edition_sources WHERE edition_id=? AND provider='e-hentai' AND native_id='101')", [&old_id], |row| row.get::<_, bool>(0)).unwrap());
    assert_eq!(fs::read(&archive).unwrap(), original);
}

#[test]
fn completed_output_finds_a_late_archive_in_the_download_folder_without_retransmission() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({
        "url": "https://e-hentai.org/g/101/aaaaaaaaaa/",
        "uid": "late-archive",
        "done": true,
        "name_zip": "removed-output/완료 책.zip"
    });
    let receipt = json!({"list": [task]});
    i.dispatch_with(&replay(vec![receipt.clone()])).unwrap();
    let waiting = i.sync_with(&replay(vec![receipt])).unwrap();
    assert_eq!(waiting.items[0].state, "output_needed");

    let target = d.path().join("new").join("하위 폴더");
    fs::create_dir_all(&target).unwrap();
    let archive = target.join("완료 책.zip");
    write_download_zip(&archive, 2);
    let i = Intake::new(i.catalog.clone());
    let offline = Replay(RefCell::new(
        [Err("downloader is closed".to_string())].into(),
    ));
    let linked = i.sync_with(&offline).unwrap();
    assert_eq!(linked.ready, 1);
    let entry = i
        .catalog
        .detail(linked.items[0].file_id.as_deref().unwrap())
        .unwrap();
    assert_eq!(
        crate::paths::key(Path::new(&entry.path)),
        crate::paths::key(&archive)
    );
}

#[test]
fn completed_output_leaves_ambiguous_or_unverified_folder_matches_for_manual_confirmation() {
    let d = tempdir().unwrap();
    let i = Intake::for_work_queue(setup(d.path()).catalog);
    collected(&i);
    for folder in ["first", "second"] {
        fs::create_dir(d.path().join(folder)).unwrap();
        write_download_zip(&d.path().join(folder).join("같은 파일.zip"), 2);
    }
    let task = json!({
        "url": "https://e-hentai.org/g/101/aaaaaaaaaa/",
        "uid": "ambiguous-archive",
        "done": true,
        "name_zip": "old/같은 파일.zip"
    });
    let receipt = json!({"list": [task]});
    i.dispatch_with(&replay(vec![receipt.clone()])).unwrap();
    let status = i.sync_with(&replay(vec![receipt.clone()])).unwrap();
    assert_eq!(status.items[0].state, "output_needed");
    assert!(status.items[0].reason.as_deref().unwrap().contains("여러"));
    assert_eq!(i.catalog.overview().unwrap().files, 0);

    fs::remove_file(d.path().join("first").join("같은 파일.zip")).unwrap();
    write_download_zip(&d.path().join("second").join("같은 파일.zip"), 1);
    let status = i.sync_with(&replay(vec![receipt])).unwrap();
    assert_eq!(status.items[0].state, "output_needed");
    assert_eq!(i.catalog.overview().unwrap().files, 0);
}

fn write_download_zip(path: &Path, pages: u32) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for page in 0..pages {
        zip.start_file(
            format!("{page}.jpg"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"test page").unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn completed_output_without_a_reported_archive_uses_the_gallery_suffix_and_title() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[1101, 100], None),
        json!({"gmetadata":[meta(1101, vec![])]}),
    ]))
    .unwrap();
    write_download_zip(&d.path().join("다른 작품 (1101).zip"), 2);
    let archive = d.path().join("한국어 책 1101 (1101).cbz");
    write_download_zip(&archive, 2);
    let task = json!({
        "url": "https://e-hentai.org/g/1101/aaaaaaaaaa/",
        "uid": "completed-without-path",
        "done": true,
        "names": ["image/1.jpg","image/2.jpg"]
    });
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    let linked = i.sync_with(&replay(vec![json!({"list":[]})])).unwrap();
    let entry = i
        .catalog
        .detail(linked.items[0].file_id.as_deref().unwrap())
        .unwrap();
    assert_eq!(
        crate::paths::key(Path::new(&entry.path)),
        crate::paths::key(&archive)
    );
}

#[test]
fn completed_outputs_cannot_claim_the_same_archive_for_different_works() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[102, 101, 100], None),
        json!({"gmetadata":[meta(101, vec![]), meta(102, vec![])]}),
    ]))
    .unwrap();
    write_download_zip(&d.path().join("same.zip"), 2);
    let task = |id| {
        json!({
            "url": format!("https://e-hentai.org/g/{id}/aaaaaaaaaa/"),
            "uid": format!("task-{id}"),
            "done": true,
            "name_zip": "same.zip"
        })
    };
    let list = json!({"list": [task(101), task(102)]});
    for id in [101, 102] {
        i.dispatch_one(
            &replay(vec![list.clone()]),
            Some(&format!("e-hentai:{id}:aaaaaaaaaa")),
        )
        .unwrap();
    }
    let status = i.sync_with(&replay(vec![list])).unwrap();
    assert_eq!(status.ready, 0);
    assert_eq!(status.output_needed, 2);
    assert_eq!(i.catalog.overview().unwrap().files, 0);
}

#[test]
fn download_progress_reads_the_latest_engine_ratio_and_confirmed_completion() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    i.dispatch_one(
        &replay(vec![
            json!({"list":[]}),
            json!({"type":["e-hentai"]}),
            json!({"status":"ok"}),
        ]),
        Some("e-hentai:101:aaaaaaaaaa"),
    )
    .unwrap();

    let mut task = json!({
        "url":"https://e-hentai.org/g/101/aaaaaaaaaa/",
        "uid":"download-progress",
        "done":false,
        "names":["download/1.jpg","download/2.jpg","download/3.jpg"],
        "pbar":[1,3,"%v / %m"]
    });
    i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    let i = Intake::new(Catalog::open(d.path().join("catalog.sqlite")).unwrap());
    let status = serde_json::to_value(i.status(0).unwrap()).unwrap();
    assert_eq!(status["items"][0]["downloadPercent"], 33);

    for (bar, expected) in [
        (json!([2, 3, "%v / %m"]), json!(66)),
        (json!(null), Value::Null),
        (json!([4, 3, "%v / %m"]), Value::Null),
        (json!([0, 0, ""]), Value::Null),
        (json!([-1, 3, "%v / %m"]), Value::Null),
        (json!([3, 3, "%v / %m"]), json!(100)),
    ] {
        task["pbar"] = bar;
        let status = serde_json::to_value(
            i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(status["items"][0]["state"], "downloading");
        assert_eq!(status["items"][0]["downloadPercent"], expected);
    }

    task["done"] = json!(true);
    task["pbar"] = Value::Null;
    let status = serde_json::to_value(
        i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status["items"][0]["state"], "output_needed");
    assert_eq!(status["items"][0]["downloadPercent"], 100);
    assert_eq!(status["activeDownloads"], 0);

    task["error"] = json!(true);
    let status =
        serde_json::to_value(i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap()).unwrap();
    assert_eq!(status["items"][0]["state"], "engine_failed");
    assert_eq!(status["items"][0]["downloadPercent"], Value::Null);
}

#[test]
fn explicit_pending_selection_does_not_send_another_book() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    i.crawl_with(&replay(vec![
        page(&[104, 101, 100], None),
        json!({"gmetadata":[meta(104,vec!["artist:favorite"]),meta(101,vec![])]}),
    ]))
    .unwrap();
    i.dispatch_one(
        &replay(vec![
            json!({"list":[{"url":"https://e-hentai.org/g/101/aaaaaaaaaa/","done":false}]}),
        ]),
        Some("e-hentai:101:aaaaaaaaaa"),
    )
    .unwrap();
    let s = i.status(0).unwrap();
    assert_eq!(
        s.items.iter().find(|v| v.gid == "104").unwrap().state,
        "pending"
    );
    assert_eq!(
        s.items.iter().find(|v| v.gid == "101").unwrap().state,
        "downloading"
    );
}

#[test]
fn review_resume_retries_blocked_metadata_page_through_start() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let id = i.status(0).unwrap().run.unwrap().id;
    assert!(
        i.crawl_with(&replay(vec![
            page(&[101, 100], None),
            json!({"gmetadata":[]})
        ]))
        .is_err()
    );
    assert_eq!(i.status(0).unwrap().run.unwrap().state, "blocked");
    let resumed = i.start().unwrap().run.unwrap();
    assert_eq!(resumed.id, id);
    assert_eq!(resumed.state, "collecting");
    i.crawl_with(&replay(vec![
        page(&[101, 100], None),
        json!({"gmetadata":[meta(101,vec![])]}),
    ]))
    .unwrap();
    assert_eq!(i.status(0).unwrap().run.unwrap().state, "complete");
}
#[test]
fn review_engine_same_gid_different_token_is_conflict_without_post() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    i.dispatch_with(&replay(vec![
        json!({"list":[{"url":"https://exhentai.org/g/101/bbbbbbbbbb/","done":false}]}),
    ]))
    .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "conflict");
}
#[test]
fn review_recovery_cannot_replace_policy_during_crawl_network_wait() {
    struct RestoreDuringMetadata {
        library: crate::Library,
        id: String,
        blocked: std::cell::Cell<bool>,
    }
    impl Transport for RestoreDuringMetadata {
        fn request(&self, _url: &str, body: Option<&Value>) -> Result<Value, CatalogError> {
            if body.is_none() {
                return Ok(page(&[101, 100], None));
            }
            self.blocked
                .set(self.library.apply_recovery(&self.id).is_err());
            Ok(json!({"gmetadata":[meta(101,vec!["other:exclude"])]}))
        }
    }
    let d = tempdir().unwrap();
    let i = setup(d.path());
    let l = crate::Library::new(i.catalog.clone());
    let backup = l.create_backup().unwrap();
    let mut a = i.settings().unwrap();
    a.excluded.clear();
    i.configure(a).unwrap();
    let p = l
        .prepare_recovery(Path::new(&backup.path), &[d.path().to_owned()])
        .unwrap();
    let transport = RestoreDuringMetadata {
        library: crate::Library::new(i.catalog.clone()),
        id: p.id,
        blocked: std::cell::Cell::new(false),
    };
    i.crawl_with(&transport).unwrap();
    assert!(
        transport.blocked.get(),
        "recovery replaced catalog while Intake was active"
    );
    assert!(i.settings().unwrap().excluded.is_empty());
    let retry = l
        .prepare_recovery(Path::new(&backup.path), &[d.path().to_owned()])
        .unwrap();
    l.apply_recovery(&retry.id).unwrap();
    assert_eq!(i.settings().unwrap().excluded, vec!["other:exclude"]);
}
#[test]
fn review_source_import_during_validation_prevents_post_claim() {
    struct ImportDuringValidation {
        catalog: Catalog,
        step: std::cell::Cell<u8>,
    }
    impl Transport for ImportDuringValidation {
        fn request(&self, _url: &str, _body: Option<&Value>) -> Result<Value, CatalogError> {
            let step = self.step.get();
            self.step.set(step + 1);
            match step {
                0 => Ok(json!({"list":[]})),
                1 => {
                    let db = self.catalog.database.write()?;
                    db.execute_batch("BEGIN; INSERT INTO works(id,display_title) VALUES('imported','existing'); INSERT INTO editions(id,work_id) VALUES('imported','imported'); INSERT INTO source_galleries(provider,native_id,token,metadata_json) VALUES('e-hentai','101','aaaaaaaaaa','{}'); INSERT INTO edition_sources(edition_id,provider,native_id) VALUES('imported','e-hentai','101'); COMMIT;")?;
                    Ok(json!({"type":["ehentai"]}))
                }
                _ => panic!("new source was imported before claim; POST must not occur"),
            }
        }
    }
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    i.dispatch_with(&ImportDuringValidation {
        catalog: i.catalog.clone(),
        step: std::cell::Cell::new(0),
    })
    .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "existing");
}

#[test]
fn converted_engine_task_is_recognized_without_resubmission_and_registers_once() {
    use std::io::Write;
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let mut task = json!({"url":"https://hitomi.la/doujinshi/book-101.html","gal_num":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"converted-task","done":false,"name_zip":""});
    // The only allowed request is /list: an existing converted task must prevent another POST.
    i.dispatch_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "downloading");
    let p = d.path().join("converted.zip");
    let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
    for name in ["1.jpg", "2.png"] {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"image data").unwrap();
    }
    z.finish().unwrap();
    task["done"] = json!(true);
    task["name_zip"] = json!("converted.zip");
    i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "ready");
    assert_eq!(i.catalog.overview().unwrap().files, 1);
    let db = i.catalog.database.read().unwrap();
    let provider: String = db
        .query_row("SELECT provider FROM edition_sources", [], |r| r.get(0))
        .unwrap();
    assert_eq!(provider, "e-hentai");
    assert!(p.is_file());
}
#[test]
fn converted_engine_original_token_conflict_blocks_dispatch() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({"url":"https://hitomi.la/galleries/101.html","gal_num":"https://e-hentai.org/g/101/bbbbbbbbbb/","uid":"other-token","done":false});
    i.dispatch_with(&replay(vec![json!({"list":[task]})]))
        .unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "conflict");
}
#[test]
fn conflicting_engine_source_fields_are_rejected_before_dispatch() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    let task = json!({"url":"https://e-hentai.org/g/102/aaaaaaaaaa/","gal_num":"https://e-hentai.org/g/101/aaaaaaaaaa/","uid":"ambiguous","done":false});
    assert!(
        i.dispatch_with(&replay(vec![json!({"list":[task]})]))
            .is_err()
    );
    assert_eq!(i.status(0).unwrap().items[0].state, "pending");
}
#[test]
fn converted_engine_numeric_id_never_matches_ehentai_by_number_alone() {
    let d = tempdir().unwrap();
    let i = setup(d.path());
    collected(&i);
    i.dispatch_with(&replay(vec![
        json!({"list":[]}),
        json!({"type":["ehentai"]}),
        json!({"status":"ok"}),
    ]))
    .unwrap();
    let task = json!({"url":"https://hitomi.la/galleries/101.html","gal_num":"101","uid":"hitomi-only","done":true});
    i.sync_with(&replay(vec![json!({"list":[task.clone()]})]))
        .unwrap();
    i.sync_with(&replay(vec![json!({"list":[task]})])).unwrap();
    assert_eq!(i.status(0).unwrap().items[0].state, "unknown");
    assert_eq!(i.catalog.overview().unwrap().files, 0);
}
