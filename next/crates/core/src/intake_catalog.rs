use crate::intake_http::invalid;
use crate::{Catalog, CatalogError, archive, archive_artist, mutation, normalize, paths, transfer};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub(super) struct ArchiveSource {
    pub gid: String,
    pub token: String,
    pub url: String,
    pub title: String,
    pub metadata: Value,
}

impl ArchiveSource {
    pub fn expected_pages(&self) -> Option<u32> {
        self.metadata["filecount"].as_str()?.parse().ok()
    }
}

pub(super) fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("cbz"))
}

pub(super) struct LockedArchive {
    _directories: transfer::Directories,
    file: File,
    real: PathBuf,
    pub identity: paths::FileIdentity,
}

impl LockedArchive {
    pub fn open(path: &Path, root: &Path) -> Result<Self, CatalogError> {
        if !is_zip(path) {
            return Err(invalid("ZIP/CBZ 압축 파일만 연결할 수 있습니다."));
        }
        let directories =
            transfer::read_only_directories(path.parent().ok_or(CatalogError::InvalidPath)?)
                .map_err(invalid)?;
        let real = paths::checked_path(root, path)?;
        let file = transfer::locked_file(path, false).map_err(invalid)?;
        let identity = paths::identity(path)?;
        Ok(Self {
            _directories: directories,
            file,
            real,
            identity,
        })
    }

    pub fn inspect(&mut self, expected: Option<u32>) -> Result<archive::Manifest, CatalogError> {
        archive::inspect(&mut self.file, expected).map_err(invalid)
    }

    pub fn check_current(&self, path: &Path, root: &Path) -> Result<(), CatalogError> {
        if paths::identity(path)?.stamp != self.identity.stamp
            || paths::checked_path(root, path)? != self.real
        {
            return Err(invalid("검사 중 압축 파일이 변경되었습니다."));
        }
        Ok(())
    }
}

pub(super) fn download_queue_complete(tx: &Transaction<'_>) -> Result<bool, CatalogError> {
    Ok(tx.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM visible_intake_items
         WHERE state NOT IN ('ready','excluded','existing'))",
        [],
        |row| row.get(0),
    )?)
}

impl Catalog {
    /// Returns true only for the registration that completes the download queue.
    pub(crate) fn register_intake_archive(
        &self,
        key: &str,
        path: &Path,
        root: &Path,
    ) -> Result<bool, CatalogError> {
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let (gid,token,url,title,raw,state,existing):(String,String,String,String,String,String,Option<String>)=db.query_row("SELECT gid,token,url,title,metadata_json,state,file_id FROM visible_intake_items WHERE source_key=?",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?))).optional()?.ok_or_else(|| invalid("수집 목록에 있는 작품만 파일을 연결할 수 있습니다."))?;
        if crate::archive_trash::is_quarantine_path(path)
            || crate::archive_delete::reserved_path(&db, &paths::key(path))?
        {
            return Err(invalid(
                "삭제 기록이 있는 경로에 파일을 자동 등록할 수 없습니다.",
            ));
        }
        let mut archive = LockedArchive::open(path, root)?;
        if state == "ready" {
            return existing
                .map(|_| false)
                .ok_or_else(|| invalid("등록된 파일 연결이 없습니다."));
        }
        if ![
            "submitting",
            "unknown",
            "sent",
            "downloading",
            "engine_failed",
            "output_needed",
        ]
        .contains(&state.as_str())
        {
            return Err(invalid("외부 다운로드에 연결된 항목만 등록할 수 있습니다."));
        }
        let source = ArchiveSource {
            gid,
            token,
            url,
            title,
            metadata: serde_json::from_str(&raw)?,
        };
        let expected = source
            .expected_pages()
            .ok_or_else(|| invalid("원천 페이지 수를 확인할 수 없습니다."))?;
        let manifest = archive.inspect(Some(expected))?;
        archive.check_current(path, root)?;
        let tx = db.transaction()?;
        let prior: Option<(String, String)> = tx
            .query_row(
                "SELECT id,edition_id FROM files WHERE path_key=?",
                [paths::key(path)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let edition = prior.as_ref().map(|(_, edition)| edition.as_str());
        let conflict:bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM source_galleries WHERE provider='e-hentai' AND native_id=?1 AND token IS NOT ?2)
             OR EXISTS(SELECT 1 FROM edition_sources WHERE provider='e-hentai' AND native_id=?1 AND edition_id IS NOT ?3)",
            params![source.gid, source.token, edition], |r|r.get(0))?;
        if conflict {
            return Err(invalid(
                "같은 출처의 장서가 이미 있어 자동 등록을 보류했습니다.",
            ));
        }
        let id = match prior {
            Some((id, edition)) if state == "output_needed" => {
                connect_registered_output(&tx, key, &id, &edition, &source, &archive, &manifest)?;
                id
            }
            Some(_) => {
                return Err(invalid(
                    "이미 다른 장서 항목이 사용하는 경로입니다. 자동 병합하지 않았습니다.",
                ));
            }
            None => insert_archive(
                &tx,
                ArchivePlacement {
                    path,
                    root,
                    collection: "new",
                },
                &archive.identity,
                &manifest,
                &source.title,
                Some(&source),
            )?,
        };
        tx.execute(
            "UPDATE intake_items SET state='ready',reason=NULL,file_id=? WHERE source_key=?",
            params![id, key],
        )?;
        tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
        let queue_complete = download_queue_complete(&tx)?;
        tx.commit()?;
        Ok(queue_complete)
    }
}

fn connect_registered_output(
    tx: &Transaction<'_>,
    key: &str,
    id: &str,
    edition: &str,
    source: &ArchiveSource,
    archive: &LockedArchive,
    manifest: &archive::Manifest,
) -> Result<(), CatalogError> {
    let verified: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND collection='new'
             AND file_state='available' AND native_stamp=?2 AND sha256=?3)
         AND NOT EXISTS(SELECT 1 FROM intake_items WHERE file_id=?1 AND source_key<>?4)",
        params![id, archive.identity.stamp, manifest.sha, key],
        |row| row.get(0),
    )?;
    if !verified {
        return Err(invalid(
            "기존 장서의 파일 상태나 연결 정보가 달라 자동 연결을 보류했습니다.",
        ));
    }

    let (known, same): (i64, bool) = tx.query_row(
        "SELECT count(*),coalesce(max(provider='e-hentai' AND native_id=?2),0)
         FROM edition_sources WHERE edition_id=?1",
        params![edition, source.gid],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if same {
        return Ok(());
    }
    if known != 0 {
        return Err(invalid(
            "기존 신작 파일에 다른 출처가 연결되어 있어 자동 연결을 보류했습니다.",
        ));
    }

    let extra = store_archive_source(tx, edition, source)?;
    fill_missing_artists(tx, edition, &archive.real, Some(source))?;
    tx.execute(
        "UPDATE search_documents SET text=text||char(10)||?2 WHERE file_id=?1",
        params![id, normalize(&extra.join("\n"))],
    )?;
    Ok(())
}

pub(super) struct ArchivePlacement<'a> {
    pub path: &'a Path,
    pub root: &'a Path,
    pub collection: &'static str,
}

pub(super) fn insert_archive(
    tx: &Transaction<'_>,
    ArchivePlacement {
        path,
        root,
        collection,
    }: ArchivePlacement<'_>,
    identity: &paths::FileIdentity,
    manifest: &archive::Manifest,
    title: &str,
    source: Option<&ArchiveSource>,
) -> Result<String, CatalogError> {
    let id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    tx.execute(
        "INSERT INTO works(id,display_title,sort_title) VALUES(?,?,?)",
        params![id, title, normalize(title)],
    )?;
    tx.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [&id])?;
    tx.execute("INSERT INTO files(id,edition_id,current_path,path_key,original_path,sha256,verification_state,root_path,file_size,modified_ns,collection,retained,file_state,native_stamp) VALUES(?1,?1,?2,?3,?2,?4,'verified',?5,?6,?7,?8,0,'available',?9)",params![id,path.to_string_lossy(),paths::key(path),manifest.sha,root.to_string_lossy(),identity.size,identity.modified,collection,identity.stamp])?;
    archive::store(tx, &id, &identity.stamp, manifest)?;
    let mut terms = vec![title.to_owned()];
    if let Some(source) = source {
        terms.extend(store_archive_source(tx, &id, source)?);
    }
    if collection == "new" {
        fill_missing_artists(tx, &id, path, source)?;
    }
    tx.execute(
        "INSERT INTO search_documents(file_id,text) VALUES(?,?)",
        params![id, normalize(&terms.join("\n"))],
    )?;
    Ok(id)
}

fn fill_missing_artists(
    tx: &Transaction<'_>,
    edition: &str,
    path: &Path,
    source: Option<&ArchiveSource>,
) -> Result<(), CatalogError> {
    let already_set: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM edition_artists WHERE edition_id=?1)
            OR EXISTS(SELECT 1 FROM edition_artist_overrides WHERE edition_id=?1)",
        [edition],
        |row| row.get(0),
    )?;
    if already_set {
        return Ok(());
    }
    let titles = source
        .map(|source| {
            [
                source.metadata["title"].as_str().unwrap_or(&source.title),
                source.metadata["title_jpn"].as_str().unwrap_or_default(),
            ]
        })
        .unwrap_or_default();
    if let Some(candidate) = archive_artist::suggest(path, titles) {
        for name in candidate.names {
            tx.execute(
                "INSERT OR IGNORE INTO edition_artists(edition_id,name,inferred_from) VALUES(?,?,?)",
                params![edition, name, candidate.source],
            )?;
        }
    }
    Ok(())
}

fn store_archive_source(
    tx: &Transaction<'_>,
    edition: &str,
    ArchiveSource {
        gid,
        token,
        url,
        metadata: meta,
        ..
    }: &ArchiveSource,
) -> Result<Vec<String>, CatalogError> {
    let original = meta["title"].as_str();
    let japanese = meta["title_jpn"].as_str();
    let mut normalized = meta.clone();
    normalized["sourceKind"] = json!("ehentai-api");
    normalized["galleryId"] = json!(gid);
    normalized["titleJapanese"] = json!(japanese);
    normalized["sourceUrl"] = json!(url);
    tx.execute("INSERT INTO source_galleries(provider,native_id,token,original_title,japanese_title,metadata_json) VALUES('e-hentai',?,?,?,?,?) ON CONFLICT(provider,native_id) DO NOTHING",params![gid,token,original,japanese,serde_json::to_string(&normalized)?])?;
    tx.execute("INSERT INTO edition_sources(edition_id,provider,native_id,origin) VALUES(?,'e-hentai',?,'intake')",params![edition,gid])?;
    let mut terms = vec![
        original.unwrap_or_default().into(),
        japanese.unwrap_or_default().into(),
    ];
    let mut artists = Vec::new();
    if let Some(tags) = meta["tags"].as_array() {
        for tag in tags.iter().filter_map(Value::as_str) {
            let (ns, v) = tag.split_once(':').unwrap_or(("other", tag));
            tx.execute(
                "INSERT OR IGNORE INTO edition_tags VALUES(?,?,?)",
                params![edition, ns, v],
            )?;
            if ns == "artist" && archive_artist::has_collected_name(v) {
                artists.push(v);
            }
            if ns == "language" {
                tx.execute(
                    "UPDATE editions SET language=? WHERE id=?",
                    params![v, edition],
                )?;
            }
            terms.push(tag.into());
        }
    }
    if !artists.is_empty() {
        tx.execute(
            "DELETE FROM edition_artists WHERE edition_id=? AND inferred_from IS NOT NULL",
            [edition],
        )?;
        for name in artists {
            tx.execute(
                "INSERT OR IGNORE INTO edition_artists(edition_id,name) VALUES(?,?)",
                params![edition, name],
            )?;
        }
    }
    Ok(terms)
}
