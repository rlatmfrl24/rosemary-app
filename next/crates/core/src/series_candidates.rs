use crate::{
    Catalog, CatalogError, ShelfGroup,
    archive_trash::STORED_COLLECTIONS,
    curation::{alias, hash, invalid},
    curation_index as index, mutation, normalize,
    shelves::{name, series_group},
};
use regex::Regex;
use rusqlite::{Connection, TransactionBehavior, params};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
use unicode_normalization::UnicodeNormalization;

static POSITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        (?P<marker>
            (?:(?:제|第)\s*)?(?P<east_number>[0-9]{1,5})\s*
                (?P<east_unit>권|巻|卷|편|부|部|화|話|회|回|장|章)
          | \b(?P<west_unit>vol(?:ume)?|ch(?:apter)?|ep(?:isode)?|part|pt|book)
                \.?\s*\#?\s*(?P<west_number>[0-9]{1,5})
        )
        \s*[\])]?\s*[.!]?\s*
        (?:\[(?:korean|english|japanese|한국어)\]\s*)*$",
    )
    .expect("explicit volume and episode notation")
});

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Unit {
    Volume,
    Chapter,
    Part,
    Episode,
}

pub(crate) fn position(title: &str) -> Option<(String, Unit, u32, String)> {
    let normalized: String = title.nfkc().collect();
    let captures = POSITION.captures(&normalized)?;
    let marker = captures.name("marker")?;
    let before_marker = &normalized[..marker.start()];
    let prefix = before_marker.trim_end();
    let bare = prefix.trim_end_matches([' ', '-', '–', '—', '~', '+', '/', ',', '.']);
    if before_marker.ends_with(|c: char| c.is_ascii_digit())
        || (bare != prefix && bare.ends_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    let base = name(prefix.trim_end_matches([' ', '[', '(', ':', '·', '-', '–', '—'])).ok()?;
    if POSITION.is_match(&base) {
        return None;
    }
    let unit = captures
        .name("east_unit")
        .or_else(|| captures.name("west_unit"))?
        .as_str()
        .to_ascii_lowercase();
    let unit = match unit.as_str() {
        "권" | "巻" | "卷" | "vol" | "volume" | "book" => Unit::Volume,
        "편" | "부" | "部" | "part" | "pt" => Unit::Part,
        "회" | "回" | "ep" | "episode" => Unit::Episode,
        _ => Unit::Chapter,
    };
    let number = captures
        .name("east_number")
        .or_else(|| captures.name("west_number"))?
        .as_str()
        .parse()
        .ok()?;
    Some((base, unit, number, marker.as_str().to_owned()))
}

// Intake titles may retain uploader credits, translated titles and publication metadata.
static EVENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\(C[0-9]{2,3}\)\s*").unwrap());
static PUBLICATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*\((?:comic\b[^()]*|[0-9]{6,}|ongoing|incomplete|digital|decensored)\)\s*$")
        .unwrap()
});
static SERIAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[\[(](?:ongoing|연재\s*중|進行中)[\])]").unwrap());
static RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[0-9]\s*(?:권|巻|화|話|편|부)?\s*[-–—~+/,]\s*(?:(?:vol|ch|ep|part)\.?\s*)?[0-9]|합본|총집편|총집판|모음|総集編|合本|\b(?:omnibus|compilation|anthology)\b)").unwrap()
});
static BARE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?)\s+[#]?([0-9]{1,3})[.!]?$").unwrap());
static NAMED_PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(.+?)(?:\s+-\s*|-\s+|\s*[~–—]\s*)[^~–—-]+(?:편|編|篇|\bhen)\s*[-~–—]?$")
        .unwrap()
});
static SEQUEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^続(?:続|編)?[・:\s]*(\p{L}.*)$").unwrap());
static CHARACTER_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([\p{L}\p{M}]+(?:[ -][\p{L}\p{M}]+)?)\s+\(([^()]+)\)$").unwrap()
});

fn cleaned_title(raw: &str) -> String {
    let normalized: String = raw.nfkc().collect();
    let mut text = EVENT.replace(normalized.trim(), "").into_owned();
    let mut part = text.trim();
    while let Some(rest) = part.strip_prefix('[').and_then(|s| s.split_once(']')) {
        part = rest.1.trim_start();
    }
    text = part.to_owned();
    loop {
        let trimmed = PUBLICATION.replace(&text, "");
        if trimmed.len() != text.len() {
            text = trimmed.trim_end().to_owned();
            continue;
        }
        if text.ends_with(']')
            && let Some((prefix, field)) = text.rsplit_once('[')
            && position(&format!("title [{field}")).is_none()
        {
            text = prefix.trim_end().to_owned();
            continue;
        }
        break;
    }
    text
}

pub(super) fn character_title(clean: &str) -> Option<(&str, &str)> {
    let c = CHARACTER_TITLE.captures(clean)?;
    Some((c.get(1)?.as_str(), c.get(2)?.as_str()))
}

#[derive(Default)]
pub(super) struct TitleHint {
    pub names: Vec<String>,
    pub positions: BTreeSet<u32>,
    pub units: BTreeSet<Unit>,
    pub signal: Option<&'static str>,
    pub excluded: bool,
}

impl TitleHint {
    pub fn read(&mut self, raw: &str) {
        if SERIAL.is_match(raw) {
            self.signal.get_or_insert("연재 중 표기");
        }
        let clean = cleaned_title(raw);
        let clean = clean.replace(" _ ", "|");
        for title in clean
            .split(['|', '│'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            if RANGE.is_match(title) {
                self.excluded = true;
                continue;
            }
            let numbered = position(title).or_else(|| {
                [" - ", " ~", " : ", ": "].into_iter().find_map(|sep| {
                    title
                        .split_once(sep)
                        .and_then(|(head, _)| position(head.trim()))
                })
            });
            let candidate = if let Some((base, unit, n, _)) = numbered {
                self.positions.insert(n);
                self.units.insert(unit);
                self.signal.get_or_insert("명시된 권·회차");
                base
            } else if let Some(c) = BARE_NUMBER.captures(title) {
                let base = c[1].trim();
                if !base.chars().any(char::is_alphabetic) {
                    continue;
                }
                self.positions
                    .insert(c[2].parse().expect("bounded digit marker"));
                base.to_owned()
            } else if let Some(c) = NAMED_PART.captures(title) {
                self.signal.get_or_insert("이름이 붙은 에피소드");
                c[1].trim().to_owned()
            } else if let Some(c) = SEQUEL.captures(title) {
                self.signal.get_or_insert("속편 표기");
                c[1].to_owned()
            } else {
                title.to_owned()
            };
            if let Ok(name) = name(&candidate)
                && name.chars().any(char::is_alphabetic)
                && !matches!(normalize(&name).as_str(), "n/a" | "unknown" | "미상")
                && !self.names.contains(&name)
            {
                self.names.push(name);
            }
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeriesCandidateIssue {
    ExistingSeries,
    MixedNotation,
    OverlappingWorks,
    DifferentArtists,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesCandidateWork {
    pub file_id: String,
    pub title: String,
    pub position: u32,
    pub marker: String,
    #[serde(skip)]
    work_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesCandidate {
    pub id: String,
    pub name: String,
    pub works: Vec<SeriesCandidateWork>,
    pub issue: Option<SeriesCandidateIssue>,
}

#[derive(Debug, Serialize)]
pub struct SeriesCandidates {
    pub examined: usize,
    pub items: Vec<SeriesCandidate>,
}

struct Match {
    name: String,
    unit: Unit,
    group: String,
    assigned: bool,
    artists: BTreeSet<String>,
    work: SeriesCandidateWork,
}

fn different_artists(works: &[Match]) -> bool {
    let mut known = works
        .iter()
        .map(|item| &item.artists)
        .filter(|keys| !keys.is_empty());
    let Some(first) = known.next() else {
        return false;
    };
    let mut common = first.clone();
    for keys in known {
        common.retain(|key| keys.contains(key));
    }
    common.is_empty()
}

fn discover(db: &Connection) -> Result<SeriesCandidates, CatalogError> {
    let catalog_id: String =
        db.query_row("SELECT catalog_id FROM catalog_meta", [], |row| row.get(0))?;
    let names: BTreeSet<String> = db
        .prepare("SELECT name_key FROM book_series")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let aliases = index::aliases(db)?;
    let mut entries = db.prepare(&format!(
        "SELECT f.id,e.work_id,coalesce(g.group_id,e.work_id),
                coalesce(w.manual_title,w.display_title),
                EXISTS(SELECT 1 FROM series_members s WHERE s.work_id=e.work_id)
                OR EXISTS(SELECT 1 FROM effective_series s WHERE s.edition_id=e.id),
                CASE WHEN EXISTS(SELECT 1 FROM edition_artist_overrides o WHERE o.edition_id=e.id)
                    THEN (SELECT json_group_array(a.name) FROM edition_manual_artists a WHERE a.edition_id=e.id)
                    ELSE (SELECT json_group_array(a.name) FROM edition_artists a WHERE a.edition_id=e.id)
                END
         FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
         LEFT JOIN edition_groups g ON g.edition_id=e.id
         WHERE f.collection IN ({STORED_COLLECTIONS}) AND f.file_state='available'
         ORDER BY f.id"
    ))?;
    let mut rows = entries.query([])?;
    let mut by_name = BTreeMap::<String, Vec<Match>>::new();
    let mut examined = 0;
    while let Some(row) = rows.next()? {
        examined += 1;
        let title: String = row.get(3)?;
        let Some((name, unit, position, marker)) = position(&title) else {
            continue;
        };
        let artist_json: String = row.get(5)?;
        let artists: BTreeSet<_> = serde_json::from_str::<Vec<String>>(&artist_json)?
            .into_iter()
            .filter(|n| {
                !matches!(
                    normalize(n.trim()).as_str(),
                    "" | "n/a" | "unknown" | "미상"
                )
            })
            .map(|n| alias(n.trim(), &aliases).map(|(key, _)| key))
            .collect::<Result<_, _>>()?;
        by_name.entry(normalize(&name)).or_default().push(Match {
            name,
            unit,
            group: row.get(2)?,
            assigned: row.get(4)?,
            artists,
            work: SeriesCandidateWork {
                file_id: row.get(0)?,
                work_id: row.get(1)?,
                title,
                position,
                marker,
            },
        });
    }
    let mut items = Vec::new();
    for (key, mut works) in by_name {
        let occupied = names.contains(&key) || works.iter().any(|item| item.assigned);
        if works
            .iter()
            .map(|m| (m.unit, m.work.position))
            .collect::<BTreeSet<_>>()
            .len()
            < 2
            || works.iter().all(|item| item.assigned)
        {
            continue;
        }
        // Multiple files or verified equivalent editions of the same installment count once.
        let mut seen = BTreeSet::new();
        works.retain(|m| seen.insert((m.unit, m.work.position, m.group.clone())));
        let issue = if occupied {
            Some(SeriesCandidateIssue::ExistingSeries)
        } else if works.iter().any(|m| m.unit != works[0].unit) {
            Some(SeriesCandidateIssue::MixedNotation)
        } else if works
            .iter()
            .map(|m| m.work.position)
            .collect::<BTreeSet<_>>()
            .len()
            != works.len()
            || works
                .iter()
                .map(|m| &m.group)
                .collect::<BTreeSet<_>>()
                .len()
                != works.len()
            || works
                .iter()
                .map(|m| &m.work.work_id)
                .collect::<BTreeSet<_>>()
                .len()
                != works.len()
        {
            Some(SeriesCandidateIssue::OverlappingWorks)
        } else if different_artists(&works) {
            Some(SeriesCandidateIssue::DifferentArtists)
        } else {
            None
        };
        works.sort_by(|a, b| {
            (a.work.position, &a.work.title, &a.work.file_id).cmp(&(
                b.work.position,
                &b.work.title,
                &b.work.file_id,
            ))
        });
        let name = works[0].name.clone();
        let fingerprint = works
            .iter()
            .map(|m| (&m.work, &m.work.work_id, &m.group, &m.artists))
            .collect::<Vec<_>>();
        let id = hash(&serde_json::to_string(&(&catalog_id, &key, fingerprint))?);
        items.push(SeriesCandidate {
            id,
            name,
            works: works.into_iter().map(|m| m.work).collect(),
            issue,
        });
    }
    Ok(SeriesCandidates { examined, items })
}

impl Catalog {
    pub fn series_candidates(&self) -> Result<SeriesCandidates, CatalogError> {
        let mut db = self.database.read()?;
        let tx = db.transaction()?;
        discover(&tx)
    }

    pub fn approve_series_candidate(&self, candidate_id: &str) -> Result<ShelfGroup, CatalogError> {
        if candidate_id.len() != 64 || !candidate_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("시리즈 후보 번호를 확인해주세요."));
        }
        let _lock = mutation::lock(&self.database)?;
        let mut db = self.database.write()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = discover(&tx)?
            .items
            .into_iter()
            .find(|item| item.id == candidate_id && item.issue.is_none())
            .ok_or_else(|| {
                invalid("후보가 변경되었거나 등록할 수 없습니다. 후보를 다시 찾아주세요.")
            })?;
        let id: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
        tx.execute(
            "INSERT INTO book_series VALUES(?,?,?)",
            params![id, item.name, normalize(&item.name)],
        )?;
        for m in item.works {
            tx.execute(
                "INSERT INTO series_members VALUES(?,?,?)",
                params![id, m.work_id, m.position],
            )?;
        }
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let group = series_group(&tx, id, item.name)?;
        tx.commit()?;
        Ok(group)
    }
}
