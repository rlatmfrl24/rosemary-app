use crate::curation::*;
use crate::curation_index as index;
use crate::{Catalog, CatalogError, Library, LibraryError, mutation, paths, transfer};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

type RelationRow = (
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    String,
    i64,
    bool,
    Option<String>,
);
pub(crate) fn relation(db: &Connection, id: &str) -> Result<Relation, CatalogError> {
    let(left,right,kind,chosen,state,confidence,reason,version,stale,comparison):RelationRow=db.query_row("SELECT left_edition,right_edition,suggested_kind,chosen_kind,state,confidence,reason,version,stale,comparison_json FROM curation_relations WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?)))?;
    Ok(Relation {
        id: id.into(),
        left: index::book(db, &left)?.brief(),
        right: index::book(db, &right)?.brief(),
        suggested_kind: RelationKind::parse(&kind)?,
        chosen_kind: chosen.map(|s| RelationKind::parse(&s)).transpose()?,
        state,
        confidence,
        reason,
        version,
        stale,
        comparison: comparison.map(|s| serde_json::from_str(&s)).transpose()?,
    })
}
fn ensure_file_relation(
    tx: &Transaction<'_>,
    left_file: &str,
    right_file: &str,
    reason: &str,
) -> Result<String, CatalogError> {
    let edition = |file: &str| -> Result<String, CatalogError> {
        Ok(
            tx.query_row("SELECT edition_id FROM files WHERE id=?", [file], |r| {
                r.get(0)
            })?,
        )
    };
    let left = edition(left_file)?;
    let right = edition(right_file)?;
    if left == right {
        return Err(invalid("이미 같은 판본입니다."));
    }
    let id = pair_key(&left, &right);
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM curation_relations WHERE id=?)",
        [&id],
        |r| r.get(0),
    )?;
    if !exists {
        let a = index::book(tx, &left)?;
        let b = index::book(tx, &right)?;
        let mut p = infer(&a, &b).unwrap_or(Proposal {
            left: left.clone(),
            right: right.clone(),
            kind: RelationKind::Related,
            confidence: "hint".into(),
            reason: String::new(),
            proof: None,
        });
        p.confidence = "hint".into();
        p.proof = None;
        p.reason = reason.into();
        index::save_proposal(
            tx,
            &id,
            &p,
            &BTreeMap::from([(a.id.clone(), &a), (b.id.clone(), &b)]),
            None,
        )?;
    }
    Ok(id)
}

pub(crate) fn keep_separate(
    tx: &Transaction<'_>,
    left_file: &str,
    right_file: &str,
) -> Result<(), CatalogError> {
    let id = ensure_file_relation(
        tx,
        left_file,
        right_file,
        "개정판 비교에서 직접 판단한 작품 쌍입니다.",
    )?;
    require_relation_unlocked(tx, &id)?;
    let (version, was_accepted) = tx.query_row(
        "SELECT version,state='accepted' FROM curation_relations WHERE id=?",
        [&id],
        |r| Ok((r.get(0)?, r.get::<_, bool>(1)?)),
    )?;
    decide(tx, &id, version, &RelationDecision::Reject)?;
    if was_accepted {
        index::bump(tx)?;
        index::refresh(tx)?;
    } else {
        index::bump_without_metadata_change(tx)?;
    }
    Ok(())
}

impl Catalog {
    pub fn propose_relation(
        &self,
        left_file: &str,
        right_file: &str,
    ) -> Result<Relation, CatalogError> {
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        index::refresh(&tx)?;
        let id = ensure_file_relation(
            &tx,
            left_file,
            right_file,
            "직접 지정한 관계 후보입니다. 파일 내용 검사는 수행하지 않았습니다. 관계 종류와 방향을 확인한 후 승인해주세요.",
        )?;
        tx.execute(
            "UPDATE curation_relations SET manual=1,active=1 WHERE id=?",
            [&id],
        )?;
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let result = relation(&tx, &id)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn relation_page(&self, state: &str, offset: u32) -> Result<RelationPage, CatalogError> {
        self.relation_page_by_kind(state, None, offset)
    }
    pub fn relation_page_by_kind(
        &self,
        state: &str,
        kind: Option<RelationKind>,
        offset: u32,
    ) -> Result<RelationPage, CatalogError> {
        if !["pending", "accepted", "rejected", "all"].contains(&state) {
            return Err(invalid("관계 필터를 확인해주세요."));
        }
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let where_sql = match state {
            "pending" => index::PENDING_RELATIONS,
            "accepted" => "state='accepted'",
            "rejected" => "state='rejected'",
            _ => "active=1 OR manual=1",
        };
        let where_sql =
            format!("({where_sql}) AND (?1 IS NULL OR coalesce(chosen_kind,suggested_kind)=?1)");
        let kind = kind.map(RelationKind::code);
        let total = tx.query_row(
            &format!("SELECT count(*) FROM curation_relations WHERE {where_sql}"),
            [kind],
            |r| r.get(0),
        )?;
        let ids=tx.prepare(&format!("SELECT id FROM curation_relations WHERE {where_sql} ORDER BY CASE confidence WHEN 'source' THEN 0 WHEN 'content' THEN 1 ELSE 2 END,id LIMIT 50 OFFSET ?2"))?.query_map(params![kind,offset],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
        let items = ids
            .iter()
            .map(|id| relation(&tx, id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RelationPage {
            items,
            total,
            offset,
        })
    }
    pub fn incoming_relations(&self, key: &str) -> Result<Vec<IncomingRelation>, CatalogError> {
        self.refresh_curation()?;
        let db = self.database.read()?;
        let (gid, token, title, raw): (String, String, String, String) = db.query_row(
            "SELECT gid,token,title,metadata_json FROM visible_intake_items WHERE source_key=?",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let v: serde_json::Value = serde_json::from_str(&raw)?;
        let artists = v["tags"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| {
                        t.as_str()
                            .and_then(|s| s.strip_prefix("artist:"))
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut titles = vec![title.clone()];
        for k in ["title_jpn", "titleJapanese"] {
            if let Some(s) = v[k].as_str() {
                titles.push(s.into());
            }
        }
        let incoming = Book {
            id: "incoming".into(),
            work: String::new(),
            title,
            titles,
            artists,
            language: None,
            pages: v["filecount"].as_str().and_then(|s| s.parse().ok()),
            files: vec![],
            sources: vec![index::source_fact("e-hentai".into(), gid, Some(token), &v)],
        };
        let mut result = Vec::new();
        for b in index::books(&db)? {
            if let Some(p) = infer(&b, &incoming) {
                result.push(IncomingRelation {
                    related: b.brief(),
                    kind: p.kind,
                    confidence: p.confidence,
                    reason: p.reason,
                });
            }
        }
        result.sort_by_key(|r| {
            (
                if r.confidence == "source" { 0 } else { 1 },
                r.related.edition_id.clone(),
            )
        });
        result.truncate(50);
        Ok(result)
    }
    pub fn book_organization(&self, file_id: &str) -> Result<BookOrganization, CatalogError> {
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let (edition, path): (String, String) = tx.query_row(
            "SELECT edition_id,current_path FROM files WHERE id=?",
            [file_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let b = index::book(&tx, &edition)?;
        let ids=tx.prepare("SELECT b.edition_id FROM edition_groups a JOIN edition_groups b USING(group_id) WHERE a.edition_id=? ORDER BY b.edition_id")?.query_map([&edition],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
        let editions = ids
            .iter()
            .map(|id| index::book(&tx, id).map(|b| b.brief()))
            .collect::<Result<Vec<_>, _>>()?;
        let source_artists = tx
            .prepare("SELECT name FROM edition_artists WHERE edition_id=? ORDER BY name")?
            .query_map([&edition], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        let artist_override = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM edition_artist_overrides WHERE edition_id=?)",
            [&edition],
            |r| r.get(0),
        )?;
        let artist_candidate = if b.artists.is_empty() && source_artists.is_empty() {
            let titles = tx
                .prepare(
                    "SELECT g.original_title,g.japanese_title FROM edition_sources s
                     JOIN source_galleries g USING(provider,native_id)
                     WHERE s.edition_id=? ORDER BY g.provider,g.native_id",
                )?
                .query_map([&edition], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            crate::archive_artist::suggest(
                Path::new(&path),
                titles
                    .iter()
                    .flat_map(|(original, japanese)| [original.as_deref(), japanese.as_deref()])
                    .flatten(),
            )
        } else {
            None
        };
        let series=tx.prepare("SELECT s.id,s.name,m.position FROM effective_series m JOIN book_series s ON s.id=m.series_id WHERE m.edition_id=? ORDER BY s.name_key,s.id")?.query_map([&edition],|r|Ok(SeriesMembership{id:r.get(0)?,name:r.get(1)?,position:r.get(2)?}))?.collect::<Result<Vec<_>,_>>()?;
        let relation_ids=tx.prepare("SELECT id FROM curation_relations WHERE (left_edition=?1 OR right_edition=?1) AND (active=1 OR manual=1) ORDER BY id LIMIT 100")?.query_map([&edition],|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
        let relations = relation_ids
            .iter()
            .map(|id| relation(&tx, id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(BookOrganization {
            edition_id: edition,
            artists: b.artists,
            source_artists,
            artist_override,
            artist_candidate,
            editions,
            series,
            relations,
        })
    }
}

fn validate_graph(db: &Connection) -> Result<(), CatalogError> {
    let ids = db
        .prepare("SELECT id FROM editions")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut u = index::Union::new(ids.into_iter());
    let mut different = Vec::new();
    let mut revision = BTreeMap::<String, Vec<String>>::new();
    let mut sequel = BTreeMap::<String, Vec<String>>::new();
    for row in db.prepare("SELECT left_edition,right_edition,chosen_kind,state FROM curation_relations WHERE state IN ('accepted','rejected')")?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,String>(3)?)))?{
  let(a,b,k,state)=row?;if state=="rejected"{different.push((a,b));continue;}let kind=RelationKind::parse(k.as_deref().ok_or_else(||invalid("관계 종류가 없습니다."))?)?;
  if kind.same_work(){u.join(&a,&b);}
  if kind==RelationKind::Sequel{different.push((a.clone(),b.clone()));sequel.entry(a).or_default().push(b);}else if kind.directed(){revision.entry(a).or_default().push(b);}
 }
    for (a, b) in different {
        if u.root(&a) == u.root(&b) {
            return Err(invalid(
                "다른 작품/후속편 결정과 모순되는 묶음입니다. 기존 관계를 먼저 수정해주세요.",
            ));
        }
    }
    let mut grouped_sequel: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (a, targets) in sequel {
        for b in targets {
            grouped_sequel
                .entry(u.root(&a))
                .or_default()
                .push(u.root(&b));
        }
    }
    for graph in [revision, grouped_sequel] {
        let mut incoming = BTreeMap::<String, usize>::new();
        for (a, targets) in &graph {
            incoming.entry(a.clone()).or_default();
            for b in targets {
                *incoming.entry(b.clone()).or_default() += 1;
            }
        }
        let mut queue = incoming
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(s, _)| s.clone())
            .collect::<Vec<_>>();
        let mut count = 0;
        while let Some(node) = queue.pop() {
            count += 1;
            if let Some(targets) = graph.get(&node) {
                for target in targets {
                    let n = incoming.get_mut(target).unwrap();
                    *n -= 1;
                    if *n == 0 {
                        queue.push(target.clone());
                    }
                }
            }
        }
        if count != incoming.len() {
            return Err(invalid(
                "개정/후속편 관계가 순환합니다. 방향을 확인해주세요.",
            ));
        }
    }
    Ok(())
}
fn decide(
    tx: &Transaction<'_>,
    id: &str,
    version: i64,
    decision: &RelationDecision,
) -> Result<(), CatalogError> {
    let current = relation(tx, id)?;
    if current.version != version {
        return Err(invalid(
            "후보가 변경되었습니다. 최신 근거를 다시 확인해주세요.",
        ));
    }
    let (left, right) = match decision {
        RelationDecision::Approve { reverse: true, .. } => (
            current.right.edition_id.clone(),
            current.left.edition_id.clone(),
        ),
        _ => (
            current.left.edition_id.clone(),
            current.right.edition_id.clone(),
        ),
    };
    let fp = hash(&format!(
        "{}{}",
        index::book(tx, &left)?.fingerprint(),
        index::book(tx, &right)?.fingerprint()
    ));
    let (state, kind, manual) = match decision {
        RelationDecision::Approve { kind, .. } => ("accepted", Some(kind.code()), true),
        RelationDecision::Reject => ("rejected", None, true),
        RelationDecision::Reset => ("pending", None, false),
    };
    if matches!(decision, RelationDecision::Approve { reverse: true, .. }) {
        if let Some(mut comparison) = current.comparison.clone() {
            std::mem::swap(&mut comparison.left_pages, &mut comparison.right_pages);
            std::mem::swap(&mut comparison.added, &mut comparison.removed);
            tx.execute(
                "UPDATE curation_relations SET comparison_json=? WHERE id=?",
                params![serde_json::to_string(&comparison)?, id],
            )?;
        }
        let proof: Option<String> = tx.query_row(
            "SELECT proof_json FROM curation_relations WHERE id=?",
            [id],
            |r| r.get(0),
        )?;
        if let Some(proof) = proof {
            let mut p: FileProof = serde_json::from_str(&proof)?;
            std::mem::swap(&mut p.left_file, &mut p.right_file);
            std::mem::swap(&mut p.left_stamp, &mut p.right_stamp);
            tx.execute(
                "UPDATE curation_relations SET proof_json=? WHERE id=?",
                params![serde_json::to_string(&p)?, id],
            )?;
        }
    }
    tx.execute("UPDATE curation_relations SET left_edition=?,right_edition=?,chosen_kind=?,state=?,manual=?,stale=0,active=1,fingerprint=?,version=version+1 WHERE id=?",params![left,right,kind,state,manual,fp,id])?;
    validate_graph(tx)?;
    if current.state == "rejected" && state != "rejected" {
        // Invalidating the receipt prevents a delayed retry from undoing a manual reset.
        tx.execute(
            "DELETE FROM quick_curation_operations WHERE kind='revision'
             AND json_extract(action_json,'$.type')='keepSeparate'
             AND EXISTS(SELECT 1 FROM files a, files b
               WHERE a.id=json_extract(candidate_json,'$.books[0].fileId')
               AND b.id=json_extract(candidate_json,'$.books[1].fileId') AND
               ((a.edition_id=?1 AND b.edition_id=?2) OR (a.edition_id=?2 AND b.edition_id=?1)))",
            params![left, right],
        )?;
    }
    if let RelationDecision::Approve {
        kind: RelationKind::Sequel,
        series_id,
        ..
    } = decision
    {
        let series = series_id
            .as_ref()
            .ok_or_else(|| invalid("후속편을 묶을 시리즈를 선택해주세요."))?;
        let found: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM book_series WHERE id=?)",
            [series],
            |r| r.get(0),
        )?;
        if !found {
            return Err(invalid("선택한 시리즈를 찾지 못했습니다."));
        }
        for edition in [&left, &right] {
            let b = index::book(tx, edition)?;
            let volume = title_key(&b.title).2;
            tx.execute(
                "INSERT OR IGNORE INTO series_members VALUES(?,?,?)",
                params![series, b.work, volume],
            )?;
        }
    }
    tx.execute(
        "INSERT INTO relation_history(relation_id,version,decision_json) VALUES(?,?,?)",
        params![id, version + 1, serde_json::to_string(decision)?],
    )?;
    Ok(())
}

pub(crate) fn connect_quick_pair(
    tx: &Transaction<'_>,
    loser: &str,
    keeper: &str,
    kind: RelationKind,
) -> Result<(), CatalogError> {
    let edition = |file: &str| -> rusqlite::Result<String> {
        tx.query_row("SELECT edition_id FROM files WHERE id=?", [file], |r| {
            r.get(0)
        })
    };
    let left = edition(loser)?;
    let right = edition(keeper)?;
    if left == right {
        return Ok(());
    }
    let conflict: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM effective_series a JOIN effective_series b USING(series_id)
         WHERE a.edition_id=? AND b.edition_id=? AND a.position<>b.position)",
        params![left, right],
        |r| r.get(0),
    )?;
    if conflict {
        return Err(invalid(
            "같은 시리즈에서 서로 다른 번호로 등록된 작품입니다.",
        ));
    }
    let id = pair_key(&left, &right);
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM curation_relations WHERE id=?)",
        [&id],
        |r| r.get(0),
    )?;
    if exists {
        let current = relation(tx, &id)?;
        if current.state == "accepted" && current.chosen_kind.is_some_and(RelationKind::same_work) {
            return Ok(());
        }
        if current.state == "rejected" || current.state == "accepted" {
            return Err(invalid(
                "이미 확정한 관계와 모순됩니다. 기존 관계를 먼저 확인해주세요.",
            ));
        }
    } else {
        let a = index::book(tx, &left)?;
        let b = index::book(tx, &right)?;
        index::save_proposal(
            tx,
            &id,
            &Proposal {
                left: left.clone(),
                right: right.clone(),
                kind,
                confidence: "content".into(),
                reason: "두 압축 파일을 비교한 후 사용자가 남길 판본을 지정했습니다.".into(),
                proof: None,
            },
            &BTreeMap::from([(left.clone(), &a), (right.clone(), &b)]),
            None,
        )?;
    }
    let current = relation(tx, &id)?;
    decide(
        tx,
        &id,
        current.version,
        &RelationDecision::Approve {
            kind,
            series_id: None,
            reverse: current.left.edition_id != left,
        },
    )
}

pub(crate) fn is_quick_pair_connected(
    db: &Connection,
    loser: &str,
    keeper: &str,
) -> Result<bool, CatalogError> {
    let (left, right): (String, String) = db.query_row(
        "SELECT a.edition_id,b.edition_id FROM files a JOIN files b ON b.id=?2 WHERE a.id=?1",
        params![loser, keeper],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if left == right {
        return Ok(true);
    }
    let connected: Option<String> = db
        .query_row(
            "SELECT chosen_kind FROM curation_relations WHERE id=? AND state='accepted'",
            [pair_key(&left, &right)],
            |r| r.get(0),
        )
        .optional()?;
    connected
        .map(|kind| RelationKind::parse(&kind).map(RelationKind::same_work))
        .transpose()
        .map(|v| v.unwrap_or(false))
}

fn require_relation_unlocked(db: &Connection, id: &str) -> Result<(), CatalogError> {
    let busy: bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM curation_relations r JOIN files f ON f.edition_id IN (r.left_edition,r.right_edition)
         JOIN quick_curation_file_locks q ON q.file_id=f.id WHERE r.id=?)",
        [id],|r| r.get(0),
    )?;
    if busy {
        return Err(invalid(
            "파일 정리 작업이 진행 중입니다. 작업이 끝난 뒤 관계를 변경해주세요.",
        ));
    }
    Ok(())
}
pub(crate) fn locked_proof(
    c: &Catalog,
    id: &str,
) -> Result<Vec<(transfer::Directories, File)>, LibraryError> {
    let db = c.database.read()?;
    let proof: Option<String> = db.query_row(
        "SELECT proof_json FROM curation_relations WHERE id=?",
        [id],
        |r| r.get(0),
    )?;
    let Some(proof) = proof else {
        return Ok(Vec::new());
    };
    let p: FileProof = serde_json::from_str(&proof).map_err(CatalogError::from)?;
    let l = Library::new(c.clone());
    let mut held = Vec::new();
    for (file_id, stamp) in [
        (&p.left_file, &p.left_stamp),
        (&p.right_file, &p.right_stamp),
    ] {
        let e = l.checked_entry(file_id)?;
        let path = Path::new(&e.path);
        let dirs = transfer::read_only_directories(
            path.parent()
                .ok_or_else(|| invalid("파일 폴더가 없습니다."))?,
        )?;
        let file = transfer::locked_file(path, false)?;
        if paths::identity(path)?.stamp != *stamp {
            return Err(LibraryError::Invalid(
                "비교 이후 파일이 변경되었습니다. 다시 비교해주세요.".into(),
            ));
        }
        held.push((dirs, file));
    }
    Ok(held)
}
impl Library {
    pub fn decide_relation(
        &self,
        id: &str,
        version: i64,
        decision: &RelationDecision,
    ) -> Result<Relation, LibraryError> {
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction()?;
        require_relation_unlocked(&tx, id)?;
        index::refresh(&tx)?;
        let _files = if matches!(decision, RelationDecision::Approve { .. }) {
            locked_proof(&self.catalog, id)?
        } else {
            Vec::new()
        };
        decide(&tx, id, version, decision)?;
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let result = relation(&tx, id)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn accept_relations(&self, items: &[(String, i64)]) -> Result<Vec<Relation>, LibraryError> {
        if items.is_empty() || items.len() > 200 {
            return Err(invalid("확정할 후보는 1~200개를 선택해주세요.").into());
        }
        let _lock = mutation::lock(&self.catalog.database)?;
        let mut db = self.catalog.database.write()?;
        let tx = db.transaction()?;
        index::refresh(&tx)?;
        let mut held = Vec::new();
        let mut seen = BTreeSet::new();
        for (id, version) in items {
            require_relation_unlocked(&tx, id)?;
            if !seen.insert(id) {
                return Err(invalid("같은 후보를 중복 선택했습니다.").into());
            }
            let row = relation(&tx, id)?;
            if row.confidence == "hint" || row.stale || row.suggested_kind == RelationKind::Sequel {
                return Err(invalid("불확실한 후보는 개별 검토해주세요.").into());
            }
            held.extend(locked_proof(&self.catalog, id)?);
            decide(
                &tx,
                id,
                *version,
                &RelationDecision::Approve {
                    kind: row.suggested_kind,
                    series_id: None,
                    reverse: false,
                },
            )?;
        }
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let result = items
            .iter()
            .map(|(id, _)| relation(&tx, id))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(result)
    }
}
