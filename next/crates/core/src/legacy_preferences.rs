use crate::{
    Catalog, CatalogError, IntakeSettings, archive, archive_delete, curation, curation_index,
    intake_catalog::{ArchivePlacement, LockedArchive, insert_archive, is_zip},
    intake_folder::review_folder,
    legacy_import::read_snapshot,
    mutation, paths, personal,
    retention::{set_storage_path, storage_path},
    transfer,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const PENDING: &str = "legacy_preferences_pending";
const RECEIPT: &str = "legacy_preferences_result:";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenceImportIssue {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenceImportPreview {
    pub import_id: String,
    pub artist_root: Option<PathBuf>,
    pub favorite_root: Option<PathBuf>,
    pub artists_to_add: usize,
    pub artists_existing: usize,
    pub favorites_to_add: usize,
    pub favorites_existing: usize,
    pub archives_to_register: usize,
    pub artist_names_to_add: Vec<String>,
    pub archive_paths_to_register: Vec<PathBuf>,
    pub current_storage: Option<String>,
    pub legacy_storage: Option<PathBuf>,
    pub storage_requires_replace: bool,
    pub issue_count: usize,
    pub issues: Vec<PreferenceImportIssue>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenceImportReport {
    pub imported_artists: usize,
    pub imported_favorites: usize,
    pub registered_archives: usize,
    pub storage_path: Option<String>,
    pub storage_changed: bool,
    pub issue_count: usize,
    pub issues: Vec<PreferenceImportIssue>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LegacyLocations {
    store_path: PathBuf,
    keep_path: PathBuf,
    favorite_artist_path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    id: String,
    profile: PathBuf,
    fingerprint: String,
}

struct Registration {
    path: PathBuf,
    root: PathBuf,
    collection: &'static str,
    archive: LockedArchive,
    manifest: archive::Manifest,
}

#[derive(Default)]
struct Import {
    preview: PreferenceImportPreview,
    stamps: BTreeMap<PathBuf, String>,
    artists: BTreeMap<String, String>,
    favorites: Vec<String>,
    compared_works: Vec<Vec<String>>,
    archives: Vec<Registration>,
}

fn invalid(message: impl Into<String>) -> CatalogError {
    CatalogError::InvalidInput(message.into())
}

fn setting(db: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT value FROM app_settings WHERE key=?", [key], |r| {
        r.get(0)
    })
    .optional()
}

fn save(db: &Connection, key: &str, value: &impl Serialize) -> Result<(), CatalogError> {
    db.execute(
        "INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, serde_json::to_string(value)?],
    )?;
    Ok(())
}

impl Import {
    fn issue(&mut self, path: &Path, reason: impl Into<String>) {
        self.preview.issue_count += 1;
        if self.preview.issues.len() < 200 {
            self.preview.issues.push(PreferenceImportIssue {
                path: path.to_string_lossy().into_owned(),
                reason: reason.into(),
            });
        }
    }

    fn root(&mut self, path: &Path, label: &str) -> Option<PathBuf> {
        if path.as_os_str().is_empty() {
            self.issue(Path::new(label), "기존 앱에 폴더가 설정되지 않았습니다.");
            return None;
        }
        match transfer::directory_stamp(path).and_then(|stamp| Ok((fs::canonicalize(path)?, stamp)))
        {
            Ok((real, stamp)) => {
                self.stamps.insert(real.clone(), stamp);
                Some(real)
            }
            Err(error) => {
                self.issue(path, format!("{label} 경로를 확인할 수 없습니다. {error}"));
                None
            }
        }
    }

    fn fingerprint(&self) -> Result<String, CatalogError> {
        let hashes = self
            .archives
            .iter()
            .map(|a| (&a.path, &a.manifest.sha))
            .collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&(
            &self.preview,
            &self.stamps,
            &self.artists,
            &self.favorites,
            &self.compared_works,
            hashes,
        ))?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }

    fn register(
        &mut self,
        db: &Connection,
        path: PathBuf,
        root: &Path,
        collection: &'static str,
    ) -> Result<(), CatalogError> {
        let inspected = LockedArchive::open(&path, root).and_then(|mut archive| {
            let manifest = archive.inspect(None)?;
            archive.check_current(&path, root)?;
            Ok((archive, manifest))
        });
        let (archive, manifest) = match inspected {
            Ok(verified) => verified,
            Err(error) => {
                self.issue(
                    &path,
                    format!("미등록 압축 파일을 확인할 수 없습니다. {error}"),
                );
                return Ok(());
            }
        };
        let duplicate: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE sha256=? AND file_state='available')",
            [&manifest.sha],
            |r| r.get(0),
        )?;
        if duplicate || self.archives.iter().any(|a| a.manifest.sha == manifest.sha) {
            self.issue(&path, "같은 압축 내용의 장서가 있어 연결을 확인해주세요.");
        } else {
            self.archives.push(Registration {
                path,
                root: root.to_owned(),
                collection,
                archive,
                manifest,
            });
        }
        Ok(())
    }
}

fn entries(dir: &Path) -> std::io::Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

fn archives(import: &mut Import, root: &Path) -> Result<Vec<PathBuf>, CatalogError> {
    let mut dirs = vec![root.to_owned()];
    let mut result = Vec::new();
    while let Some(dir) = dirs.pop() {
        let _held = match transfer::read_only_directories(&dir) {
            Ok(guard) => guard,
            Err(error) => {
                import.issue(&dir, error.to_string());
                continue;
            }
        };
        for entry in entries(&dir)? {
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if paths::is_archive(&entry.path()) {
                result.push(entry.path());
            } else if kind.is_symlink() {
                import.issue(&entry.path(), "선호 폴더 안의 링크는 경로를 확인해주세요.");
            }
        }
    }
    result.sort();
    Ok(result)
}

fn overlaps(first: &Path, second: &Path) -> bool {
    paths::key(first) == paths::key(second)
        || paths::inside(first, second)
        || paths::inside(second, first)
}

fn completed_moves(profile: &Path) -> Result<BTreeMap<String, Vec<String>>, CatalogError> {
    let source = read_snapshot(&profile.join("crawler.sqlite"))?;
    let exists: bool = source.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='managed_library_moves')",
        [], |r| r.get(0),
    )?;
    let mut moved = BTreeMap::<String, Vec<String>>::new();
    if exists {
        let mut statement = source.prepare(
            "SELECT source_path,target_path FROM managed_library_moves WHERE completed_at IS NOT NULL AND trim(completed_at)<>'' ORDER BY id",
        )?;
        for row in
            statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (from, to) = row?;
            moved
                .entry(paths::key(Path::new(&to)))
                .or_default()
                .push(paths::key(Path::new(&from)));
        }
    }
    Ok(moved)
}

struct Matching<'a> {
    db: &'a Connection,
    moves: BTreeMap<String, Vec<String>>,
    aliases: BTreeMap<String, (String, String)>,
    existing_favorites: BTreeSet<String>,
    counted_favorites: BTreeSet<String>,
}

impl Matching<'_> {
    fn file(
        &mut self,
        import: &mut Import,
        path: PathBuf,
        root: &Path,
        artist: Option<&str>,
    ) -> Result<(), CatalogError> {
        let key = paths::key(&path);
        let stamp = match paths::checked_path(root, &path).and_then(|real| {
            if paths::key(&real) != key {
                return Err(invalid("압축 파일을 가리키는 링크는 가져올 수 없습니다."));
            }
            paths::identity(&path)
        }) {
            Ok(identity) => identity.stamp,
            Err(error) => {
                import.issue(&path, format!("파일 경로를 확인할 수 없습니다. {error}"));
                return Ok(());
            }
        };
        import.stamps.insert(path.clone(), stamp.clone());
        let row: Option<(String, String, String, Option<String>)> = self.db.query_row(
            "SELECT f.id,e.work_id,f.file_state,f.native_stamp FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.path_key=?",
            [&key], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).optional()?;
        if archive_delete::reserved_path(self.db, &key)? {
            import.issue(&path, "삭제 기록에 연결된 경로입니다.");
        } else if let Some((id, work, state, expected)) = row {
            if state != "available" || expected.as_deref() != Some(stamp.as_str()) {
                import.issue(&path, "기존 장서의 파일 신원과 달라 연결을 확인해주세요.");
            } else if let Some(artist) = artist {
                self.check_artist(import, &path, &id, artist)?;
            } else {
                self.favorite(import, &id, work)?;
            }
        } else if self.has_conflicting_move(&key)? {
            import.issue(&path, "기존 앱의 완료된 이동 기록이 다른 장서 경로에 연결돼 있습니다. 장서 가져오기에서 연결을 확인해주세요.");
        } else if is_zip(&path) {
            import.register(
                self.db,
                path,
                root,
                if artist.is_some() {
                    "favorite-artist"
                } else {
                    "favorite"
                },
            )?;
        } else {
            import.issue(
                &path,
                "미등록 파일은 ZIP 또는 CBZ만 검증해 등록할 수 있습니다.",
            );
        }
        Ok(())
    }

    fn has_conflicting_move(&self, key: &str) -> Result<bool, CatalogError> {
        let mut visited = BTreeSet::from([key]);
        let mut pending = vec![key];
        while let Some(target) = pending.pop() {
            for source in self.moves.get(target).into_iter().flatten() {
                if !visited.insert(source.as_str()) {
                    continue;
                }
                let linked: bool = self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?1 UNION ALL SELECT 1 FROM legacy_bindings WHERE path_key=?1)",
                    [source], |r| r.get(0),
                )?;
                if linked {
                    return Ok(true);
                }
                pending.push(source);
            }
        }
        Ok(false)
    }

    fn check_artist(
        &self,
        import: &mut Import,
        path: &Path,
        id: &str,
        folder_key: &str,
    ) -> Result<(), CatalogError> {
        let mut names = curation_index::artist_names(self.db, id)?
            .into_iter()
            .filter_map(|name| personal::artist_name(&name).ok())
            .peekable();
        if names.peek().is_none() {
            return Ok(());
        }
        for name in names {
            if curation::alias(&name, &self.aliases)?.0 == folder_key {
                return Ok(());
            }
        }
        import.issue(
            path,
            "기존 장서의 작가 정보와 작가 폴더명이 일치하지 않습니다.",
        );
        Ok(())
    }

    fn favorite(
        &mut self,
        import: &mut Import,
        id: &str,
        work: String,
    ) -> Result<(), CatalogError> {
        let works = self
            .db
            .prepare(&format!("{} ORDER BY e.work_id", personal::WORKS))?
            .query_map([id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if !works.iter().any(|w| self.counted_favorites.contains(w)) {
            if works.iter().any(|w| self.existing_favorites.contains(w)) {
                import.preview.favorites_existing += 1;
            } else {
                import.favorites.push(work);
            }
        }
        self.counted_favorites.extend(works.iter().cloned());
        import.compared_works.push(works);
        Ok(())
    }
}

fn inspect(db: &Connection, profile: &Path, id: String) -> Result<Import, CatalogError> {
    let config: LegacyLocations =
        serde_json::from_slice(&fs::read(profile.join("settings.json"))?)?;
    let mut import = Import::default();
    import.preview.import_id = id;
    let favorite = import.root(&config.keep_path, "Favorite");
    let artists = import.root(&config.favorite_artist_path, "Favorite Artist");
    if let (Some(favorite), Some(artists)) = (&favorite, &artists)
        && overlaps(favorite, artists)
    {
        return Err(invalid(
            "Favorite과 Favorite Artist가 겹칩니다. 기존 앱에서 두 경로를 확인해주세요.",
        ));
    }
    let mut storage = import.root(&config.store_path, "기본 저장소");
    if let Some(raw) = setting(db, "intake")? {
        let intake: IntakeSettings = serde_json::from_str(&raw)?;
        let review = review_folder(Path::new(&intake.download_root));
        if storage.as_ref().is_some_and(|path| {
            paths::key(&review) == paths::key(path) || paths::inside(&review, path)
        }) {
            import.issue(
                &config.store_path,
                "신작 검토 폴더는 관리 저장소로 가져올 수 없습니다.",
            );
            storage = None;
        }
    }
    import.preview.current_storage = storage_path(db)?;
    import.preview.storage_requires_replace = storage.as_ref().is_some_and(|candidate| {
        import
            .preview
            .current_storage
            .as_deref()
            .is_some_and(|current| paths::key(Path::new(current)) != paths::key(candidate))
    });

    let mut matching = Matching {
        db,
        moves: completed_moves(profile)?,
        aliases: curation_index::aliases(db)?,
        existing_favorites: db
            .prepare("SELECT work_id FROM work_favorites")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?,
        counted_favorites: BTreeSet::new(),
    };
    if let Some(root) = &favorite {
        for path in archives(&mut import, root)? {
            matching.file(&mut import, path, root, None)?;
        }
    }
    if let Some(root) = &artists {
        let existing = personal::follows(db)?;
        let _held = transfer::read_only_directories(root).map_err(|e| invalid(e.to_string()))?;
        let mut seen = BTreeSet::new();
        for entry in entries(root)? {
            let path = entry.path();
            if !entry.file_type()?.is_dir() {
                if paths::is_archive(&path) || entry.file_type()?.is_symlink() {
                    import.issue(&path, "Favorite Artist의 1단계 작가 폴더를 확인해주세요.");
                }
                continue;
            }
            let Some(path) = import.root(&path, "작가 폴더") else {
                continue;
            };
            let name = match personal::artist_name(&entry.file_name().to_string_lossy()) {
                Ok(name) => name,
                Err(error) => {
                    import.issue(&path, error.to_string());
                    continue;
                }
            };
            let (key, _) = curation::alias(&name, &matching.aliases)?;
            if seen.insert(key.clone()) {
                if existing.contains_key(&key) {
                    import.preview.artists_existing += 1;
                } else {
                    import.artists.insert(key.clone(), name);
                }
            }
            for file in archives(&mut import, &path)? {
                matching.file(&mut import, file, root, Some(&key))?;
            }
        }
    }
    import.preview.favorite_root = favorite;
    import.preview.artist_root = artists;
    import.preview.legacy_storage = storage;
    import.preview.artists_to_add = import.artists.len();
    import.preview.artist_names_to_add = import
        .artists
        .iter()
        .map(|(key, name)| {
            if crate::normalize(name) == *key {
                Ok(name.clone())
            } else {
                Ok(curation::alias(name, &matching.aliases)?.1)
            }
        })
        .collect::<Result<_, CatalogError>>()?;
    import.preview.archives_to_register = import.archives.len();
    import.preview.archive_paths_to_register =
        import.archives.iter().map(|a| a.path.clone()).collect();
    import.preview.favorites_to_add = import.favorites.len()
        + import
            .archives
            .iter()
            .filter(|a| a.collection == "favorite")
            .count();
    Ok(import)
}

impl Catalog {
    pub fn preview_legacy_preferences(
        &self,
        profile: &Path,
    ) -> Result<PreferenceImportPreview, CatalogError> {
        if !profile.is_absolute() {
            return Err(CatalogError::InvalidPath);
        }
        let profile = fs::canonicalize(profile)?;
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| {
            r.get::<_, String>(0)
        })?;
        let import = inspect(&tx, &profile, id.clone())?;
        save(
            &tx,
            PENDING,
            &Pending {
                id,
                profile,
                fingerprint: import.fingerprint()?,
            },
        )?;
        tx.commit()?;
        Ok(import.preview)
    }

    pub fn apply_legacy_preferences(
        &self,
        id: &str,
        replace_storage: bool,
    ) -> Result<PreferenceImportReport, CatalogError> {
        if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalid("선호 가져오기 번호를 확인해주세요."));
        }
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let receipt = format!("{RECEIPT}{id}");
        if let Some(report) = setting(&tx, &receipt)? {
            return Ok(serde_json::from_str(&report)?);
        }
        let pending: Pending = serde_json::from_str(
            &setting(&tx, PENDING)?
                .ok_or_else(|| invalid("선호·보관 경로를 먼저 미리보기해주세요."))?,
        )?;
        let stale = || {
            invalid("미리보기 이후 선호 파일 또는 관리 경로가 바뀌었습니다. 다시 미리보기해주세요.")
        };
        if pending.id != id {
            return Err(stale());
        }
        let import = inspect(&tx, &pending.profile, id.to_owned())?;
        if import.fingerprint()? != pending.fingerprint {
            return Err(stale());
        }
        let storage_guard = if let Some(path) = &import.preview.legacy_storage
            && (import.preview.current_storage.is_none()
                || (import.preview.storage_requires_replace && replace_storage))
        {
            let held = transfer::directories(path, false).map_err(|e| invalid(e.to_string()))?;
            if Some(&transfer::directory_stamp(path).map_err(|e| invalid(e.to_string()))?)
                != import.stamps.get(path)
            {
                return Err(stale());
            }
            set_storage_path(&tx, path).map_err(|e| invalid(e.to_string()))?;
            Some(held)
        } else {
            None
        };
        let storage_changed = storage_guard.is_some();
        for name in import.artists.values() {
            tx.execute(
                "INSERT OR IGNORE INTO followed_artists(artist_key,name) VALUES(?,?)",
                params![crate::normalize(name), name],
            )?;
        }
        for work in &import.favorites {
            tx.execute("INSERT OR IGNORE INTO work_favorites VALUES(?)", [work])?;
        }
        for file in &import.archives {
            file.archive.check_current(&file.path, &file.root)?;
            let title = file
                .path
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or(CatalogError::InvalidPath)?;
            let work = insert_archive(
                &tx,
                ArchivePlacement {
                    path: &file.path,
                    root: &file.root,
                    collection: file.collection,
                },
                &file.archive.identity,
                &file.manifest,
                title,
                None,
            )?;
            if file.collection == "favorite" {
                tx.execute("INSERT INTO work_favorites VALUES(?)", [&work])?;
            }
        }
        let report = PreferenceImportReport {
            imported_artists: import.preview.artists_to_add,
            imported_favorites: import.preview.favorites_to_add,
            registered_archives: import.preview.archives_to_register,
            storage_path: storage_path(&tx)?,
            storage_changed,
            issue_count: import.preview.issue_count,
            issues: import.preview.issues,
        };
        if report.registered_archives > 0 {
            curation_index::bump(&tx)?;
        } else if report.imported_artists + report.imported_favorites > 0 || storage_changed {
            curation_index::bump_without_metadata_change(&tx)?;
        }
        save(&tx, &receipt, &report)?;
        tx.execute("DELETE FROM app_settings WHERE key=?", [PENDING])?;
        tx.commit()?;
        drop(storage_guard);
        Ok(report)
    }
}
