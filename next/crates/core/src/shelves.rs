use crate::creator_shelves::{ShelfRole, registered_series, series_with_uncredited_works};
use crate::curation::*;
use crate::curation_index as index;
use crate::{
    Catalog, CatalogError, archive_trash::STORED_COLLECTIONS, mutation, normalize,
    query::ACTIVE_FILE_FILTER,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const SERIES_PAGE_SIZE: u32 = 50;
const SHELF_PREVIEW_LIMIT: i64 = 8;

pub(crate) fn shelf_collections(include_new: bool) -> String {
    if include_new {
        format!("{STORED_COLLECTIONS},'new'")
    } else {
        STORED_COLLECTIONS.to_owned()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfWorkPreview {
    pub file_id: String,
    pub title: String,
    pub can_preview: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesShelf {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub work_count: i64,
    pub previews: Vec<ShelfWorkPreview>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesShelfPage {
    pub items: Vec<SeriesShelf>,
    pub total: i64,
    pub offset: u32,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SeriesShelfFilter {
    #[default]
    All,
    Circle,
    Joint,
    Uncredited,
}

pub(crate) enum ShelfKind {
    Artist,
    Series,
}

#[derive(Default)]
pub(crate) struct ShelfWorks {
    pub work_count: i64,
    pub previews: Vec<ShelfWorkPreview>,
}

pub(crate) fn shelf_works(
    db: &Connection,
    kind: ShelfKind,
    ids: &[&str],
) -> Result<BTreeMap<String, ShelfWorks>, CatalogError> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let keys = serde_json::to_string(ids)?;
    let collections = shelf_collections(matches!(kind, ShelfKind::Series));
    let (membership, order) = match kind {
        ShelfKind::Artist => (
            "SELECT a.artist_key,a.edition_id,NULL FROM json_each(?1) requested
             JOIN effective_artists a ON a.artist_key=requested.value",
            "can_preview DESC,sort_title,file_id",
        ),
        ShelfKind::Series => (
            "SELECT s.series_id,s.edition_id,s.position FROM json_each(?1) requested
             JOIN effective_series s ON s.series_id=requested.value",
            "position IS NULL,position,sort_title,file_id",
        ),
    };
    // Pick a file for each confirmed work before counting and limiting the previews.
    let mut statement = db.prepare(&format!(
        "WITH members(shelf_id,edition_id,position) AS ({membership}),
         candidates AS (
            SELECT m.shelf_id,m.position,coalesce(g.group_id,e.work_id) AS work_key,
                   f.id AS file_id,coalesce(w.manual_title,w.display_title) AS title,
                   coalesce(w.manual_title,w.sort_title) AS sort_title,
                   f.file_state='available' AS available,
                   f.collection='new' AS incoming,
                   f.file_state='available' AND (
                       lower(f.current_path) LIKE '%.zip' OR lower(f.current_path) LIKE '%.cbz'
                   ) AS can_preview
            FROM members m
            JOIN editions e ON e.id=m.edition_id
            JOIN works w ON w.id=e.work_id
            JOIN files f ON f.edition_id=e.id
            LEFT JOIN edition_groups g ON g.edition_id=e.id
            WHERE f.collection IN ({collections}) AND {ACTIVE_FILE_FILTER}
        ), ranked_files AS (
            SELECT *,row_number() OVER (
                PARTITION BY shelf_id,work_key
                ORDER BY can_preview DESC,available DESC,incoming,sort_title,file_id
            ) AS file_rank
            FROM candidates
        ), ranked_works AS (
            SELECT *,count(*) OVER (PARTITION BY shelf_id) AS work_count,
                   row_number() OVER (PARTITION BY shelf_id ORDER BY {order}) AS work_rank
            FROM ranked_files WHERE file_rank=1
        )
        SELECT shelf_id,work_count,file_id,title,can_preview
        FROM ranked_works WHERE work_rank<=?2 ORDER BY shelf_id,work_rank"
    ))?;
    let rows = statement.query_map(params![keys, SHELF_PREVIEW_LIMIT], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            ShelfWorkPreview {
                file_id: row.get(2)?,
                title: row.get(3)?,
                can_preview: row.get(4)?,
            },
        ))
    })?;
    let mut works = BTreeMap::<String, ShelfWorks>::new();
    for row in rows {
        let (id, work_count, preview) = row?;
        let entry = works.entry(id).or_default();
        entry.work_count = work_count;
        entry.previews.push(preview);
    }
    Ok(works)
}

pub(crate) fn name(value: &str) -> Result<String, CatalogError> {
    let n = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 200 || n.chars().any(char::is_control) {
        return Err(invalid("이름은 1~200자로 입력해주세요."));
    }
    Ok(n)
}

pub(crate) fn series_group(
    db: &Connection,
    id: String,
    name: String,
) -> Result<ShelfGroup, CatalogError> {
    let (works, files) = db.query_row(
        "SELECT count(DISTINCT g.group_id),count(DISTINCT f.id) FROM effective_series m
         JOIN edition_groups g ON g.edition_id=m.edition_id LEFT JOIN files f ON f.edition_id=m.edition_id WHERE m.series_id=?",
        [&id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(ShelfGroup {
        id,
        name,
        works,
        files,
    })
}

impl Catalog {
    pub fn series_shelves(
        &self,
        query: &str,
        offset: u32,
    ) -> Result<SeriesShelfPage, CatalogError> {
        self.filtered_series_shelves(query, offset, SeriesShelfFilter::All)
    }

    pub fn filtered_series_shelves(
        &self,
        query: &str,
        offset: u32,
        filter: SeriesShelfFilter,
    ) -> Result<SeriesShelfPage, CatalogError> {
        if query.chars().count() > 500 || !offset.is_multiple_of(SERIES_PAGE_SIZE) {
            return Err(invalid("시리즈 검색 조건을 확인해주세요."));
        }
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let key = normalize(query.trim());
        let uncredited = if filter == SeriesShelfFilter::Uncredited {
            series_with_uncredited_works(&tx)?
        } else {
            BTreeSet::new()
        };
        let mut names = registered_series(&tx)?;
        names.retain(|series| {
            let placement = series.placement.as_ref();
            let role = placement.map(|p| p.role);
            let included = match filter {
                SeriesShelfFilter::All => true,
                SeriesShelfFilter::Circle => role == Some(ShelfRole::Circle),
                SeriesShelfFilter::Joint => role == Some(ShelfRole::Joint),
                SeriesShelfFilter::Uncredited => uncredited.contains(&series.id),
            };
            included
                && (key.is_empty()
                    || normalize(&series.name).contains(&key)
                    || placement.is_some_and(|p| {
                        normalize(&p.name).contains(&key)
                            || p.label
                                .as_ref()
                                .is_some_and(|label| normalize(label).contains(&key))
                    }))
        });
        let total = names.len();
        let page_size = SERIES_PAGE_SIZE as usize;
        let offset = (offset as usize).min(total.saturating_sub(1) / page_size * page_size);
        let page = &names[offset..total.min(offset + page_size)];
        let ids = page.iter().map(|s| s.id.as_str()).collect::<Vec<_>>();
        let mut works = shelf_works(&tx, ShelfKind::Series, &ids)?;
        let items = page
            .iter()
            .map(|s| {
                let ShelfWorks {
                    work_count,
                    previews,
                } = works.remove(&s.id).unwrap_or_default();
                SeriesShelf {
                    id: s.id.clone(),
                    name: s.name.clone(),
                    label: s.placement.as_ref().and_then(|p| p.label.clone()),
                    work_count,
                    previews,
                }
            })
            .collect();
        Ok(SeriesShelfPage {
            items,
            total: total as i64,
            offset: offset as u32,
        })
    }

    pub fn group_page(
        &self,
        kind: &str,
        query: &str,
        offset: u32,
    ) -> Result<GroupPage, CatalogError> {
        if !["artist", "series"].contains(&kind) || query.chars().count() > 200 {
            return Err(invalid("모아보기 조건을 확인해주세요."));
        }
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let key = normalize(query);
        let base = if kind == "artist" {
            "SELECT a.artist_key AS id,min(a.name) AS name,count(DISTINCT g.group_id) AS works,count(DISTINCT f.id) AS files FROM effective_artists a JOIN edition_groups g ON g.edition_id=a.edition_id LEFT JOIN files f ON f.edition_id=a.edition_id GROUP BY a.artist_key"
        } else {
            "SELECT s.id,s.name,count(DISTINCT g.group_id) AS works,count(DISTINCT f.id) AS files FROM book_series s LEFT JOIN effective_series m ON m.series_id=s.id LEFT JOIN edition_groups g ON g.edition_id=m.edition_id LEFT JOIN files f ON f.edition_id=m.edition_id GROUP BY s.id"
        };
        let rows = tx
            .prepare(&format!(
                "SELECT id,name,works,files FROM ({base}) ORDER BY name,id"
            ))?
            .query_map([], |r| {
                Ok(ShelfGroup {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    works: r.get(2)?,
                    files: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = rows
            .into_iter()
            .filter(|r| normalize(&r.name).contains(&key))
            .collect::<Vec<_>>();
        let total = rows.len() as i64;
        let items = rows.drain(..).skip(offset as usize).take(50).collect();
        Ok(GroupPage {
            items,
            total,
            offset,
        })
    }
    pub fn set_artist_alias(
        &self,
        from: &str,
        to: Option<&str>,
    ) -> Result<CurationSummary, CatalogError> {
        let from = normalize(&name(from)?);
        let target = to.map(name).transpose()?;
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        if let Some(target) = target {
            let key = normalize(&target);
            if key == from {
                return Err(invalid("같은 이름은 별칭으로 연결할 수 없습니다."));
            }
            tx.execute("INSERT INTO artist_aliases VALUES(?,?,?) ON CONFLICT(alias_key) DO UPDATE SET target_key=excluded.target_key,target_name=excluded.target_name",params![from,key,target])?;
        } else {
            tx.execute("DELETE FROM artist_aliases WHERE alias_key=?", [&from])?;
        }
        let aliases = index::aliases(&tx)?;
        for key in aliases.keys() {
            alias(key, &aliases)?;
        }
        index::bump(&tx)?;
        let n = index::refresh(&tx)?;
        let r = index::summary(&tx, n)?;
        tx.commit()?;
        Ok(r)
    }
    pub fn set_book_artists(
        &self,
        file_id: &str,
        names: Option<Vec<String>>,
    ) -> Result<CurationSummary, CatalogError> {
        if names.as_ref().is_some_and(|n| n.len() > 50) {
            return Err(invalid("작가는 최대 50명까지 지정할 수 있습니다."));
        }
        let names = names
            .map(|v| v.iter().map(|s| name(s)).collect::<Result<Vec<_>, _>>())
            .transpose()?;
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let id: String =
            tx.query_row("SELECT edition_id FROM files WHERE id=?", [file_id], |r| {
                r.get(0)
            })?;
        tx.execute(
            "DELETE FROM edition_manual_artists WHERE edition_id=?",
            [&id],
        )?;
        tx.execute(
            "DELETE FROM edition_artist_overrides WHERE edition_id=?",
            [&id],
        )?;
        if let Some(names) = names {
            tx.execute("INSERT INTO edition_artist_overrides VALUES(?)", [&id])?;
            let mut seen = BTreeSet::new();
            for n in names {
                let key = normalize(&n);
                if seen.insert(key.clone()) {
                    tx.execute(
                        "INSERT INTO edition_manual_artists VALUES(?,?,?)",
                        params![id, n, key],
                    )?;
                }
            }
        }
        tx.execute("INSERT OR IGNORE INTO curation_dirty VALUES(?)", [&id])?;
        index::bump(&tx)?;
        let n = index::refresh(&tx)?;
        let r = index::summary(&tx, n)?;
        tx.commit()?;
        Ok(r)
    }
    pub fn save_series(&self, id: Option<&str>, value: &str) -> Result<ShelfGroup, CatalogError> {
        self.write_series(id, value, None)
    }

    pub fn create_series_for_book(
        &self,
        value: &str,
        file: &str,
        position: Option<u32>,
    ) -> Result<ShelfGroup, CatalogError> {
        if position.is_some_and(|n| n > 99999) {
            return Err(invalid("시리즈 순서는 0~99999입니다."));
        }
        self.write_series(None, value, Some((file, position)))
    }

    fn write_series(
        &self,
        id: Option<&str>,
        value: &str,
        first_book: Option<(&str, Option<u32>)>,
    ) -> Result<ShelfGroup, CatalogError> {
        let value = name(value)?;
        let key = normalize(&value);
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let exists: Option<String> = tx
            .query_row("SELECT id FROM book_series WHERE name_key=?", [&key], |r| {
                r.get(0)
            })
            .optional()?;
        if exists
            .as_deref()
            .is_some_and(|existing| Some(existing) != id)
        {
            return Err(invalid(
                "같은 이름의 시리즈가 있습니다. 기존 시리즈를 선택하거나 이름을 구분해주세요.",
            ));
        }
        let id = if let Some(id) = id {
            if tx.execute(
                "UPDATE book_series SET name=?,name_key=? WHERE id=?",
                params![value, key, id],
            )? != 1
            {
                return Err(invalid("시리즈가 없습니다."));
            }
            id.to_owned()
        } else {
            let id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
            tx.execute(
                "INSERT INTO book_series VALUES(?,?,?)",
                params![id, value, key],
            )?;
            id
        };
        if let Some((file, position)) = first_book {
            let inserted = tx.execute(
                &format!(
                    "INSERT INTO series_members(series_id,work_id,position)
                    SELECT ?1,e.work_id,?2 FROM files f JOIN editions e ON e.id=f.edition_id
                    WHERE f.id=?3 AND {ACTIVE_FILE_FILTER}"
                ),
                params![id, position, file],
            )?;
            if inserted != 1 {
                return Err(invalid("시리즈에 넣을 작품을 다시 확인해주세요."));
            }
        }
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let group = series_group(&tx, id, value)?;
        tx.commit()?;
        Ok(group)
    }
    pub fn assign_series(
        &self,
        file_id: &str,
        series: &str,
        position: Option<u32>,
        remove: bool,
    ) -> Result<CurationSummary, CatalogError> {
        if position.is_some_and(|n| n > 99999) {
            return Err(invalid("시리즈 순서는 0~99999입니다."));
        }
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        index::refresh(&tx)?;
        let (work, id): (String, String) = tx.query_row(
            "SELECT e.work_id,e.id FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.id=?",
            [file_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let found: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM book_series WHERE id=?)",
            [series],
            |r| r.get(0),
        )?;
        if !found {
            return Err(invalid("시리즈가 없습니다."));
        }
        if remove {
            tx.execute("DELETE FROM series_members WHERE series_id=? AND work_id IN (SELECT e.work_id FROM editions e JOIN edition_groups b ON b.edition_id=e.id JOIN edition_groups a ON a.group_id=b.group_id WHERE a.edition_id=?)",params![series,id])?;
        } else {
            tx.execute("UPDATE series_members SET position=? WHERE series_id=? AND work_id IN (SELECT e.work_id FROM editions e JOIN edition_groups b ON b.edition_id=e.id JOIN edition_groups a ON a.group_id=b.group_id WHERE a.edition_id=?)",params![position,series,id])?;
            tx.execute("INSERT INTO series_members VALUES(?,?,?) ON CONFLICT(series_id,work_id) DO UPDATE SET position=excluded.position",params![series,work,position])?;
        }
        index::bump(&tx)?;
        let n = index::refresh(&tx)?;
        let result = index::summary(&tx, n)?;
        tx.commit()?;
        Ok(result)
    }
}
