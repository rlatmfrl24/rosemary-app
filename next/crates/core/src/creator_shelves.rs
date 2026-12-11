use crate::{
    Catalog, CatalogError, Library, archive_artist,
    archive_trash::STORED_COLLECTIONS,
    curation::{alias, invalid},
    curation_index, mutation, normalize, personal,
    query::ACTIVE_FILE_FILTER,
    shelves::{name, shelf_collections},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const PAGE: usize = 40;
const OWNER: &str = "creator_shelf/series/";
const FOLLOW: &str = "creator_shelf/follow/";
const UNCREDITED: &str = "작가 미상";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum CreatorKind {
    Artist,
    Circle,
    Joint,
    Uncredited,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShelfRole {
    Artist,
    Primary,
    Circle,
    Joint,
    Storage,
}
impl ShelfRole {
    fn kind(self) -> CreatorKind {
        match self {
            Self::Circle => CreatorKind::Circle,
            Self::Joint => CreatorKind::Joint,
            _ => CreatorKind::Artist,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreatorPlacement {
    pub series_id: String,
    pub role: ShelfRole,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorEntry {
    pub kind: CreatorKind,
    pub key: String,
    pub name: String,
    pub following: bool,
    pub work_count: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorSeries {
    pub id: String,
    pub name: String,
    pub registered_name: String,
    pub work_count: usize,
    pub matched: usize,
    pub role: Option<ShelfRole>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorBook {
    pub file_id: String,
    pub title: String,
    pub language: Option<String>,
    pub pages: Option<u32>,
    pub position: Option<i64>,
    pub artists: Vec<String>,
    pub circles: Vec<String>,
    #[serde(skip)]
    can_count: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorBookPage {
    pub items: Vec<CreatorBook>,
    pub total: usize,
    pub offset: usize,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorShelf {
    pub series: Vec<CreatorSeries>,
    pub singles: CreatorBookPage,
}

type Identity = (CreatorKind, String);
type Aliases = BTreeMap<String, (String, String)>;
#[derive(Default)]
struct Entry {
    name: String,
    following: bool,
    credits: BTreeSet<String>,
    works: BTreeSet<String>,
}
struct Series {
    name: String,
    placement: Option<CreatorPlacement>,
    owner: Option<Identity>,
    works: BTreeMap<String, Option<i64>>,
}
struct Directory {
    entries: BTreeMap<Identity, Entry>,
    series: BTreeMap<String, Series>,
}

fn identity(
    kind: CreatorKind,
    raw: &str,
    aliases: &Aliases,
) -> Result<(Identity, String), CatalogError> {
    let display = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let k = normalize(&display);
    if kind == CreatorKind::Artist && aliases.contains_key(&k) {
        let (key, name) = alias(&k, aliases)?;
        return Ok(((kind, key), name));
    }
    Ok(((kind, k), display))
}
fn entry(entries: &mut BTreeMap<Identity, Entry>, id: Identity, label: String) -> &mut Entry {
    let e = entries.entry(id).or_default();
    if e.name.is_empty() || label < e.name {
        e.name = label;
    }
    e
}
fn group_follow_prefix(kind: CreatorKind) -> Result<String, CatalogError> {
    let part = match kind {
        CreatorKind::Circle => "circle",
        CreatorKind::Joint => "joint",
        CreatorKind::Uncredited => {
            return Err(invalid("작가 미상은 관심 명의로 등록할 수 없습니다."));
        }
        CreatorKind::Artist => return Err(invalid("작가 관심 설정은 작가 명의로 저장해주세요.")),
    };
    Ok(format!("{FOLLOW}{part}/"))
}
pub(super) struct RegisteredSeries {
    pub id: String,
    pub name: String,
    pub placement: Option<CreatorPlacement>,
}

pub(super) fn registered_series(db: &Connection) -> Result<Vec<RegisteredSeries>, CatalogError> {
    let mut statement = db.prepare(
        "SELECT b.id,b.name,p.value FROM book_series b
         LEFT JOIN app_settings p ON p.key=?||b.id ORDER BY b.name,b.id",
    )?;
    let mut rows = statement.query([OWNER])?;
    let mut series = Vec::new();
    while let Some(row) = rows.next()? {
        let placement = row
            .get::<_, Option<String>>(2)?
            .map(|s| serde_json::from_str(&s))
            .transpose()?;
        series.push(RegisteredSeries {
            id: row.get(0)?,
            name: row.get(1)?,
            placement,
        });
    }
    Ok(series)
}

pub(super) fn series_with_uncredited_works(
    db: &Connection,
) -> Result<BTreeSet<String>, CatalogError> {
    let directory = Directory::read(db)?;
    let credited: BTreeSet<_> = directory
        .entries
        .values()
        .flat_map(|e| &e.credits)
        .collect();
    Ok(directory
        .series
        .into_iter()
        .filter(|(_, s)| s.works.keys().any(|work| !credited.contains(work)))
        .map(|(id, _)| id)
        .collect())
}

impl Directory {
    fn read(db: &Connection) -> Result<Self, CatalogError> {
        let aliases = curation_index::aliases(db)?;
        let mut entries = BTreeMap::new();
        let sql=format!("WITH credits(edition_id,kind,name) AS (
             SELECT edition_id,'artist',name FROM effective_artists UNION ALL
             SELECT edition_id,'circle',value FROM visible_edition_tags WHERE namespace='group')
             SELECT c.kind,c.name,coalesce(g.group_id,e.work_id),
             EXISTS(SELECT 1 FROM edition_manual_artists m WHERE m.edition_id=e.id AND m.name=c.name) FROM credits c JOIN editions e ON e.id=c.edition_id
             LEFT JOIN edition_groups g ON g.edition_id=e.id
             WHERE EXISTS(SELECT 1 FROM files f WHERE f.edition_id=e.id AND {ACTIVE_FILE_FILTER}
             AND (f.collection IN ({STORED_COLLECTIONS}) OR (f.collection='new' AND EXISTS(
                 SELECT 1 FROM effective_series s WHERE s.edition_id=e.id))))");
        let mut stmt = db.prepare(&sql)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let label: String = row.get(1)?;
            if !archive_artist::has_collected_name(&label) {
                continue;
            }
            let kind = if row.get::<_, String>(0)? == "circle" {
                CreatorKind::Circle
            } else {
                if !archive_artist::has_artist_credit(&label, row.get(3)?) {
                    continue;
                }
                CreatorKind::Artist
            };
            let (id, label) = identity(kind, &label, &aliases)?;
            let e = entry(&mut entries, id, label);
            let work: String = row.get(2)?;
            e.credits.insert(work.clone());
            e.works.insert(work);
        }
        for (key, label) in personal::follows(db)? {
            entry(&mut entries, (CreatorKind::Artist, key), label).following = true;
        }
        for kind in [CreatorKind::Circle, CreatorKind::Joint] {
            let prefix = group_follow_prefix(kind)?;
            let mut st = db.prepare("SELECT value FROM app_settings WHERE key GLOB ?")?;
            for name in st.query_map([format!("{prefix}*")], |r| r.get::<_, String>(0))? {
                let (id, label) = identity(kind, &name?, &aliases)?;
                entry(&mut entries, id, label).following = true;
            }
        }
        let mut series = BTreeMap::new();
        for RegisteredSeries {
            id,
            name,
            placement,
        } in registered_series(db)?
        {
            let owner = if let Some(p) = &placement {
                let (id, label) = identity(p.role.kind(), &p.name, &aliases)?;
                entry(&mut entries, id.clone(), label);
                Some(id)
            } else {
                None
            };
            series.insert(
                id,
                Series {
                    name,
                    placement,
                    owner,
                    works: BTreeMap::new(),
                },
            );
        }
        let mut st=db.prepare(&format!("SELECT s.series_id,coalesce(g.group_id,e.work_id),min(s.position) FROM effective_series s
            JOIN editions e ON e.id=s.edition_id LEFT JOIN edition_groups g ON g.edition_id=e.id
            WHERE EXISTS(SELECT 1 FROM files f WHERE f.edition_id=e.id AND f.collection IN ({STORED_COLLECTIONS},'new') AND {ACTIVE_FILE_FILTER})
            GROUP BY s.series_id,coalesce(g.group_id,e.work_id)"))?;
        let mut rs = st.query([])?;
        while let Some(r) = rs.next()? {
            let sid: String = r.get(0)?;
            let work: String = r.get(1)?;
            if let Some(s) = series.get_mut(&sid) {
                if let Some(e) = s.owner.as_ref().and_then(|k| entries.get_mut(k)) {
                    e.works.insert(work.clone());
                }
                s.works.insert(work, r.get(2)?);
            }
        }
        Ok(Self { entries, series })
    }
}

fn uncredited_files(db: &Connection) -> Result<BTreeMap<String, Option<i64>>, CatalogError> {
    let mut stmt = db.prepare(&format!("SELECT f.id, CASE WHEN o.edition_id IS NULL
        THEN (SELECT group_concat(a.name,char(31)) FROM edition_artists a WHERE a.edition_id=f.edition_id)
        ELSE (SELECT group_concat(a.name,char(31)) FROM edition_manual_artists a WHERE a.edition_id=f.edition_id) END,
        o.edition_id IS NOT NULL FROM files f LEFT JOIN edition_artist_overrides o USING(edition_id)
        WHERE {ACTIVE_FILE_FILTER} AND f.collection IN ({STORED_COLLECTIONS},'new')"))?;
    let mut rows = stmt.query([])?;
    let mut files = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let names = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let manual = row.get(2)?;
        if !names
            .split('\u{1f}')
            .any(|n| archive_artist::has_artist_credit(n, manual))
        {
            files.insert(row.get(0)?, None);
        }
    }
    Ok(files)
}

fn book_page(
    db: &Connection,
    works: &BTreeMap<String, Option<i64>>,
    series: Option<&str>,
    offset: usize,
    by_file: bool,
) -> Result<CreatorBookPage, CatalogError> {
    if !offset.is_multiple_of(PAGE) {
        return Err(invalid("서가 페이지를 확인해주세요."));
    }
    let total = works.len();
    let offset = offset.min(total.saturating_sub(1) / PAGE * PAGE);
    if works.is_empty() {
        return Ok(CreatorBookPage {
            items: vec![],
            total,
            offset,
        });
    }
    let keys = serde_json::to_string(works)?;
    let work_key = if by_file {
        "f.id"
    } else {
        "coalesce(g.group_id,e.work_id)"
    };
    let collections = shelf_collections(by_file || series.is_some());
    let sql=format!("WITH ranked AS (SELECT f.id,coalesce(w.manual_title,w.display_title) AS title,e.language,
        f.file_state='available' AND (lower(f.current_path) LIKE '%.zip' OR lower(f.current_path) LIKE '%.cbz') AS zip,
        {work_key} AS work_key,m.page_count,e.id AS edition_id,coalesce(w.manual_title,w.sort_title) AS sort_title,
        row_number() OVER(PARTITION BY {work_key} ORDER BY (f.file_state='available') DESC,
        (lower(f.current_path) LIKE '%.zip' OR lower(f.current_path) LIKE '%.cbz') DESC,f.collection='new',coalesce(w.manual_title,w.sort_title),f.id) AS rank
        FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id LEFT JOIN edition_groups g ON g.edition_id=e.id
        LEFT JOIN file_manifests m ON m.file_id=f.id AND m.stamp=f.native_stamp
        WHERE f.collection IN ({collections}) AND {ACTIVE_FILE_FILTER}
        AND {work_key} IN (SELECT key FROM json_each(?1))
        AND (?2 IS NULL OR EXISTS(SELECT 1 FROM effective_series s WHERE s.edition_id=e.id AND s.series_id=?2)))
        SELECT r.id,r.title,r.language,coalesce(r.page_count,json_extract(b.record_json,'$.pages')),k.value,r.zip
        FROM ranked r JOIN json_each(?1) k ON k.key=r.work_key LEFT JOIN curation_books b ON b.edition_id=r.edition_id
        WHERE rank=1 ORDER BY k.value IS NULL,k.value,r.sort_title,r.id LIMIT ?3 OFFSET ?4");
    let mut items = db
        .prepare(&sql)?
        .query_map(params![keys, series, PAGE as i64, offset as i64], |r| {
            Ok(CreatorBook {
                file_id: r.get(0)?,
                title: r.get(1)?,
                language: r.get(2)?,
                pages: r.get(3)?,
                position: r.get(4)?,
                can_count: r.get(5)?,
                artists: Vec::new(),
                circles: Vec::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if series.is_some() && !items.is_empty() {
        let ids = serde_json::to_string(&items.iter().map(|b| &b.file_id).collect::<Vec<_>>())?;
        let mut by_id: BTreeMap<_, _> = items.iter_mut().map(|b| (b.file_id.clone(), b)).collect();
        let mut stmt=db.prepare("WITH page AS (SELECT f.id,f.edition_id FROM json_each(?) j JOIN files f ON f.id=j.value)
            SELECT p.id,0,a.name FROM page p JOIN effective_artists a USING(edition_id)
            UNION ALL SELECT p.id,1,t.value FROM page p JOIN visible_edition_tags t USING(edition_id) WHERE t.namespace='group' ORDER BY 1,2,3")?;
        let mut rows = stmt.query([ids])?;
        while let Some(r) = rows.next()? {
            let label: String = r.get(2)?;
            if !archive_artist::has_collected_name(&label) {
                continue;
            }
            if let Some(book) = by_id.get_mut(&r.get::<_, String>(0)?) {
                let names = if r.get::<_, bool>(1)? {
                    &mut book.circles
                } else {
                    &mut book.artists
                };
                if !names.contains(&label) {
                    names.push(label);
                }
            }
        }
    }
    Ok(CreatorBookPage {
        items,
        total,
        offset,
    })
}
impl CreatorBookPage {
    fn fill_pages(&mut self, catalog: &Catalog) {
        let library = Library::new(catalog.clone());
        for book in &mut self.items {
            if book.pages.is_none() && book.can_count {
                book.pages = library.archive_page_count(&book.file_id).ok().flatten();
            }
        }
    }
}
impl Catalog {
    pub fn creator_directory(&self) -> Result<Vec<CreatorEntry>, CatalogError> {
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let d = Directory::read(&tx)?;
        let mut out: Vec<_> = d
            .entries
            .into_iter()
            .map(|((kind, key), e)| CreatorEntry {
                kind,
                key,
                name: e.name,
                following: e.following,
                work_count: e.works.len(),
            })
            .collect();
        let unknown = uncredited_files(&tx)?;
        if !unknown.is_empty() {
            out.push(CreatorEntry {
                kind: CreatorKind::Uncredited,
                key: UNCREDITED.into(),
                name: UNCREDITED.into(),
                following: false,
                work_count: unknown.len(),
            });
        }
        out.sort_by(|a, b| {
            b.following
                .cmp(&a.following)
                .then(b.work_count.cmp(&a.work_count))
                .then(a.key.cmp(&b.key))
                .then(a.kind.cmp(&b.kind))
        });
        Ok(out)
    }
    pub fn creator_shelf(
        &self,
        kind: CreatorKind,
        key: &str,
        offset: usize,
    ) -> Result<CreatorShelf, CatalogError> {
        let key = name(key)?;
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        if kind == CreatorKind::Uncredited {
            if key != UNCREDITED {
                return Err(invalid("작가 미상 서가를 확인해주세요."));
            }
            let mut singles = book_page(&tx, &uncredited_files(&tx)?, None, offset, true)?;
            tx.commit()?;
            singles.fill_pages(self);
            return Ok(CreatorShelf {
                series: Vec::new(),
                singles,
            });
        }
        let d = Directory::read(&tx)?;
        let (id, _) = identity(kind, &key, &curation_index::aliases(&tx)?)?;
        let mut series = Vec::new();
        let mut singles = BTreeMap::new();
        if let Some(e) = d.entries.get(&id) {
            singles.extend(e.works.iter().map(|w| (w.clone(), None)));
            for (sid, s) in d.series {
                let matched = s.works.keys().filter(|w| e.credits.contains(*w)).count();
                for w in s.works.keys() {
                    singles.remove(w);
                }
                let owned = s.owner.as_ref() == Some(&id);
                if owned || matched > 0 {
                    series.push(CreatorSeries {
                        id: sid,
                        name: s
                            .placement
                            .as_ref()
                            .and_then(|p| p.label.clone())
                            .unwrap_or_else(|| s.name.clone()),
                        registered_name: s.name,
                        work_count: s.works.len(),
                        matched,
                        role: s.placement.filter(|_| owned).map(|p| p.role),
                    });
                }
            }
        }
        series.sort_by(|a, b| {
            b.role
                .is_some()
                .cmp(&a.role.is_some())
                .then(b.work_count.cmp(&a.work_count))
                .then(a.name.cmp(&b.name))
                .then(a.id.cmp(&b.id))
        });
        let mut singles = book_page(&tx, &singles, None, offset, false)?;
        tx.commit()?;
        singles.fill_pages(self);
        Ok(CreatorShelf { series, singles })
    }
    pub fn creator_series_books(
        &self,
        id: &str,
        offset: usize,
    ) -> Result<CreatorBookPage, CatalogError> {
        if id.is_empty() || id.len() > 128 {
            return Err(invalid("시리즈 ID를 확인해주세요."));
        }
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let sql=format!("SELECT coalesce(g.group_id,e.work_id),min(s.position) FROM effective_series s
          JOIN editions e ON e.id=s.edition_id LEFT JOIN edition_groups g ON g.edition_id=e.id JOIN files f ON f.edition_id=e.id
          WHERE s.series_id=? AND f.collection IN ({STORED_COLLECTIONS},'new') AND {ACTIVE_FILE_FILTER} GROUP BY coalesce(g.group_id,e.work_id)");
        let works = tx
            .prepare(&sql)?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let mut page = book_page(&tx, &works, Some(id), offset, false)?;
        tx.commit()?;
        page.fill_pages(self);
        Ok(page)
    }
    pub fn follow_creator(
        &self,
        kind: CreatorKind,
        label: &str,
        enabled: bool,
    ) -> Result<(), CatalogError> {
        let label = name(label)?;
        if kind == CreatorKind::Artist {
            self.follow_artist(&label, enabled)?;
            return Ok(());
        }
        let k = format!("{}{}", group_follow_prefix(kind)?, normalize(&label));
        let _guard = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        if enabled {
            tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![k,label])?;
        } else {
            tx.execute("DELETE FROM app_settings WHERE key=?", [k])?;
        }
        curation_index::bump_without_metadata_change(&tx)?;
        tx.commit()?;
        Ok(())
    }
    // These are catalog-specific display choices, independent of the authors credited on each volume.
    pub fn set_creator_placements(
        &self,
        catalog_id: &str,
        placements: &[CreatorPlacement],
    ) -> Result<usize, CatalogError> {
        let _guard = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let current: String =
            tx.query_row("SELECT catalog_id FROM catalog_meta", [], |r| r.get(0))?;
        if current != catalog_id || placements.len() > 10000 {
            return Err(invalid("서가를 지정할 카탈로그와 목록을 확인해주세요."));
        }
        let mut seen = BTreeSet::new();
        let mut changed = 0;
        for p in placements {
            if !seen.insert(&p.series_id)
                || name(&p.name)? != p.name
                || !archive_artist::has_collected_name(&p.name)
                || p.label.as_deref().is_some_and(|n| {
                    n.trim().is_empty()
                        || n.chars().count() > 500
                        || n.chars().any(char::is_control)
                })
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM book_series WHERE id=?)",
                    [&p.series_id],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(invalid("시리즈와 표시 명의를 확인해주세요."));
            }
            changed+=tx.execute("INSERT INTO app_settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",params![format!("{OWNER}{}",p.series_id),serde_json::to_string(p)?])?;
        }
        if changed > 0 {
            curation_index::bump_without_metadata_change(&tx)?;
        }
        tx.commit()?;
        Ok(changed)
    }
}
