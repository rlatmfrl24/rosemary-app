use crate::query::{SELECT, item};
use crate::reading_order::ReadingRecommendation;
use crate::reading_signals::ReadingTaste;
use crate::{Catalog, CatalogError, CatalogItem, CatalogQuery};
use rusqlite::{Connection, params_from_iter};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

const PAGE: u32 = 50;
const TITLE_ORDER: &str = "coalesce(w.manual_title,w.sort_title),f.id";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CatalogBrowseOrder {
    #[default]
    Title,
    Registered,
    Personalized,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CatalogBrowseQuery {
    pub filter: CatalogQuery,
    pub order: CatalogBrowseOrder,
    pub anchor_file_id: Option<String>,
    pub selected_file_id: Option<String>,
    pub hidden_file_ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogBrowseItem {
    pub entry: CatalogItem,
    pub recommendation: Option<ReadingRecommendation>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogBrowsePage {
    pub items: Vec<CatalogBrowseItem>,
    pub total: u32,
    pub offset: u32,
    pub anchor_index: Option<u32>,
    pub selected_index: Option<u32>,
    pub selected_recommendation: Option<ReadingRecommendation>,
    pub revision: i64,
}

#[derive(PartialEq, Eq)]
struct BrowseKey {
    path: PathBuf,
    catalog_id: String,
    revision: i64,
    filter: CatalogQuery,
    order: CatalogBrowseOrder,
}

struct RankedFile {
    id: String,
    available: bool,
    recommendation: Option<ReadingRecommendation>,
}

#[derive(Default)]
pub struct CatalogBrowseCache {
    index: Mutex<Option<(BrowseKey, Vec<RankedFile>)>>,
}

impl CatalogBrowseCache {
    pub fn clear(&self) {
        *self.index.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

fn ranked_files(
    tx: &Connection,
    key: &BrowseKey,
    clause: &str,
    mut args: Vec<rusqlite::types::Value>,
) -> Result<Vec<RankedFile>, CatalogError> {
    let order = match key.order {
        CatalogBrowseOrder::Title => key.filter.title_order(&mut args),
        CatalogBrowseOrder::Registered => "f.rowid DESC,f.id",
        CatalogBrowseOrder::Personalized => TITLE_ORDER,
    };
    let mut statement = tx.prepare(&format!(
        "SELECT f.id,f.edition_id,f.file_state='available' FROM files f
         JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
         WHERE {clause} ORDER BY {order}"
    ))?;
    let candidates = statement
        .query_map(params_from_iter(args), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if candidates.is_empty() || key.order != CatalogBrowseOrder::Personalized {
        return Ok(candidates
            .into_iter()
            .map(|(id, _, available)| RankedFile {
                id,
                available,
                recommendation: None,
            })
            .collect());
    }
    let editions = candidates
        .iter()
        .map(|(_, edition, _)| edition.clone())
        .collect();
    let taste = ReadingTaste::load(tx, &editions)?;
    let follows = crate::personal::follows(tx)?;
    let mut ranked = candidates
        .into_iter()
        .map(|(id, edition, available)| {
            let artists = taste.artists(&edition);
            let tags = taste.tags(&edition, &artists);
            let recommendation = taste.recommend(&artists, &tags, Some(&edition), Some(&follows));
            RankedFile {
                id,
                available,
                recommendation: Some(recommendation),
            }
        })
        .collect::<Vec<_>>();
    // Keep the title and file ID order from SQLite when the scores tie.
    ranked.sort_by_key(|file| {
        (
            !file.available,
            Reverse(file.recommendation.as_ref().map_or(0, |value| value.score)),
        )
    });
    Ok(ranked)
}

impl Catalog {
    pub fn browse(
        &self,
        request: &CatalogBrowseQuery,
        cache: &CatalogBrowseCache,
    ) -> Result<CatalogBrowsePage, CatalogError> {
        if request.filter.limit != PAGE as u16
            || !request.filter.offset.is_multiple_of(PAGE)
            || request
                .anchor_file_id
                .iter()
                .chain(&request.selected_file_id)
                .chain(&request.hidden_file_ids)
                .any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(CatalogError::InvalidInput(
                "장서 조회 범위를 확인해주세요.".into(),
            ));
        }
        let mut filter = request.filter.clone();
        filter.offset = 0;
        let (clause, args) = filter.predicates()?;
        let roles = crate::shelves::shelf_collections(filter.series.is_some());
        let clause =
            format!("({clause}) AND f.collection IN ({roles}) AND f.file_state<>'deleted'");
        if filter.artist.is_some() || filter.series.is_some() {
            self.refresh_curation()?;
        }
        let mut connection = self.database.read()?;
        let tx = connection.transaction()?;
        let (catalog_id, revision) =
            tx.query_row("SELECT catalog_id,revision FROM catalog_meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let key = BrowseKey {
            path: self.database.path.clone(),
            catalog_id,
            revision,
            filter,
            order: request.order,
        };
        let mut cached = cache
            .index
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if cached.as_ref().is_none_or(|(current, _)| *current != key) {
            let ranked = ranked_files(&tx, &key, &clause, args)?;
            *cached = Some((key, ranked));
        }
        let (_, ranked) = cached
            .as_ref()
            .expect("catalog browse index is initialized");
        let hidden = request
            .hidden_file_ids
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let visible = ranked
            .iter()
            .filter(|candidate| !hidden.contains(candidate.id.as_str()));
        let total = visible.clone().count() as u32;
        let anchor_index = request.anchor_file_id.as_ref().and_then(|id| {
            visible
                .clone()
                .position(|candidate| candidate.id == *id)
                .map(|i| i as u32)
        });
        let selected = request.selected_file_id.as_ref().and_then(|id| {
            visible
                .clone()
                .enumerate()
                .find(|(_, candidate)| candidate.id == *id)
        });
        let selected_index = selected.map(|(i, _)| i as u32);
        let selected_recommendation = selected.and_then(|(_, file)| file.recommendation.clone());
        let offset = anchor_index
            .map(|index| index / PAGE * PAGE)
            .unwrap_or(request.filter.offset)
            .min(total.saturating_sub(1) / PAGE * PAGE);
        let window = visible
            .skip(offset as usize)
            .take(PAGE as usize)
            .map(|file| (file.id.clone(), file.recommendation.clone()))
            .collect::<Vec<_>>();
        drop(cached);
        let mut statement = tx.prepare(&format!("{SELECT} WHERE f.id=?"))?;
        let mut items = Vec::with_capacity(window.len());
        for (id, recommendation) in window {
            let mut entry = statement.query_row([&id], item)?;
            entry.artists = crate::curation_index::visible_artists(&tx, &id)?;
            items.push(CatalogBrowseItem {
                entry,
                recommendation,
            });
        }
        Ok(CatalogBrowsePage {
            items,
            total,
            offset,
            anchor_index,
            selected_index,
            selected_recommendation,
            revision,
        })
    }
}
