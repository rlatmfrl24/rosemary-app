use crate::CatalogItem;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingQueueQuery {
    pub text: String,
    pub order: String,
    pub offset: u32,
    pub limit: u16,
    pub all: bool,
    pub group_candidates: bool,
    pub series_review_file_ids: Option<Vec<String>>,
    pub focus_file_id: Option<String>,
    pub hidden_file_ids: Vec<String>,
}
impl Default for ReadingQueueQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            order: "personalized".into(),
            offset: 0,
            limit: 50,
            all: false,
            group_candidates: false,
            series_review_file_ids: None,
            focus_file_id: None,
            hidden_file_ids: Vec::new(),
        }
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingProfile {
    pub kept_works: u32,
    pub explicit_keeps: u32,
    pub legacy_kept_works: u32,
    pub preferred_tags: u32,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingReason {
    pub kind: String,
    pub value: String,
    pub works: u32,
    pub points: u32,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingQueueItem {
    pub tags: Vec<String>,
    pub preferred_artists: Vec<String>,
    pub entry: CatalogItem,
    pub score: u32,
    pub reasons: Vec<ReadingReason>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingQueuePage {
    pub review_cases: Vec<crate::quick_curation::ReviewCase>,
    pub quick_options: Vec<crate::QuickCandidate>,
    pub items: Vec<ReadingQueueItem>,
    pub focused: Option<ReadingQueueItem>,
    pub total: i64,
    pub unavailable: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_warning: Option<String>,
    pub revision: i64,
    pub profile: ReadingProfile,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReadingRecommendation {
    pub score: u32,
    pub reasons: Vec<ReadingReason>,
}

pub(crate) struct Signals {
    pub artists: BTreeMap<String, (String, BTreeSet<String>)>,
    pub tags: BTreeMap<String, BTreeSet<String>>,
    pub preferred: BTreeSet<String>,
}
pub(crate) fn recommend(
    names: &[String],
    tags: &BTreeSet<String>,
    profile: &Signals,
    exclude_work: Option<&String>,
    followed: Option<&BTreeMap<String, String>>,
) -> ReadingRecommendation {
    let count = |units: &BTreeSet<String>| {
        (units.len() - usize::from(exclude_work.is_some_and(|work| units.contains(work)))) as u32
    };
    let mut reasons = tags
        .intersection(&profile.preferred)
        .take(3)
        .map(|t| ReadingReason {
            kind: "preferred_tag".into(),
            value: t.clone(),
            works: 0,
            points: 40,
        })
        .collect::<Vec<_>>();
    let artist_keys = names
        .iter()
        .map(|name| crate::normalize(name.trim()))
        .collect::<BTreeSet<_>>();
    if let Some(name) = followed.and_then(|names| artist_keys.iter().find_map(|key| names.get(key)))
    {
        reasons.push(ReadingReason {
            kind: "followed_artist".into(),
            value: name.clone(),
            works: 0,
            points: 40,
        });
    }
    let mut artists = artist_keys
        .iter()
        .filter_map(|key| {
            let (label, units) = profile.artists.get(key)?;
            let n = count(units);
            (n > 0).then(|| ReadingReason {
                kind: "saved_artist".into(),
                value: label.clone(),
                works: n,
                points: 30 + n.min(10),
            })
        })
        .collect::<Vec<_>>();
    artists.sort_by(|a, b| b.points.cmp(&a.points).then(a.value.cmp(&b.value)));
    reasons.extend(artists.into_iter().take(1));
    let mut learned = tags
        .iter()
        .filter_map(|tag| {
            let n = count(profile.tags.get(tag)?);
            (n > 0).then(|| ReadingReason {
                kind: "saved_tag".into(),
                value: tag.clone(),
                works: n,
                points: 10 + n.min(10),
            })
        })
        .collect::<Vec<_>>();
    learned.sort_by(|a, b| b.points.cmp(&a.points).then(a.value.cmp(&b.value)));
    reasons.extend(learned.into_iter().take(3));
    ReadingRecommendation {
        score: reasons.iter().map(|r| r.points).sum(),
        reasons,
    }
}
pub(crate) fn learn_tag(tag: &str) -> bool {
    !matches!(
        tag.split_once(':').map(|(ns, _)| ns).unwrap_or(""),
        "" | "artist" | "group" | "language" | "category" | "translator"
    )
}

pub(crate) fn compare(
    a: &ReadingQueueItem,
    ao: i64,
    b: &ReadingQueueItem,
    bo: i64,
    personalized: bool,
) -> std::cmp::Ordering {
    (a.entry.file_state != "available")
        .cmp(&(b.entry.file_state != "available"))
        .then_with(|| {
            if personalized {
                b.score.cmp(&a.score)
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .then(ao.cmp(&bo))
        .then(a.entry.file_id.cmp(&b.entry.file_id))
}
