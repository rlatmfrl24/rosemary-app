use crate::intake_http::{Http, Transport, invalid};
use crate::legacy_import::hash;
use crate::{Catalog, CatalogError, mutation, normalize};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    path::Path,
};

const LISTING: &str = "https://e-hentai.org/?f_search=korean&f_srdd=3";
const API: &str = "https://api.e-hentai.org/api.php";
const MISSING_ANCHOR: &str = "기준 작품이 최신 목록에 없습니다. 수집 설정에서 목록에 남아 있는 이전 작품을 기준으로 지정해주세요.";
const EXPIRED_RUN_IDS: &str = "SELECT id FROM intake_run_bounds
    WHERE (length(next_gid), next_gid) < (length(stop_gid), stop_gid)";
const DOWNLOAD_SOUND_KEY: &str = "download_completion_sound";
const DOWNLOAD_SOUND_OPTIONS_KEY: &str = "download_completion_sound_options";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadSound {
    System,
    Bell,
    Chime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DownloadSoundOptions {
    pub sound: DownloadSound,
    pub volume: u8,
}

impl Default for DownloadSoundOptions {
    fn default() -> Self {
        Self {
            sound: DownloadSound::System,
            volume: 100,
        }
    }
}

impl DownloadSoundOptions {
    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.volume > 100 {
            return Err(invalid("알림음 볼륨은 0~100%로 지정해주세요."));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IntakeSettings {
    pub cursor_url: String,
    pub download_root: String,
    #[serde(default)]
    pub downloader_dir: String,
    pub preferred: Vec<String>,
    pub excluded: Vec<String>,
    pub auto_start: bool,
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "section",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum IntakeSettingsUpdate {
    Paths {
        download_root: String,
        downloader_dir: String,
    },
    Conditions {
        cursor_url: Option<String>,
        preferred: Vec<String>,
        excluded: Vec<String>,
        auto_start: bool,
    },
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakeRun {
    pub id: String,
    pub state: String,
    pub stop_url: String,
    pub head_url: Option<String>,
    pub next_cursor: Option<String>,
    pub pages: i64,
    pub error: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakeItem {
    pub source_key: String,
    pub gid: String,
    pub url: String,
    pub title: String,
    pub state: String,
    pub reason: Option<String>,
    pub priority: i64,
    pub file_id: Option<String>,
    pub download_percent: Option<u8>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntakeList {
    #[default]
    RecentDownloads,
    RecentExcluded,
    HistoryDownloads,
    HistoryExcluded,
}

impl IntakeList {
    fn is_recent(self) -> bool {
        matches!(self, Self::RecentDownloads | Self::RecentExcluded)
    }

    fn is_excluded(self) -> bool {
        matches!(self, Self::RecentExcluded | Self::HistoryExcluded)
    }
}

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakeListCounts {
    pub recent_downloads: i64,
    pub recent_excluded: i64,
    pub history_downloads: i64,
    pub history_excluded: i64,
}

impl IntakeListCounts {
    fn listed(&self, list: IntakeList) -> i64 {
        match list {
            IntakeList::RecentDownloads => self.recent_downloads,
            IntakeList::RecentExcluded => self.recent_excluded,
            IntakeList::HistoryDownloads => self.history_downloads,
            IntakeList::HistoryExcluded => self.history_excluded,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntakeStatus {
    pub settings: IntakeSettings,
    pub configured: bool,
    pub run: Option<IntakeRun>,
    pub resume_phase: Option<&'static str>,
    pub items: Vec<IntakeItem>,
    pub list: Option<IntakeList>,
    pub counts: IntakeListCounts,
    pub total: i64,
    pub pending: i64,
    pub waiting: i64,
    pub active_downloads: i64,
    pub awaiting_receipt: bool,
    pub output_needed: i64,
    pub ready: i64,
    pub catalog_revision: i64,
    pub offset: u32,
}
pub struct Intake {
    pub(super) catalog: Catalog,
    stop_check: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    list: Option<IntakeList>,
}

pub(super) fn source(value: &str) -> Result<(String, String, String), CatalogError> {
    let u = url::Url::parse(value).map_err(invalid)?;
    if u.scheme() != "https"
        || u.host_str() != Some("e-hentai.org")
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err(invalid("E-Hentai 작품 URL을 입력해주세요."));
    }
    let p = u
        .path()
        .trim_end_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    if p.len() != 4
        || p[1] != "g"
        || p[2].parse::<u64>().ok().is_none_or(|n| n == 0)
        || p[2].starts_with('0')
        || p[3].len() != 10
        || !p[3].bytes().all(|x| x.is_ascii_hexdigit())
    {
        return Err(invalid("작품 ID와 토큰을 확인할 수 없습니다."));
    }
    Ok((
        p[2].into(),
        p[3].to_ascii_lowercase(),
        format!(
            "https://e-hentai.org/g/{}/{}/",
            p[2],
            p[3].to_ascii_lowercase()
        ),
    ))
}
pub(crate) fn tags(values: &[String]) -> Result<Vec<String>, CatalogError> {
    if values.len() > 500 {
        return Err(invalid("태그는 종류별 500개까지 지정할 수 있습니다."));
    }
    let mut result = Vec::new();
    for s in values {
        let n = normalize(s);
        let (ns, v) = n
            .split_once(':')
            .ok_or_else(|| invalid("태그는 namespace:value 형식이어야 합니다."))?;
        let ns = ns.trim();
        let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
        if ns.is_empty()
            || v.is_empty()
            || n.len() > 256
            || ns.contains(char::is_whitespace)
            || v.contains(':')
        {
            return Err(invalid("태그 형식을 확인해주세요."));
        }
        result.push(format!("{ns}:{v}"));
    }
    result.sort();
    result.dedup();
    Ok(result)
}
pub(super) fn policy(meta: &Value, s: &IntakeSettings) -> (bool, i64, Option<String>) {
    let ts = meta["tags"]
        .as_array()
        .map(|v| {
            v.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let ts = ts
        .into_iter()
        .flat_map(|t| {
            let t = if t.contains(':') {
                t
            } else {
                format!("other:{t}")
            };
            tags(&[t]).unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let excluded = s.excluded.iter().find(|t| ts.contains(t)).cloned();
    (
        excluded.is_some(),
        s.preferred.iter().filter(|t| ts.contains(t)).count() as i64,
        excluded,
    )
}
pub(super) fn reclassify(
    tx: &rusqlite::Transaction<'_>,
    s: &IntakeSettings,
) -> Result<(), CatalogError> {
    let rows=tx.prepare("SELECT source_key,metadata_json FROM visible_intake_items WHERE state IN ('pending','excluded') AND file_id IS NULL")?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
    for (key, raw) in rows {
        let (excluded, priority, reason) = policy(&serde_json::from_str(&raw)?, s);
        tx.execute(
            "UPDATE intake_items SET state=?,priority=?,reason=? WHERE source_key=?",
            params![
                if excluded { "excluded" } else { "pending" },
                priority,
                reason,
                key
            ],
        )?;
    }
    Ok(())
}

fn optional_file_hash(path: &Path) -> Result<Option<String>, CatalogError> {
    match hash(path) {
        Err(CatalogError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        result => result.map(Some),
    }
}

pub(super) fn legacy_crawler_snapshot(profile: &Path) -> Result<tempfile::TempDir, CatalogError> {
    let source = profile.join("crawler.sqlite");
    let wal = profile.join("crawler.sqlite-wal");
    let journal = profile.join("crawler.sqlite-journal");
    for _ in 0..3 {
        if journal.try_exists()? {
            continue;
        }
        let scratch = tempfile::tempdir()?;
        let database_copy = scratch.path().join("crawler.sqlite");
        let wal_copy = scratch.path().join("crawler.sqlite-wal");
        fs::copy(&source, &database_copy)?;
        let wal_hash = match fs::copy(&wal, &wal_copy) {
            Ok(_) => Some(hash(&wal_copy)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        let database_hash = hash(&database_copy)?;
        // Check the source in reverse order to detect writes across the DB and WAL copy.
        if wal_hash == optional_file_hash(&wal)?
            && Some(database_hash) == optional_file_hash(&source)?
            && !journal.try_exists()?
        {
            return Ok(scratch);
        }
    }
    Err(invalid(
        "기존 앱 DB가 갱신 중입니다. 잠시 후 수집 기준·태그를 다시 불러와주세요.",
    ))
}

pub(crate) fn read_settings(db: &Connection) -> Result<IntakeSettings, CatalogError> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM app_settings WHERE key='intake'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(raw
        .map(|value| serde_json::from_str(&value))
        .transpose()?
        .unwrap_or_default())
}

fn normalize_download_paths(settings: &mut IntakeSettings) -> Result<(), CatalogError> {
    let root = Path::new(&settings.download_root);
    if !root.is_absolute() || !root.is_dir() {
        return Err(invalid("다운로드 폴더는 존재하는 절대 경로여야 합니다."));
    }
    let _dirs = crate::transfer::directories(root, false).map_err(invalid)?;
    settings.download_root = fs::canonicalize(root)?.to_string_lossy().into();
    if !settings.downloader_dir.is_empty() {
        let dir = Path::new(&settings.downloader_dir);
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(invalid("외부 다운로더 설치 폴더를 확인해주세요."));
        }
        let _dirs = crate::transfer::directories(dir, false).map_err(invalid)?;
        settings.downloader_dir = fs::canonicalize(dir)?.to_string_lossy().into();
    }
    Ok(())
}

impl Intake {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog,
            stop_check: None,
            list: None,
        }
    }
    pub fn for_work_queue(catalog: Catalog) -> Self {
        Self {
            list: Some(IntakeList::default()),
            ..Self::new(catalog)
        }
    }
    pub fn with_list(mut self, list: IntakeList) -> Self {
        self.list = Some(list);
        self
    }
    pub fn with_stop_check(mut self, check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.stop_check = Some(Box::new(check));
        self
    }
    pub(super) fn stopped(&self) -> bool {
        self.stop_check.as_ref().is_some_and(|check| check())
    }
    pub(super) fn lock(&self) -> Result<File, CatalogError> {
        let p = self.catalog.database.path.with_extension("intake.lock");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(p)?;
        f.try_lock()
            .map_err(|_| invalid("다른 신작 수집/전송 작업이 진행 중입니다."))?;
        Ok(f)
    }
    pub fn settings(&self) -> Result<IntakeSettings, CatalogError> {
        read_settings(&self.catalog.database.read()?)
    }
    pub fn download_sound_enabled(&self) -> Result<bool, CatalogError> {
        let enabled = self
            .catalog
            .database
            .read()?
            .query_row(
                "SELECT value='1' FROM app_settings WHERE key=?",
                [DOWNLOAD_SOUND_KEY],
                |row| row.get::<_, bool>(0),
            )
            .optional()?;
        Ok(enabled.unwrap_or(true))
    }
    pub fn set_download_sound_enabled(&self, enabled: bool) -> Result<bool, CatalogError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog.database.write()?.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![DOWNLOAD_SOUND_KEY, if enabled { "1" } else { "0" }],
        )?;
        Ok(enabled)
    }
    pub fn download_sound_options(&self) -> Result<DownloadSoundOptions, CatalogError> {
        let raw: Option<String> = self
            .catalog
            .database
            .read()?
            .query_row(
                "SELECT value FROM app_settings WHERE key=?",
                [DOWNLOAD_SOUND_OPTIONS_KEY],
                |row| row.get(0),
            )
            .optional()?;
        let options = raw
            .map(|value| serde_json::from_str::<DownloadSoundOptions>(&value))
            .transpose()?
            .unwrap_or_default();
        options.validate()?;
        Ok(options)
    }
    pub fn set_download_sound_options(
        &self,
        options: DownloadSoundOptions,
    ) -> Result<DownloadSoundOptions, CatalogError> {
        options.validate()?;
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog.database.write()?.execute(
            "INSERT INTO app_settings(key,value) VALUES(?,?)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![DOWNLOAD_SOUND_OPTIONS_KEY, serde_json::to_string(&options)?],
        )?;
        Ok(options)
    }
    pub fn configure(&self, mut s: IntakeSettings) -> Result<IntakeStatus, CatalogError> {
        self.update_settings(true, |settings| {
            s.cursor_url = source(s.cursor_url.trim())?.2;
            normalize_download_paths(&mut s)?;
            s.preferred = tags(&s.preferred)?;
            s.excluded = tags(&s.excluded)?;
            *settings = s;
            Ok(())
        })
    }
    pub fn configure_section(
        &self,
        update: IntakeSettingsUpdate,
    ) -> Result<IntakeStatus, CatalogError> {
        match update {
            IntakeSettingsUpdate::Paths {
                download_root,
                downloader_dir,
            } => self.update_settings(false, |settings| {
                settings.download_root = download_root;
                settings.downloader_dir = downloader_dir;
                normalize_download_paths(settings)
            }),
            IntakeSettingsUpdate::Conditions {
                cursor_url,
                preferred,
                excluded,
                auto_start,
            } => self.update_settings(true, |settings| {
                if let Some(cursor) = cursor_url {
                    settings.cursor_url = source(cursor.trim())?.2;
                }
                settings.preferred = tags(&preferred)?;
                settings.excluded = tags(&excluded)?;
                settings.auto_start = auto_start;
                Ok(())
            }),
        }
    }
    fn update_settings(
        &self,
        recheck_tags: bool,
        update: impl FnOnce(&mut IntakeSettings) -> Result<(), CatalogError>,
    ) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction()?;
        let previous = read_settings(&tx)?;
        let mut s = previous.clone();
        update(&mut s)?;
        if previous.cursor_url != s.cursor_url {
            tx.execute("DELETE FROM app_settings WHERE key='intake_cycle'", [])?;
            tx.execute("UPDATE intake_runs SET state='stopped',error='사용자가 수집 기준을 변경했습니다.' WHERE state IN ('collecting','blocked')",[])?;
        }
        tx.execute("INSERT INTO app_settings VALUES('intake',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[serde_json::to_string(&s)?])?;
        if recheck_tags {
            reclassify(&tx, &s)?;
        }
        if previous.preferred != s.preferred {
            crate::curation_index::bump_without_metadata_change(&tx)?;
        }
        tx.commit()?;
        self.status(0)
    }
    pub fn legacy_suggestion(&self, profile: &Path) -> Result<IntakeSettings, CatalogError> {
        if !profile.is_absolute() {
            return Err(CatalogError::InvalidPath);
        }
        let settings: Value = serde_json::from_slice(&fs::read(profile.join("settings.json"))?)?;
        let snapshot = legacy_crawler_snapshot(profile)?;
        let snap = Connection::open_with_flags(
            snapshot.path().join("crawler.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        snap.pragma_update(None, "trusted_schema", false)?;
        let cursor:String=snap.query_row("SELECT link FROM crawl_items WHERE link LIKE 'https://e-hentai.org/g/%' ORDER BY CAST(code AS INTEGER) DESC LIMIT 1",[],|r|r.get(0))?;
        let mut s = IntakeSettings {
            cursor_url: source(&cursor)?.2,
            download_root: settings["storePath"].as_str().unwrap_or_default().into(),
            downloader_dir: settings["hitomiDownloaderPath"]
                .as_str()
                .and_then(|s| Path::new(s).parent())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            ..Default::default()
        };
        if snap.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='user_tag_preferences')",
            [],
            |r| r.get::<_, bool>(0),
        )? {
            for row in snap
                .prepare("SELECT namespace,value,kind FROM user_tag_preferences")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
            {
                let (ns, v, kind) = row?;
                let tag = format!("{ns}:{v}");
                if kind == "excluded" {
                    s.excluded.push(tag)
                } else if kind == "preferred" {
                    s.preferred.push(tag)
                }
            }
        }
        s.excluded = tags(&s.excluded)?;
        s.preferred = tags(&s.preferred)?;
        Ok(s)
    }
    pub fn status(&self, offset: u32) -> Result<IntakeStatus, CatalogError> {
        let mut connection = self.catalog.database.read()?;
        let db = connection.transaction()?;
        let settings = read_settings(&db)?;
        let run=db.query_row("SELECT id,state,stop_url,head_url,next_cursor,pages,error FROM intake_runs ORDER BY rowid DESC LIMIT 1",[],|r|Ok(IntakeRun{id:r.get(0)?,state:r.get(1)?,stop_url:r.get(2)?,head_url:r.get(3)?,next_cursor:r.get(4)?,pages:r.get(5)?,error:r.get(6)?})).optional()?;
        const PAGE_SIZE: u32 = 50;
        // A discovery still belongs to its run after dismissal or review deletion.
        // Empty runs and legacy candidates outside their crawl bounds do not roll history forward.
        let recent_run: Option<String> = db.query_row(
            "SELECT i.run_id FROM intake_items i JOIN intake_runs r ON r.id=i.run_id
             WHERE NOT EXISTS (SELECT 1 FROM out_of_range_intake_candidates b WHERE b.source_key=i.source_key)
             ORDER BY r.rowid DESC LIMIT 1", [], |r| r.get(0),
        ).optional()?;
        let visible_items = if self.list.is_some() {
            "(SELECT i.source_key,i.gid,i.url,i.title,i.priority,i.file_id,i.engine_json,i.created_at,i.run_id,
                CASE WHEN d.file_id IS NOT NULL AND i.state='excluded' THEN 'ready' ELSE i.state END AS state,
                CASE WHEN d.file_id IS NULL THEN i.reason END AS reason
              FROM visible_intake_items i LEFT JOIN new_archive_deletions d ON d.file_id=i.file_id
              WHERE d.completed_at IS NULL)"
        } else {
            "visible_intake_items"
        };
        let classified = format!(
            "(SELECT v.*, run_id IS ?1 AS recent, state IN ('excluded','existing') AS excluded FROM {visible_items} v)"
        );
        let (total, ready, pending, waiting, active_downloads, output_needed, awaiting_receipt, counts) = db.query_row(
            &format!(
                "SELECT count(*),
                        count(*) FILTER (WHERE state='ready'),
                        count(*) FILTER (WHERE state='pending'),
                        count(*) FILTER (WHERE state IN ('submitting','unknown','sent','downloading','engine_failed','output_needed')),
                        count(*) FILTER (WHERE state IN ('submitting','sent','downloading')),
                        count(*) FILTER (WHERE state='output_needed'),
                        count(*) FILTER (WHERE recent AND NOT excluded),
                        count(*) FILTER (WHERE recent AND excluded),
                        count(*) FILTER (WHERE NOT recent AND NOT excluded),
                        count(*) FILTER (WHERE NOT recent AND excluded),
                        count(*) FILTER (WHERE state IN ('submitting','sent')) > 0
                 FROM {classified}"
            ),
            [&recent_run],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(10)?,
                    IntakeListCounts { recent_downloads: r.get(6)?, recent_excluded: r.get(7)?,
                                       history_downloads: r.get(8)?, history_excluded: r.get(9)? })),
        )?;
        let listed = self.list.map_or(total, |list| counts.listed(list));
        let offset = offset.min(
            (u32::try_from(listed.saturating_sub(1).max(0)).unwrap_or(u32::MAX) / PAGE_SIZE)
                * PAGE_SIZE,
        );
        let items = db
            .prepare(&format!(
                "SELECT source_key,gid,url,title,state,reason,priority,file_id,engine_json
                 FROM {classified}
                 WHERE (?2 IS NULL OR (recent=?2 AND excluded=?3))
                 ORDER BY (?2 IS NOT NULL AND state='downloading') DESC,
                          priority DESC,created_at DESC,source_key LIMIT ?4 OFFSET ?5",
            ))?
            .query_map(
                params![
                    recent_run,
                    self.list.map(IntakeList::is_recent),
                    self.list.map(IntakeList::is_excluded),
                    PAGE_SIZE,
                    offset
                ],
                |r| {
                    let state: String = r.get(4)?;
                    let raw: Option<String> = r.get(8)?;
                    let download_percent = raw
                        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                        .filter(|observed| {
                            state == "downloading"
                                || (matches!(state.as_str(), "output_needed" | "ready")
                                    && observed["done"] == true)
                        })
                        .and_then(|observed| observed["downloadPercent"].as_u64())
                        .filter(|&percent| percent <= 100)
                        .map(|percent| percent as u8);
                    Ok(IntakeItem {
                        source_key: r.get(0)?,
                        gid: r.get(1)?,
                        url: r.get(2)?,
                        title: r.get(3)?,
                        state,
                        reason: r.get(5)?,
                        priority: r.get(6)?,
                        file_id: r.get(7)?,
                        download_percent,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let checkpoint: Option<String> = db
            .query_row(
                "SELECT value FROM app_settings WHERE key='intake_cycle'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let resume_phase = match run.as_ref() {
            Some(r) if matches!(r.state.as_str(), "collecting" | "blocked") => {
                let valid: bool = db.query_row(
                    &format!("SELECT ? NOT IN ({EXPIRED_RUN_IDS})"),
                    [&r.id],
                    |row| row.get(0),
                )?;
                valid.then_some("collection")
            }
            Some(r)
                if r.state == "complete"
                    && checkpoint.as_deref() == Some(r.id.as_str())
                    && (pending > 0 || waiting > 0) =>
            {
                Some("downloads")
            }
            _ if checkpoint.as_deref() == Some("preparing") => Some("collection"),
            _ => None,
        };
        Ok(IntakeStatus {
            resume_phase,
            configured: !settings.cursor_url.is_empty() && !settings.download_root.is_empty(),
            settings,
            run,
            items,
            list: self.list,
            counts,
            total,
            pending,
            waiting,
            active_downloads,
            awaiting_receipt,
            output_needed,
            ready,
            catalog_revision: db.query_row(
                "SELECT revision FROM catalog_meta WHERE id=1",
                [],
                |r| r.get(0),
            )?,
            offset,
        })
    }
    pub fn dismiss(&self, key: &str, offset: u32) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        let _lock = mutation::lock(&self.catalog.database)?;
        let db = self.catalog.database.write()?;
        db.execute(
            "INSERT OR IGNORE INTO intake_dismissals(source_key)
             SELECT source_key FROM intake_items WHERE source_key=?",
            [key],
        )?;
        if !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM intake_dismissals WHERE source_key=?)",
            [key],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(invalid("수집 목록에서 해당 작품을 찾지 못했습니다."));
        }
        self.status(offset)
    }
    pub fn begin_cycle(&self) -> Result<(), CatalogError> {
        let _intake = self.lock()?;
        self.record_cycle_start()
    }
    pub(super) fn record_cycle_start(&self) -> Result<(), CatalogError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog.database.write()?.execute(
            "INSERT OR IGNORE INTO app_settings(key,value) VALUES('intake_cycle','preparing')",
            [],
        )?;
        Ok(())
    }
    pub fn finish_cycle(&self) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog
            .database
            .write()?
            .execute("DELETE FROM app_settings WHERE key='intake_cycle'", [])?;
        self.status(0)
    }
    pub fn start(&self) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        if self.stopped() {
            return self.status(0);
        }
        let s = self.settings()?;
        source(&s.cursor_url)?;
        if !Path::new(&s.download_root).is_dir() {
            return Err(invalid("다운로드 폴더를 확인해주세요."));
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction()?;
        tx.execute(
            &format!(
                "UPDATE intake_runs
             SET state='stopped', error='이전 실행의 저장 위치가 수집 기준을 지났습니다.'
             WHERE state IN ('collecting','blocked') AND id IN ({EXPIRED_RUN_IDS})"
            ),
            [],
        )?;
        tx.execute("INSERT INTO intake_runs(id,stop_url,state) SELECT lower(hex(randomblob(16))),?,'collecting' WHERE NOT EXISTS(SELECT 1 FROM intake_runs WHERE state IN ('collecting','blocked'))",[s.cursor_url])?;
        tx.execute(
            "UPDATE intake_runs SET state='collecting',error=NULL WHERE state='blocked'",
            [],
        )?;
        tx.execute(
            "UPDATE app_settings SET value=(SELECT id FROM intake_runs WHERE state='collecting' ORDER BY rowid DESC LIMIT 1)
             WHERE key='intake_cycle'", [],
        )?;
        tx.commit()?;
        self.status(0)
    }
    pub fn crawl_step(&self) -> Result<IntakeStatus, CatalogError> {
        self.crawl_with(&Http::new()?)
    }
    fn crawl_with(&self, http: &impl Transport) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        let status = self.status(0)?;
        if self.stopped() {
            return Ok(status);
        }
        let run = status
            .run
            .ok_or_else(|| invalid("먼저 신작 수집을 시작해주세요."))?;
        if run.state == "complete" || run.state == "stopped" {
            return self.status(0);
        }
        let result = self.collect_page(http, &run, &status.settings);
        if let Err(ref error) = result {
            if self.stopped() {
                return self.status(0);
            }
            let _lock = mutation::lock(&self.catalog.database)?;
            self.catalog.database.write()?.execute("UPDATE intake_runs SET state='blocked',error=? WHERE id=? AND state IN ('collecting','blocked')",params![error.to_string(),run.id])?;
        }
        result?;
        self.status(0)
    }
    fn collect_page(
        &self,
        http: &impl Transport,
        run: &IntakeRun,
        s: &IntakeSettings,
    ) -> Result<(), CatalogError> {
        let (stop_gid, _, stop_url) = source(&run.stop_url)?;
        let stop_gid = stop_gid.parse::<u64>().map_err(invalid)?;
        let mut url = url::Url::parse(LISTING).map_err(invalid)?;
        if let Some(c) = &run.next_cursor {
            if c.parse::<u64>().map_err(invalid)? < stop_gid {
                return Err(invalid(
                    "저장된 페이지가 수집 기준을 지났습니다. 수집 시작을 눌러 처음부터 다시 확인해주세요.",
                ));
            }
            url.query_pairs_mut().append_pair("next", c);
        }
        let html = http.request(url.as_str(), None)?;
        let (links, next_gid) = listing(
            html.as_str()
                .ok_or_else(|| invalid("목록 HTML 응답이 아닙니다."))?,
        )?;
        let boundary = links.partition_point(|gallery| gallery.gid > stop_gid);
        let reached = links.get(boundary).is_some_and(|g| g.url == stop_url);
        let missing =
            !reached && (boundary < links.len() || next_gid.is_none_or(|gid| gid < stop_gid));
        let next = next_gid.map(|gid| gid.to_string());
        let mut metas = Vec::new();
        for chunk in links[..boundary].chunks(25) {
            if self.stopped() {
                return Ok(());
            }
            let ids: Vec<_> = chunk
                .iter()
                .map(|gallery| json!([gallery.gid, gallery.token]))
                .collect();
            let v = http.request(
                API,
                Some(&json!({"method":"gdata","gidlist":ids,"namespace":1})),
            )?;
            let entries = v["gmetadata"]
                .as_array()
                .ok_or_else(|| invalid("메타데이터 응답이 아닙니다."))?;
            if entries.len() != chunk.len() {
                return Err(invalid(
                    "일부 작품 메타데이터가 없어 페이지를 다시 확인해야 합니다.",
                ));
            }
            for gallery in chunk {
                let m = entries
                    .iter()
                    .find(|m| m["gid"].as_u64() == Some(gallery.gid))
                    .ok_or_else(|| invalid("메타데이터 작품 ID 불일치"))?;
                if m["token"].as_str() != Some(gallery.token.as_str())
                    || m["error"].is_string()
                    || !m["title"].as_str().is_some_and(|t| !t.trim().is_empty())
                    || !m["tags"]
                        .as_array()
                        .is_some_and(|a| a.iter().all(|v| v.is_string()))
                {
                    return Err(invalid("작품 메타데이터 또는 토큰을 확인할 수 없습니다."));
                }
                metas.push((gallery, m.clone()));
            }
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction()?;
        let still:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM intake_runs WHERE id=? AND next_cursor IS ? AND state IN ('collecting','blocked'))",params![run.id,run.next_cursor],|r|r.get(0))?;
        if !still || self.settings()?.cursor_url != s.cursor_url {
            return Err(invalid("수집 상태가 바뀌었습니다. 다시 확인해주세요."));
        }
        let cursor = run.next_cursor.as_deref().unwrap_or("");
        if let Some(n) = &next
            && !reached
            && !missing
        {
            if n == cursor {
                return Err(invalid("같은 페이지 커서가 반복됩니다."));
            }
            if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM intake_pages WHERE run_id=? AND cursor=?)",
                params![run.id, n],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(invalid("이전에 방문한 페이지 커서가 반복됩니다."));
            }
        }
        for (gallery, m) in metas {
            let id = gallery.gid.to_string();
            let token = &gallery.token;
            let key = format!("e-hentai:{id}:{token}");
            let (excluded, priority, reason) = policy(&m, s);
            let conflict:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM source_galleries WHERE provider='e-hentai' AND native_id=? AND (token IS NULL OR token<>?)) OR EXISTS(SELECT 1 FROM intake_items WHERE gid=? AND token<>?)",params![id,token,id,token],|r|r.get(0))?;
            let existing:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM edition_sources es JOIN source_galleries g USING(provider,native_id) WHERE es.provider='e-hentai' AND es.native_id=? AND g.token=?)",params![id,token],|r|r.get(0))?;
            let state = if conflict {
                "conflict"
            } else if existing {
                "existing"
            } else if excluded {
                "excluded"
            } else {
                "pending"
            };
            tx.execute(
                "INSERT INTO intake_items(source_key,gid,token,url,title,metadata_json,run_id,priority,state,reason)
                 VALUES(?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(source_key) DO UPDATE SET
                    run_id=excluded.run_id, title=excluded.title, metadata_json=excluded.metadata_json,
                    priority=excluded.priority, state=excluded.state, reason=excluded.reason
                 WHERE intake_items.file_id IS NULL AND intake_items.engine_uid IS NULL
                   AND intake_items.engine_json IS NULL
                   AND EXISTS (
                       SELECT 1 FROM out_of_range_intake_candidates AS stale
                       WHERE stale.source_key=intake_items.source_key
                   )",
                params![key,id,token,gallery.url,m["title"].as_str(),serde_json::to_string(&m)?,run.id,priority,state,reason],
            )?;
        }
        let pages_added = tx.execute(
            "INSERT OR IGNORE INTO intake_pages VALUES(?,?)",
            params![run.id, cursor],
        )?;
        let head = if run.next_cursor.is_none() {
            (boundary > 0 || reached).then(|| links[0].url.as_str())
        } else {
            run.head_url.as_deref()
        };
        let (state, next_cursor, error) = if reached {
            ("complete", next.as_deref(), None)
        } else if missing {
            ("blocked", run.next_cursor.as_deref(), Some(MISSING_ANCHOR))
        } else {
            ("collecting", next.as_deref(), None)
        };
        tx.execute(
            "UPDATE intake_runs SET state=?,head_url=?,next_cursor=?,pages=pages+?,error=? WHERE id=?",
            params![state, head, next_cursor, pages_added as i64, error, run.id],
        )?;
        if reached {
            let mut updated = s.clone();
            if let Some(head) = head {
                updated.cursor_url = head.to_owned();
            }
            tx.execute(
                "UPDATE app_settings SET value=? WHERE key='intake'",
                [serde_json::to_string(&updated)?],
            )?;
        }
        tx.commit()?;
        if missing {
            return Err(invalid(MISSING_ANCHOR));
        }
        Ok(())
    }
}

struct ListedGallery {
    gid: u64,
    token: String,
    url: String,
}

fn listing(html: &str) -> Result<(Vec<ListedGallery>, Option<u64>), CatalogError> {
    use scraper::{Html, Selector};
    let doc = Html::parse_document(html);
    let container = Selector::parse(".itg").unwrap();
    if doc.select(&container).next().is_none() {
        return Err(invalid(
            "작품 목록을 찾지 못했습니다. 차단 또는 페이지 변경을 확인해주세요.",
        ));
    }
    let mut links = Vec::<ListedGallery>::new();
    for a in doc.select(&Selector::parse(".itg a[href]").unwrap()) {
        if let Ok((gid, token, url)) = source(a.attr("href").unwrap_or_default())
            && !links.iter().any(|gallery| gallery.url == url)
        {
            links.push(ListedGallery {
                gid: gid.parse().map_err(invalid)?,
                token,
                url,
            });
        }
    }
    if links.is_empty() {
        return Err(invalid(
            "작품이 없는 목록입니다. 자동으로 기준을 전진하지 않습니다.",
        ));
    }
    if links.windows(2).any(|pair| pair[0].gid <= pair[1].gid) {
        return Err(invalid(
            "최신 목록의 작품 순서가 올바르지 않아 수집을 멈췄습니다.",
        ));
    }
    let next = doc
        .select(&Selector::parse("#dnext").unwrap())
        .next()
        .and_then(|n| n.attr("href"));
    let next = next
        .map(|href| {
            let u = url::Url::parse(LISTING)
                .unwrap()
                .join(href)
                .map_err(invalid)?;
            if u.scheme() != "https" || u.host_str() != Some("e-hentai.org") || u.path() != "/" {
                return Err(invalid("다음 목록 URL이 올바르지 않습니다."));
            }
            u.query_pairs()
                .find(|(k, _)| k == "next")
                .and_then(|(_, v)| v.parse::<u64>().ok())
                .filter(|&gid| gid > 0)
                .ok_or_else(|| invalid("다음 페이지 커서가 없습니다."))
        })
        .transpose()?;
    Ok((links, next))
}

#[cfg(test)]
#[path = "intake_tests.rs"]
mod tests;
