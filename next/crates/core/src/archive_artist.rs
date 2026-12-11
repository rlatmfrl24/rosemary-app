use crate::{normalize, shelves};
use regex::Regex;
use serde::Serialize;
use std::{path::Path, sync::LazyLock};

static LEADING_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[([^\[\]]+)\]\s*(.*)$").unwrap());
static ARTIST_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:작가|artist|author)\s*[:：]\s*(.*)$").unwrap());
static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}").unwrap());
static OTHER_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:미분류|원작|original|manga|doujinshi|korean|english|japanese|한글|한국어|영어|일본어|번역|완결|digital|color|fullcolor|c[0-9]{2,4})$").unwrap()
});

#[derive(Debug, Serialize)]
pub(crate) struct ArtistCandidate {
    pub names: Vec<String>,
    pub source: &'static str,
}

fn field_key(name: &str) -> String {
    normalize(name)
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '.' | '/' | '_' | '-'))
        .collect()
}

fn missing(key: &str) -> bool {
    matches!(
        key,
        "" | "na"
            | "unknown"
            | "unknownartist"
            | "unknownauthor"
            | "none"
            | "noartist"
            | "미상"
            | "작가미상"
            | "작가없음"
            | "정보없음"
            | "없음"
    )
}

pub(super) fn has_collected_name(name: &str) -> bool {
    !missing(&field_key(name))
}

pub(super) fn has_imported_artist(name: &str) -> bool {
    has_artist_credit(name, false)
}

pub(super) fn has_artist_credit(name: &str, manual: bool) -> bool {
    has_collected_name(name) && (manual || !matches!(name.trim(), "기타" | "미분류"))
}

fn leading_artist(text: &str, require_category: bool) -> Option<Vec<String>> {
    let text = text.replace('［', "[").replace('］', "]");
    let fields = LEADING_FIELD.captures(text.trim())?;
    let author = fields.get(1)?.as_str().trim();
    let rest = fields.get(2)?.as_str();
    let labeled = ARTIST_LABEL
        .captures(author)
        .and_then(|parts| parts.get(1))
        .map(|name| name.as_str());
    // An unlabeled archive name needs the existing [artist] [category] title format.
    if rest.is_empty()
        || (require_category
            && labeled.is_none()
            && LEADING_FIELD
                .captures(rest)
                .is_none_or(|category| category[2].is_empty()))
    {
        return None;
    }
    let names = labeled
        .unwrap_or(author)
        .split(',')
        .map(|part| {
            let name = shelves::name(part).ok()?;
            let key = field_key(&name);
            (!missing(&key) && LETTER.is_match(&key) && !OTHER_FIELD.is_match(&key)).then_some(name)
        })
        .collect::<Option<Vec<_>>>()?;
    (names.len() <= 50).then_some(names)
}

pub(crate) fn suggest<'a>(
    path: &Path,
    source_titles: impl IntoIterator<Item = &'a str>,
) -> Option<ArtistCandidate> {
    if let Some(names) = path
        .file_stem()
        .and_then(|filename| filename.to_str())
        .and_then(|filename| leading_artist(filename, true))
    {
        return Some(ArtistCandidate {
            names,
            source: "filename",
        });
    }
    let mut titles = source_titles
        .into_iter()
        .filter_map(|title| leading_artist(title, false));
    let names = titles.next()?;
    let key = normalize(&names.join(","));
    if titles.any(|other| normalize(&other.join(",")) != key) {
        return None;
    }
    Some(ArtistCandidate {
        names,
        source: "source_title",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_only_named_archive_fields_and_consistent_source_titles() {
        let archive = |path| suggest(Path::new(path), []);
        for (filename, expected) in [
            ("[별빛 작가] [원작] 밤하늘 (12345).zip", "별빛 작가"),
            ("［작가：한글 이름］ 밤하늘.cbz", "한글 이름"),
        ] {
            let candidate = archive(filename).unwrap();
            assert_eq!(candidate.names, [expected]);
            assert_eq!(candidate.source, "filename");
        }
        for filename in [
            "[N／A] [원작] 밤하늘.zip",
            "[작가 미상] [원작] 밤하늘.zip",
            "[완결] [원작] 밤하늘.zip",
            "[작가：없음] 밤하늘.zip",
            "[별빛 작가] 밤하늘.zip",
            "[별빛 작가] [원작]/밤하늘.zip",
        ] {
            assert!(archive(filename).is_none(), "{filename}");
        }
        let path = Path::new("밤하늘.zip");
        let result = suggest(path, ["[Oreco] 연재 표본 / 첫 편", "［oreco］ 原題"]).unwrap();
        assert_eq!(result.names, ["Oreco"]);
        assert_eq!(result.source, "source_title");
        assert!(suggest(path, ["[Oreco] 제목", "[다른 작가] 원제"]).is_none());
        assert!(suggest(path, ["원제 [Oreco]", "[N/A] 제목", "[Korean] 제목"]).is_none());
    }
}
