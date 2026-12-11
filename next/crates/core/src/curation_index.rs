use crate::curation::*;
use crate::{Catalog, CatalogError, mutation, normalize};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;
use std::collections::BTreeMap;

fn text(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match &v[*key] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}
pub(crate) fn source_fact(
    provider: String,
    id: String,
    token: Option<String>,
    v: &Value,
) -> SourceFact {
    SourceFact {
        provider,
        id,
        token: token.map(|t| t.to_ascii_lowercase()),
        parent: text(v, &["parent_gid", "parentGalleryId"]),
        parent_token: text(v, &["parent_key", "parentToken", "parent_token"])
            .map(|s| s.to_ascii_lowercase()),
        current: text(v, &["current_gid", "currentGalleryId"]),
        current_token: text(v, &["current_key", "currentToken", "current_token"])
            .map(|s| s.to_ascii_lowercase()),
        first: text(v, &["first_gid", "firstGalleryId"]),
        first_token: text(v, &["first_key", "firstToken", "first_token"])
            .map(|s| s.to_ascii_lowercase()),
    }
}
pub(crate) fn aliases(db: &Connection) -> Result<BTreeMap<String, (String, String)>, CatalogError> {
    Ok(db
        .prepare("SELECT alias_key,target_key,target_name FROM artist_aliases")?
        .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
        .collect::<Result<_, _>>()?)
}
pub(crate) fn artist_names(db: &Connection, file: &str) -> Result<Vec<String>, CatalogError> {
    let edition: String = db.query_row("SELECT edition_id FROM files WHERE id=?", [file], |r| {
        r.get(0)
    })?;
    let manual: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM edition_artist_overrides WHERE edition_id=?)",
        [&edition],
        |r| r.get(0),
    )?;
    let sql = if manual {
        "SELECT name FROM edition_manual_artists WHERE edition_id=? ORDER BY artist_key"
    } else {
        "SELECT name FROM edition_artists WHERE edition_id=? ORDER BY name"
    };
    let names = db
        .prepare(sql)?
        .query_map([&edition], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names
        .into_iter()
        .filter(|name| crate::archive_artist::has_artist_credit(name, manual))
        .collect())
}
pub(crate) fn visible_artists(db: &Connection, file: &str) -> Result<Vec<String>, CatalogError> {
    let names = artist_names(db, file)?;
    let aliases = aliases(db)?;
    let mut values = names
        .into_iter()
        .map(|n| {
            let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
            let (key, label) = alias(&n, &aliases)?;
            Ok(if key == normalize(&n) { n } else { label })
        })
        .collect::<Result<Vec<_>, CatalogError>>()?;
    values.sort();
    values.dedup();
    Ok(values)
}
pub(crate) fn books(db: &Connection) -> Result<Vec<Book>, CatalogError> {
    let names = aliases(db)?;
    let raw = db
        .prepare("SELECT record_json FROM curation_books ORDER BY edition_id")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    raw.into_iter()
        .map(|raw| {
            let mut b: Book = serde_json::from_str(&raw)?;
            b.artists = b
                .artists
                .iter()
                .map(|name| {
                    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                    let (key, label) = alias(&name, &names)?;
                    Ok(if key == normalize(&name) {
                        name.clone()
                    } else {
                        label
                    })
                })
                .collect::<Result<_, CatalogError>>()?;
            b.artists.sort();
            b.artists.dedup();
            Ok(b)
        })
        .collect()
}
pub(crate) fn book(db: &Connection, id: &str) -> Result<Book, CatalogError> {
    let raw: String = db.query_row(
        "SELECT record_json FROM curation_books WHERE edition_id=?",
        [id],
        |r| r.get(0),
    )?;
    let mut b: Book = serde_json::from_str(&raw)?;
    let names = aliases(db)?;
    b.artists = b
        .artists
        .iter()
        .map(|n| {
            let (key, label) = alias(n, &names)?;
            Ok(if key == normalize(n) {
                n.clone()
            } else {
                label
            })
        })
        .collect::<Result<Vec<_>, CatalogError>>()?;
    b.artists.sort();
    b.artists.dedup();
    Ok(b)
}
fn read_book(db: &Connection, id: &str) -> Result<Book, CatalogError> {
    let(work,title,language):(String,String,Option<String>)=db.query_row("SELECT e.work_id,coalesce(w.manual_title,w.display_title),e.language FROM editions e JOIN works w ON w.id=e.work_id WHERE e.id=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let manual: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM edition_artist_overrides WHERE edition_id=?)",
        [id],
        |r| r.get(0),
    )?;
    let sql = if manual {
        "SELECT name FROM edition_manual_artists WHERE edition_id=? ORDER BY artist_key"
    } else {
        "SELECT name FROM edition_artists WHERE edition_id=? ORDER BY name"
    };
    let artists = db
        .prepare(sql)?
        .query_map([id], |r| r.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    let files=db.prepare("SELECT f.id,f.file_state,f.native_stamp,f.sha256,CASE WHEN m.stamp=f.native_stamp THEN m.digest END FROM files f LEFT JOIN file_manifests m ON m.file_id=f.id WHERE f.edition_id=? ORDER BY f.id")?.query_map([id],|r|Ok(FileFact{id:r.get(0)?,state:r.get(1)?,stamp:r.get(2)?,sha:r.get(3)?,digest:r.get(4)?}))?.collect::<Result<Vec<_>,_>>()?;
    let mut pages=db.query_row("SELECT m.page_count FROM files f JOIN file_manifests m ON m.file_id=f.id AND m.stamp=f.native_stamp WHERE f.edition_id=? ORDER BY f.id LIMIT 1",[id],|r|r.get(0)).optional()?;
    let mut titles = vec![title.clone()];
    let mut sources = Vec::new();
    let mut stmt=db.prepare("SELECT g.provider,g.native_id,g.token,g.original_title,g.japanese_title,g.metadata_json FROM edition_sources es JOIN source_galleries g USING(provider,native_id) WHERE es.edition_id=? ORDER BY g.provider,g.native_id")?;
    for row in stmt.query_map([id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, String>(5)?,
        ))
    })? {
        let (provider, native, token, en, jp, raw) = row?;
        let v: Value = serde_json::from_str(&raw)?;
        for t in en
            .into_iter()
            .chain(jp)
            .chain(text(&v, &["title"]))
            .chain(text(&v, &["title_jpn", "titleJapanese"]))
        {
            if !t.trim().is_empty() {
                titles.push(t);
            }
        }
        if pages.is_none() {
            pages = text(&v, &["filecount", "fileCount"]).and_then(|s| s.parse::<u32>().ok());
        }
        sources.push(source_fact(provider, native, token, &v));
    }
    titles.sort();
    titles.dedup();
    Ok(Book {
        id: id.into(),
        work,
        title,
        titles,
        artists,
        language,
        pages,
        files,
        sources,
    })
}
pub(crate) const PENDING_RELATIONS: &str =
    "active=1 AND (state='pending' OR (state='accepted' AND stale=1))";

pub(crate) fn summary(db: &Connection, indexed: i64) -> Result<CurationSummary, CatalogError> {
    let count = |sql: &str| db.query_row(sql, [], |r| r.get(0));
    Ok(CurationSummary {
        editions: count("SELECT count(*) FROM editions")?,
        pending: count(&format!(
            "SELECT count(*) FROM curation_relations WHERE {PENDING_RELATIONS}"
        ))?,
        accepted: count("SELECT count(*) FROM curation_relations WHERE state='accepted'")?,
        rejected: count("SELECT count(*) FROM curation_relations WHERE state='rejected'")?,
        indexed,
    })
}
pub(crate) fn proof_current(db: &Connection, proof: &FileProof) -> Result<bool, CatalogError> {
    for (id, stamp) in [
        (&proof.left_file, &proof.left_stamp),
        (&proof.right_file, &proof.right_stamp),
    ] {
        let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM files WHERE id=? AND native_stamp=? AND file_state='available')",params![id,stamp],|r|r.get(0))?;
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(crate) fn refresh(tx: &Transaction<'_>) -> Result<i64, CatalogError> {
    let dirty = tx
        .prepare("SELECT edition_id FROM curation_dirty ORDER BY edition_id")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let changed:bool=tx.query_row("SELECT (SELECT revision FROM curation_epoch WHERE id=1)<>(SELECT revision FROM catalog_meta WHERE id=1)",[],|r|r.get(0))?;
    if dirty.is_empty() && !changed {
        return Ok(0);
    }
    for id in &dirty {
        let b = read_book(tx, id)?;
        tx.execute("INSERT INTO curation_books VALUES(?,?,?,?) ON CONFLICT(edition_id) DO UPDATE SET title=excluded.title,record_json=excluded.record_json,fingerprint=excluded.fingerprint",params![id,b.title,serde_json::to_string(&b)?,b.fingerprint()])?;
        tx.execute("DELETE FROM curation_titles WHERE edition_id=?", [id])?;
        for title in &b.titles {
            let (key, family, volume) = title_key(title);
            if !key.is_empty() {
                tx.execute(
                    "INSERT OR IGNORE INTO curation_titles VALUES(?,?,?,?)",
                    params![id, key, family, volume],
                )?;
            }
        }
        tx.execute("DELETE FROM curation_artists WHERE edition_id=?", [id])?;
        for artist in &b.artists {
            tx.execute(
                "INSERT OR IGNORE INTO curation_artists VALUES(?,?,?)",
                params![id, artist, normalize(artist)],
            )?;
        }
    }
    tx.execute("DELETE FROM curation_dirty", [])?;
    let all = books(tx)?;
    let map: BTreeMap<_, _> = all.iter().map(|b| (b.id.clone(), b)).collect();
    let candidates = proposals(&all);
    for (id, p) in &candidates {
        save_proposal(tx, id, p, &map, None)?;
    }
    let old = tx
        .prepare("SELECT id,left_edition,right_edition,manual,proof_json FROM curation_relations")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, left, right, manual, proof) in old {
        if !candidates.contains_key(&id) {
            let valid = proof
                .as_ref()
                .map(|s| serde_json::from_str::<FileProof>(s))
                .transpose()?
                .map(|p| proof_current(tx, &p))
                .transpose()?
                .unwrap_or(false);
            tx.execute(
                "UPDATE curation_relations SET active=? WHERE id=?",
                params![manual || valid, id],
            )?;
        }
        if manual && let (Some(l), Some(r)) = (map.get(&left), map.get(&right)) {
            let fp = hash(&format!("{}{}", l.fingerprint(), r.fingerprint()));
            tx.execute(
                "UPDATE curation_relations SET stale=1,version=version+1,fingerprint=?2 WHERE id=?1 AND fingerprint<>?2",
                params![id, fp],
            )?;
        }
    }
    project(tx)?;
    tx.execute("UPDATE curation_epoch SET revision=(SELECT revision FROM catalog_meta WHERE id=1) WHERE id=1",[])?;
    Ok(dirty.len() as i64)
}
pub(crate) fn save_proposal(
    tx: &Transaction<'_>,
    id: &str,
    p: &Proposal,
    all: &BTreeMap<String, &Book>,
    comparison: Option<&PageComparison>,
) -> Result<(), CatalogError> {
    let l = all
        .get(&p.left)
        .ok_or_else(|| invalid("왼쪽 판본이 없습니다."))?;
    let r = all
        .get(&p.right)
        .ok_or_else(|| invalid("오른쪽 판본이 없습니다."))?;
    let fp = hash(&format!("{}{}", l.fingerprint(), r.fingerprint()));
    let old:Option<(String,bool,Option<String>,Option<String>)>=tx.query_row("SELECT fingerprint,manual,comparison_json,proof_json FROM curation_relations WHERE id=?",[id],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).optional()?;
    if let Some((ref previous, manual, ref cached, ref proof)) = old {
        if manual {
            let (a, b): (String, String) = tx.query_row(
                "SELECT left_edition,right_edition FROM curation_relations WHERE id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let current_fp = hash(&format!(
                "{}{}",
                book(tx, &a)?.fingerprint(),
                book(tx, &b)?.fingerprint()
            ));
            if previous != &current_fp {
                tx.execute("UPDATE curation_relations SET stale=1,version=version+1,fingerprint=?2 WHERE id=?1",params![id,current_fp])?;
            }
            return Ok(());
        }
        if comparison.is_none()
            && cached.is_some()
            && let Some(proof) = proof
            && proof_current(tx, &serde_json::from_str(proof)?)?
        {
            if previous != &fp {
                tx.execute(
                    "UPDATE curation_relations SET fingerprint=?,version=version+1 WHERE id=?",
                    params![fp, id],
                )?;
            }
            return Ok(());
        }
    }
    let proof = p.proof.as_ref().map(serde_json::to_string).transpose()?;
    let comparison = comparison.map(serde_json::to_string).transpose()?;
    tx.execute("INSERT INTO curation_relations(id,left_edition,right_edition,suggested_kind,confidence,reason,fingerprint,comparison_json,proof_json) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET left_edition=excluded.left_edition,right_edition=excluded.right_edition,suggested_kind=excluded.suggested_kind,confidence=excluded.confidence,reason=excluded.reason,fingerprint=excluded.fingerprint,comparison_json=excluded.comparison_json,proof_json=excluded.proof_json,stale=0,active=1,version=curation_relations.version+CASE WHEN curation_relations.fingerprint<>excluded.fingerprint OR curation_relations.suggested_kind<>excluded.suggested_kind OR curation_relations.confidence<>excluded.confidence OR coalesce(curation_relations.comparison_json,'')<>coalesce(excluded.comparison_json,'') THEN 1 ELSE 0 END",params![id,p.left,p.right,p.kind.code(),p.confidence,p.reason,fp,comparison,proof])?;
    Ok(())
}
pub(crate) struct Union {
    parent: BTreeMap<String, String>,
}
impl Union {
    pub fn new(ids: impl Iterator<Item = String>) -> Self {
        Self {
            parent: ids.map(|s| (s.clone(), s)).collect(),
        }
    }
    pub fn root(&self, id: &str) -> String {
        let mut key = id;
        while let Some(next) = self.parent.get(key) {
            if next == key {
                break;
            }
            key = next;
        }
        key.into()
    }
    pub fn join(&mut self, a: &str, b: &str) {
        let a = self.root(a);
        let b = self.root(b);
        if a != b {
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            self.parent.insert(hi, lo);
        }
    }
}
pub(crate) fn project(tx: &Transaction<'_>) -> Result<(), CatalogError> {
    let all = books(tx)?;
    let mut u = Union::new(all.iter().map(|b| b.id.clone()));
    for row in tx.prepare("SELECT left_edition,right_edition,chosen_kind FROM curation_relations WHERE state='accepted'")?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?{let(a,b,k)=row?;if RelationKind::parse(&k)?.same_work(){u.join(&a,&b);}}
    tx.execute("DELETE FROM edition_groups", [])?;
    for b in &all {
        tx.execute(
            "INSERT INTO edition_groups VALUES(?,?)",
            params![b.id, u.root(&b.id)],
        )?;
    }
    tx.execute("DELETE FROM effective_artists", [])?;
    let mut group_artists: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for b in &all {
        for name in &b.artists {
            group_artists
                .entry(u.root(&b.id))
                .or_default()
                .insert(normalize(name), name.clone());
        }
    }
    for b in &all {
        if let Some(names) = group_artists.get(&u.root(&b.id)) {
            for (key, name) in names {
                tx.execute(
                    "INSERT INTO effective_artists VALUES(?,?,?)",
                    params![b.id, key, name],
                )?;
            }
        }
    }
    tx.execute("DELETE FROM effective_series", [])?;
    tx.execute("INSERT OR REPLACE INTO effective_series SELECT sm.series_id,gm2.edition_id,min(sm.position) FROM series_members sm JOIN editions e ON e.work_id=sm.work_id JOIN edition_groups gm1 ON gm1.edition_id=e.id JOIN edition_groups gm2 ON gm2.group_id=gm1.group_id GROUP BY sm.series_id,gm2.edition_id",[])?;
    Ok(())
}
pub(crate) fn bump_without_metadata_change(tx: &Transaction<'_>) -> Result<(), CatalogError> {
    // Interest and judgment changes do not alter the relationship projection; preserve pending invalidation.
    tx.execute("UPDATE curation_epoch SET revision=revision+1 WHERE revision=(SELECT revision FROM catalog_meta WHERE id=1) AND NOT EXISTS(SELECT 1 FROM curation_dirty)",[])?;
    tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
    Ok(())
}
pub(crate) fn bump(tx: &Transaction<'_>) -> Result<(), CatalogError> {
    tx.execute("UPDATE catalog_meta SET revision=revision+1", [])?;
    tx.execute("UPDATE curation_epoch SET revision=-1", [])?;
    Ok(())
}
impl Catalog {
    pub fn refresh_curation(&self) -> Result<CurationSummary, CatalogError> {
        {
            let db = self.database.read()?;
            let dirty:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM curation_dirty) OR (SELECT revision FROM curation_epoch WHERE id=1)<>(SELECT revision FROM catalog_meta WHERE id=1)",[],|r|r.get(0))?;
            if !dirty {
                return summary(&db, 0);
            }
        }
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let n = refresh(&tx)?;
        let result = summary(&tx, n)?;
        tx.commit()?;
        Ok(result)
    }
}
