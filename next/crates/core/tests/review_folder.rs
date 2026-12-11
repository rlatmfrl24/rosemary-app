use rosemary_core::{Catalog, Intake, IntakeSettings, Library, ReadingQueueQuery, ReviewDecision};
use rusqlite::{Connection, params};
use std::{fs, io::Write, path::Path};
use tempfile::tempdir;

fn zip(path: &Path, pages: usize, content: &str) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for page in 0..pages {
        zip.start_file(
            format!("{page}.jpg"),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn registers_nested_verified_archives_once_and_keeps_existing_decisions() {
    let d = tempdir().unwrap();
    let db_path = d.path().join("catalog.sqlite");
    let catalog = Catalog::open(&db_path).unwrap();
    let intake = Intake::new(catalog.clone());
    let folder = d.path().join("new/분류/시리즈");
    fs::create_dir_all(&folder).unwrap();
    intake
        .configure(IntakeSettings {
            cursor_url: "https://e-hentai.org/g/100/aaaaaaaaaa/".into(),
            download_root: d.path().to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap();
    let existing = folder.join("작품 제목.cbz");
    zip(&existing, 2, "verified archive");
    let original = fs::read(&existing).unwrap();
    fs::copy(&existing, folder.join("같은 파일.zip")).unwrap();
    let damaged = folder.join("손상.zip");
    let page = b"damaged image bytes";
    zip(&damaged, 1, "damaged image bytes");
    let mut tampered = fs::read(&damaged).unwrap();
    let offset = tampered
        .windows(page.len())
        .position(|bytes| bytes == page)
        .unwrap();
    tampered[offset] ^= 1;
    fs::write(&damaged, tampered).unwrap();
    zip(&folder.join("빈 압축.zip"), 0, "");
    zip(&d.path().join("다른 저장소.zip"), 1, "outside");

    let mut progress = Vec::new();
    let report = intake
        .sync_review_folder_with_progress(None, |work| {
            progress.push((work.completed, work.total));
        })
        .unwrap();
    assert_eq!(progress, [(0, 4), (1, 4), (2, 4), (3, 4), (4, 4)]);
    assert_eq!(report.registered, 1);
    assert_eq!(report.unverified, 2);
    let page = catalog
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap();
    assert_eq!(page.total, 1);
    let id = &page.items[0].entry.file_id;
    let db = Connection::open(db_path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT page_count FROM file_manifests WHERE file_id=?",
            [id],
            |r| r.get::<_, u32>(0)
        )
        .unwrap(),
        2
    );
    Library::new(catalog.clone())
        .save_review(id, &ReviewDecision::Discard)
        .unwrap();
    assert_eq!(intake.sync_review_folder(None).unwrap().registered, 0);
    assert_eq!(
        catalog
            .reading_queue(&ReadingQueueQuery::default())
            .unwrap()
            .total,
        0
    );
    assert_eq!(catalog.detail(id).unwrap().review_decision, "discard");
    assert_eq!(fs::read(existing).unwrap(), original);
    assert_eq!(catalog.overview().unwrap().files, 1);
}

#[test]
fn matches_known_archive_page_count_and_links_the_intake_item_without_a_download() {
    let d = tempdir().unwrap();
    let db_path = d.path().join("catalog.sqlite");
    let catalog = Catalog::open(&db_path).unwrap();
    let intake = Intake::new(catalog.clone());
    let folder = d.path().join("new");
    fs::create_dir(&folder).unwrap();
    intake
        .configure(IntakeSettings {
            cursor_url: "https://e-hentai.org/g/100/aaaaaaaaaa/".into(),
            download_root: d.path().to_string_lossy().into(),
            ..Default::default()
        })
        .unwrap();
    let db = Connection::open(&db_path).unwrap();
    db.execute("INSERT INTO intake_runs(id,stop_url,state) VALUES ('test','https://e-hentai.org/g/100/aaaaaaaaaa/','complete')", []).unwrap();
    for gid in ["1001", "1002"] {
        db.execute(
            "INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id)
             VALUES(?1,?2,'aaaaaaaaaa',?3,?4,?5,'test')",
            params![
                format!("e-hentai:{gid}:aaaaaaaaaa"),
                gid,
                format!("https://e-hentai.org/g/{gid}/aaaaaaaaaa/"),
                "카탈로그 제목",
                r#"{"filecount":"2","tags":["artist:test author","language:korean"]}"#
            ],
        )
        .unwrap();
    }
    zip(&folder.join("정상 (1001).zip"), 2, "complete");
    zip(&folder.join("페이지 부족 (1002).zip"), 1, "incomplete");

    let report = intake.sync_review_folder(None).unwrap();
    assert_eq!((report.registered, report.unverified), (1, 1));
    let page = catalog
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].entry.title, "카탈로그 제목");
    assert_eq!(page.items[0].entry.artists, ["test author"]);
    let states = db
        .prepare("SELECT state FROM intake_items ORDER BY gid")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(states, ["ready", "pending"]);
}
