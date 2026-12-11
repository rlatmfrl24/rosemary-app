use crate::quick_curation::{QuickBook, QuickCandidate, QuickKind, conflict, make_candidate};
use crate::{
    CatalogError,
    curation::invalid,
    normalize,
    series_candidates::{TitleHint, character_title, position},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesSlot {
    pub book: QuickBook,
    pub position: Option<u32>,
    pub work_id: String,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesPlan {
    pub name: String,
    pub series_id: Option<String>,
    pub before: Vec<SeriesSlot>,
    pub after: Vec<SeriesSlot>,
    pub gaps: Vec<[u32; 2]>,
    pub issue: Option<String>,
    pub conflicts: Vec<QuickCandidate>,
    #[serde(default)]
    pub unordered: bool,
    #[serde(default)]
    pub group_issue: Option<String>,
    #[serde(default)]
    pub eligible_file_ids: Option<Vec<String>>,
    #[serde(default)]
    pub deferred: Vec<SeriesSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<SeriesSlot>,
}

impl SeriesPlan {
    pub(crate) fn enrollable_file_ids(&self) -> Vec<String> {
        if self.group_issue.is_some() {
            return Vec::new();
        }
        let old: BTreeSet<_> = self.before.iter().map(|slot| &slot.work_id).collect();
        let mut counts = BTreeMap::new();
        for slot in &self.after {
            *counts.entry(slot.position).or_insert(0) += 1;
        }
        self.after
            .iter()
            .filter(|slot| {
                slot.available
                    && slot.book.collection == "new"
                    && !old.contains(&slot.work_id)
                    && (slot.position.is_none() && self.unordered
                        || slot.position.is_some() && counts[&slot.position] == 1)
            })
            .map(|slot| slot.book.file_id.clone())
            .collect()
    }

    pub(crate) fn scope_for_review(
        &mut self,
        db: &Connection,
        ids: &[String],
        candidates: &BTreeMap<String, QuickCandidate>,
    ) -> Result<(), CatalogError> {
        let requested: BTreeSet<_> = ids.iter().cloned().collect();
        let slot_safe: BTreeSet<_> = self.enrollable_file_ids().into_iter().collect();
        let changed = || {
            invalid("편입할 새 작품이나 우선 검토할 후보가 변경되었습니다. 목록을 다시 열어주세요.")
        };
        if requested.len() != ids.len() || !requested.is_subset(&slot_safe) {
            return Err(changed());
        }
        if !ids.is_empty() {
            let available: i64 = db.query_row(
                &format!(
                    "SELECT count(*) FROM files f LEFT JOIN file_reviews r ON r.file_id=f.id
                 WHERE {} AND {} AND f.id IN (SELECT value FROM json_each(?))
                 AND NOT EXISTS(SELECT 1 FROM quick_curation_file_locks l WHERE l.file_id=f.id)",
                    crate::reading_queue::QUEUE_ELIGIBILITY,
                    crate::quick_curation::READY
                ),
                [serde_json::to_string(ids)?],
                |row| row.get(0),
            )?;
            if available != ids.len() as i64
                || candidates.values().any(|candidate| {
                    candidate.state != crate::QuickState::Done
                        && matches!(candidate.kind, QuickKind::Duplicate | QuickKind::Revision)
                        && candidate
                            .books
                            .iter()
                            .any(|book| requested.contains(&book.file_id))
                })
            {
                return Err(changed());
            }
        }
        let old: BTreeSet<_> = self.before.iter().map(|slot| &slot.work_id).collect();
        (self.after, self.deferred) =
            std::mem::take(&mut self.after)
                .into_iter()
                .partition(|slot| {
                    old.contains(&slot.work_id) || requested.contains(&slot.book.file_id)
                });
        self.gaps = gaps(&self.after);
        self.eligible_file_ids = Some(requested.into_iter().collect());
        Ok(())
    }
}

pub(crate) fn gaps(slots: &[SeriesSlot]) -> Vec<[u32; 2]> {
    let mut previous = None;
    let mut gaps = Vec::new();
    for number in slots.iter().filter_map(|slot| slot.position) {
        if let Some(last) = previous
            && number > last + 1
        {
            gaps.push([last + 1, number - 1]);
        }
        previous = Some(number);
    }
    gaps
}

struct Member {
    slot: SeriesSlot,
    group: String,
    hint: TitleHint,
    character: Option<String>,
    verified_evidence: Option<String>,
}

fn character_collection(
    db: &Connection,
    edition: &str,
    title: &str,
) -> Result<Option<(String, String)>, CatalogError> {
    use rusqlite::OptionalExtension;
    let Some((character, franchise)) = character_title(title) else {
        return Ok(None);
    };
    let character_key = normalize(character);
    let artist: Option<String> = db.query_row(
        "SELECT a.name FROM effective_artists a WHERE a.edition_id=?1
         AND (SELECT count(*) FROM effective_artists WHERE edition_id=?1)=1
         AND EXISTS(SELECT 1 FROM visible_edition_tags WHERE edition_id=?1 AND namespace='parody' AND lower(value)=?2)
         AND EXISTS(SELECT 1 FROM visible_edition_tags WHERE edition_id=?1 AND namespace='character'
             AND instr(' '||lower(value)||' ', ' '||?3||' ')>0)",
        params![edition, normalize(franchise), character_key], |r| r.get(0),
    ).optional()?;
    Ok(artist.map(|artist| (format!("{artist} · {franchise}"), character_key)))
}

fn existing_slots(db: &Connection, id: &str) -> Result<Vec<SeriesSlot>, CatalogError> {
    let mut stmt = db.prepare(
        "SELECT coalesce(f.id,w.id),coalesce(copy.manual_title,copy.display_title,w.manual_title,w.display_title),
                coalesce(f.collection,'store'),m.position,w.id,coalesce(eg.group_id,e.id),
                coalesce(f.file_state='available' AND f.native_stamp IS NOT NULL,0)
         FROM series_members m JOIN works w ON w.id=m.work_id JOIN editions e ON e.work_id=m.work_id
         LEFT JOIN edition_groups eg ON eg.edition_id=e.id
         LEFT JOIN edition_groups linked ON linked.group_id=eg.group_id
         LEFT JOIN editions ce ON ce.id=coalesce(linked.edition_id,e.id)
         LEFT JOIN works copy ON copy.id=ce.work_id
         LEFT JOIN files f ON f.edition_id=ce.id
         WHERE m.series_id=?1
         ORDER BY m.position IS NULL,m.position,7 DESC,f.collection='new',f.id",
    )?;
    let mut seen = BTreeSet::new();
    let mut slots = Vec::new();
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        if seen.insert((row.get::<_, String>(5)?, row.get::<_, Option<u32>>(3)?)) {
            slots.push(SeriesSlot {
                book: QuickBook {
                    file_id: row.get(0)?,
                    title: row.get(1)?,
                    collection: row.get(2)?,
                },
                position: row.get(3)?,
                work_id: row.get(4)?,
                available: row.get(6)?,
            });
        }
    }
    Ok(slots)
}

type SeriesCandidates = Vec<(QuickCandidate, SeriesPlan)>;
type Targets = BTreeMap<String, BTreeSet<(String, String)>>;

fn intake_pattern(aliases: &BTreeMap<String, String>, targets: &Targets) -> Option<regex::Regex> {
    let registered: BTreeSet<_> = aliases
        .keys()
        .filter_map(|key| targets.get(key))
        .flatten()
        .collect();
    let words: BTreeSet<_> = aliases
        .keys()
        .chain(targets.iter().filter_map(|(name, series)| {
            series
                .iter()
                .any(|s| registered.contains(s))
                .then_some(name)
        }))
        .filter_map(|name| {
            let name = name
                .rsplit_once(" · ")
                .map_or(name.as_str(), |(_, franchise)| franchise);
            name.split_whitespace()
                .max_by_key(|word| word.len())
                .map(regex::escape)
        })
        .collect();
    // Exact evidence is still checked below; this only avoids parsing unrelated library titles.
    if words.is_empty() {
        return regex::Regex::new(r"\A\z").ok();
    }
    regex::Regex::new(&words.into_iter().collect::<Vec<_>>().join("|")).ok()
}

pub(crate) fn discover(
    db: &Connection,
    focus: &BTreeSet<String>,
    review_members: Option<&BTreeSet<&String>>,
) -> Result<SeriesCandidates, CatalogError> {
    let mut targets_by_title = BTreeMap::<String, BTreeSet<(String, String)>>::new();
    let mut names = db.prepare("SELECT name_key,id,name FROM book_series")?;
    let mut rows = names.query([])?;
    while let Some(row) = rows.next()? {
        targets_by_title
            .entry(row.get(0)?)
            .or_default()
            .insert((row.get(1)?, row.get(2)?));
    }
    let mut assigned = Targets::new();
    let mut assignments = db.prepare(
        "SELECT DISTINCT w.id,coalesce(w.manual_title,w.display_title),s.id,s.name
         FROM effective_series m JOIN book_series s ON s.id=m.series_id
         JOIN editions e ON e.id=m.edition_id JOIN works w ON w.id=e.work_id",
    )?;
    let mut rows = assignments.query([])?;
    while let Some(row) = rows.next()? {
        let target = (row.get::<_, String>(2)?, row.get::<_, String>(3)?);
        assigned
            .entry(row.get(0)?)
            .or_default()
            .insert(target.clone());
        let mut hint = TitleHint::default();
        hint.read(&row.get::<_, String>(1)?);
        for name in hint.names {
            targets_by_title
                .entry(normalize(&name))
                .or_default()
                .insert(target.clone());
        }
    }
    let mut stmt = db.prepare(&format!(
        "SELECT f.id,coalesce(w.manual_title,w.display_title),f.collection,e.work_id,coalesce(g.group_id,e.id),
                f.current_path,e.id,w.manual_title IS NOT NULL,h.name,h.position,h.evidence
         FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id
         LEFT JOIN edition_groups g ON g.edition_id=e.id
         LEFT JOIN quick_series_hints h ON h.file_id=f.id AND h.native_stamp=f.native_stamp
         WHERE {} ORDER BY f.collection='new' DESC, f.id", crate::quick_curation::READY
    ))?;
    let mut sources = db.prepare("SELECT s.original_title,s.japanese_title FROM edition_sources x
        JOIN source_galleries s USING(provider,native_id) WHERE x.edition_id=? ORDER BY x.provider,x.native_id")?;
    let mut source_series = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM visible_edition_tags
        WHERE edition_id=? AND namespace='other' AND value='multi-work series')",
    )?;
    let mut intake_aliases = BTreeMap::<String, String>::new();
    let mut pattern = None;
    let mut indexed_peers: Option<BTreeSet<String>> = None;
    let mut intake_ids = BTreeSet::new();
    let mut only_intake = false;
    let mut selected = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let title: String = row.get(1)?;
        let collection: String = row.get(2)?;
        let new_book = collection == "new";
        if new_book
            && let Some(allowed) = review_members
            && !allowed.contains(&row.get::<_, String>(0)?)
        {
            continue;
        }
        let edition: String = row.get(6)?;
        let path: String = row.get(5)?;
        let filename = Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let mut hint = TitleHint::default();
        let verified_name: Option<String> = row.get(8)?;
        if !new_book && indexed_peers.is_none() {
            only_intake = !focus.is_empty() && focus.is_subset(&intake_ids);
            let families = serde_json::to_string(&intake_aliases.keys().collect::<Vec<_>>())?;
            indexed_peers = Some(db.prepare(
                "SELECT DISTINCT edition_id FROM curation_titles WHERE family_key IN (SELECT value FROM json_each(?))",
            )?.query_map([families], |r| r.get(0))?.collect::<Result<_,_>>()?);
        }
        let source_peer = indexed_peers
            .as_ref()
            .is_some_and(|peers| peers.contains(&edition));
        let legacy_only = !new_book
            && !source_peer
            && verified_name.is_none()
            && pattern
                .get_or_insert_with(|| intake_pattern(&intake_aliases, &targets_by_title))
                .as_ref()
                .is_some_and(|p| {
                    !p.is_match(&normalize(&title)) && !p.is_match(&normalize(filename))
                });
        if legacy_only {
            if only_intake {
                continue;
            }
            let Some((name, unit, n, _)) = position(&title) else {
                continue;
            };
            hint.names.push(name);
            hint.units.insert(unit);
            hint.positions.insert(n);
            hint.signal = Some("명시된 권·회차");
        } else {
            hint.read(&title);
        }
        if let Some(name) = verified_name {
            hint = TitleHint {
                names: vec![name],
                positions: row.get::<_, Option<u32>>(9)?.into_iter().collect(),
                signal: Some("확인된 시리즈 자료"),
                ..Default::default()
            };
        } else if !legacy_only && !row.get::<_, bool>(7)? {
            if filename.starts_with('[')
                || hint.names.is_empty()
                || filename.chars().any(|c| c.is_ascii_digit())
            {
                let mut file_hint = TitleHint::default();
                file_hint.read(filename);
                if file_hint.signal.is_some()
                    || !file_hint.positions.is_empty()
                    || hint.names.is_empty()
                {
                    hint.read(filename);
                }
            }
            if new_book || source_peer {
                let mut linked = sources.query([&edition])?;
                while let Some(source) = linked.next()? {
                    for field in [0, 1] {
                        if let Some(alias) = source.get::<_, Option<String>>(field)?
                            && alias != title
                        {
                            hint.read(&alias);
                        }
                    }
                }
            }
        }
        if hint.excluded || hint.names.is_empty() {
            continue;
        }
        if new_book && source_series.query_row([&edition], |r| r.get::<_, bool>(0))? {
            hint.signal.get_or_insert("출처의 연작 태그");
        }
        let mut character = None;
        if hint.signal.is_none()
            && hint.positions.is_empty()
            && let Some((name, who)) = character_collection(db, &edition, &hint.names[0])?
        {
            hint.names = vec![name];
            character = Some(who);
        }
        let keys: Vec<_> = hint.names.iter().map(|n| normalize(n)).collect();
        if new_book {
            intake_ids.insert(row.get::<_, String>(0)?);
            // The same intake work can supply both the original and the translated series name.
            let existing: BTreeSet<_> = keys
                .iter()
                .filter_map(|k| intake_aliases.get(k).cloned())
                .collect();
            let key = existing.first().cloned().unwrap_or_else(|| keys[0].clone());
            if existing.len() > 1 {
                for other in intake_aliases
                    .values_mut()
                    .filter(|other| existing.contains(*other))
                {
                    other.clone_from(&key);
                }
            }
            for alias in &keys {
                intake_aliases.insert(alias.clone(), key.clone());
            }
        } else if !legacy_only
            && !keys.iter().any(|k| intake_aliases.contains_key(k))
            && position(&title).is_none()
        {
            // Keep standalone library curation limited to its established explicit-volume contract.
            continue;
        }
        let number = (hint.positions.len() == 1).then(|| *hint.positions.first().unwrap());
        selected.push(Member {
            group: row.get(4)?,
            hint,
            character,
            verified_evidence: row.get(10)?,
            slot: SeriesSlot {
                book: QuickBook {
                    file_id: row.get(0)?,
                    title,
                    collection,
                },
                position: number,
                work_id: row.get(3)?,
                available: true,
            },
        });
    }
    for member in &selected {
        if let Some(targets) = assigned.get(&member.slot.work_id) {
            for alias in &member.hint.names {
                targets_by_title
                    .entry(normalize(alias))
                    .or_default()
                    .extend(targets.iter().cloned());
            }
        }
    }
    let mut registered_intake = BTreeMap::<String, BTreeSet<_>>::new();
    for (alias, key) in &intake_aliases {
        if let Some(targets) = targets_by_title.get(alias) {
            registered_intake
                .entry(key.clone())
                .or_default()
                .extend(targets.iter().cloned());
        }
    }
    let mut groups = BTreeMap::new();
    for member in selected {
        let keys: Vec<_> = member.hint.names.iter().map(|n| normalize(n)).collect();
        let key = keys
            .iter()
            .find_map(|k| intake_aliases.get(k))
            .unwrap_or(&keys[0])
            .clone();
        let targets = keys
            .iter()
            .filter_map(|k| targets_by_title.get(k))
            .chain(registered_intake.get(&key))
            .flatten()
            .cloned()
            .collect::<BTreeSet<_>>();
        // Registered title aliases compete for the same authoritative slots.
        let unresolved = (targets.len() != 1).then(|| key.clone());
        groups
            .entry((unresolved, targets))
            .or_insert_with(|| (key, Vec::new()))
            .1
            .push(member);
    }
    let mut result = Vec::new();
    for ((_, targets), (key, members)) in groups {
        if !focus.is_empty() && !members.iter().any(|m| focus.contains(&m.slot.book.file_id)) {
            continue;
        }
        let name = members[0].hint.names[0].clone();
        let units: BTreeSet<_> = members
            .iter()
            .flat_map(|m| &m.hint.units)
            .copied()
            .collect();
        let mixed_members = units.len() > 1;
        let characters: BTreeSet<_> = members
            .iter()
            .filter_map(|m| m.character.as_ref())
            .collect();
        let character_group = characters.len() > 1;
        let different_slots = members
            .iter()
            .map(|m| m.slot.position)
            .collect::<BTreeSet<_>>()
            .len()
            > 1;
        let signal = members.iter().find_map(|m| m.hint.signal);
        let verified = members.iter().find_map(|m| m.verified_evidence.clone());
        let explicit_intake = members.iter().any(|m| {
            m.slot.book.collection == "new"
                && !assigned.contains_key(&m.slot.work_id)
                && m.hint.signal.is_some()
        });
        if targets.is_empty() && !different_slots && signal.is_none() && !character_group {
            continue;
        }
        let disputed: BTreeSet<_> = members
            .iter()
            .filter(|m| m.hint.positions.len() > 1)
            .flat_map(|m| m.hint.positions.iter().copied())
            .collect();
        let unordered = members.iter().any(|m| m.slot.position.is_none());
        let mut pending = Vec::new();
        let mut seen = BTreeSet::new();
        let mut groups_seen = BTreeMap::new();
        let mut multiple_numbers = false;
        for member in members {
            if !seen.insert((member.group.clone(), member.slot.position)) {
                continue;
            }
            multiple_numbers |= groups_seen
                .insert(member.group, member.slot.position)
                .is_some_and(|old| old != member.slot.position);
            if !assigned.contains_key(&member.slot.work_id) {
                pending.push(member.slot);
            }
        }
        if pending.is_empty()
            || (targets.is_empty() && pending.len() < 2 && !explicit_intake)
            || !focus.is_empty() && !pending.iter().any(|s| focus.contains(&s.book.file_id))
        {
            continue;
        }
        let ambiguous_target = targets.len() > 1;
        let (series_id, name) = if targets.len() == 1 {
            let (id, name) = targets.into_iter().next().unwrap();
            (Some(id), name)
        } else {
            (None, name)
        };
        let before = series_id
            .as_deref()
            .map(|id| existing_slots(db, id))
            .transpose()?
            .unwrap_or_default();
        let mut after = before.clone();
        let books: Vec<_> = pending.iter().map(|slot| slot.book.clone()).collect();
        after.extend(pending);
        after.sort_by(|a, b| {
            (
                a.position.is_none(),
                a.position,
                &a.book.title,
                &a.book.file_id,
            )
                .cmp(&(
                    b.position.is_none(),
                    b.position,
                    &b.book.title,
                    &b.book.file_id,
                ))
        });
        let mut collisions = Vec::new();
        let mut slot_conflict = false;
        let mut previous: Option<&SeriesSlot> = None;
        for slot in after.iter().filter(|item| item.position.is_some()) {
            if let Some(last) = previous {
                let n = slot.position.unwrap_or_default();
                let k = last.position.unwrap_or_default();
                if n == k {
                    slot_conflict = true;
                    if last.available
                        && slot.available
                        && !mixed_members
                        && let Some(pair) = conflict(db, last.book.clone(), slot.book.clone())?
                    {
                        collisions.push(pair);
                    }
                }
            }
            previous = Some(slot);
        }
        let mixed = mixed_members
            || before.iter().any(|slot| {
                position(&slot.book.title)
                    .is_some_and(|p| !units.is_empty() && !units.contains(&p.1))
            });
        let mut compatible: Option<BTreeSet<String>> = None;
        for slot in &after {
            let artists: BTreeSet<String> = db.prepare(
                "SELECT DISTINCT artist_key FROM files f JOIN effective_artists a ON a.edition_id=f.edition_id WHERE f.id=?",
            )?.query_map([&slot.book.file_id], |r| r.get(0))?.collect::<Result<_,_>>()?;
            if !artists.is_empty() {
                match &mut compatible {
                    Some(common) => common.retain(|key| artists.contains(key)),
                    None => compatible = Some(artists),
                }
            }
        }
        let group_issue = if ambiguous_target || multiple_numbers || mixed {
            Some("기존 시리즈 또는 권·편 표기가 서로 겹칩니다.")
        } else if compatible.is_some_and(|common| common.is_empty()) {
            Some("작가가 서로 달라 같은 시리즈로 확정하기 어렵습니다.")
        } else {
            None
        };
        let issue = group_issue.or(if slot_conflict && collisions.is_empty() {
            Some("같은 번호의 등록 장서가 있습니다. 기존 시리즈의 권·편을 확인해주세요.")
        } else if slot_conflict {
            Some("같은 번호의 작품이 있습니다. 편입하기 전에 두 파일을 비교해주세요.")
        } else {
            None
        });
        let gaps = gaps(&after);
        let message = issue.unwrap_or(if series_id.is_some() {
            "기존 시리즈에 편입"
        } else {
            "새 시리즈로 묶기"
        });
        let evidence = if verified.is_some() {
            verified
        } else if !disputed.is_empty() {
            Some(format!(
                "출처 번호 불일치 ({}) · 번호 미정",
                disputed
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        } else if character_group {
            Some("같은 작가·원작, 서로 다른 캐릭터 제목 · 번호 미정".to_owned())
        } else {
            signal.map(str::to_owned)
        };
        let reason = evidence.map_or_else(
            || format!("{name} · {message}"),
            |e| format!("{name} · {message} · {e}"),
        );
        let candidate = make_candidate(QuickKind::Series, books, reason, Some(&key));
        result.push((
            candidate,
            SeriesPlan {
                name,
                series_id,
                before,
                after,
                gaps,
                issue: issue.map(str::to_owned),
                conflicts: collisions,
                unordered,
                group_issue: group_issue.map(str::to_owned),
                eligible_file_ids: None,
                deferred: Vec::new(),
                replaces: None,
            },
        ));
    }
    Ok(result)
}

pub(crate) fn apply(db: &Connection, plan: &SeriesPlan) -> Result<(), CatalogError> {
    if plan
        .eligible_file_ids
        .as_ref()
        .map_or(plan.issue.is_some(), |ids| {
            ids.is_empty() || plan.group_issue.is_some()
        })
    {
        return Err(invalid("시리즈 후보의 충돌을 먼저 확인해주세요."));
    }
    let id = if let Some(id) = &plan.series_id {
        id.clone()
    } else {
        let id: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |row| row.get(0))?;
        db.execute(
            "INSERT INTO book_series VALUES(?,?,?)",
            params![id, plan.name, normalize(&plan.name)],
        )?;
        id
    };
    let old: BTreeSet<_> = plan.before.iter().map(|slot| &slot.work_id).collect();
    for slot in plan
        .after
        .iter()
        .filter(|slot| !old.contains(&slot.work_id))
    {
        if db.execute(
            "INSERT INTO series_members(series_id,work_id,position)
             SELECT ?1,?2,?3 WHERE NOT EXISTS(SELECT 1 FROM series_members WHERE series_id=?1 AND position=?3)",
            params![id, slot.work_id, slot.position],
        )? != 1 {
            return Err(invalid("등록된 권·편 번호가 겹칩니다. 후보를 다시 확인해주세요."));
        }
    }
    Ok(())
}
