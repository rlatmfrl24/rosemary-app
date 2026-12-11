use crate::{Catalog, CatalogError};
use rusqlite::{params_from_iter, types::Value};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

pub fn normalize(text: &str) -> String {
    text.nfkc().flat_map(char::to_lowercase).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogQuery {
    pub text: String,
    pub collection: String,
    pub review: String,
    pub offset: u32,
    pub limit: u16,
    pub artist: Option<String>,
    pub series: Option<String>,
    pub favorites_only: bool,
}
impl Default for CatalogQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            collection: "all".into(),
            review: "all".into(),
            offset: 0,
            limit: 50,
            artist: None,
            series: None,
            favorites_only: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub file_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub collection: String,
    pub format: String,
    pub file_state: String,
    pub retained: bool,
    pub review_decision: String,
    pub review_applied: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    pub items: Vec<CatalogItem>,
    pub total: i64,
    pub revision: i64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceGallery {
    pub provider: String,
    pub native_id: String,
    pub original_title: Option<String>,
    pub japanese_title: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    #[serde(flatten)]
    pub item: CatalogItem,
    pub path: String,
    pub root_path: Option<String>,
    pub file_size: Option<i64>,
    pub modified_ns: Option<String>,
    #[serde(skip)]
    pub(crate) native_stamp: Option<String>,
    pub manual_title: Option<String>,
    pub tags: Vec<String>,
    pub sources: Vec<SourceGallery>,
}
impl std::ops::Deref for CatalogEntry {
    type Target = CatalogItem;
    fn deref(&self) -> &Self::Target {
        &self.item
    }
}

pub(crate) fn item(row: &rusqlite::Row<'_>) -> rusqlite::Result<CatalogItem> {
    let path: String = row.get(4)?;
    Ok(CatalogItem {
        file_id: row.get(0)?,
        title: row.get(1)?,
        artists: Vec::new(),
        collection: row.get(2)?,
        file_state: row.get(3)?,
        format: std::path::Path::new(&path)
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        retained: row.get(5)?,
        review_decision: row.get(6)?,
        review_applied: row.get(7)?,
    })
}
pub(crate) const SELECT: &str = "SELECT f.id,coalesce(w.manual_title,w.display_title),f.collection,f.file_state,f.current_path,f.retained,coalesce((SELECT nullif(decision,'clear') FROM file_reviews WHERE file_id=f.id),'unreviewed'),coalesce((SELECT applied_version=version FROM file_reviews WHERE file_id=f.id),0) FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id";
pub(crate) const ACTIVE_FILE_FILTER: &str =
    "f.file_state NOT IN ('source_removed','source_moved','deleted','trashed')";

impl CatalogQuery {
    pub(crate) fn predicates(&self) -> Result<(String, Vec<Value>), CatalogError> {
        if self.limit == 0
            || self.limit > 200
            || self.text.chars().count() > 512
            || !["all", "unreviewed", "keep", "discard", "applied"].contains(&self.review.as_str())
            || ![
                "all",
                "new",
                "store",
                "favorite",
                "favorite-artist",
                "inactive",
            ]
            .contains(&self.collection.as_str())
        {
            return Err(CatalogError::InvalidInput(
                "검색 조건이 올바르지 않습니다.".into(),
            ));
        }
        let mut predicates = vec![if self.collection == "inactive" {
            "f.file_state IN ('source_removed','source_moved','deleted')".to_owned()
        } else {
            ACTIVE_FILE_FILTER.to_owned()
        }];
        let mut values: Vec<Value> = Vec::new();
        match self.review.as_str() {
            "unreviewed"=>predicates.push("NOT EXISTS(SELECT 1 FROM file_reviews r WHERE r.file_id=f.id AND r.decision<>'clear')".into()),
            "keep"|"discard"=>{predicates.push("EXISTS(SELECT 1 FROM file_reviews r WHERE r.file_id=f.id AND r.decision=? AND coalesce(r.applied_version<>r.version,1))".into());values.push(self.review.clone().into());},
            "applied"=>predicates.push("EXISTS(SELECT 1 FROM file_reviews r WHERE r.file_id=f.id AND r.applied_version=r.version)".into()),
            _=>{}
        }
        if !["all", "inactive"].contains(&self.collection.as_str()) {
            predicates.push("f.collection=?".into());
            values.push(self.collection.clone().into());
        }
        if let Some(artist) = &self.artist {
            if artist.is_empty() || artist.chars().count() > 256 {
                return Err(CatalogError::InvalidInput(
                    "작가 필터를 확인해주세요.".into(),
                ));
            }
            predicates.push("EXISTS(SELECT 1 FROM effective_artists a WHERE a.edition_id=f.edition_id AND a.artist_key=?)".into());
            values.push(artist.clone().into());
        }
        if let Some(series) = &self.series {
            if series.is_empty() || series.len() > 128 {
                return Err(CatalogError::InvalidInput(
                    "시리즈 필터를 확인해주세요.".into(),
                ));
            }
            predicates.push("EXISTS(SELECT 1 FROM effective_series m WHERE m.edition_id=f.edition_id AND m.series_id=?)".into());
            values.push(series.clone().into());
        }
        if self.favorites_only {
            predicates.push("f.edition_id IN (SELECT e.id FROM work_favorites m JOIN editions e ON e.work_id=m.work_id UNION SELECT linked.edition_id FROM work_favorites m JOIN editions e ON e.work_id=m.work_id JOIN edition_groups g ON g.edition_id=e.id JOIN edition_groups linked ON linked.group_id=g.group_id)".into());
        }
        for term in normalize(&self.text).split_whitespace() {
            let source = if term.chars().count() >= 3 {
                values.push(format!("\"{}\"", term.replace('"', "\"\"")).into());
                "SELECT d.file_id FROM search_fts JOIN search_documents d ON d.id=search_fts.rowid WHERE search_fts MATCH ?"
            } else {
                values.push(term.to_owned().into());
                "SELECT file_id FROM search_documents WHERE instr(text,?)>0"
            };
            predicates.push(format!("(f.id IN ({source})
                OR f.edition_id IN (SELECT edition_id FROM effective_artists WHERE instr(artist_key,?)>0)
                OR f.edition_id IN (SELECT t.id FROM quick_title_search q JOIN editions t USING(work_id) WHERE instr(q.title_key,?)>0)
                OR f.edition_id IN (SELECT edition_id FROM edition_manual_tags WHERE instr(namespace||':'||value,?)>0))"));
            values.extend([
                term.to_owned().into(),
                term.to_owned().into(),
                term.to_owned().into(),
            ]);
        }
        Ok((predicates.join(" AND "), values))
    }

    pub(crate) fn title_order(&self, values: &mut Vec<Value>) -> &'static str {
        if let Some(series) = &self.series {
            values.push(series.clone().into());
            "coalesce((SELECT position FROM effective_series m WHERE m.series_id=? AND m.edition_id=f.edition_id),999999),coalesce(w.manual_title,w.sort_title),f.id"
        } else {
            "coalesce(w.manual_title,w.sort_title),f.id"
        }
    }
}

impl Catalog {
    pub fn query(&self, query: &CatalogQuery) -> Result<CatalogPage, CatalogError> {
        let (clause, mut values) = query.predicates()?;
        if query.artist.is_some() || query.series.is_some() {
            self.refresh_curation()?;
        }
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let total = tx.query_row(
            &format!("SELECT COUNT(*) FROM files f WHERE {clause}"),
            params_from_iter(&values),
            |r| r.get(0),
        )?;
        let revision = tx.query_row("SELECT revision FROM catalog_meta", [], |r| r.get(0))?;
        let order = query.title_order(&mut values);
        values.push(i64::from(query.limit).into());
        values.push(i64::from(query.offset).into());
        let mut stmt = tx.prepare(&format!(
            "{SELECT} WHERE {clause} ORDER BY {order} LIMIT ? OFFSET ?"
        ))?;
        let mut items = stmt
            .query_map(params_from_iter(&values), item)?
            .collect::<Result<Vec<_>, _>>()?;
        for entry in &mut items {
            entry.artists = crate::curation_index::visible_artists(&tx, &entry.file_id)?;
        }
        Ok(CatalogPage {
            items,
            total,
            revision,
        })
    }
    pub fn detail(&self, file_id: &str) -> Result<CatalogEntry, CatalogError> {
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        detail_from(&tx, file_id)
    }
}
// File operations need the registered identity and location, without display-only metadata.
pub(crate) fn registered_entry_from(
    tx: &rusqlite::Connection,
    file_id: &str,
) -> Result<CatalogEntry, CatalogError> {
    let entry = tx.query_row(&format!("{SELECT} WHERE f.id=?"), [file_id], item)?;
    let (path,root_path,file_size,modified_ns,manual_title,native_stamp)=tx.query_row("SELECT f.current_path,f.root_path,f.file_size,f.modified_ns,w.manual_title,f.native_stamp FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id WHERE f.id=?",[file_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    Ok(CatalogEntry {
        item: entry,
        path,
        root_path,
        file_size,
        modified_ns,
        native_stamp,
        manual_title,
        tags: Vec::new(),
        sources: Vec::new(),
    })
}

pub(crate) fn detail_from(
    tx: &rusqlite::Connection,
    file_id: &str,
) -> Result<CatalogEntry, CatalogError> {
    let mut entry = registered_entry_from(tx, file_id)?;
    entry.item.artists = crate::curation_index::visible_artists(tx, file_id)?;
    entry.tags=tx.prepare("SELECT namespace||':'||value FROM visible_edition_tags WHERE edition_id=(SELECT edition_id FROM files WHERE id=?) ORDER BY namespace,value")?.query_map([file_id],|r|r.get(0))?.collect::<Result<_,_>>()?;
    entry.sources=tx.prepare("SELECT s.provider,s.native_id,s.original_title,s.japanese_title FROM source_galleries s JOIN edition_sources e USING(provider,native_id) JOIN files f ON f.edition_id=e.edition_id WHERE f.id=? ORDER BY s.provider,s.native_id")?.query_map([file_id],|r|Ok(SourceGallery{provider:r.get(0)?,native_id:r.get(1)?,original_title:r.get(2)?,japanese_title:r.get(3)?}))?.collect::<Result<_,_>>()?;
    Ok(entry)
}
