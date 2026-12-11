use crate::intake::{legacy_crawler_snapshot, source};
use crate::intake_catalog::{
    ArchivePlacement, ArchiveSource, LockedArchive, download_queue_complete, insert_archive, is_zip,
};
use crate::intake_http::invalid;
use crate::reading_queue::review_file_present;
use crate::{CatalogError, Intake, mutation, paths, transfer};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct ReviewFolderSync {
    pub registered: usize,
    pub unverified: usize,
    pub download_queue_completed: bool,
}

#[derive(serde::Serialize)]
pub struct ReviewFolderProgress {
    pub completed: usize,
    pub total: usize,
}

pub(crate) fn review_folder(root: &Path) -> PathBuf {
    if root
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("new"))
    {
        root.to_owned()
    } else {
        root.join("new")
    }
}

pub(super) fn archive_paths(root: &Path) -> Result<Vec<PathBuf>, CatalogError> {
    let mut directories = vec![root.to_owned()];
    let mut archives = Vec::new();
    while let Some(dir) = directories.pop() {
        let _guard = match transfer::read_only_directories(&dir) {
            Ok(guard) => guard,
            Err(error) if dir == root => return Err(invalid(error)),
            Err(_) => continue,
        };
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if crate::archive_trash::is_quarantine_path(&path) {
                continue;
            }
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() && is_zip(&path) {
                archives.push(path);
            }
        }
    }
    archives.sort();
    Ok(archives)
}

pub(super) fn gallery_suffix(stem: &str) -> Option<(&str, &str)> {
    let (title, gid) = stem.strip_suffix(')')?.rsplit_once('(')?;
    (gid.len() >= 4 && gid.bytes().all(|b| b.is_ascii_digit())).then_some((title.trim_end(), gid))
}

fn intake_source(db: &Connection, gid: &str) -> Result<Option<ArchiveSource>, CatalogError> {
    let mut stmt =
        db.prepare("SELECT token,url,title,metadata_json FROM intake_items WHERE gid=? LIMIT 2")?;
    let mut rows = stmt.query([gid])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let (token, url, title, raw): (String, String, String, String) =
        (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
    if rows.next()?.is_some() || !source(&url).is_ok_and(|s| s.0 == gid && s.1 == token) {
        return Ok(None);
    }
    Ok(Some(ArchiveSource {
        gid: gid.into(),
        token,
        url,
        title,
        metadata: serde_json::from_str(&raw)?,
    }))
}

fn legacy_source(db: &Connection, gid: &str) -> Result<Option<ArchiveSource>, CatalogError> {
    let row = db
        .query_row(
            "SELECT c.link,m.token,m.title,m.title_japanese,m.file_count,m.category,
                m.parent_gallery_id,m.parent_token,m.current_gallery_id,m.current_token,
                m.first_gallery_id,m.first_token
         FROM crawl_items c JOIN crawl_item_metadata m ON m.gallery_id=c.code
         WHERE c.code=? AND m.source_kind='ehentai-api' AND m.file_count>0",
            [gid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    json!({
                        "title_jpn": r.get::<_, Option<String>>(3)?,
                        "filecount": r.get::<_, i64>(4)?.to_string(),
                        "category": r.get::<_, String>(5)?,
                        "parent_gid": r.get::<_, Option<String>>(6)?,
                        "parent_token": r.get::<_, Option<String>>(7)?,
                        "current_gid": r.get::<_, Option<String>>(8)?,
                        "current_token": r.get::<_, Option<String>>(9)?,
                        "first_gid": r.get::<_, Option<String>>(10)?,
                        "first_token": r.get::<_, Option<String>>(11)?,
                    }),
                ))
            },
        )
        .optional()?;
    let Some((link, token, title, mut metadata)) = row else {
        return Ok(None);
    };
    let Ok((link_gid, link_token, url)) = source(&link) else {
        return Ok(None);
    };
    if link_gid != gid || link_token != token {
        return Ok(None);
    }
    let tags = db.prepare(
        "SELECT namespace || ':' || value FROM crawl_item_tags WHERE gallery_id=? ORDER BY position",
    )?.query_map([gid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    metadata["title"] = json!(&title);
    metadata["tags"] = json!(tags);
    Ok(Some(ArchiveSource {
        gid: gid.into(),
        token,
        url,
        title,
        metadata,
    }))
}

fn legacy_snapshot(profile: &Path, folder: &Path) -> Option<(Connection, tempfile::TempDir)> {
    let settings: Value =
        serde_json::from_slice(&fs::read(profile.join("settings.json")).ok()?).ok()?;
    let old_root = fs::canonicalize(settings["storePath"].as_str()?).ok()?;
    if paths::key(&review_folder(&old_root)) != paths::key(folder) {
        return None;
    }
    let snapshot = legacy_crawler_snapshot(profile).ok()?;
    let db = Connection::open_with_flags(
        snapshot.path().join("crawler.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    Some((db, snapshot))
}

pub(super) fn resolve_folder_source(
    db: &Connection,
    title: &str,
    folder: &Path,
    legacy_profile: Option<&Path>,
    legacy: &mut Option<Option<(Connection, tempfile::TempDir)>>,
) -> Result<Option<ArchiveSource>, CatalogError> {
    let Some((_, gid)) = gallery_suffix(title) else {
        return Ok(None);
    };
    let mut source = intake_source(db, gid)?;
    if source.is_none() {
        let snapshot = legacy.get_or_insert_with(|| {
            legacy_profile.and_then(|profile| legacy_snapshot(profile, folder))
        });
        if let Some((old, _)) = snapshot {
            source = legacy_source(old, gid).ok().flatten();
        }
    }
    Ok(source.filter(|s| s.expected_pages().is_some()))
}
pub(super) fn connect_folder_source(
    db: &Connection,
    id: &str,
    s: &ArchiveSource,
) -> Result<bool, CatalogError> {
    let pending=db.query_row("SELECT EXISTS(SELECT 1 FROM visible_intake_items WHERE gid=? AND token=? AND file_id IS NULL AND state IN ('submitting','unknown','sent','downloading','engine_failed','output_needed'))",params![s.gid,s.token],|r|r.get(0))?;
    db.execute("UPDATE intake_items SET state='ready',reason=NULL,file_id=? WHERE gid=? AND token=? AND file_id IS NULL AND state NOT IN ('conflict','existing') AND source_key IN (SELECT source_key FROM visible_intake_items)",params![id,s.gid,s.token])?;
    Ok(pending)
}
fn path_registered(db: &Connection, key: &str) -> Result<bool, CatalogError> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=?)",
        [key],
        |r| r.get(0),
    )? || crate::archive_delete::reserved_path(db, key)?)
}

impl Intake {
    pub fn sync_review_folder(
        &self,
        legacy_profile: Option<&Path>,
    ) -> Result<ReviewFolderSync, CatalogError> {
        self.sync_review_folder_with_progress(legacy_profile, |_| {})
    }

    pub fn sync_review_folder_with_progress(
        &self,
        legacy_profile: Option<&Path>,
        mut on_progress: impl FnMut(ReviewFolderProgress),
    ) -> Result<ReviewFolderSync, CatalogError> {
        let mut report = ReviewFolderSync::default();
        let settings = self.settings()?;
        let root = Path::new(&settings.download_root);
        if !root.is_absolute() {
            return Ok(report);
        }
        let folder = review_folder(root);
        if !folder.try_exists()? {
            return Ok(report);
        }
        let db = self.catalog.database.read()?;
        let mut candidates = Vec::new();
        for path in archive_paths(&folder)? {
            if !path_registered(&db, &paths::key(&path))? {
                candidates.push(path);
            }
        }
        if candidates.is_empty() {
            return Ok(report);
        }
        let imported: Option<String> = db.query_row(
            "SELECT profile_dir FROM legacy_imports WHERE state='completed' ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        ).optional()?;
        let legacy_profile = imported.as_deref().map(Path::new).or(legacy_profile);
        let mut legacy = None;
        let total = candidates.len();
        for (completed, path) in candidates.into_iter().enumerate() {
            on_progress(ReviewFolderProgress { completed, total });
            let Some(title) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty())
            else {
                report.unverified += 1;
                continue;
            };
            let mut source =
                resolve_folder_source(&db, title, &folder, legacy_profile, &mut legacy)?;
            let expected = source.as_ref().and_then(ArchiveSource::expected_pages);
            let inspected = LockedArchive::open(&path, &folder).and_then(|mut archive| {
                let manifest = archive.inspect(expected)?;
                Ok((archive, manifest))
            });
            let Ok((archive, manifest)) = inspected else {
                report.unverified += 1;
                continue;
            };

            let _lock = mutation::lock(&self.catalog.database)?;
            if self.settings()?.download_root != settings.download_root {
                return Err(invalid(
                    "다운로드 폴더가 변경되었습니다. 신작 목록을 다시 불러와주세요.",
                ));
            }
            if archive.check_current(&path, &folder).is_err() {
                report.unverified += 1;
                continue;
            }
            let mut write = self.catalog.database.write()?;
            let tx = write.transaction()?;
            if path_registered(&tx, &paths::key(&path))? {
                continue;
            }
            let identical = tx
                .prepare(
                    "SELECT current_path FROM files WHERE sha256=? AND file_state='available'",
                )?
                .query_map([&manifest.sha], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if identical.iter().any(|p| review_file_present(p)) {
                continue;
            }
            if let Some(s) = &source {
                let conflict: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM source_galleries WHERE provider='e-hentai' AND native_id=? AND token IS NOT ?)",
                    params![s.gid, s.token],
                    |r| r.get(0),
                )?;
                if conflict {
                    source = None;
                }
            }
            let title = source.as_ref().map_or(title, |s| s.title.as_str());
            let id = insert_archive(
                &tx,
                ArchivePlacement {
                    path: &path,
                    root: &folder,
                    collection: "new",
                },
                &archive.identity,
                &manifest,
                title,
                source.as_ref(),
            )?;
            let download_registered = match source.as_ref() {
                Some(s) => connect_folder_source(&tx, &id, s)?,
                None => false,
            };
            tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
            let queue_completed = download_registered && download_queue_complete(&tx)?;
            tx.commit()?;
            report.registered += 1;
            report.download_queue_completed |= queue_completed;
        }
        on_progress(ReviewFolderProgress {
            completed: total,
            total,
        });
        Ok(report)
    }
}
