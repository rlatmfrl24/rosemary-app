use super::*;
use crate::{
    RelationKind, StoredArchiveAction,
    archive_delete::windows::{check_retention, checked_file, protected_parent},
    curation_index as index,
    intake_catalog::{ArchivePlacement, LockedArchive, insert_archive},
    mutation, quick_curation, relationships, transfer,
};
use std::{
    fs::File,
    io::{Seek, SeekFrom},
};

fn resolve(j: &Journal, run: &str, b: &Book) -> Result<String> {
    if !b.id.starts_with("scan-") {
        return Ok(b.id.clone());
    }
    let (state, id) = j.step(run, &format!("add:{}", b.id))?;
    if state == "done" {
        Ok(id)
    } else {
        Err(invalid("미등록 경로 검증이 완료되지 않았습니다."))
    }
}
fn register(lib: &Library, j: &Journal, run: &str, a: &Addition) -> Result<()> {
    let b = &a.book;
    let key = format!("add:{}", b.id);
    if j.step(run, &key)?.0 == "done" {
        return Ok(());
    }
    let _lock = mutation::lock(&lib.catalog.database)?;
    let mut db = lib.catalog.database.write()?;
    let (root, role) = inventory::scope(&db, &b.path)?;
    if paths::key(&root) != paths::key(&b.root) || role != b.role {
        return Err(invalid("등록 위치의 분류가 변경되었습니다."));
    }
    let mut locked = LockedArchive::open(&b.path, &root)?;
    if locked.identity.stamp != b.stamp {
        return Err(invalid("등록 대상이 미리보기 후 교체되었습니다."));
    }
    let manifest = locked.inspect(None)?;
    locked.check_current(&b.path, &root)?;
    if manifest.sha != b.sha {
        return Err(invalid("등록 대상의 해시가 달라졌습니다."));
    }
    let pathkey = paths::key(&b.path);
    let prior: Option<(String, String, Option<String>, Option<String>)> = db
        .query_row(
            "SELECT id,file_state,native_stamp,sha256 FROM files WHERE path_key=?",
            [&pathkey],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    if let Some((id, state, stamp, sha)) = prior {
        if state == "available"
            && stamp.as_ref() == Some(&b.stamp)
            && sha.as_ref() == Some(&b.sha)
            && a.relink.as_ref().is_none_or(|old| old == &id)
        {
            return j.set(run, &key, "done", &id);
        }
        return Err(invalid("경로가 다른 장서 항목에 사용 중입니다."));
    }
    let fresh = inventory::addition(&db, &b.path, &root, &role)?;
    if fresh.relink != a.relink || fresh.source != a.source {
        return Err(invalid("재연결 근거가 미리보기 후 변경되었습니다."));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = if let Some(id) = &a.relink {
        quick_curation::available_for_other_work(&tx, id)?;
        tx.execute("INSERT INTO file_reconnections(recovery_id,file_id,old_path,new_path,old_stamp,new_stamp,sha256,confidence) SELECT ?1,id,current_path,?2,native_stamp,?3,?4,'verified' FROM files WHERE id=?5",params![run,b.path.to_string_lossy(),b.stamp,b.sha,id])?;
        tx.execute("UPDATE files SET current_path=?,path_key=?,root_path=?,collection=?,file_size=?,modified_ns=?,native_stamp=?,sha256=?,file_state='available',verification_state='verified' WHERE id=?",params![b.path.to_string_lossy(),pathkey,root.to_string_lossy(),role,b.size,locked.identity.modified,b.stamp,b.sha,id])?;
        crate::archive::store(&tx, id, &b.stamp, &manifest)?;
        id.clone()
    } else {
        let role = match role.as_str() {
            "favorite" => "favorite",
            "favorite-artist" => "favorite-artist",
            "new" => "new",
            "store" => "store",
            _ => return Err(invalid("보관 분류 오류")),
        };
        insert_archive(
            &tx,
            ArchivePlacement {
                path: &b.path,
                root: &root,
                collection: role,
            },
            &locked.identity,
            &manifest,
            &b.title,
            a.source.as_ref(),
        )?
    };
    if b.role == "favorite" {
        tx.execute("INSERT OR IGNORE INTO work_favorites SELECT work_id FROM editions e JOIN files f ON e.id=f.edition_id WHERE f.id=?",[&id])?;
    }
    if let Some(s) = &a.source {
        crate::intake_folder::connect_folder_source(&tx, &id, s)?;
    }
    index::bump(&tx)?;
    tx.commit()?;
    j.set(run, &key, "done", &id)
}
fn bind(db: &Connection, id: &str, b: &Book) -> Result<crate::CatalogEntry> {
    quick_curation::available_for_other_work(db, id)?;
    let entry = crate::query::detail_from(db, id)?;
    if entry.file_state != "available"
        || entry.collection != b.role
        || entry.native_stamp.as_ref() != Some(&b.stamp)
        || paths::key(Path::new(&entry.path)) != paths::key(&b.path)
        || entry.title != b.title
    {
        return Err(invalid(
            "파일의 경로·분류·제목 또는 식별 정보가 변경되었습니다.",
        ));
    }
    check_retention(db, id, &b.path)?;
    Ok(entry)
}
fn verified(
    db: &Connection,
    entry: &crate::CatalogEntry,
    sha: &str,
    removable: bool,
) -> Result<(transfer::Directories, File)> {
    let (dir, mut file, _, _) = checked_file(db, entry, removable)?;
    if transfer::hash(&mut file)? != sha {
        return Err(invalid("파일 SHA-256이 미리보기와 다릅니다."));
    }
    Ok((dir, file))
}
#[derive(Serialize, Deserialize)]
struct Move {
    stage: PathBuf,
    node: String,
    parent: String,
}
fn relocate(db: &mut Connection, j: &Journal, run: &str, c: &Choice, id: &str) -> Result<()> {
    if paths::key(&c.keep.path) == paths::key(&c.target) {
        bind(db, id, &c.keep)?;
        return Ok(());
    }
    let key = format!("move:{id}");
    let (state, info) = j.step(run, &key)?;
    let root = &c.location.root;
    let (_dir, parent) = protected_parent(root, &c.target)?;
    let (registered, _) = inventory::scope(db, &c.target)?;
    if paths::key(&registered) != paths::key(root) {
        return Err(invalid("선호 보관 위치가 변경되었습니다."));
    }
    if state.is_empty() {
        let location_id = resolve(j, run, &c.location)?;
        let entry = bind(db, &location_id, &c.location)?;
        checked_file(db, &entry, false)?;
    }
    let source_entry = crate::query::detail_from(db, id)?;
    if source_entry.file_state != "available" {
        return Err(invalid("보관할 파일이 더 이상 활성 상태가 아닙니다."));
    }
    let at_target = paths::key(Path::new(&source_entry.path)) == paths::key(&c.target);
    let moved: Option<Move> = if info.is_empty() {
        None
    } else {
        Some(decode(&info)?)
    };
    if at_target {
        let saved = moved.ok_or_else(|| invalid("다른 작업이 보관 경로를 변경했습니다."))?;
        let (_g, _verified) = verified(db, &source_entry, &c.keep.sha, false)?;
        if saved.parent != parent
            || source_entry.collection != c.location.role
            || !transfer::same_node(
                &saved.node,
                source_entry.native_stamp.as_deref().unwrap_or(""),
            )
        {
            return Err(invalid("보관한 복사본의 식별 정보가 변경되었습니다."));
        }
        if state == "done" {
            return Ok(());
        }
        if c.keep.path.try_exists()? {
            let (_s, _) = protected_parent(&c.keep.root, &c.keep.path)?;
            let mut old = transfer::locked_file(&c.keep.path, true)?;
            if paths::handle_identity(&old)?.stamp != c.keep.stamp
                || transfer::hash(&mut old)? != c.keep.sha
            {
                return Err(invalid("보관 후 기존 경로의 파일이 교체되었습니다."));
            }
            transfer::remove(old, &c.keep.path)?;
        }
        return j.set(run, &key, "done", &info);
    }
    let expected = bind(db, id, &c.keep)?;
    let (_source_dir, mut source) = verified(db, &expected, &c.keep.sha, true)?;
    let occupied: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE path_key=? AND id<>?)",
        params![paths::key(&c.target), id],
        |r| r.get(0),
    )?;
    if occupied || crate::archive_delete::reserved_path(db, &paths::key(&c.target))? {
        return Err(invalid("목적지 경로가 다른 장서에 예약되어 있습니다."));
    }
    let mv = match moved {
        Some(m) => m,
        None => {
            if c.target.try_exists()? {
                return Err(invalid("목적지에 다른 파일이 있습니다."));
            }
            let tmp = tempfile::Builder::new()
                .prefix(".rosemary-organize-")
                .suffix(".partial")
                .tempfile_in(c.target.parent().ok_or(CatalogError::InvalidPath)?)?;
            let (file, stage) = tmp.keep().map_err(|e| e.error)?;
            let m = Move {
                stage,
                node: paths::handle_identity(&file)?.stamp,
                parent: parent.clone(),
            };
            j.set(run, &key, "copying", &json(&m)?)?;
            m
        }
    };
    if mv.parent != parent || mv.stage.parent() != c.target.parent() {
        return Err(invalid("목적지 폴더가 교체되었습니다."));
    }
    if !c.target.try_exists()? {
        use std::os::windows::fs::OpenOptionsExt;
        let mut out = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&mv.stage)?;
        if !transfer::same_node(&mv.node, &paths::handle_identity(&out)?.stamp) {
            return Err(invalid("임시 복사 파일이 교체되었습니다."));
        }
        out.set_len(0)?;
        source.seek(SeekFrom::Start(0))?;
        std::io::copy(&mut source, &mut out)?;
        out.sync_all()?;
        if transfer::hash(&mut out)? != c.keep.sha {
            return Err(invalid("선호 폴더 복사본 검증 실패"));
        }
        drop(out);
        let mut staged = transfer::locked_file(&mv.stage, true)?;
        if !transfer::same_node(&mv.node, &paths::handle_identity(&staged)?.stamp)
            || transfer::hash(&mut staged)? != c.keep.sha
        {
            return Err(invalid("검증한 임시 파일이 변경되었습니다."));
        }
        transfer::publish(&staged, &mv.stage, &c.target)?;
    }
    let mut final_file = transfer::locked_file(&c.target, false)?;
    let identity = paths::handle_identity(&final_file)?;
    if !transfer::same_node(&mv.node, &identity.stamp)
        || transfer::hash(&mut final_file)? != c.keep.sha
    {
        return Err(invalid("최종 파일이 검증한 복사본과 다릅니다."));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if tx.execute("UPDATE files SET current_path=?,path_key=?,root_path=?,collection=?,native_stamp=?,modified_ns=?,file_size=?,sha256=? WHERE id=? AND native_stamp=?",params![c.target.to_string_lossy(),paths::key(&c.target),root.to_string_lossy(),c.location.role,identity.stamp,identity.modified,identity.size,c.keep.sha,id,c.keep.stamp])?!=1{return Err(invalid("원본 연결이 변경되었습니다."));}
    tx.execute("INSERT INTO file_reconnections(recovery_id,file_id,old_path,new_path,old_stamp,new_stamp,sha256,confidence) VALUES(?,?,?,?,?,?,?,'verified')",params![run,id,c.keep.path.to_string_lossy(),c.target.to_string_lossy(),c.keep.stamp,identity.stamp,c.keep.sha])?;
    index::bump(&tx)?;
    tx.commit()?;
    if paths::handle_identity(&source)?.stamp != c.keep.stamp {
        return Err(invalid("원본 식별 정보 변경"));
    }
    transfer::remove(source, &c.keep.path)?;
    j.set(run, &key, "done", &json(&mv)?)?;
    Ok(())
}
fn edition(db: &Connection, file: &str) -> Result<String> {
    Ok(
        db.query_row("SELECT edition_id FROM files WHERE id=?", [file], |r| {
            r.get(0)
        })?,
    )
}
fn metadata_compatible(db: &Connection, w: &str, l: &str) -> Result<()> {
    let conflict:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM file_reviews a JOIN file_reviews b ON a.file_id=?1 AND b.file_id=?2 AND a.decision<>b.decision)",params![w,l],|r|r.get(0))?;
    if conflict {
        return Err(invalid("두 파일에 서로 다른 직접 검토 판단이 있습니다."));
    }
    let (w, l) = (edition(db, w)?, edition(db, l)?);
    for (overrides, manual, cols) in [
        (
            "edition_artist_overrides",
            "edition_manual_artists",
            "artist_key",
        ),
        (
            "edition_tag_overrides",
            "edition_manual_tags",
            "namespace,value",
        ),
    ] {
        let sql=format!("SELECT EXISTS(SELECT 1 FROM {overrides} WHERE edition_id=?1) AND EXISTS(SELECT 1 FROM {overrides} WHERE edition_id=?2) AND
            (EXISTS(SELECT {cols} FROM {manual} WHERE edition_id=?1 EXCEPT SELECT {cols} FROM {manual} WHERE edition_id=?2) OR EXISTS(SELECT {cols} FROM {manual} WHERE edition_id=?2 EXCEPT SELECT {cols} FROM {manual} WHERE edition_id=?1))");
        if db.query_row(&sql, params![w, l], |r| r.get::<_, bool>(0))? {
            return Err(invalid(
                "기존 작품의 수동 작가 또는 태그 지정이 서로 다릅니다.",
            ));
        }
    }
    Ok(())
}
fn merge_history(tx: &rusqlite::Transaction<'_>, winner: &str, loser: &str) -> Result<()> {
    metadata_compatible(tx, winner, loser)?;
    tx.execute("UPDATE files SET retained=max(retained,(SELECT retained FROM files WHERE id=?2)) WHERE id=?1",params![winner,loser])?;
    tx.execute("INSERT OR IGNORE INTO work_favorites SELECT w.work_id FROM files a JOIN editions w ON w.id=a.edition_id JOIN files b ON b.id=?2 JOIN editions l ON l.id=b.edition_id JOIN work_favorites fav ON fav.work_id=l.work_id WHERE a.id=?1",params![winner,loser])?;
    let (w, l) = (edition(tx, winner)?, edition(tx, loser)?);
    for (overrides, manual, cols) in [
        (
            "edition_artist_overrides",
            "edition_manual_artists",
            "name,artist_key",
        ),
        (
            "edition_tag_overrides",
            "edition_manual_tags",
            "namespace,value",
        ),
    ] {
        let inserted = tx.execute(
            &format!(
                "INSERT OR IGNORE INTO {overrides} SELECT ?1 FROM {overrides} WHERE edition_id=?2"
            ),
            params![w, l],
        )?;
        if inserted > 0 {
            tx.execute(&format!("INSERT INTO {manual}(edition_id,{cols}) SELECT ?1,{cols} FROM {manual} WHERE edition_id=?2"),params![w,l])?;
        }
    }
    let inserted=tx.execute("INSERT OR IGNORE INTO file_reviews(file_id,decision,version,source_stamp,applied_version,updated_at)
        SELECT ?1,r.decision,coalesce((SELECT max(version) FROM review_history WHERE file_id=?1),0)+1,f.native_stamp,
        CASE WHEN r.applied_version=r.version THEN coalesce((SELECT max(version) FROM review_history WHERE file_id=?1),0)+1 END,r.updated_at FROM file_reviews r JOIN files f ON f.id=?1 WHERE r.file_id=?2",params![winner,loser])?;
    if inserted > 0 {
        tx.execute("INSERT INTO review_history(file_id,version,decision,source_stamp,created_at) SELECT file_id,version,decision,source_stamp,updated_at FROM file_reviews WHERE file_id=?",[winner])?;
    }
    tx.execute("INSERT OR IGNORE INTO collection_files SELECT collection_id,?1 FROM collection_files WHERE file_id=?2",params![winner,loser])?;
    tx.execute("UPDATE search_documents SET text=text||char(10)||(SELECT text FROM search_documents WHERE file_id=?2)
        WHERE file_id=?1 AND EXISTS(SELECT 1 FROM search_documents WHERE file_id=?2) AND instr(text,(SELECT text FROM search_documents WHERE file_id=?2))=0",params![winner,loser])?;
    Ok(())
}
fn finish_titles(lib: &Library, j: &Journal, run: &str, plan: &Plan) -> Result<()> {
    let mut groups: BTreeMap<&str, Vec<&Choice>> = BTreeMap::new();
    for c in &plan.choices {
        groups.entry(&c.keep.id).or_default().push(c);
    }
    for (_, mut group) in groups {
        let key = format!("title:{}", group[0].keep.id);
        if j.step(run, &key)?.0 == "done" {
            continue;
        }
        let mut done = true;
        for c in &group {
            done &= j.step(run, &c.lose.id)?.0 == "done";
        }
        if !done {
            continue;
        }
        let _lock = mutation::lock(&lib.catalog.database)?;
        let mut db = lib.catalog.database.write()?;
        let tx = db.transaction()?;
        let winner = resolve(j, run, &group[0].keep)?;
        group.sort_by_key(|c| c.lose.order());
        for c in group {
            let loser = resolve(j, run, &c.lose)?;
            let changed=tx.execute("UPDATE works SET (manual_title,sort_title)=(SELECT l.manual_title,l.sort_title FROM files f JOIN editions e ON f.edition_id=e.id JOIN works l ON l.id=e.work_id WHERE f.id=?2) WHERE id=(SELECT e.work_id FROM files f JOIN editions e ON f.edition_id=e.id WHERE f.id=?1 AND f.file_state='available') AND manual_title IS NULL AND EXISTS(SELECT 1 FROM files f JOIN editions e ON f.edition_id=e.id JOIN works l ON l.id=e.work_id WHERE f.id=?2 AND l.manual_title IS NOT NULL)",params![winner,loser])?;
            if changed > 0 {
                index::bump(&tx)?;
                break;
            }
        }
        tx.commit()?;
        j.set(run, &key, "done", "")?;
    }
    Ok(())
}
fn clean(lib: &Library, j: &Journal, run: &str, c: &Choice) -> Result<()> {
    let (state, token) = j.step(run, &c.lose.id)?;
    if state == "done" {
        return Ok(());
    }
    let _lock = mutation::lock(&lib.catalog.database)?;
    let mut db = lib.catalog.database.write()?;
    let winner = resolve(j, run, &c.keep)?;
    let loser = resolve(j, run, &c.lose)?;
    for p in [&c.keep.path, &c.lose.path, &c.target] {
        if inventory::in_flight(&db, p)? {
            return Err(invalid("다운로더가 사용하는 경로입니다."));
        }
    }
    check_retention(&db, &winner, &c.target)?;
    if winner == loser {
        return Err(invalid("동일 카탈로그 파일에 대한 삭제는 보류합니다."));
    }
    let kind = if c.reason == Reason::Hash {
        RelationKind::Duplicate
    } else {
        RelationKind::Revision
    };
    let resuming = state == "purging";
    if !resuming {
        metadata_compatible(&db, &winner, &loser)?;
        if c.reason == Reason::Hash && (c.keep.sha != c.lose.sha || c.keep.size != c.lose.size) {
            return Err(invalid("전체 해시 중복의 근거가 일치하지 않습니다."));
        }
        if c.reason != Reason::Hash {
            let check = |id: &str, b: &Book| -> Result<_> {
                let (_, lang, mut keys) = inventory::facts(&db, id)?;
                if keys.is_empty() {
                    keys.extend(
                        b.path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(|s| crate::curation::title_key(s).0)
                            .filter(|s| !s.is_empty()),
                    );
                }
                Ok((lang, keys))
            };
            let (a, ka) = check(&winner, &c.keep)?;
            let (b, kb) = check(&loser, &c.lose)?;
            if ka.is_disjoint(&kb)
                || (!a.is_empty() && !b.is_empty() && crate::normalize(&a) != crate::normalize(&b))
            {
                return Err(invalid("판본 제목 또는 언어 근거가 달라졌습니다."));
            }
        }
        let e = bind(&db, &loser, &c.lose)?;
        let (_g, _file) = verified(&db, &e, &c.lose.sha, false)?;
        if c.reason != Reason::Hash {
            let entry = crate::query::detail_from(&db, &winner)?;
            let (_dirs, _file) = verified(&db, &entry, &c.keep.sha, false)?;
            let current = Book {
                path: PathBuf::from(&entry.path),
                root: PathBuf::from(
                    entry
                        .root_path
                        .as_deref()
                        .ok_or(CatalogError::InvalidPath)?,
                ),
                stamp: entry
                    .native_stamp
                    .clone()
                    .ok_or(CatalogError::InvalidPath)?,
                ..c.keep.clone()
            };
            // Rebuild both manifests under the same locks as the content hashes.
            // A cached preview can never authorize a purge or relocation on its own.
            let (keep_left, reason, _) = pages::Cache::new(None).compare(&current, &c.lose)?;
            if !keep_left || reason != c.reason {
                return Err(invalid(
                    "원본 페이지를 다시 대조한 결과가 미리보기와 다릅니다.",
                ));
            }
        }
        let tx = db.transaction()?;
        relationships::connect_quick_pair(&tx, &loser, &winner, kind)?;
        tx.rollback()?;
    }
    relocate(&mut db, j, run, c, &winner)?;
    let keeper = crate::query::detail_from(&db, &winner)?;
    let (_guard, _open) = verified(&db, &keeper, &c.keep.sha, false)?;
    let token = if resuming {
        token
    } else {
        let e = bind(&db, &loser, &c.lose)?;
        let (_dir, _proof) = verified(&db, &e, &c.lose.sha, false)?;
        let token = lib
            .prepare_trash_locked(&loser, StoredArchiveAction::Purge, true)?
            .fingerprint;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        relationships::connect_quick_pair(&tx, &loser, &winner, kind)?;
        merge_history(&tx, &winner, &loser)?;
        index::bump(&tx)?;
        tx.commit()?;
        j.set(run, &c.lose.id, "purging", &token)?;
        token
    };
    if !relationships::is_quick_pair_connected(&db, &loser, &winner)? {
        return Err(invalid("승인된 작품 관계가 변경되었습니다."));
    }
    lib.apply_trash_locked(
        &loser,
        StoredArchiveAction::Purge,
        &token,
        Some(&c.lose.sha),
    )?;
    let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM stored_archive_trash t JOIN files f ON t.file_id=f.id WHERE f.id=? AND f.file_state='deleted' AND t.phase='purged' AND t.sha256=? AND t.confirmation=?)",params![loser,c.lose.sha,token],|r|r.get(0))?;
    if !ok || c.lose.path.try_exists()? {
        return Err(invalid("삭제 완료 상태와 실제 경로를 대조하지 못했습니다."));
    }
    j.set(run, &c.lose.id, "done", &token)
}
impl Library {
    pub fn organize_apply(&self, id: &str) -> Result<OrganizeResult> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("실행 ID가 올바르지 않습니다."));
        }
        let j = Journal::open(self)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(j.dir.join("apply.lock"))?;
        file.try_lock()
            .map_err(|_| invalid("다른 장서 정리 작업이 실행 중입니다."))?;
        let plan: Plan = decode(&j.db.query_row(
            "SELECT plan FROM runs WHERE id=?",
            [id],
            |r| r.get::<_, String>(0),
        )?)?;
        if plan.catalog != self.catalog.overview()?.catalog_id {
            return Err(invalid("다른 카탈로그에서 만든 정리 계획입니다."));
        }
        if plan.stage == "Editions" && plan.proof_version != 2 {
            return Err(invalid(
                "판본 검사 기준이 갱신되었습니다. Editions 미리보기를 다시 실행해주세요.",
            ));
        }
        if j.step(id, "preview")?.0 == "scanning" {
            return Err(invalid(
                "미리보기가 완료되지 않았습니다. Resume으로 검사를 이어주세요.",
            ));
        }
        j.set(id, "apply", "started", "")?;
        if (!plan.additions.is_empty() || !plan.choices.is_empty())
            && j.step(id, "backup")?.0 != "done"
        {
            let backup = self.create_backup()?;
            j.set(id, "backup", "done", &backup.path)?;
        }
        for a in &plan.additions {
            if let Err(e) = register(self, &j, id, a) {
                j.set(id, &format!("add:{}", a.book.id), "held", &e.to_string())?;
            }
        }
        if !plan.choices.is_empty() {
            self.catalog.refresh_curation()?;
        }
        for (i, c) in plan.choices.iter().enumerate() {
            report("영구삭제 검증", i, plan.choices.len());
            if let Err(e) = clean(self, &j, id, c) {
                let (state, _) = j.step(id, &c.lose.id)?;
                if state == "purging" {
                    j.set(id, &format!("error:{}", c.lose.id), "retry", &e.to_string())?;
                } else {
                    j.set(id, &c.lose.id, "held", &e.to_string())?;
                }
            } else {
                j.db.execute(
                    "DELETE FROM steps WHERE run=? AND key=?",
                    params![id, format!("error:{}", c.lose.id)],
                )?;
            }
        }
        report("영구삭제 검증", plan.choices.len(), plan.choices.len());
        finish_titles(self, &j, id, &plan)?;
        self.catalog.refresh_curation()?;
        j.result(id, &plan)
    }
}
