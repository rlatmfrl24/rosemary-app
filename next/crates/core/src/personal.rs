pub use crate::shelves::ShelfWorkPreview as ArtistWorkPreview;
use crate::{
    Catalog, CatalogError, curation, curation_index, mutation, normalize,
    shelves::{ShelfKind, ShelfWorks, shelf_works},
};
use rusqlite::params;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalArtist {
    pub name: String,
    pub source_name: String,
    pub following: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowedArtist {
    pub key: String,
    pub name: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowedArtistShelf {
    #[serde(flatten)]
    pub artist: FollowedArtist,
    pub work_count: i64,
    pub previews: Vec<ArtistWorkPreview>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalState {
    pub favorite: bool,
    pub artists: Vec<PersonalArtist>,
}
pub(crate) const WORKS: &str = "SELECT DISTINCT e.work_id FROM editions e LEFT JOIN edition_groups g ON g.edition_id=e.id WHERE e.work_id=(SELECT work_id FROM editions WHERE id=(SELECT edition_id FROM files WHERE id=?1)) OR g.group_id=(SELECT group_id FROM edition_groups WHERE edition_id=(SELECT edition_id FROM files WHERE id=?1))";
pub(crate) fn artist_name(value: &str) -> Result<String, CatalogError> {
    let s = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() || s.chars().count() > 200 || s.chars().any(char::is_control) {
        return Err(CatalogError::InvalidInput(
            "작가 이름은 1~200자로 입력해주세요.".into(),
        ));
    }
    Ok(s)
}
pub(crate) fn follows(db: &rusqlite::Connection) -> Result<BTreeMap<String, String>, CatalogError> {
    let aliases = curation_index::aliases(db)?;
    let mut result = BTreeMap::new();
    for row in db
        .prepare("SELECT name FROM followed_artists ORDER BY artist_key")?
        .query_map([], |r| r.get::<_, String>(0))?
    {
        let (key, name) = curation::alias(&artist_name(&row?)?, &aliases)?;
        result.insert(key, name);
    }
    Ok(result)
}
pub(crate) fn preferred_artist_keys(
    db: &rusqlite::Connection,
) -> Result<std::collections::BTreeSet<String>, CatalogError> {
    let mut keys: std::collections::BTreeSet<_> = follows(db)?.into_keys().collect();
    let aliases = curation_index::aliases(db)?;
    for tag in crate::intake::tags(&crate::intake::read_settings(db)?.preferred)? {
        if let Some(name) = tag.strip_prefix("artist:") {
            keys.insert(curation::alias(name, &aliases)?.0);
        }
    }
    Ok(keys)
}

impl Catalog {
    pub fn personal_state(&self, file_id: &str) -> Result<PersonalState, CatalogError> {
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let favorite = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM work_favorites WHERE work_id IN ({WORKS}))"),
            [file_id],
            |r| r.get(0),
        )?;
        let following = follows(&tx)?;
        let aliases = curation_index::aliases(&tx)?;
        let artists = curation_index::artist_names(&tx, file_id)?
            .into_iter()
            .filter_map(|n| artist_name(&n).ok())
            .map(|source_name| {
                let (key, name) = curation::alias(&source_name, &aliases)?;
                Ok((
                    normalize(&source_name),
                    PersonalArtist {
                        source_name,
                        name,
                        following: following.contains_key(&key),
                    },
                ))
            })
            .collect::<Result<BTreeMap<_, _>, CatalogError>>()?
            .into_values()
            .collect();
        Ok(PersonalState { favorite, artists })
    }
    pub fn set_favorite(
        &self,
        file_id: &str,
        enabled: bool,
    ) -> Result<PersonalState, CatalogError> {
        let lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let work: String = tx.query_row(
            "SELECT e.work_id FROM files f JOIN editions e ON e.id=f.edition_id WHERE f.id=?",
            [file_id],
            |r| r.get(0),
        )?;
        if enabled {
            tx.execute("INSERT OR IGNORE INTO work_favorites VALUES(?)", [work])?;
        } else {
            tx.execute(
                &format!("DELETE FROM work_favorites WHERE work_id IN ({WORKS})"),
                [file_id],
            )?;
        }
        crate::curation_index::bump_without_metadata_change(&tx)?;
        tx.commit()?;
        drop(lock);
        self.personal_state(file_id)
    }
    pub fn followed_artists(&self) -> Result<Vec<FollowedArtist>, CatalogError> {
        let db = self.database.read()?;
        Ok(follows(&db)?
            .into_iter()
            .map(|(key, name)| FollowedArtist { key, name })
            .collect())
    }
    pub fn followed_artist_shelves(&self) -> Result<Vec<FollowedArtistShelf>, CatalogError> {
        self.refresh_curation()?;
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        let followed = follows(&tx)?;
        let keys = followed.keys().map(String::as_str).collect::<Vec<_>>();
        let mut works = shelf_works(&tx, ShelfKind::Artist, &keys)?;
        let mut ordered = followed
            .into_iter()
            .map(|(key, name)| {
                let ShelfWorks {
                    work_count,
                    previews,
                } = works.remove(&key).unwrap_or_default();
                FollowedArtistShelf {
                    artist: FollowedArtist { key, name },
                    work_count,
                    previews,
                }
            })
            .collect::<Vec<_>>();
        ordered.sort_by_key(|shelf| Reverse(shelf.work_count));
        Ok(ordered)
    }
    pub fn follow_artist(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<Vec<FollowedArtist>, CatalogError> {
        let name = artist_name(name)?;
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction()?;
        let aliases = curation_index::aliases(&tx)?;
        let (key, _) = curation::alias(&name, &aliases)?;
        if enabled {
            tx.execute("INSERT INTO followed_artists VALUES(?,?) ON CONFLICT(artist_key) DO UPDATE SET name=excluded.name",params![normalize(&name),name])?;
        } else {
            let rows = tx
                .prepare("SELECT artist_key,name FROM followed_artists")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            for (stored, n) in rows {
                if curation::alias(&artist_name(&n)?, &aliases)?.0 == key {
                    tx.execute("DELETE FROM followed_artists WHERE artist_key=?", [stored])?;
                }
            }
        }
        crate::curation_index::bump_without_metadata_change(&tx)?;
        let result = follows(&tx)?
            .into_iter()
            .map(|(key, name)| FollowedArtist { key, name })
            .collect();
        tx.commit()?;
        Ok(result)
    }
}
