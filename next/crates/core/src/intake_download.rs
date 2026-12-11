use crate::intake::source;
use crate::intake_http::{ENGINE, Http, Transport, invalid};
use crate::intake_output::{DownloadArchives, reported_archive};
use crate::{CatalogError, Intake, IntakeStatus, mutation, paths};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

#[cfg(windows)]
fn ensure_downloader_process(
    directory: &Path,
    require_api_extension: bool,
    allow_launch: bool,
    stopped: impl Fn() -> bool,
) -> Result<bool, CatalogError> {
    use std::{
        os::windows::process::CommandExt,
        path::PathBuf,
        process::{Command, Stdio},
    };

    const EXE: &str = "hitomi_downloader_GUI.exe";
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("Windows 시스템 경로를 확인하지 못했습니다."))?;
    let processes = Command::new(system.join("System32/tasklist.exe"))
        .args([
            "/FI",
            "IMAGENAME eq hitomi_downloader_GUI.exe",
            "/FO",
            "CSV",
            "/NH",
        ])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|e| invalid(format!("다운로더 실행 상태를 확인하지 못했습니다. {e}")))?;
    if !processes.status.success() {
        return Err(invalid("다운로더 실행 상태를 확인하지 못했습니다."));
    }
    if stopped()
        || String::from_utf8_lossy(&processes.stdout)
            .lines()
            .filter_map(|line| line.split(',').next())
            .any(|name| name.trim().trim_matches('"').eq_ignore_ascii_case(EXE))
    {
        return Ok(true);
    }
    if !allow_launch {
        return Ok(false);
    }

    let executable = directory.join(EXE);
    if !directory.is_absolute() || !executable.is_file() {
        return Err(invalid(
            "수집 설정에서 Hitomi Downloader 실행 파일이 있는 설치 폴더를 지정해주세요.",
        ));
    }
    if require_api_extension && !directory.join("scripts").join("api.hds").is_file() {
        return Err(invalid(
            "Hitomi Downloader 설치 폴더에서 API 확장(scripts/api.hds)을 찾지 못했습니다.",
        ));
    }
    if stopped() {
        return Ok(true);
    }
    Command::new(executable)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| invalid(format!("Hitomi Downloader를 실행하지 못했습니다. {e}")))?;
    Ok(true)
}

#[cfg(not(windows))]
fn ensure_downloader_process(
    _: &Path,
    _: bool,
    allow_launch: bool,
    stopped: impl Fn() -> bool,
) -> Result<bool, CatalogError> {
    if stopped() {
        return Ok(true);
    }
    if !allow_launch {
        return Ok(false);
    }
    Err(invalid(
        "Hitomi Downloader를 실행하고 API 연결을 확인해주세요.",
    ))
}

fn engine_source(s: &str) -> Option<(String, String, String)> {
    let mut u = url::Url::parse(s).ok()?;
    if u.host_str() == Some("exhentai.org") {
        u.set_host(Some("e-hentai.org")).ok()?;
    }
    u.set_query(None);
    u.set_fragment(None);
    source(u.as_str()).ok()
}

fn engine_task_source(task: &Value) -> Result<Option<(String, String, String)>, CatalogError> {
    // The downloader keeps the submitted URL in gal_num even when url changes extractor/provider.
    let submitted = task["gal_num"].as_str().and_then(engine_source);
    let current = task["url"].as_str().and_then(engine_source);
    match (submitted, current) {
        (Some(a), Some(b)) if a != b => Err(invalid(
            "다운로더 작업의 원본 주소 정보가 서로 다릅니다. 전송과 파일 등록을 보류했습니다.",
        )),
        (Some(origin), _) | (_, Some(origin)) => Ok(Some(origin)),
        _ => Ok(None),
    }
}

fn tasks(http: &impl Transport) -> Result<Vec<Value>, CatalogError> {
    decode_tasks(http.request(&format!("{ENGINE}/list"), None)?)
}

fn decode_tasks(v: Value) -> Result<Vec<Value>, CatalogError> {
    let a = v["list"]
        .as_array()
        .ok_or_else(|| invalid("다운로더 작업 목록 응답이 올바르지 않습니다."))?;
    if a.iter().any(|t| !t.is_object() || !t["url"].is_string()) {
        return Err(invalid(
            "지원하지 않는 다운로더 작업 목록입니다. 전송을 보류했습니다.",
        ));
    }
    for task in a {
        engine_task_source(task)?;
    }
    Ok(a.clone())
}

struct WaitingDownload {
    key: String,
    url: String,
    title: String,
    metadata: String,
    state: String,
    observation: Option<String>,
}

impl WaitingDownload {
    fn confirmed_completion(&self) -> Option<Value> {
        if self.state != "output_needed" {
            return None;
        }
        let proof: Value = serde_json::from_str(self.observation.as_deref()?).ok()?;
        (proof["done"] == true && proof["url"].as_str() == Some(self.url.as_str())).then_some(proof)
    }
}
fn matching<'a>(tasks: &'a [Value], url: &str) -> Vec<&'a Value> {
    tasks
        .iter()
        .filter(|t| {
            engine_task_source(t)
                .ok()
                .flatten()
                .is_some_and(|s| s.2 == url)
        })
        .collect()
}
fn token_conflict(tasks: &[Value], gid: &str, token: &str) -> bool {
    tasks
        .iter()
        .filter_map(|t| engine_task_source(t).ok().flatten())
        .any(|(id, t, _)| id == gid && t != token)
}

fn engine_download_percent(task: &Value) -> Option<u8> {
    let value = task["pbar"][0].as_u64()?;
    let max = task["pbar"][1].as_u64()?;
    (max > 0 && value <= max).then(|| (u128::from(value) * 100 / u128::from(max)) as u8)
}

fn catalog_source_state(
    db: &Connection,
    gid: &str,
    token: &str,
) -> Result<Option<&'static str>, CatalogError> {
    let known:Option<Option<String>>=db.query_row("SELECT g.token FROM edition_sources es JOIN source_galleries g USING(provider,native_id) WHERE es.provider='e-hentai' AND es.native_id=? LIMIT 1",[gid],|r|r.get(0)).optional()?;
    Ok(known.map(|known| {
        if known.as_deref() == Some(token) {
            "existing"
        } else {
            "conflict"
        }
    }))
}
impl Intake {
    pub fn launch_downloader(&self) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        if !self.stopped() {
            let settings = self.settings()?;
            let directory = Path::new(&settings.downloader_dir);
            ensure_downloader_process(directory, false, true, || self.stopped())?;
        }
        self.status(0)
    }

    pub fn prepare_downloader(&self) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        self.connect_downloader(true)?;
        self.status(0)
    }

    pub fn prepare_collection_downloader(
        &self,
        allow_launch: bool,
    ) -> Result<Option<IntakeStatus>, CatalogError> {
        let _intake = self.lock()?;
        if !self.connect_downloader(allow_launch)? {
            return Ok(None);
        }
        if !self.stopped() {
            self.record_cycle_start()?;
        }
        self.status(0).map(Some)
    }

    fn connect_downloader(&self, allow_launch: bool) -> Result<bool, CatalogError> {
        if self.stopped() {
            return Ok(true);
        }
        let settings = self.settings()?;
        source(&settings.cursor_url)?;
        if !Path::new(&settings.download_root).is_dir() {
            return Err(invalid("다운로드 폴더를 확인해주세요."));
        }
        let http = Http::new()?;
        let ping_timeout = Duration::from_secs(1);
        if http.ping_downloader(ping_timeout) || self.stopped() {
            return Ok(true);
        }
        if !ensure_downloader_process(
            Path::new(&settings.downloader_dir),
            true,
            allow_launch,
            || self.stopped(),
        )? {
            return Ok(false);
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if self.stopped() || http.ping_downloader(remaining.min(ping_timeout)) || self.stopped()
            {
                return Ok(true);
            }
            std::thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(500)),
            );
        }
        Err(invalid(
            "Hitomi Downloader API에 연결하지 못했습니다. API 확장이 활성화되어 있고 포트가 16009인지 확인해주세요.",
        ))
    }

    fn journal(&self) -> Result<Connection, CatalogError> {
        // Submission claims deliberately outlive catalog backup restoration.
        let db = Connection::open(
            self.catalog
                .database
                .path
                .with_file_name("intake-dispatch.sqlite"),
        )?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS claims(source_key TEXT PRIMARY KEY,created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')));")?;
        Ok(db)
    }
    pub fn dispatch_next(&self) -> Result<IntakeStatus, CatalogError> {
        self.dispatch_with(&Http::new()?)
    }
    pub(crate) fn dispatch_with(
        &self,
        http: &impl Transport,
    ) -> Result<IntakeStatus, CatalogError> {
        self.dispatch_one(http, None)
    }
    pub fn dispatch_item(&self, key: &str) -> Result<IntakeStatus, CatalogError> {
        self.dispatch_one(&Http::new()?, Some(key))
    }
    pub(crate) fn dispatch_one(
        &self,
        http: &impl Transport,
        target: Option<&str>,
    ) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        if self.stopped() {
            return self.status(0);
        }
        let s = self.settings()?;
        source(&s.cursor_url)?;
        let tasks = tasks(http)?;
        if self.stopped() {
            return self.status(0);
        }
        let key = {
            let _lock = mutation::lock(&self.catalog.database)?;
            let mut db = self.catalog.database.write()?;
            let tx = db.transaction()?;
            crate::intake::reclassify(&tx, &s)?;
            let key: Option<String> = if let Some(key) = target {
                Some(tx.query_row("SELECT source_key FROM visible_intake_items WHERE source_key=? AND state='pending'",[key],|r|r.get(0)).optional()?.ok_or_else(||invalid("전송 대기 항목만 선택할 수 있습니다. 태그 제외나 기존 접수 상태를 확인해주세요."))?)
            } else {
                tx.query_row("SELECT source_key FROM visible_intake_items WHERE state='pending' ORDER BY priority DESC,created_at,source_key LIMIT 1",[],|r|r.get(0)).optional()?
            };
            tx.commit()?;
            key
        };
        let Some(key) = key else {
            return self.status(0);
        };
        let db = self.catalog.database.read()?;
        let (url, gid, token): (String, String, String) = db.query_row(
            "SELECT url,gid,token FROM intake_items WHERE source_key=?",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let parsed = source(&url)?;
        if parsed.0 != gid || parsed.1 != token || format!("e-hentai:{gid}:{token}") != key {
            return Err(invalid("전송 원본 식별 정보가 일치하지 않습니다."));
        }
        if token_conflict(&tasks, &gid, &token) {
            self.mark(
                &key,
                "conflict",
                Some("다운로더에 같은 작품 ID의 다른 토큰 작업이 있습니다. 전송을 보류했습니다."),
            )?;
            return self.status(0);
        }
        if let Some(state) = catalog_source_state(&db, &gid, &token)? {
            self.mark(
                &key,
                state,
                Some("장서에 같은 E-Hentai 출처가 있습니다. 기존 항목을 확인해주세요."),
            )?;
            return self.status(0);
        }
        if self.legacy_submitted(&key)? {
            self.journal()?
                .execute("INSERT OR IGNORE INTO claims(source_key) VALUES(?)", [&key])?;
            self.mark(
                &key,
                "unknown",
                Some("기존 앱의 전송 기록이 있어 중복 전송을 보류했습니다."),
            )?;
            return self.status(0);
        }
        let found = matching(&tasks, &url);
        if found.len() > 1 {
            self.mark(
                &key,
                "conflict",
                Some("다운로더에 같은 원본 작업이 여러 개 있습니다."),
            )?;
            return self.status(0);
        }
        if let Some(task) = found.first() {
            self.journal()?
                .execute("INSERT OR IGNORE INTO claims(source_key) VALUES(?)", [&key])?;
            self.observe(&key, task)?;
            return self.status(0);
        }
        if self.journal()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM claims WHERE source_key=?)",
            [&key],
            |r| r.get::<_, bool>(0),
        )? {
            self.mark(&key,"unknown",Some("이전에 전송을 시도했습니다. 목록에서 접수를 확인할 때까지 재전송하지 않습니다."))?;
            return self.status(0);
        }
        if self.stopped() {
            return self.status(0);
        }
        let valid = http.request(
            &format!("{ENGINE}/valid_url"),
            Some(&json!({"gal_num":url})),
        )?;
        if self.stopped() {
            return self.status(0);
        }
        if valid["error"] == "not_valid" {
            self.mark(
                &key,
                "conflict",
                Some("다운로더가 이 원본 URL을 지원하지 않습니다."),
            )?;
            return self.status(0);
        }
        if !valid["type"]
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string))
        {
            return Err(invalid("다운로더가 원본 URL을 확인하지 못했습니다."));
        }
        {
            let _lock = mutation::lock(&self.catalog.database)?;
            let mut db = self.catalog.database.write()?;
            let tx = db.transaction()?;
            let unchanged:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM visible_intake_items WHERE source_key=? AND gid=? AND token=? AND state='pending')",params![key,gid,token],|r|r.get(0))?;
            if !unchanged {
                return Err(invalid("전송 대기열이 변경되었습니다. 다시 확인해주세요."));
            }
            if let Some(state) = catalog_source_state(&tx, &gid, &token)? {
                tx.execute("UPDATE intake_items SET state=?,reason='전송 확인 중 같은 출처의 장서가 등록되어 전송을 보류했습니다.' WHERE source_key=?",params![state,key])?;
                tx.commit()?;
                return self.status(0);
            }
            let journal = self.journal()?;
            if self.stopped() {
                return self.status(0);
            }
            if journal.execute("INSERT OR IGNORE INTO claims(source_key) VALUES(?)", [&key])? == 0 {
                return Err(invalid("기존 전송 의도가 있어 재전송하지 않았습니다."));
            }
            tx.execute("UPDATE intake_items SET state='submitting',reason='접수 확인 중. 중단 시 자동 재전송하지 않습니다.' WHERE source_key=?",[&key])?;
            tx.commit()?;
        }
        match http.request(&format!("{ENGINE}/download"), Some(&json!({"gal_num":url}))) {
            Ok(v) if v["status"] == "ok" => self.mark(&key, "sent", None)?,
            _ => self.mark(
                &key,
                "unknown",
                Some("전송 응답을 확인하지 못했습니다. 재전송을 보류하고 작업 목록과 대조합니다."),
            )?,
        }
        self.status(0)
    }
    fn legacy_submitted(&self, key: &str) -> Result<bool, CatalogError> {
        let db = self.catalog.database.read()?;
        let profile:Option<String>=db.query_row("SELECT profile_dir FROM legacy_imports WHERE state='completed' ORDER BY rowid DESC LIMIT 1",[],|r|r.get(0)).optional()?;
        let Some(profile) = profile else {
            return Ok(false);
        };
        let path = Path::new(&profile).join("crawler.sqlite");
        if !path.exists() {
            return Ok(false);
        }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='hitomi_download_requests')",
            [],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(false);
        }
        Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM hitomi_download_requests WHERE source_key=? AND status IN ('sent','submitting','unknown'))",[key],|r|r.get(0))?)
    }
    pub(super) fn mark(
        &self,
        key: &str,
        state: &str,
        reason: Option<&str>,
    ) -> Result<(), CatalogError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog.database.write()?.execute(
            "UPDATE intake_items SET state=?,reason=? WHERE source_key=? AND state<>'ready'",
            params![state, reason, key],
        )?;
        Ok(())
    }
    fn observe(&self, key: &str, task: &Value) -> Result<Option<Value>, CatalogError> {
        let done = task["done"].as_bool().ok_or_else(|| {
            invalid("외부 작업의 완료 상태 형식을 확인할 수 없습니다. 재전송하지 않았습니다.")
        })?;
        let error = task["error"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(512).collect::<String>())
            .or_else(|| {
                (task["error"].as_bool() == Some(true))
                    .then(|| "외부 다운로더에서 오류를 보고했습니다.".into())
            });
        let state = if error.is_some() {
            "engine_failed"
        } else if done {
            "output_needed"
        } else {
            "downloading"
        };
        let reason = error.or_else(|| {
            done.then(|| "다운로드 완료 신호를 확인했습니다. 압축 파일을 검사합니다.".into())
        });
        let files = task["filenames"]
            .as_array()
            .filter(|a| a.len() == 1 && a[0].is_string());
        let download_percent = match state {
            "output_needed" => Some(100),
            "downloading" => engine_download_percent(task),
            _ => None,
        };
        let observed = json!({
            "url": engine_task_source(task)?.map(|s| s.2),
            "uid": task["uid"],
            "done": done,
            "filenames": files,
            "name_zip": task["name_zip"],
            "archivePath": reported_archive(task).and_then(Path::to_str),
            "namesCount": task["names"].as_array().map(Vec::len),
            "downloadPercent": download_percent
        });
        let _lock = mutation::lock(&self.catalog.database)?;
        self.catalog.database.write()?.execute("UPDATE intake_items SET state=?,engine_uid=?,engine_json=?,reason=? WHERE source_key=? AND state<>'ready'",params![state,task["uid"].as_str(),serde_json::to_string(&observed)?,reason,key])?;
        Ok((state == "output_needed").then_some(observed))
    }
    pub fn sync_downloads(&self) -> Result<IntakeStatus, CatalogError> {
        self.sync_downloads_with_completion(|| {})
    }
    pub fn sync_downloads_with_completion(
        &self,
        on_completed: impl FnOnce(),
    ) -> Result<IntakeStatus, CatalogError> {
        self.sync_with_completion(&Http::new()?, on_completed)
    }
    #[cfg(test)]
    pub(crate) fn sync_with(&self, http: &impl Transport) -> Result<IntakeStatus, CatalogError> {
        self.sync_with_completion(http, || {})
    }
    pub(super) fn sync_with_completion(
        &self,
        http: &impl Transport,
        on_completed: impl FnOnce(),
    ) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        if self.stopped() {
            return self.status(0);
        }
        let db = self.catalog.database.read()?;
        const FIRST_LIST_MISS: &str = r#"{"awaitingList":true}"#;
        let rows = db.prepare(
            "SELECT source_key,url,title,metadata_json,state,engine_json FROM visible_intake_items
             WHERE state IN ('submitting','unknown','sent','downloading','engine_failed','output_needed')",
        )?.query_map([], |r| {
            Ok(WaitingDownload {
                key: r.get(0)?, url: r.get(1)?, title: r.get(2)?, metadata: r.get(3)?,
                state: r.get(4)?, observation: r.get(5)?,
            })
        })?.collect::<Result<Vec<_>, _>>()?;
        if rows.is_empty() {
            return self.status(0);
        }
        let (tasks, offline) = match http.request(&format!("{ENGINE}/list"), None) {
            Ok(response) => (Some(decode_tasks(response)?), None),
            Err(error) if rows.iter().any(|row| row.confirmed_completion().is_some()) => {
                let has_active = rows
                    .iter()
                    .any(|row| matches!(row.state.as_str(), "sent" | "submitting" | "downloading"));
                (None, has_active.then_some(error))
            }
            Err(error) => return Err(error),
        };
        let settings = self.settings()?;
        let root = Path::new(&settings.download_root);
        let mut archives = DownloadArchives {
            root,
            downloader: Path::new(&settings.downloader_dir),
            paths: None,
        };
        let mut matches = BTreeMap::<String, Vec<_>>::new();
        for row in rows {
            if self.stopped() {
                break;
            }
            let (gid, token, url) = source(&row.url)?;
            let key = &row.key;
            let mut completion = row.confirmed_completion();
            if let Some(tasks) = &tasks {
                if token_conflict(tasks, &gid, &token) {
                    self.mark(
                        key,
                        "conflict",
                        Some("다운로더에 같은 작품 ID의 다른 토큰 작업이 있습니다."),
                    )?;
                    continue;
                }
                let found = matching(tasks, &url);
                if found.len() > 1 {
                    self.mark(
                        key,
                        "conflict",
                        Some("다운로더에 같은 원본 작업이 여러 개 있습니다."),
                    )?;
                    continue;
                }
                if let Some(task) = found.first() {
                    completion = self.observe(key, task)?;
                } else if completion.is_none()
                    && row.state == "sent"
                    && row.observation.as_deref() != Some(FIRST_LIST_MISS)
                {
                    let _lock = mutation::lock(&self.catalog.database)?;
                    self.catalog.database.write()?.execute(
                        "UPDATE intake_items SET engine_json=?,reason='접수됨. 다운로더 목록에 표시되기를 기다립니다.' WHERE source_key=? AND state='sent'",
                        params![FIRST_LIST_MISS, key],
                    )?;
                } else if completion.is_none() {
                    self.mark(key, "unknown", Some("외부 작업 목록에서 찾지 못했습니다. 재전송하지 않고 확인을 기다립니다."))?;
                }
            }
            let Some(completion) = completion else {
                continue;
            };
            if db.query_row(
                "SELECT EXISTS(SELECT 1 FROM intake_items WHERE gid=? AND token<>?)",
                params![gid, token],
                |r| r.get::<_, bool>(0),
            )? {
                self.mark(
                    key,
                    "conflict",
                    Some("수집 기록에 같은 작품 ID의 다른 토큰이 있습니다."),
                )?;
                continue;
            }
            let metadata: Value = serde_json::from_str(&row.metadata)?;
            let titles = [
                row.title.as_str(),
                metadata["title"].as_str().unwrap_or_default(),
                metadata["title_jpn"].as_str().unwrap_or_default(),
            ];
            let archive = archives.find(reported_archive(&completion), &gid, &titles);
            if self.stopped() {
                break;
            }
            match archive {
                Ok(path) => matches
                    .entry(paths::key(&path))
                    .or_default()
                    .push((row.key, path)),
                Err(error) => self.mark(key, "output_needed", Some(&error.to_string()))?,
            }
        }
        let mut queue_completed = false;
        for outputs in matches.into_values() {
            if self.stopped() {
                break;
            }
            if outputs.len() != 1 {
                for (key, _) in outputs {
                    self.mark(&key, "output_needed", Some("여러 완료 작업이 같은 압축 파일을 가리킵니다. 파일을 직접 선택해주세요."))?;
                }
                continue;
            }
            let (key, path) = &outputs[0];
            match self.catalog.register_intake_archive(key, path, root) {
                Ok(completed) => queue_completed |= completed,
                Err(error) => self.mark(key, "output_needed", Some(&error.to_string()))?,
            }
        }
        if queue_completed {
            on_completed();
        }
        if let Some(error) = offline {
            return Err(error);
        }
        self.status(0)
    }
    pub fn connect_archive(&self, key: &str, path: &Path) -> Result<IntakeStatus, CatalogError> {
        self.connect_archive_with_completion(key, path, || {})
    }

    pub fn connect_archive_with_completion(
        &self,
        key: &str,
        path: &Path,
        on_completed: impl FnOnce(),
    ) -> Result<IntakeStatus, CatalogError> {
        let _intake = self.lock()?;
        if self.catalog.register_intake_archive(
            key,
            path,
            Path::new(&self.settings()?.download_root),
        )? {
            on_completed();
        }
        self.status(0)
    }
}
