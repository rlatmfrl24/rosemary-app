use crate::curation::alias;
use crate::curation_index::{Union, aliases};
use crate::reading_order::{ReadingRecommendation, Signals, learn_tag, recommend};
use crate::{CatalogError, IntakeSettings, ReadingProfile, normalize};
use rusqlite::{Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct HistoryFile {
    edition: String,
    work: String,
    collection: String,
    state: String,
    decision: String,
    group: Option<String>,
}
fn active(state: &str) -> bool {
    !matches!(
        state,
        "source_removed" | "source_moved" | "deleted" | "trashed"
    )
}
pub(crate) fn comparison_tag(namespace: &str, value: &str) -> String {
    format!(
        "{}:{}",
        normalize(namespace).trim(),
        normalize(value)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    )
}
pub(crate) struct ReadingTaste {
    artists: BTreeMap<String, BTreeMap<String, String>>,
    candidate_tags: BTreeMap<String, BTreeSet<String>>,
    edition_units: BTreeMap<String, String>,
    signals: Signals,
    favorite_signals: Option<Signals>,
    pub profile: ReadingProfile,
}

impl ReadingTaste {
    pub(crate) fn load(
        tx: &Connection,
        candidate_editions: &BTreeSet<String>,
    ) -> Result<Self, CatalogError> {
        Self::load_inner(tx, candidate_editions, false, None)
    }

    pub(crate) fn load_with_favorites(
        tx: &Connection,
        candidate_editions: &BTreeSet<String>,
    ) -> Result<Self, CatalogError> {
        Self::load_inner(tx, candidate_editions, true, None)
    }

    /// Collect the same source labels as catalog detail during the ranking query.
    pub(crate) fn load_for_queue(
        tx: &Connection,
        editions: &BTreeSet<String>,
        visible: &mut BTreeMap<String, Vec<String>>,
    ) -> Result<Self, CatalogError> {
        Self::load_inner(tx, editions, false, Some(visible))
    }

    fn load_inner(
        tx: &Connection,
        candidate_editions: &BTreeSet<String>,
        include_favorites: bool,
        mut visible: Option<&mut BTreeMap<String, Vec<String>>>,
    ) -> Result<Self, CatalogError> {
        let files=tx.prepare("SELECT e.id,e.work_id,f.collection,f.file_state,coalesce(r.decision,'clear'),g.group_id FROM files f JOIN editions e ON e.id=f.edition_id LEFT JOIN file_reviews r ON r.file_id=f.id LEFT JOIN edition_groups g ON g.edition_id=e.id")?.query_map([],|r|Ok(HistoryFile{edition:r.get(0)?,work:r.get(1)?,collection:r.get(2)?,state:r.get(3)?,decision:r.get(4)?,group:r.get(5)?}))?.collect::<Result<Vec<_>,_>>()?;
        // Work identity and accepted edition equivalence both count as one preference example.
        let mut units = Union::new(files.iter().map(|f| f.work.clone()));
        let mut representatives: BTreeMap<&str, &str> = BTreeMap::new();
        for f in &files {
            if let Some(g) = &f.group {
                if let Some(work) = representatives.get(g.as_str()) {
                    units.join(work, &f.work);
                } else {
                    representatives.insert(g, &f.work);
                }
            }
        }
        let mut kept = BTreeMap::<String, bool>::new();
        let mut positive = BTreeMap::<String, String>::new();
        let mut edition_units = BTreeMap::new();
        for f in &files {
            let unit = units.root(&f.work);
            edition_units.insert(f.edition.clone(), unit.clone());
            if active(&f.state)
                && f.decision != "discard"
                && (f.decision == "keep"
                    || matches!(
                        f.collection.as_str(),
                        "store" | "favorite" | "favorite-artist"
                    ))
            {
                kept.entry(unit.clone())
                    .and_modify(|explicit| *explicit |= f.decision == "keep")
                    .or_insert(f.decision == "keep");
                positive.insert(f.edition.clone(), unit);
            }
        }
        let relevant = positive
            .keys()
            .cloned()
            .chain(candidate_editions.iter().cloned())
            .collect::<BTreeSet<_>>();
        let aliases = aliases(tx)?;
        let mut artists = BTreeMap::<String, BTreeMap<String, String>>::new();
        let mut stmt=tx.prepare("SELECT edition_id,name,0 FROM edition_artists a WHERE NOT EXISTS(SELECT 1 FROM edition_artist_overrides o WHERE o.edition_id=a.edition_id) UNION ALL SELECT edition_id,name,1 FROM edition_manual_artists ORDER BY edition_id,name")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })? {
            let (edition, name, manual) = row?;
            if relevant.contains(&edition)
                && crate::archive_artist::has_artist_credit(&name, manual)
            {
                let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                let (key, label) = alias(&name, &aliases)?;
                let label = if key == normalize(&name) { name } else { label };
                artists.entry(edition).or_default().insert(key, label);
            }
        }
        let mut artist_units = BTreeMap::<String, (String, BTreeSet<String>)>::new();
        for (edition, unit) in &positive {
            if let Some(names) = artists.get(edition) {
                for (key, label) in names {
                    artist_units
                        .entry(key.clone())
                        .or_insert_with(|| (label.clone(), BTreeSet::new()))
                        .1
                        .insert(unit.clone());
                }
            }
        }
        let mut candidate_tags = BTreeMap::<String, BTreeSet<String>>::new();
        let candidate_json = serde_json::to_string(candidate_editions)?;
        let mut stmt=tx.prepare("SELECT edition_id,namespace,value FROM visible_edition_tags WHERE edition_id IN (SELECT value FROM json_each(?)) ORDER BY edition_id,namespace,value")?;
        for row in stmt.query_map([candidate_json], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (edition, namespace, value) = row?;
            if let Some(raw) = visible.as_deref_mut() {
                raw.entry(edition.clone())
                    .or_default()
                    .push(format!("{namespace}:{value}"));
            }
            let tag = comparison_tag(&namespace, &value);
            if !tag.starts_with("artist:") {
                candidate_tags.entry(edition).or_default().insert(tag);
            }
        }
        let wanted = candidate_tags
            .values()
            .flat_map(|tags| tags.iter().filter(|tag| learn_tag(tag)).cloned())
            .collect::<BTreeSet<_>>();
        let mut tag_units = wanted
            .iter()
            .map(|tag| (tag.clone(), BTreeSet::new()))
            .collect::<BTreeMap<String, BTreeSet<String>>>();
        if !wanted.is_empty() {
            let mut normalized = HashMap::<(String, String), Option<String>>::new();
            let mut stmt=tx.prepare("SELECT edition_id,namespace,value FROM visible_edition_tags ORDER BY edition_id,namespace,value")?;
            for row in stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })? {
                let (edition, namespace, value) = row?;
                if let Some(unit) = positive.get(&edition) {
                    // Normalize each distinct source spelling once; only candidate features affect this ranking.
                    let tag =
                        normalized
                            .entry((namespace, value))
                            .or_insert_with_key(|(ns, value)| {
                                let tag = comparison_tag(ns, value);
                                wanted.contains(&tag).then_some(tag)
                            });
                    if let Some(tag) = tag {
                        tag_units.get_mut(tag).unwrap().insert(unit.clone());
                    }
                }
            }
        }
        let settings: Option<String> = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key='intake'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let settings: IntakeSettings = settings
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        let preferred = crate::intake::tags(&settings.preferred)?
            .into_iter()
            .map(|tag| {
                if let Some(name) = tag.strip_prefix("artist:") {
                    Ok(comparison_tag("artist", &alias(name, &aliases)?.0))
                } else {
                    Ok(tag)
                }
            })
            .collect::<Result<BTreeSet<_>, CatalogError>>()?;
        let profile = ReadingProfile {
            kept_works: kept.len() as u32,
            explicit_keeps: kept.values().filter(|v| **v).count() as u32,
            legacy_kept_works: kept.values().filter(|v| !**v).count() as u32,
            preferred_tags: preferred.len() as u32,
        };
        let favorite_signals = if include_favorites {
            let mut stmt = tx.prepare("SELECT work_id FROM work_favorites")?;
            let favorites = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .map(|work| work.map(|work| units.root(&work)))
                .collect::<Result<BTreeSet<_>, _>>()?;
            Some(Signals {
                artists: artist_units
                    .iter()
                    .map(|(key, (name, works))| {
                        (
                            key.clone(),
                            (
                                name.clone(),
                                works.intersection(&favorites).cloned().collect(),
                            ),
                        )
                    })
                    .collect(),
                tags: tag_units
                    .iter()
                    .map(|(key, works)| {
                        (
                            key.clone(),
                            works.intersection(&favorites).cloned().collect(),
                        )
                    })
                    .collect(),
                preferred: BTreeSet::new(),
            })
        } else {
            None
        };
        Ok(Self {
            artists,
            candidate_tags,
            edition_units,
            signals: Signals {
                artists: artist_units,
                tags: tag_units,
                preferred,
            },
            favorite_signals,
            profile,
        })
    }

    pub(crate) fn artists(&self, edition: &str) -> Vec<String> {
        self.artists
            .get(edition)
            .map(|names| names.values().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn tags(&self, edition: &str, artists: &[String]) -> BTreeSet<String> {
        let mut tags = self
            .candidate_tags
            .get(edition)
            .cloned()
            .unwrap_or_default();
        tags.extend(artists.iter().map(|name| comparison_tag("artist", name)));
        tags
    }

    pub(crate) fn recommend(
        &self,
        artists: &[String],
        tags: &BTreeSet<String>,
        exclude_edition: Option<&str>,
        followed: Option<&BTreeMap<String, String>>,
    ) -> ReadingRecommendation {
        let exclude_work = exclude_edition.and_then(|edition| self.edition_units.get(edition));
        recommend(artists, tags, &self.signals, exclude_work, followed)
    }

    pub(crate) fn recommend_from_favorites(
        &self,
        artists: &[String],
        tags: &BTreeSet<String>,
        edition: &str,
    ) -> ReadingRecommendation {
        self.favorite_signals.as_ref().map_or_else(
            || ReadingRecommendation {
                score: 0,
                reasons: vec![],
            },
            |signals| {
                recommend(
                    artists,
                    tags,
                    signals,
                    self.edition_units.get(edition),
                    None,
                )
            },
        )
    }
}
