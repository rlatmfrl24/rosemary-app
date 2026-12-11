use super::*;
use crate::{
    archive_delete, curation::title_key, intake_catalog::LockedArchive, quick_curation::READY,
    transfer,
};
use sha2::{Digest, Sha256};
use std::fs::File;

pub(super) fn open(book: &Book) -> Result<(transfer::Directories, File)> {
    let guard = transfer::read_only_directories(book.parent()?)?;
    paths::checked_path(&book.root, &book.path)?;
    let file = transfer::locked_file(&book.path, false)?;
    if paths::identity(&book.path)?.stamp != book.stamp {
        return Err(invalid("확인한 파일이 교체되었습니다."));
    }
    Ok((guard, file))
}
pub(super) fn hash(b: &mut Book) -> Result<()> {
    let (_g, mut f) = open(b)?;
    if b.sha.is_empty() {
        b.sha = transfer::hash(&mut f)?;
    }
    Ok(())
}
fn key(text: &str) -> Option<String> {
    let s = title_key(text).0;
    (!s.is_empty()).then_some(s)
}
pub(super) fn facts(db: &Connection, id: &str) -> Result<(String, String, BTreeSet<String>)> {
    let (title,language):(String,String)=db.query_row("SELECT coalesce(w.manual_title,w.display_title),coalesce(e.language,'') FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.id=?",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let mut keys: BTreeSet<_> = key(&title).into_iter().collect();
    let mut stmt=db.prepare("SELECT s.original_title,s.japanese_title,json_extract(s.metadata_json,'$.title'),coalesce(json_extract(s.metadata_json,'$.title_jpn'),json_extract(s.metadata_json,'$.titleJapanese')) FROM files f JOIN edition_sources es ON es.edition_id=f.edition_id JOIN source_galleries s USING(provider,native_id) WHERE f.id=?")?;
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        for i in 0..4 {
            if let Some(k) = row.get::<_, Option<String>>(i)?.and_then(|s| key(&s)) {
                keys.insert(k);
            }
        }
    }
    for row in db.prepare("SELECT t.title_key FROM files f JOIN edition_groups a ON a.edition_id=f.edition_id JOIN edition_groups b ON a.group_id=b.group_id AND b.edition_id<>a.edition_id JOIN curation_titles t ON t.edition_id=b.edition_id WHERE f.id=?")?.query_map([id],|r|r.get::<_,String>(0))?{keys.insert(row?);}
    Ok((title, language, keys))
}
fn role_roots(db: &Connection) -> Result<Vec<(PathBuf, String)>> {
    let mut roles: BTreeMap<String, (PathBuf, BTreeSet<String>)> = BTreeMap::new();
    for row in db.prepare("SELECT DISTINCT root_path,collection FROM files WHERE root_path IS NOT NULL AND file_state='available'")?.query_map([],|r|Ok((PathBuf::from(r.get::<_,String>(0)?),r.get::<_,String>(1)?)))?{
        let(root,role)=row?;if rank(&role)>3||!root.is_absolute()||root.parent().is_none(){continue;}
        roles.entry(paths::key(&root)).or_insert_with(||(root,BTreeSet::new())).1.insert(role);
    }
    let mut roots: BTreeMap<_, _> = roles
        .into_iter()
        .map(|(k, (root, roles))| {
            let role = if roles.len() == 1 {
                roles.into_iter().next().unwrap()
            } else {
                "store".into()
            };
            (k, (root, role))
        })
        .collect();
    let mut configured = |value: &str, role: &str| {
        let root = PathBuf::from(value);
        if root.is_absolute() && root.parent().is_some() && root.is_dir() {
            roots.insert(paths::key(&root), (root, role.to_owned()));
        }
    };
    // Imported settings describe the physical shelves. A book's own collection can differ from its root.
    if let Some(raw)=db.query_row("SELECT settings_json FROM legacy_imports WHERE state='completed' ORDER BY created_at DESC LIMIT 1",[],|r|r.get::<_,String>(0)).optional()?{
        let settings: serde_json::Value = decode(&raw)?;
        let legacy_shelves = [("storePath", "store"), ("keepPath", "favorite"), ("favoriteArtistPath", "favorite-artist")];
        let mut physical = BTreeMap::new();
        for (key, role) in legacy_shelves {
            if let Some(path) = settings[key].as_str() {
                physical.entry(paths::key(Path::new(path))).and_modify(|(_, role)| *role = "store").or_insert((path, role));
            }
        }
        for (path, role) in physical.into_values() {
            configured(path, role);
        }
    }
    if let Some(root) = db
        .query_row(
            "SELECT value FROM app_settings WHERE key='storage_path'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        configured(&root, "store");
    }
    if let Some(raw) = db
        .query_row(
            "SELECT value FROM app_settings WHERE key='intake'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        let settings: serde_json::Value = decode(&raw)?;
        if let Some(root) = settings["downloadRoot"].as_str() {
            let new = crate::intake_folder::review_folder(Path::new(root));
            configured(&new.to_string_lossy(), "new");
        }
    }
    let mut result: Vec<_> = roots.into_values().collect();
    result.sort_by_key(|(p, _)| std::cmp::Reverse(paths::key(p).len()));
    Ok(result)
}
pub(super) fn scope(db: &Connection, path: &Path) -> Result<(PathBuf, String)> {
    role_roots(db)?
        .into_iter()
        .find(|(r, _)| paths::inside(r, path))
        .ok_or_else(|| invalid("등록된 관리 경로에서 제외된 파일입니다."))
}
pub(super) fn in_flight(db: &Connection, path: &Path) -> Result<bool> {
    let key = paths::key(path);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .map(crate::normalize);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut stmt=db.prepare("SELECT gid,engine_json FROM intake_items WHERE state IN ('submitting','unknown','sent','downloading','output_needed')")?;
    for row in stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
    })? {
        let (gid, raw) = row?;
        if stem.split(|c: char| !c.is_ascii_digit()).any(|s| s == gid) {
            return Ok(true);
        }
        if let Some(raw) = raw {
            let engine: serde_json::Value = decode(&raw)?;
            if let Some(reported) = crate::intake_output::reported_archive(&engine)
                && (paths::key(reported) == key
                    || reported
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(crate::normalize)
                        == file_name)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
pub(super) fn addition(db: &Connection, path: &Path, root: &Path, role: &str) -> Result<Addition> {
    if archive_delete::reserved_path(db, &paths::key(path))? || in_flight(db, path)? {
        return Err(invalid("삭제 기록 또는 다운로더 작업과 겹치는 경로입니다."));
    }
    let mut archive = LockedArchive::open(path, root)?;
    let manifest = archive.inspect(None)?;
    archive.check_current(path, root)?;
    let stamp = archive.identity.stamp.clone();
    let node = stamp.split(':').take(2).collect::<Vec<_>>().join(":");
    let mut matches = BTreeSet::new();
    let histkey = paths::key(path);
    let mut statement=db.prepare("SELECT DISTINCT f.id,f.current_path,f.file_state,f.native_stamp,f.sha256,f.original_path,h.current_path,h.previous_path,h.sha256,h.target_stamp
        FROM files f LEFT JOIN file_path_history h ON h.file_id=f.id
        WHERE f.native_stamp GLOB ? OR f.sha256=? OR h.sha256=? OR lower(replace(h.current_path,'\\\\?\\',''))=? OR lower(replace(f.original_path,'\\\\?\\',''))=?")?;
    let mut rows = statement.query(params![
        format!("{node}:*"),
        manifest.sha,
        manifest.sha,
        histkey,
        histkey
    ])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        let current = PathBuf::from(r.get::<_, String>(1)?);
        if paths::key(&current) == histkey {
            return Err(invalid("이미 카탈로그가 사용하는 경로입니다."));
        }
        let state: String = r.get(2)?;
        let old: Option<String> = r.get(3)?;
        let sha: Option<String> = r.get(4)?;
        let history = [r.get::<_, Option<String>>(5)?, r.get(6)?, r.get(7)?]
            .into_iter()
            .flatten()
            .any(|p| paths::key(Path::new(&p)) == histkey);
        let hist_sha: Option<String> = r.get(8)?;
        let target_stamp: Option<String> = r.get(9)?;
        let same = old.as_ref().is_some_and(|s| {
            transfer::same_node(s, &stamp)
                && s.split(':').nth(2) == stamp.split(':').nth(2)
                && s.split(':').nth(3) == stamp.split(':').nth(3)
        });
        if history && matches!(state.as_str(), "deleted" | "trashed" | "conflict") {
            return Err(invalid("기존 삭제·충돌 기록을 확인해주세요."));
        }
        if matches!(
            state.as_str(),
            "missing" | "available" | "unverified" | "source_moved"
        ) && !current.try_exists()?
            && (same || history)
        {
            if !(same
                || target_stamp.as_deref() == Some(&stamp)
                || sha.as_deref() == Some(&manifest.sha)
                || hist_sha.as_deref() == Some(&manifest.sha))
            {
                return Err(invalid("이동 기록의 파일 내용을 확인할 수 없습니다."));
            }
            if sha.as_ref().is_some_and(|value| value != &manifest.sha) {
                return Err(invalid("이전 장서의 해시와 다릅니다."));
            }
            matches.insert(id);
        } else if same && current.try_exists()? {
            return Err(invalid("다른 경로가 같은 실제 파일을 사용합니다."));
        }
    }
    if matches.len() > 1 {
        return Err(invalid("둘 이상의 기존 파일과 연결될 수 있습니다."));
    }
    let filename = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or(CatalogError::InvalidPath)?;
    let relink = matches.into_iter().next();
    let source = if role == "new" && relink.is_none() {
        let profile:Option<String>=db.query_row("SELECT profile_dir FROM legacy_imports WHERE state='completed' ORDER BY rowid DESC LIMIT 1",[],|r|r.get(0)).optional()?;
        crate::intake_folder::resolve_folder_source(
            db,
            filename,
            root,
            profile.as_deref().map(Path::new),
            &mut None,
        )?
    } else {
        None
    };
    if let Some(s) = &source {
        if s.expected_pages().map(|n| n as usize) != Some(manifest.pages.len()) {
            return Err(invalid("다운로드 출처의 페이지 수와 다릅니다."));
        }
        let conflict:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM source_galleries WHERE provider='e-hentai' AND native_id=? AND token IS NOT ?)",params![s.gid,s.token],|r|r.get(0))?;
        if conflict {
            return Err(invalid("다운로드 출처 식별자가 기존 장서와 충돌합니다."));
        }
    }
    let (title, language, mut keys) = if let Some(id) = &relink {
        facts(db, id)?
    } else if let Some(s) = &source {
        let mut keys: BTreeSet<String> = key(&s.title).into_iter().collect();
        for field in ["title", "title_jpn", "titleJapanese"] {
            if let Some(k) = s.metadata[field].as_str().and_then(key) {
                keys.insert(k);
            }
        }
        (s.title.clone(), String::new(), keys)
    } else {
        (filename.to_owned(), String::new(), BTreeSet::new())
    };
    if keys.is_empty() {
        keys.extend(key(filename));
    }
    let id = format!("scan-{:x}", Sha256::digest(histkey.as_bytes()));
    Ok(Addition {
        relink,
        source,
        book: Book {
            id,
            path: path.into(),
            root: root.into(),
            role: role.into(),
            keys,
            title,
            stamp,
            size: archive.identity.size,
            sha: manifest.sha,
            language,
        },
    })
}
pub(super) fn read(lib: &Library, plan: &mut Plan) -> Result<Vec<Book>> {
    let mut conn = lib.catalog.database.read()?;
    let db = conn.transaction()?;
    let mut books = BTreeMap::new();
    for row in db.prepare(&format!("SELECT f.id,f.current_path,f.root_path,f.collection,coalesce(w.manual_title,w.display_title),f.native_stamp,f.file_size,coalesce(e.language,'')
        FROM files f JOIN editions e ON f.edition_id=e.id JOIN works w ON w.id=e.work_id WHERE {READY}"))?.query_map([],|r|{
        let title:String=r.get(4)?;Ok(Book{id:r.get(0)?,path:PathBuf::from(r.get::<_,String>(1)?),root:PathBuf::from(r.get::<_,String>(2)?),role:r.get(3)?,keys:key(&title).into_iter().collect(),title,stamp:r.get(5)?,size:r.get(6)?,sha:String::new(),language:r.get(7)?})
    })?{let b=row?;books.insert(b.id.clone(),b);}
    let mut stmt=db.prepare("SELECT f.id,s.original_title,s.japanese_title,json_extract(s.metadata_json,'$.title'),coalesce(json_extract(s.metadata_json,'$.title_jpn'),json_extract(s.metadata_json,'$.titleJapanese')) FROM files f JOIN edition_sources es ON f.edition_id=es.edition_id JOIN source_galleries s USING(provider,native_id)")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(b) = books.get_mut(&row.get::<_, String>(0)?) {
            for i in 1..5 {
                if let Some(k) = row.get::<_, Option<String>>(i)?.and_then(|s| key(&s)) {
                    b.keys.insert(k);
                }
            }
        }
    }
    for row in db.prepare(&format!("SELECT f.id,t.title_key FROM files f JOIN edition_groups a ON a.edition_id=f.edition_id JOIN edition_groups b ON a.group_id=b.group_id AND b.edition_id<>a.edition_id JOIN curation_titles t ON t.edition_id=b.edition_id WHERE {READY}"))?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?{let(id,k)=row?;if let Some(b)=books.get_mut(&id){b.keys.insert(k);}}
    let pending:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM intake_items WHERE state IN ('submitting','unknown','sent','downloading','output_needed'))",[],|r|r.get(0))?;
    if pending {
        let mut blocked = vec![];
        for (id, b) in &books {
            if in_flight(&db, &b.path)? {
                blocked.push(id.clone());
                plan.held.push(Issue {
                    paths: vec![b.path.clone()],
                    reason: "다운로더가 사용 중인 파일입니다.".into(),
                });
            }
        }
        for id in blocked {
            books.remove(&id);
        }
    }
    for b in books.values_mut() {
        if b.keys.is_empty() {
            b.keys
                .extend(b.path.file_stem().and_then(|s| s.to_str()).and_then(key));
        }
    }
    let known: BTreeSet<_> = db
        .prepare("SELECT current_path FROM files")?
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|r| r.map(|p| paths::key(Path::new(&p))))
        .collect::<rusqlite::Result<_>>()?;
    let mut seen = BTreeSet::new();
    let roots = role_roots(&db)?;
    for (root, _) in &roots {
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            if !seen.insert(paths::key(&dir)) {
                continue;
            }
            let _guard = match transfer::read_only_directories(&dir) {
                Ok(g) => g,
                Err(e) => {
                    plan.held.push(Issue {
                        paths: vec![dir],
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) => {
                    plan.held.push(Issue {
                        paths: vec![dir],
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                let kind = entry.file_type()?;
                if crate::archive_trash::is_quarantine_path(&path) || kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if !kind.is_file()
                    || !paths::is_archive(&path)
                    || known.contains(&paths::key(&path))
                {
                    continue;
                }
                let Some((r, role)) = roots.iter().find(|(r, _)| paths::inside(r, &path)) else {
                    continue;
                };
                match addition(&db, &path, r, role) {
                    Ok(a) => {
                        if let Some(id) = &a.relink {
                            books.remove(id);
                        }
                        books.insert(a.book.id.clone(), a.book.clone());
                        plan.additions.push(a);
                    }
                    Err(e) => plan.held.push(Issue {
                        paths: vec![path],
                        reason: e.to_string(),
                    }),
                }
            }
        }
    }
    let mut links = BTreeMap::<String, usize>::new();
    for a in &plan.additions {
        if let Some(id) = &a.relink {
            *links.entry(id.clone()).or_default() += 1;
        }
    }
    plan.additions.retain(|a| {
        if a.relink.as_ref().is_some_and(|id| links[id] > 1) {
            books.remove(&a.book.id);
            plan.held.push(Issue {
                paths: vec![a.book.path.clone()],
                reason: "여러 경로가 한 장서에 재연결될 수 있습니다.".into(),
            });
            false
        } else {
            true
        }
    });
    Ok(books.into_values().collect())
}
