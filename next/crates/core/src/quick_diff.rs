use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct QuickImage {
    pub sha: String,
    pub visual: Option<String>,
    pub sample: Option<VisualSample>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

// Approximate samples align the comparison view. Only byte equality can prove a duplicate.
#[derive(Clone)]
pub(crate) struct VisualSample {
    values: Vec<i16>,
    norm: f64,
    edges: u64,
    aspect: f64,
}

impl VisualSample {
    pub(crate) fn from_preview(image: &image::RgbaImage, aspect: f64) -> Option<Self> {
        let thumb = image::imageops::resize(image, 16, 16, image::imageops::FilterType::Triangle);
        let mut values: Vec<i16> = thumb
            .pixels()
            .map(|p| {
                let [r, g, b, a] = p.0.map(u32::from);
                let gray = (77 * r + 150 * g + 29 * b) / 256;
                ((gray * a + 255 * (255 - a)) / 255) as i16
            })
            .collect();
        let mean = values.iter().map(|&v| i32::from(v)).sum::<i32>() / 256;
        for v in &mut values {
            *v -= mean as i16;
        }
        let norm = values
            .iter()
            .map(|&v| f64::from(v).powi(2))
            .sum::<f64>()
            .sqrt();
        if norm < 16.0 * 12.0 {
            return None;
        }
        let mut edges = 0;
        for y in 0..8 {
            for x in 0..8 {
                let i = 32 * y + 2 * x;
                edges = (edges << 1) | u64::from(values[i] > values[i + 1]);
            }
        }
        Some(Self {
            values,
            norm,
            edges,
            aspect,
        })
    }

    fn similarity(&self, other: &Self) -> f64 {
        if (self.aspect - other.aspect).abs() > self.aspect.min(other.aspect) * 0.08
            || (self.edges ^ other.edges).count_ones() > 14
        {
            return 0.0;
        }
        let dot: i32 = self
            .values
            .iter()
            .zip(&other.values)
            .map(|(&a, &b)| i32::from(a) * i32::from(b))
            .sum();
        f64::from(dot) / (self.norm * other.norm)
    }
}

impl QuickImage {
    fn key(&self) -> (&str, bool) {
        self.visual
            .as_deref()
            .map_or((&self.sha, false), |key| (key, true))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditionSide {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PageChange {
    Unchanged,
    Resolution,
    Reencoded,
    Changed,
    LeftOnly,
    RightOnly,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparedPage {
    pub number: u32,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffRow {
    pub left: Option<ComparedPage>,
    pub right: Option<ComparedPage>,
    pub change: PageChange,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickDiff {
    pub complete: bool,
    pub rows: Vec<DiffRow>,
    pub left_only: usize,
    pub right_only: usize,
    pub changed: usize,
    pub reordered: bool,
    pub exact: bool,
    #[serde(default)]
    pub visually_similar: usize,
    pub recommendation: Option<EditionSide>,
}

fn side_page(pages: &[QuickImage], index: usize) -> Option<ComparedPage> {
    pages.get(index).map(|image| ComparedPage {
        number: index as u32 + 1,
        width: image.width,
        height: image.height,
    })
}

fn append_gap(
    rows: &mut Vec<DiffRow>,
    left: &[QuickImage],
    right: &[QuickImage],
    a: std::ops::Range<usize>,
    b: std::ops::Range<usize>,
) {
    for offset in 0..a.len().max(b.len()) {
        let left = (offset < a.len())
            .then(|| side_page(left, a.start + offset))
            .flatten();
        let right = (offset < b.len())
            .then(|| side_page(right, b.start + offset))
            .flatten();
        let change = match (&left, &right) {
            (Some(_), Some(_)) => PageChange::Changed,
            (Some(_), None) => PageChange::LeftOnly,
            _ => PageChange::RightOnly,
        };
        rows.push(DiffRow {
            left,
            right,
            change,
        });
    }
}

fn resolution_order(left: &[QuickImage], right: &[QuickImage]) -> Option<EditionSide> {
    let mut better = (false, false);
    for (a, b) in left.iter().zip(right) {
        let (aw, ah, bw, bh) = (a.width?, a.height?, b.width?, b.height?);
        better.0 |= aw > bw || ah > bh;
        better.1 |= bw > aw || bh > ah;
    }
    match better {
        (true, false) => Some(EditionSide::Left),
        (false, true) => Some(EditionSide::Right),
        _ => None,
    }
}

fn align_gap(
    rows: &mut Vec<DiffRow>,
    left: &[QuickImage],
    right: &[QuickImage],
    a: std::ops::Range<usize>,
    b: std::ops::Range<usize>,
) -> usize {
    let mut start = (a.start, b.start);
    let mut aligned = 0;
    for i in a.clone() {
        let Some(sample) = &left[i].sample else {
            continue;
        };
        let mut best = None;
        let mut score = 0.0;
        let mut runner_up = 0.0f64;
        for (j, page) in right.iter().enumerate().take(b.end).skip(start.1) {
            let Some(other) = &page.sample else {
                continue;
            };
            let current = sample.similarity(other);
            if current > score {
                runner_up = score;
                score = current;
                best = Some(j);
            } else {
                runner_up = runner_up.max(current);
            }
        }
        if let Some(j) = best
            && score >= 0.94
            && score - runner_up >= 0.015
        {
            append_gap(rows, left, right, start.0..i, start.1..j);
            rows.push(DiffRow {
                left: side_page(left, i),
                right: side_page(right, j),
                change: PageChange::Changed,
            });
            start = (i + 1, j + 1);
            aligned += 1;
        }
    }
    append_gap(rows, left, right, start.0..a.end, start.1..b.end);
    aligned
}

pub(crate) fn compare(left: &[QuickImage], right: &[QuickImage]) -> QuickDiff {
    let positions = |pages: &[QuickImage]| {
        let mut positions = BTreeMap::<(String, bool), Vec<usize>>::new();
        for (index, page) in pages.iter().enumerate() {
            let (key, visual) = page.key();
            positions
                .entry((key.to_owned(), visual))
                .or_default()
                .push(index);
        }
        positions
    };
    let right_positions = positions(right);
    let overlapping: usize = positions(left)
        .iter()
        .map(|(key, items)| {
            right_positions
                .get(key)
                .map_or(0, |r| r.len().min(items.len()))
        })
        .sum();
    let mut rows = Vec::new();
    let mut start = (0, 0);
    let mut matched = 0;
    let mut visually_similar = 0;
    for (i, a) in left.iter().enumerate() {
        let (key, visual) = a.key();
        let Some(matching) = right_positions.get(&(key.to_owned(), visual)) else {
            continue;
        };
        let Some(&j) = matching.get(matching.partition_point(|n| *n < start.1)) else {
            continue;
        };
        visually_similar += align_gap(&mut rows, left, right, start.0..i, start.1..j);
        let b = &right[j];
        let change = if a.sha == b.sha {
            PageChange::Unchanged
        } else if (a.width, a.height) != (b.width, b.height) {
            PageChange::Resolution
        } else {
            PageChange::Reencoded
        };
        rows.push(DiffRow {
            left: side_page(left, i),
            right: side_page(right, j),
            change,
        });
        start = (i + 1, j + 1);
        matched += 1;
    }
    visually_similar += align_gap(
        &mut rows,
        left,
        right,
        start.0..left.len(),
        start.1..right.len(),
    );
    let reordered = overlapping > matched;
    let exact = !left.is_empty()
        && left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| a.sha == b.sha);
    let complete = rows.iter().all(|row| {
        row.change == PageChange::Unchanged
            || row
                .left
                .iter()
                .chain(&row.right)
                .all(|page| page.width.is_some() && page.height.is_some())
    });
    let recommendation = if !complete || reordered || matched == 0 {
        None
    } else if matched == left.len() && matched < right.len() {
        Some(EditionSide::Right)
    } else if matched == right.len() && matched < left.len() {
        Some(EditionSide::Left)
    } else if matched == left.len() && matched == right.len() {
        resolution_order(left, right)
    } else {
        None
    };
    QuickDiff {
        visually_similar,
        complete,
        left_only: rows
            .iter()
            .filter(|r| r.change == PageChange::LeftOnly)
            .count(),
        right_only: rows
            .iter()
            .filter(|r| r.change == PageChange::RightOnly)
            .count(),
        changed: rows
            .iter()
            .filter(|r| r.change == PageChange::Changed)
            .count(),
        rows,
        reordered,
        exact,
        recommendation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(original: &str, visual: &str, side: u32) -> QuickImage {
        QuickImage {
            sha: original.into(),
            visual: Some(visual.into()),
            sample: None,
            width: Some(side),
            height: Some(side),
        }
    }

    #[test]
    fn complete_edition_precedes_resolution() {
        let a = page("cover-large", "cover", 2000);
        let b = page("cover-small", "cover", 1000);
        let extra = page("extra", "extra", 1000);
        let diff = compare(&[a], &[b, extra]);
        assert_eq!(diff.recommendation, Some(EditionSide::Right));
        assert_eq!(diff.right_only, 1);
        assert!(!diff.exact);
    }

    #[test]
    fn visually_similar_inserted_sequence_aligns_without_a_replacement_recommendation() {
        let image_page = |seed: u32, offset: u8| {
            let raw = image::RgbaImage::from_fn(16, 16, |x, y| {
                let gray = ((x * 97 + y * 53 + seed * (x + 17) * (y + 3)) % 210) as u8 + offset;
                image::Rgba([gray, gray, gray, 255])
            });
            let mut item = page(
                &format!("{seed}-{offset}"),
                &format!("{seed}-{offset}"),
                1280,
            );
            item.sample = VisualSample::from_preview(&raw, 1.0);
            item
        };
        let left = (1..=5).map(|n| image_page(n, 0)).collect::<Vec<_>>();
        let right = [8, 9, 2, 3, 4, 5].map(|n| image_page(n, 2));
        let diff = compare(&left, &right);
        assert_eq!(diff.visually_similar, 4);
        assert_eq!(diff.recommendation, None);
        assert!(!diff.exact);
        assert!(
            diff.rows
                .iter()
                .any(|r| r.left.as_ref().is_some_and(|p| p.number == 2)
                    && r.right.as_ref().is_some_and(|p| p.number == 3)
                    && r.change == PageChange::Changed)
        );
    }

    #[test]
    fn improves_resolution_only_when_all_pages_align() {
        let diff = compare(
            &[page("cover", "visual", 500)],
            &[page("large", "visual", 800)],
        );
        assert_eq!(diff.recommendation, Some(EditionSide::Right));
        assert_eq!(diff.rows[0].change, PageChange::Resolution);
        let diff = compare(&[page("a", "a", 500)], &[page("b", "b", 800)]);
        assert_eq!(diff.recommendation, None);
        assert_eq!(diff.rows[0].change, PageChange::Changed);
    }

    #[test]
    fn reordered_pages_and_exact_duplicate_are_distinct() {
        let a = page("a", "a", 500);
        let b = page("b", "b", 500);
        let identical = compare(&[a.clone(), b.clone()], &[a.clone(), b.clone()]);
        assert!(identical.exact);
        assert_eq!(identical.recommendation, None);
        let reordered = compare(&[a.clone(), b.clone()], &[b, a]);
        assert!(reordered.reordered);
        assert!(!reordered.exact);
        assert_eq!(reordered.recommendation, None);
    }
}
