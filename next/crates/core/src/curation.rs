use crate::{CatalogError, normalize};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};

pub(crate) fn invalid(s: impl ToString) -> CatalogError {
    CatalogError::InvalidInput(s.to_string())
}
pub(crate) fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
pub(crate) fn pair_key(a: &str, b: &str) -> String {
    if a < b {
        hash(&serde_json::to_string(&[a, b]).unwrap())
    } else {
        hash(&serde_json::to_string(&[b, a]).unwrap())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Duplicate,
    PagesAdded,
    Revised,
    Revision,
    Edition,
    Sequel,
    Related,
}
impl RelationKind {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::PagesAdded => "pages_added",
            Self::Revised => "revised",
            Self::Revision => "revision",
            Self::Edition => "edition",
            Self::Sequel => "sequel",
            Self::Related => "related",
        }
    }
    pub(crate) fn same_work(self) -> bool {
        matches!(
            self,
            Self::Duplicate | Self::PagesAdded | Self::Revised | Self::Revision | Self::Edition
        )
    }
    pub(crate) fn directed(self) -> bool {
        matches!(
            self,
            Self::PagesAdded | Self::Revised | Self::Revision | Self::Sequel
        )
    }
    pub(crate) fn parse(s: &str) -> Result<Self, CatalogError> {
        serde_json::from_value(serde_json::Value::String(s.into())).map_err(Into::into)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum RelationDecision {
    Approve {
        kind: RelationKind,
        series_id: Option<String>,
        #[serde(default)]
        reverse: bool,
    },
    Reject,
    Reset,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationFile {
    pub file_id: String,
    pub state: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditionBrief {
    pub edition_id: String,
    pub work_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub language: Option<String>,
    pub pages: Option<u32>,
    pub files: Vec<RelationFile>,
    pub sources: Vec<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageComparison {
    pub left_pages: u32,
    pub right_pages: u32,
    pub unchanged: u32,
    pub added: u32,
    pub removed: u32,
    pub modified: u32,
    pub order_changed: bool,
    pub same_content: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub id: String,
    pub left: EditionBrief,
    pub right: EditionBrief,
    pub suggested_kind: RelationKind,
    pub chosen_kind: Option<RelationKind>,
    pub state: String,
    pub confidence: String,
    pub reason: String,
    pub version: i64,
    pub stale: bool,
    pub comparison: Option<PageComparison>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationPage {
    pub items: Vec<Relation>,
    pub total: i64,
    pub offset: u32,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurationSummary {
    pub editions: i64,
    pub pending: i64,
    pub accepted: i64,
    pub rejected: i64,
    pub indexed: i64,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfGroup {
    pub id: String,
    pub name: String,
    pub works: i64,
    pub files: i64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupPage {
    pub items: Vec<ShelfGroup>,
    pub total: i64,
    pub offset: u32,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesMembership {
    pub id: String,
    pub name: String,
    pub position: Option<u32>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookOrganization {
    pub edition_id: String,
    pub artists: Vec<String>,
    pub source_artists: Vec<String>,
    pub artist_override: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) artist_candidate: Option<crate::archive_artist::ArtistCandidate>,
    pub editions: Vec<EditionBrief>,
    pub series: Vec<SeriesMembership>,
    pub relations: Vec<Relation>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRelation {
    pub related: EditionBrief,
    pub kind: RelationKind,
    pub confidence: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct SourceFact {
    pub provider: String,
    pub id: String,
    pub token: Option<String>,
    pub parent: Option<String>,
    pub parent_token: Option<String>,
    pub current: Option<String>,
    pub current_token: Option<String>,
    pub first: Option<String>,
    pub first_token: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct FileFact {
    pub id: String,
    pub state: String,
    pub stamp: Option<String>,
    pub sha: Option<String>,
    pub digest: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Book {
    pub id: String,
    pub work: String,
    pub title: String,
    pub titles: Vec<String>,
    pub artists: Vec<String>,
    pub language: Option<String>,
    pub pages: Option<u32>,
    pub files: Vec<FileFact>,
    pub sources: Vec<SourceFact>,
}
impl Book {
    pub fn brief(&self) -> EditionBrief {
        EditionBrief {
            edition_id: self.id.clone(),
            work_id: self.work.clone(),
            title: self.title.clone(),
            artists: self.artists.clone(),
            language: self.language.clone(),
            pages: self.pages,
            files: self
                .files
                .iter()
                .map(|f| RelationFile {
                    file_id: f.id.clone(),
                    state: f.state.clone(),
                })
                .collect(),
            sources: self
                .sources
                .iter()
                .map(|s| {
                    format!(
                        "{}:{}{}",
                        s.provider,
                        s.id,
                        s.token
                            .as_ref()
                            .map(|t| format!("/{t}"))
                            .unwrap_or_default()
                    )
                })
                .collect(),
        }
    }
    pub fn fingerprint(&self) -> String {
        hash(&serde_json::to_string(self).unwrap())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct FileProof {
    pub left_file: String,
    pub left_stamp: String,
    pub right_file: String,
    pub right_stamp: String,
}
#[derive(Clone, Debug)]
pub(crate) struct Proposal {
    pub left: String,
    pub right: String,
    pub kind: RelationKind,
    pub confidence: String,
    pub reason: String,
    pub proof: Option<FileProof>,
}

pub(crate) fn title_key(title: &str) -> (String, String, Option<u32>) {
    static BRACKETS: OnceLock<regex::Regex> = OnceLock::new();
    static VOLUME: OnceLock<regex::Regex> = OnceLock::new();
    let n = normalize(title);
    let clean = BRACKETS
        .get_or_init(|| regex::Regex::new(r"\[[^\]]*\]|【[^】]*】").unwrap())
        .replace_all(&n, " ");
    let full = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let re=VOLUME.get_or_init(||regex::Regex::new(r"(?i)(?:\s*(?:vol(?:ume)?\.?|chapter|ch\.?|part|pt\.?|제|第)\s*(\d{1,4})\s*(?:권|화|편|巻|話|章)?|\s+(\d{1,4})\s*(?:권|화|편|巻|話|章)?|(\d{1,4})(?:권|화|편|巻|話|章))$").unwrap());
    if let Some(c) = re.captures(&full) {
        let volume = (1..c.len())
            .find_map(|i| c.get(i))
            .and_then(|m| m.as_str().parse().ok());
        let family = full[..c.get(0).unwrap().start()]
            .trim()
            .trim_end_matches(['-', '_', ':'])
            .trim()
            .to_owned();
        if !family.is_empty() {
            return (full, family, volume);
        }
    }
    for (suffix, number) in [
        ("전편", 1),
        ("후편", 2),
        ("前編", 1),
        ("後編", 2),
        ("上巻", 1),
        ("下巻", 2),
    ] {
        let suffix = normalize(suffix);
        if let Some(prefix) = full.strip_suffix(&suffix) {
            let family = prefix.trim().to_owned();
            if !family.is_empty() {
                return (full, family, Some(number));
            }
        }
    }
    (full.clone(), full, None)
}
pub(crate) fn alias(
    key: &str,
    aliases: &BTreeMap<String, (String, String)>,
) -> Result<(String, String), CatalogError> {
    let mut key = normalize(key);
    let mut label = key.clone();
    let mut seen = BTreeSet::new();
    while let Some((next, name)) = aliases.get(&key) {
        if !seen.insert(key.clone()) {
            return Err(invalid("작가 별칭이 순환합니다."));
        }
        key = next.clone();
        label = name.clone();
    }
    Ok((key, label))
}
fn valid_token(s: &Option<String>) -> bool {
    s.as_ref()
        .is_some_and(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn refers(a: &SourceFact, id: &Option<String>, token: &Option<String>) -> bool {
    a.provider == "e-hentai"
        && id.as_ref() == Some(&a.id)
        && valid_token(token)
        && a.token == *token
}
pub(crate) fn infer(a: &Book, b: &Book) -> Option<Proposal> {
    let mut p = Proposal {
        left: a.id.clone(),
        right: b.id.clone(),
        kind: RelationKind::Related,
        confidence: "hint".into(),
        reason: String::new(),
        proof: None,
    };
    for sa in &a.sources {
        for sb in &b.sources {
            if sa.provider != "e-hentai" || sb.provider != "e-hentai" || sa.id == sb.id {
                continue;
            }

            if refers(sa, &sb.parent, &sb.parent_token)
                || refers(sa, &sb.first, &sb.first_token)
                || refers(sb, &sa.current, &sa.current_token)
            {
                p.kind = RelationKind::Revision;
                p.confidence = "source".into();
                p.reason="E-Hentai가 ID·토큰으로 개정 관계를 명시합니다. 페이지 변경 내용은 파일 비교가 필요합니다.".into();
                return Some(p);
            }
            if refers(sb, &sa.parent, &sa.parent_token)
                || refers(sb, &sa.first, &sa.first_token)
                || refers(sa, &sb.current, &sb.current_token)
            {
                p.left = b.id.clone();
                p.right = a.id.clone();
                p.kind = RelationKind::Revision;
                p.confidence = "source".into();
                p.reason =
                    "E-Hentai 개정 참조의 ID·토큰이 일치합니다. 왼쪽이 이전 판본입니다.".into();
                return Some(p);
            }
        }
    }
    for fa in &a.files {
        for fb in &b.files {
            if fa.state == "available"
                && fb.state == "available"
                && fa.stamp.is_some()
                && fb.stamp.is_some()
                && ((fa.sha.is_some() && fa.sha == fb.sha)
                    || (fa.digest.is_some() && fa.digest == fb.digest))
            {
                p.kind = RelationKind::Duplicate;
                p.confidence = "content".into();
                p.reason="검사된 압축 또는 정렬한 페이지 내용 해시가 같습니다. 확정 직전에 파일을 다시 확인합니다.".into();
                p.proof = Some(FileProof {
                    left_file: fa.id.clone(),
                    left_stamp: fa.stamp.clone().unwrap(),
                    right_file: fb.id.clone(),
                    right_stamp: fb.stamp.clone().unwrap(),
                });
                return Some(p);
            }
        }
    }
    let artist = a
        .artists
        .iter()
        .any(|x| b.artists.iter().any(|y| normalize(x) == normalize(y)))
        || a.artists.is_empty()
        || b.artists.is_empty();
    for ta in &a.titles {
        for tb in &b.titles {
            let (ka, fa, va) = title_key(ta);
            let (kb, fb, vb) = title_key(tb);
            if fa.is_empty() || fa != fb || !artist {
                continue;
            }
            if let (Some(x), Some(y)) = (va, vb)
                && x != y
            {
                p.kind = RelationKind::Sequel;
                p.reason =
                    "제목 줄기·작가와 다른 권/화 번호가 일치합니다. 후속편인지 직접 확인해주세요."
                        .into();
                if x > y {
                    p.left = b.id.clone();
                    p.right = a.id.clone();
                }
                return Some(p);
            }
            if a.language.is_some() && b.language.is_some() && a.language != b.language {
                p.kind = RelationKind::Edition;
                p.reason =
                    "제목·작가가 비슷하지만 언어가 다릅니다. 중복 파일로 확정하지 않았습니다."
                        .into();
                return Some(p);
            }
            if ka == kb {
                p.kind = RelationKind::Duplicate;
                p.reason="정규화한 제목과 작가가 같습니다. 페이지 내용은 아직 동일하다고 확인하지 않았습니다.".into();
                return Some(p);
            }
        }
    }
    None
}
pub(crate) fn proposals(books: &[Book]) -> BTreeMap<String, Proposal> {
    let mut pairs = BTreeSet::new();
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut sources: BTreeMap<(String, String, String), Vec<usize>> = BTreeMap::new();
    for (i, b) in books.iter().enumerate() {
        for t in &b.titles {
            let (_, family, volume) = title_key(t);
            if family.len() < 2 {
                continue;
            }
            for author in b
                .artists
                .iter()
                .map(|s| normalize(s))
                .chain(b.artists.is_empty().then(String::new))
            {
                groups
                    .entry(format!("title:{family}\0{author}"))
                    .or_default()
                    .push(i);
                let _ = volume;
            }
        }
        for f in &b.files {
            if let Some(h) = &f.sha {
                groups.entry(format!("sha:{h}")).or_default().push(i);
            }
            if let Some(h) = &f.digest {
                groups.entry(format!("pages:{h}")).or_default().push(i);
            }
        }
        for s in &b.sources {
            sources
                .entry((
                    s.provider.clone(),
                    s.id.clone(),
                    s.token.clone().unwrap_or_default(),
                ))
                .or_default()
                .push(i);
        }
    }
    for group in groups.values_mut() {
        group.sort_by_key(|&i| (title_key(&books[i].title).2, books[i].id.clone()));
        group.dedup();
        for w in group.windows(2) {
            pairs.insert((w[0].min(w[1]), w[0].max(w[1])));
        }
    }
    for (i, b) in books.iter().enumerate() {
        for s in &b.sources {
            if s.provider != "e-hentai" {
                continue;
            }
            for (id, tok) in [
                (&s.parent, &s.parent_token),
                (&s.first, &s.first_token),
                (&s.current, &s.current_token),
            ] {
                if let (Some(id), Some(tok)) = (id, tok)
                    && let Some(targets) =
                        sources.get(&("e-hentai".into(), id.clone(), tok.clone()))
                {
                    for &j in targets {
                        if i != j {
                            pairs.insert((i.min(j), i.max(j)));
                        }
                    }
                }
            }
        }
    }
    pairs
        .into_iter()
        .filter_map(|(i, j)| infer(&books[i], &books[j]).map(|p| (pair_key(&p.left, &p.right), p)))
        .collect()
}
pub(crate) fn page_comparison(left: &[String], right: &[String]) -> PageComparison {
    let mut a = BTreeMap::new();
    let mut b = BTreeMap::new();
    for h in left {
        *a.entry(h).or_insert(0u32) += 1;
    }
    for h in right {
        *b.entry(h).or_insert(0u32) += 1;
    }
    let common: u32 = a.iter().map(|(h, n)| n.min(b.get(h).unwrap_or(&0))).sum();
    let l = left.len() as u32;
    let r = right.len() as u32;
    let missing_l = l - common;
    let missing_r = r - common;
    PageComparison {
        left_pages: l,
        right_pages: r,
        unchanged: common,
        added: missing_r.saturating_sub(missing_l),
        removed: missing_l.saturating_sub(missing_r),
        modified: missing_l.min(missing_r),
        order_changed: l == r && common == l && left != right,
        same_content: left == right,
    }
}
pub(crate) fn subsequence(left: &[String], right: &[String]) -> bool {
    let mut i = 0;
    for h in right {
        if left.get(i) == Some(h) {
            i += 1;
        }
    }
    i == left.len()
}
