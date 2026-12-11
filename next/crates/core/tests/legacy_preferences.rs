use rosemary_core::{Catalog, CatalogQuery, Library, ReviewDecision};
use rusqlite::{Connection, params};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::{TempDir, tempdir};

mod common;

fn archive(path: &Path, content: &str) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("1.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(content.as_bytes()).unwrap();
    zip.finish().unwrap();
}

struct Fixture {
    dirs: TempDir,
    catalog: Catalog,
    profile: PathBuf,
    store: PathBuf,
    favorites: PathBuf,
    artists: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dirs = tempdir().unwrap();
        let profile = dirs.path().join("legacy");
        let store = dirs.path().join("archive");
        let favorites = dirs.path().join("Favorite");
        let artists = dirs.path().join("Favorite Artist");
        for p in [&profile, &store, &favorites, &artists] {
            fs::create_dir(p).unwrap();
        }
        fs::create_dir(artists.join("  Old Name")).unwrap();
        fs::write(
            profile.join("settings.json"),
            json!({
                "storePath": store, "keepPath": favorites, "favoriteArtistPath": artists
            })
            .to_string(),
        )
        .unwrap();
        let old = Connection::open(profile.join("crawler.sqlite")).unwrap();
        old.execute_batch(
            "CREATE TABLE managed_library_files(path_key TEXT PRIMARY KEY,path TEXT,stamp TEXT,record_json TEXT,source_json TEXT,observed_at TEXT,moved_to TEXT,removed_at TEXT);
            CREATE TABLE managed_library_moves(id INTEGER PRIMARY KEY,source_path TEXT,target_path TEXT,completed_at TEXT);",
        ).unwrap();
        let catalog = Catalog::open(dirs.path().join("data/catalog.sqlite")).unwrap();
        Self {
            dirs,
            catalog,
            profile,
            store,
            favorites,
            artists,
        }
    }

    fn legacy_file(&self, path: &Path, role: &str, author: &str) {
        let path = path.to_str().unwrap();
        let old = Connection::open(self.profile.join("crawler.sqlite")).unwrap();
        old.execute(
            "INSERT INTO managed_library_files VALUES(?1,?1,?2,?3,NULL,'2026',NULL,NULL)",
            params![path, common::stamp(Path::new(path)), json!({
                "role": role, "local": {"title":Path::new(path).file_stem().unwrap(), "artist":author}
            }).to_string()],
        ).unwrap();
    }

    fn import_legacy_catalog(&self) {
        let p = self.catalog.prepare_legacy_import(&self.profile).unwrap();
        assert_eq!(
            self.catalog
                .apply_legacy_import(&p.import_id)
                .unwrap()
                .conflicts,
            0
        );
    }

    fn reopen(&self) -> Catalog {
        Catalog::open_existing(self.dirs.path().join("data/catalog.sqlite")).unwrap()
    }
}

#[test]
fn imports_placement_and_storage_without_rewriting_existing_books() {
    let f = Fixture::new();
    let first = f.favorites.join("즐겨찾기.zip");
    let variant = f.favorites.join("다른 판본.zip");
    let different = f.artists.join("  Old Name").join("기존 작가 정보.zip");
    let incoming = f.store.join("new/신작.zip");
    let extra_favorite = f.favorites.join("추가 즐겨찾기.zip");
    let extra_artist = f.artists.join("  Old Name").join("추가 작가 장서.zip");
    let move_source = f.store.join("이동 전.zip");
    let move_middle = f.store.join("이전 중간 경로.zip");
    let move_target = f.favorites.join("이동 충돌.zip");
    fs::create_dir(incoming.parent().unwrap()).unwrap();
    for (path, content) in [
        (&first, "favorite"),
        (&variant, "edition"),
        (&different, "another-author"),
        (&incoming, "incoming"),
        (&extra_favorite, "new-favorite"),
        (&extra_artist, "new-artist"),
        (&move_source, "move-source"),
        (&move_target, "move-target"),
    ] {
        archive(path, content);
    }
    fs::write(f.favorites.join("손상.zip"), b"unreadable").unwrap();
    f.legacy_file(&first, "favorite", "Old Name");
    f.legacy_file(&variant, "favorite", "Old Name");
    f.legacy_file(&different, "favorite-artist", "Other Name");
    f.legacy_file(&incoming, "new", "Other Name");
    f.legacy_file(&move_source, "store", "Other Name");
    f.import_legacy_catalog();
    Connection::open(f.profile.join("crawler.sqlite")).unwrap().execute(
        "INSERT INTO managed_library_moves(source_path,target_path,completed_at) VALUES(?1,?2,'2026'),(?2,?3,'2026')",
        params![move_source.to_str().unwrap(), move_middle.to_str().unwrap(), move_target.to_str().unwrap()],
    ).unwrap();
    let id = |file: &Path| -> String {
        let db = Connection::open(f.dirs.path().join("data/catalog.sqlite")).unwrap();
        let key = if cfg!(windows) {
            file.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', "\\")
                .to_lowercase()
        } else {
            file.to_string_lossy().into_owned()
        };
        db.query_row("SELECT id FROM files WHERE path_key=?", [&key], |r| {
            r.get(0)
        })
        .unwrap_or_else(|error| panic!("{key}: {error}"))
    };
    use rosemary_core::{RelationDecision, RelationKind};
    let relation = f
        .catalog
        .propose_relation(&id(&first), &id(&variant))
        .unwrap();
    Library::new(f.catalog.clone())
        .decide_relation(
            &relation.id,
            relation.version,
            &RelationDecision::Approve {
                kind: RelationKind::Edition,
                reverse: false,
                series_id: None,
            },
        )
        .unwrap();
    f.catalog
        .set_artist_alias("Old Name", Some("New Name"))
        .unwrap();
    f.catalog.follow_artist("Already Followed", true).unwrap();
    let preview = f.catalog.preview_legacy_preferences(&f.profile).unwrap();
    assert_eq!(
        (
            preview.artists_to_add,
            preview.favorites_to_add,
            preview.archives_to_register
        ),
        (1, 2, 2)
    );
    assert_eq!(preview.favorites_existing, 0);
    assert!(preview.issues.iter().any(|i| i.path.ends_with("손상.zip")));
    assert!(
        preview
            .issues
            .iter()
            .any(|i| i.path.ends_with("이동 충돌.zip"))
    );
    assert!(
        preview
            .issues
            .iter()
            .any(|i| i.path.ends_with("기존 작가 정보.zip"))
    );
    assert!(
        f.catalog
            .followed_artists()
            .unwrap()
            .iter()
            .all(|a| a.name != "New Name")
    );
    assert!(
        Library::new(f.catalog.clone())
            .storage_settings()
            .unwrap()
            .path
            .is_none()
    );
    let report = f
        .reopen()
        .apply_legacy_preferences(&preview.import_id, false)
        .unwrap();
    assert_eq!(
        (
            report.imported_artists,
            report.imported_favorites,
            report.registered_archives
        ),
        (1, 2, 2)
    );
    assert_eq!(
        serde_json::to_value(&report).unwrap(),
        serde_json::to_value(
            f.reopen()
                .apply_legacy_preferences(&preview.import_id, false)
                .unwrap()
        )
        .unwrap()
    );
    let catalog = f.reopen();
    let repeat_preview = catalog.preview_legacy_preferences(&f.profile).unwrap();
    assert_eq!(repeat_preview.issue_count, preview.issue_count);
    assert!(catalog.personal_state(&id(&variant)).unwrap().favorite);
    assert_eq!(
        catalog.detail(&id(&different)).unwrap().artists,
        ["Other Name"]
    );
    assert_eq!(
        catalog.detail(&id(&extra_artist)).unwrap().collection,
        "favorite-artist"
    );
    assert!(
        catalog
            .personal_state(&id(&extra_favorite))
            .unwrap()
            .favorite
    );
    assert!(!catalog.personal_state(&id(&extra_artist)).unwrap().favorite);
    assert_eq!(
        catalog
            .followed_artists()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>(),
        ["already followed", "New Name"]
    );
    let library = Library::new(catalog);
    let file = id(&incoming);
    library.save_review(&file, &ReviewDecision::Keep).unwrap();
    let batch = library.prepare_retention(&[file]).unwrap();
    let target = PathBuf::from(&batch.items[0].target_path);
    assert!(target.starts_with(fs::canonicalize(&f.store).unwrap()));
    assert!(!target.starts_with(fs::canonicalize(incoming.parent().unwrap()).unwrap()));
    assert!(incoming.is_file());
}

#[test]
fn stale_preview_is_atomic_and_different_storage_requires_opt_in() {
    let f = Fixture::new();
    let copy = f.favorites.join("new.zip");
    archive(&copy, "first");
    let library = Library::new(f.catalog.clone());
    let current = f.dirs.path().join("other-store");
    fs::create_dir(&current).unwrap();
    library.set_storage(&current).unwrap();
    let first = f.catalog.preview_legacy_preferences(&f.profile).unwrap();
    assert!(first.storage_requires_replace);
    common::replace_preserving_size_and_mtime(&copy);
    assert!(
        f.catalog
            .apply_legacy_preferences(&first.import_id, true)
            .is_err()
    );
    assert!(f.catalog.followed_artists().unwrap().is_empty());
    assert_eq!(f.catalog.query(&CatalogQuery::default()).unwrap().total, 0);
    assert_eq!(
        library.storage_settings().unwrap().path,
        Some(
            fs::canonicalize(&current)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        )
    );
    archive(&copy, "changed archive");
    let next = f.catalog.preview_legacy_preferences(&f.profile).unwrap();
    let report = f
        .catalog
        .apply_legacy_preferences(&next.import_id, false)
        .unwrap();
    assert!(!report.storage_changed);
    assert_eq!(report.registered_archives, 1);
    let again = f.catalog.preview_legacy_preferences(&f.profile).unwrap();
    assert_eq!(again.favorites_existing, 1);
    assert!(
        f.catalog
            .apply_legacy_preferences(&again.import_id, true)
            .unwrap()
            .storage_changed
    );
}
