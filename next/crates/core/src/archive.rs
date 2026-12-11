use crate::curation::*;
use crate::curation_index as index;
use crate::quick_diff::{self, PageChange, QuickDiff, QuickImage};
use crate::thumbnail_cache::CacheFile;
use crate::{CatalogError, Library, LibraryError, normalize, paths, transfer};
use image::{
    DynamicImage, ImageDecoder, ImageReader, Limits,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs::File,
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
};

#[derive(Clone)]
pub(crate) struct Page {
    pub name: String,
    pub sha: String,
}
pub(crate) struct Manifest {
    pub pages: Vec<Page>,
    pub sha: String,
    pub digest: String,
}
const ARCHIVE_BUFFER_SIZE: usize = 128 * 1024;

pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let a = normalize(a);
    let b = normalize(b);
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let mut na = &a[si..i];
            let mut nb = &b[sj..j];
            while na.len() > 1 && na[0] == b'0' {
                na = &na[1..];
            }
            while nb.len() > 1 && nb[0] == b'0' {
                nb = &nb[1..];
            }
            let c = na.len().cmp(&nb.len()).then(na.cmp(nb));
            if c != Ordering::Equal {
                return c;
            }
        } else {
            let c = a[i].cmp(&b[j]);
            if c != Ordering::Equal {
                return c;
            }
            i += 1;
            j += 1;
        }
    }
    a.len().cmp(&b.len())
}
fn page_digest(pages: &[Page]) -> String {
    let mut h = Sha256::new();
    for p in pages {
        h.update(p.sha.as_bytes());
    }
    format!("{:x}", h.finalize())
}
fn image_entries<R: Read + Seek>(zip: &zip::ZipArchive<R>) -> Option<Vec<(usize, String)>> {
    if zip.len() > 100_000 {
        return None;
    }
    let mut images: Vec<_> = zip
        .file_names()
        .enumerate()
        .filter_map(|(index, name)| {
            let name = name.ok()?;
            let mut parts = name.split(['/', '\\']);
            if parts.any(|part| part.starts_with('.') || part == "__MACOSX") {
                return None;
            }
            let ext = Path::new(name.as_ref())
                .extension()?
                .to_str()?
                .to_ascii_lowercase();
            ["jpg", "jpeg", "png", "webp", "gif"]
                .contains(&ext.as_str())
                .then(|| (index, name.into_owned()))
        })
        .collect();
    images.sort_unstable_by(|(_, a), (_, b)| natural(a, b).then(a.cmp(b)));
    Some(images)
}

fn read_page<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, index: usize) -> Option<Vec<u8>> {
    const MAX_PAGE: u64 = 12 * 1024 * 1024;
    let entry = zip.by_index(index).ok()?;
    if entry.is_dir() || entry.size() > MAX_PAGE || entry.compressed_size() > MAX_PAGE {
        return None;
    }
    let mut bytes = Vec::new();
    entry.take(MAX_PAGE + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_PAGE).then_some(bytes)
}

fn page_decoder(bytes: &[u8]) -> Option<impl ImageDecoder + '_> {
    const MAX_PIXELS_BYTES: u64 = 48 * 1024 * 1024;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_PIXELS_BYTES);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > MAX_PIXELS_BYTES {
        return None;
    }
    Some(decoder)
}

fn decode_page<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, index: usize) -> Option<DynamicImage> {
    DynamicImage::from_decoder(page_decoder(&read_page(zip, index)?)?).ok()
}

fn encode_preview(image: DynamicImage, width: u32, height: u32) -> Option<Vec<u8>> {
    let image = if image.width() > width || image.height() > height {
        image.thumbnail(width, height)
    } else {
        image
    };
    let mut result = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut result, CompressionType::Fast, FilterType::Adaptive);
    image.write_with_encoder(encoder).ok()?;
    Some(result)
}

fn thumbnail(file: &mut File) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(BufReader::with_capacity(ARCHIVE_BUFFER_SIZE, file)).ok()?;
    // Check a few early pages so corrupt covers cannot trigger a full-archive decode.
    image_entries(&zip)?
        .into_iter()
        .take(4)
        .find_map(|(index, _)| encode_preview(decode_page(&mut zip, index)?, 352, 480))
}

fn preview_samples(file: &mut File) -> Option<Vec<(u32, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(BufReader::with_capacity(ARCHIVE_BUFFER_SIZE, file)).ok()?;
    let images = image_entries(&zip)?;
    let interior = images.len().saturating_sub(1);
    let count = interior.min(3);
    Some(
        (1..=count)
            .filter_map(|slot| {
                let index = 1 + interior * slot / (count + 1);
                let image = decode_page(&mut zip, images[index].0)?;
                let pixels = if image.width() > 640 || image.height() > 880 {
                    image.thumbnail(640, 880)
                } else {
                    image
                };
                let png = encode_preview(DynamicImage::ImageRgba8(pixels.into_rgba8()), 640, 880)?;
                Some((index as u32 + 1, png))
            })
            .collect(),
    )
}

fn is_comparison_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| {
            ["jpg", "jpeg", "png", "webp", "gif", "avif"]
                .iter()
                .any(|ext| s.eq_ignore_ascii_case(ext))
        })
}

pub(crate) fn inspect(file: &mut File, expected: Option<u32>) -> Result<Manifest, LibraryError> {
    let mut pages = Vec::new();
    {
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0))?;
        let mut archive =
            zip::ZipArchive::new(BufReader::with_capacity(ARCHIVE_BUFFER_SIZE, &mut *file))
                .map_err(|e| invalid(e.to_string()))?;
        if archive.has_duplicate_names() {
            return Err(invalid("압축 파일 안에 중복된 항목명이 있습니다.").into());
        }
        if archive.is_empty() || archive.len() > 100_000 {
            return Err(invalid("압축 항목 개수가 올바르지 않습니다.").into());
        }
        let mut total = 0u64;
        let mut buffer = [0; ARCHIVE_BUFFER_SIZE];
        for n in 0..archive.len() {
            let mut entry = archive.by_index(n).map_err(|e| invalid(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            if entry.size() > 2 * 1024 * 1024 * 1024 {
                return Err(invalid("단일 압축 항목 크기가 제한을 넘었습니다.").into());
            }
            total = total
                .checked_add(entry.size())
                .ok_or_else(|| invalid("압축 크기 초과"))?;
            if total > 64 * 1024 * 1024 * 1024 {
                return Err(invalid("압축 해제 크기가 검증 제한을 넘었습니다.").into());
            }
            let name = entry
                .name()
                .map_err(|e| invalid(e.to_string()))?
                .into_owned();
            let image = is_comparison_image(&name);
            let mut hash = Sha256::new();
            loop {
                let n = entry.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                if image {
                    hash.update(&buffer[..n]);
                }
            }
            if image {
                pages.push(Page {
                    name,
                    sha: format!("{:x}", hash.finalize()),
                });
            }
        }
    }
    if pages.is_empty() {
        return Err(invalid("압축 파일에 이미지 페이지가 없습니다.").into());
    }
    if let Some(n) = expected
        && pages.len() != n as usize
    {
        return Err(invalid(format!(
            "원천 페이지 {n}장과 압축 이미지 {}장이 다릅니다.",
            pages.len()
        ))
        .into());
    }
    pages.sort_by(|a, b| natural(&a.name, &b.name).then(a.name.cmp(&b.name)));
    let digest = page_digest(&pages);
    let sha = transfer::hash(file)?;
    Ok(Manifest { pages, sha, digest })
}
pub(crate) fn store(
    tx: &Transaction<'_>,
    id: &str,
    stamp: &str,
    m: &Manifest,
) -> Result<(), CatalogError> {
    tx.execute("INSERT INTO file_manifests(file_id,stamp,archive_sha,digest,page_count) VALUES(?,?,?,?,?) ON CONFLICT(file_id) DO UPDATE SET stamp=excluded.stamp,archive_sha=excluded.archive_sha,digest=excluded.digest,page_count=excluded.page_count,verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",params![id,stamp,m.sha,m.digest,m.pages.len() as i64])?;
    tx.execute("DELETE FROM archive_pages WHERE file_id=?", [id])?;
    let mut insert = tx.prepare("INSERT INTO archive_pages VALUES(?,?,?,?)")?;
    for (n, p) in m.pages.iter().enumerate() {
        insert.execute(params![id, n as i64, p.name, p.sha])?;
    }
    Ok(())
}
fn cached(db: &Connection, id: &str, stamp: &str) -> Result<Option<Manifest>, CatalogError> {
    let row: Option<(String, String, i64)> = db
        .query_row(
            "SELECT archive_sha,digest,page_count FROM file_manifests WHERE file_id=? AND stamp=?",
            params![id, stamp],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((sha, digest, count)) = row else {
        return Ok(None);
    };
    let pages = db
        .prepare("SELECT name,sha256 FROM archive_pages WHERE file_id=? ORDER BY ordinal")?
        .query_map([id], |r| {
            Ok(Page {
                name: r.get(0)?,
                sha: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if pages.len() != count as usize || page_digest(&pages) != digest {
        return Ok(None);
    }
    Ok(Some(Manifest { pages, sha, digest }))
}
struct Checked {
    _dirs: transfer::Directories,
    file: File,
    stamp: String,
    path: String,
    edition: String,
}
fn check(l: &Library, id: &str) -> Result<Checked, LibraryError> {
    read_archive(l, id, true)
}

fn read_archive(l: &Library, id: &str, zip_required: bool) -> Result<Checked, LibraryError> {
    let e = l.checked_entry(id)?;
    let p = Path::new(&e.path);
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if zip_required && !["zip", "cbz"].contains(&ext.as_str()) {
        return Err(invalid("페이지 비교는 ZIP/CBZ를 지원합니다.").into());
    }
    let dirs = transfer::read_only_directories(
        p.parent().ok_or_else(|| invalid("파일 폴더가 없습니다."))?,
    )?;
    let file = transfer::locked_file(p, false)?;
    let stamp = paths::identity(p)?.stamp;
    if e.native_stamp.as_deref() != Some(&stamp) {
        return Err(invalid("검사 전에 파일이 변경되었습니다.").into());
    }
    let edition = l.catalog.database.read()?.query_row(
        "SELECT edition_id FROM files WHERE id=?",
        [id],
        |r| r.get(0),
    )?;
    Ok(Checked {
        _dirs: dirs,
        file,
        stamp,
        path: e.path,
        edition,
    })
}

fn webp_comparison_sample(bytes: &[u8], dimensions: (u32, u32)) -> Option<image::RgbaImage> {
    use libwebp_sys as webp;
    let mut config = std::mem::MaybeUninit::uninit();
    // libwebp initializes the ABI-specific config and writes into our fixed-size output buffer.
    unsafe {
        if !webp::WebPInitDecoderConfig(config.as_mut_ptr()) {
            return None;
        }
        let mut config = config.assume_init();
        let ok = webp::VP8StatusCode::VP8_STATUS_OK;
        if webp::WebPGetFeatures(bytes.as_ptr(), bytes.len(), &mut config.input) != ok
            || config.input.has_animation != 0
            || (config.input.width as u32, config.input.height as u32) != dimensions
        {
            return None;
        }
        let mut pixels = image::RgbaImage::new(64, 64);
        config.options.use_scaling = 1;
        config.options.scaled_width = 64;
        config.options.scaled_height = 64;
        config.output.colorspace = webp::WEBP_CSP_MODE::MODE_RGBA;
        config.output.is_external_memory = 1;
        config.output.u.RGBA = webp::WebPRGBABuffer {
            rgba: pixels.as_mut_ptr(),
            stride: 64 * 4,
            size: pixels.len(),
        };
        let status = webp::WebPDecode(bytes.as_ptr(), bytes.len(), &mut config);
        webp::WebPFreeDecBuffer(&mut config.output);
        (status == ok).then_some(pixels)
    }
}

fn quick_images(
    file: &mut File,
    manifest: &Manifest,
    raw_matches: Option<&[bool]>,
    verified_images: &BTreeMap<&str, &QuickImage>,
    webp_pair: bool,
    verify_matched_pages: bool,
) -> Result<(Vec<QuickImage>, bool), LibraryError> {
    let mut zip = zip::ZipArchive::new(BufReader::with_capacity(ARCHIVE_BUFFER_SIZE, file))
        .map_err(|error| invalid(error.to_string()))?;
    let complete = zip.file_names().all(|name| {
        name.is_ok_and(|name| name.ends_with(['/', '\\']) || is_comparison_image(&name))
    });
    let mut entries: BTreeMap<_, _> = image_entries(&zip)
        .ok_or_else(|| invalid("압축 파일의 이미지 목록을 확인할 수 없습니다."))?
        .into_iter()
        .map(|(index, name)| (name, index))
        .collect();
    let mut jobs = manifest.pages.iter().enumerate().map(|(ordinal, page)| {
        let verified = verified_images.get(page.sha.as_str()).copied();
        let bytes = entries
            .remove(&page.name)
            .filter(|_| verified.is_none())
            .and_then(|index| read_page(&mut zip, index));
        (
            page,
            bytes,
            raw_matches.is_some_and(|matched| matched[ordinal]),
            verified,
        )
    });
    let compare = |(page, bytes, byte_matched, verified): (
        &Page,
        Option<Vec<u8>>,
        bool,
        Option<&QuickImage>,
    )| {
        if let Some(image) = verified {
            return image.clone();
        }
        let mut visual = None;
        let mut sample = None;
        let dimensions = bytes.and_then(|bytes| {
            let decoder = page_decoder(&bytes)?;
            let (width, height) = decoder.dimensions();
            if byte_matched && !verify_matched_pages {
                return Some((width, height));
            }
            // Visually align pages only when the byte hashes cannot account for an entire edition.
            if raw_matches.is_none() && width.min(height) >= 64 {
                let aspect = u64::from(width) * 1024 / u64::from(height);
                let scaled = if webp_pair {
                    webp_comparison_sample(&bytes, (width, height))
                } else {
                    None
                };
                let preview = scaled.or_else(|| {
                    Some(
                        DynamicImage::from_decoder(decoder)
                            .ok()?
                            .resize_exact(64, 64, image::imageops::FilterType::Triangle)
                            .into_rgba8(),
                    )
                })?;
                sample = quick_diff::VisualSample::from_preview(
                    &preview,
                    f64::from(width) / f64::from(height),
                );
                visual = Some(format!("{aspect}:{:x}", Sha256::digest(preview.as_raw())));
            } else {
                DynamicImage::from_decoder(decoder).ok()?;
            }
            Some((width, height))
        });
        QuickImage {
            sha: page.sha.clone(),
            visual,
            sample,
            width: dimensions.map(|(width, _)| width),
            height: dimensions.map(|(_, height)| height),
        }
    };
    let pages = manifest.pages.len();
    let decodes = raw_matches.map_or(pages, |matched| {
        matched.iter().filter(|&&same| !same).count()
    });
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get().min(4));
    if decodes < workers || workers == 1 {
        return Ok((jobs.map(compare).collect(), complete));
    }
    let mut images = Vec::with_capacity(pages);
    // Advance the ZIP reader on one thread and keep only one batch of decoded pages in flight.
    for _ in 0..pages.div_ceil(workers) {
        let batch: Vec<_> = jobs.by_ref().take(workers).collect();
        std::thread::scope(|scope| {
            let tasks: Vec<_> = batch
                .into_iter()
                .map(|job| scope.spawn(move || compare(job)))
                .collect();
            for task in tasks {
                images.push(
                    task.join()
                        .map_err(|_| invalid("페이지 비교가 중단되었습니다."))?,
                );
            }
            Ok::<(), CatalogError>(())
        })?;
    }
    Ok((images, complete))
}

fn byte_matched_pages(left: &Manifest, right: &Manifest) -> Option<[Vec<bool>; 2]> {
    let hashes = |manifest: &Manifest| {
        manifest
            .pages
            .iter()
            .map(|page| QuickImage {
                sha: page.sha.clone(),
                visual: None,
                sample: None,
                width: None,
                height: None,
            })
            .collect::<Vec<_>>()
    };
    let diff = quick_diff::compare(&hashes(left), &hashes(right));
    if diff.changed != 0 || diff.reordered || (diff.left_only != 0 && diff.right_only != 0) {
        return None;
    }
    let mut matched = [
        vec![false; left.pages.len()],
        vec![false; right.pages.len()],
    ];
    for row in diff.rows {
        if let (PageChange::Unchanged, Some(left), Some(right)) = (row.change, row.left, row.right)
        {
            matched[0][left.number as usize - 1] = true;
            matched[1][right.number as usize - 1] = true;
        }
    }
    Some(matched)
}

fn compare_zip_pages(
    left: &mut File,
    left_manifest: &Manifest,
    right: &mut File,
    right_manifest: &Manifest,
    verify_matched_pages: bool,
) -> Result<QuickDiff, LibraryError> {
    if left_manifest.pages.len().max(right_manifest.pages.len()) > 5000 {
        return Err(invalid("페이지가 5,000장을 넘겨 화면에서 비교할 수 없습니다.").into());
    }
    let matched = byte_matched_pages(left_manifest, right_manifest);
    // Both editions must use the same resampler for comparable visual fingerprints.
    let webp_pair = left_manifest
        .pages
        .iter()
        .chain(&right_manifest.pages)
        .all(|page| {
            Path::new(&page.name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
        });
    let (left, left_complete) = quick_images(
        left,
        left_manifest,
        matched.as_ref().map(|matches| matches[0].as_slice()),
        &BTreeMap::new(),
        webp_pair,
        verify_matched_pages,
    )?;
    // inspect() already decompressed both archives and hashed every page. Identical
    // bytes have the same decoder outcome, dimensions and visual comparison key.
    let verified = if matched.is_none() || verify_matched_pages {
        left.iter()
            .map(|image| (image.sha.as_str(), image))
            .collect()
    } else {
        BTreeMap::new()
    };
    let (right, right_complete) = quick_images(
        right,
        right_manifest,
        matched.as_ref().map(|matches| matches[1].as_slice()),
        &verified,
        webp_pair,
        verify_matched_pages,
    )?;
    let mut diff = quick_diff::compare(&left, &right);
    diff.complete &= left_complete && right_complete;
    if verify_matched_pages {
        diff.complete &= !left.is_empty()
            && !right.is_empty()
            && left
                .iter()
                .chain(&right)
                .all(|page| page.width.is_some() && page.height.is_some());
    }
    if !diff.complete {
        diff.exact = false;
        diff.recommendation = None;
    }
    Ok(diff)
}

pub(crate) struct QuickFileComparison {
    pub diff: Option<QuickDiff>,
    pub identical_archive: bool,
    pub left_sha: String,
    pub right_sha: String,
}

impl Library {
    pub(crate) fn hash_registered_archive(
        &self,
        id: &str,
        stamp: &str,
        cached: Option<&str>,
    ) -> Result<String, LibraryError> {
        let mut archive = read_archive(self, id, false)?;
        let path = Path::new(&archive.path);
        if archive.stamp != stamp || !paths::is_archive(path) {
            return Err(invalid("등록된 압축 파일 정보를 다시 확인해주세요.").into());
        }
        let sha = match cached {
            Some(sha) => sha.to_owned(),
            None => transfer::hash(&mut archive.file)?,
        };
        if paths::identity(path)?.stamp != archive.stamp {
            return Err(invalid("해시 검사 중 파일이 변경되었습니다.").into());
        }
        Ok(sha)
    }

    pub(crate) fn quick_compare_archives(
        &self,
        left: &str,
        right: &str,
        verify_matched_pages: bool,
    ) -> Result<QuickFileComparison, LibraryError> {
        let mut a = read_archive(self, left, false)?;
        let mut b = read_archive(self, right, false)?;
        let zip = |path: &str| {
            Path::new(path).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("cbz")
            })
        };
        let (diff, left_sha, right_sha) = if zip(&a.path) && zip(&b.path) {
            let am = inspect(&mut a.file, None)?;
            let bm = inspect(&mut b.file, None)?;
            let diff =
                match compare_zip_pages(&mut a.file, &am, &mut b.file, &bm, verify_matched_pages) {
                    Ok(diff) => Some(diff),
                    // The verified archive hashes still prove equality when page comparison is unavailable.
                    Err(_) if am.sha == bm.sha => None,
                    Err(error) => return Err(error),
                };
            (diff, am.sha, bm.sha)
        } else {
            (
                None,
                transfer::hash(&mut a.file)?,
                transfer::hash(&mut b.file)?,
            )
        };
        if paths::identity(Path::new(&a.path))?.stamp != a.stamp
            || paths::identity(Path::new(&b.path))?.stamp != b.stamp
        {
            return Err(invalid("비교 중 파일이 변경되었습니다.").into());
        }
        Ok(QuickFileComparison {
            diff,
            identical_archive: left_sha == right_sha,
            left_sha,
            right_sha,
        })
    }

    pub fn quick_page_preview(
        &self,
        file_id: &str,
        number: u32,
    ) -> Result<Option<Vec<u8>>, LibraryError> {
        let mut entry = check(self, file_id)?;
        let manifest = {
            // The order is the comparison order, including pages the preview decoder cannot read.
            let mut zip = zip::ZipArchive::new(BufReader::with_capacity(
                ARCHIVE_BUFFER_SIZE,
                &mut entry.file,
            ))
            .map_err(|error| invalid(error.to_string()))?;
            let mut images = Vec::new();
            for (index, name) in zip.file_names().enumerate() {
                let name = name
                    .map_err(|error| invalid(error.to_string()))?
                    .into_owned();
                if is_comparison_image(&name) {
                    images.push((index, name));
                }
            }
            images.sort_unstable_by(|(_, a), (_, b)| natural(a, b).then(a.cmp(b)));
            number
                .checked_sub(1)
                .and_then(|n| images.get(n as usize))
                .and_then(|(index, _)| decode_page(&mut zip, *index))
                .and_then(|image| encode_preview(image, 800, 1100))
        };
        if paths::identity(Path::new(&entry.path))?.stamp != entry.stamp {
            return Err(invalid("미리보기 파일이 변경되었습니다.").into());
        }
        Ok(manifest)
    }

    pub(crate) fn archive_page_count(&self, file_id: &str) -> Result<Option<u32>, LibraryError> {
        let mut checked = check(self, file_id)?;
        let count = zip::ZipArchive::new(BufReader::with_capacity(
            ARCHIVE_BUFFER_SIZE,
            &mut checked.file,
        ))
        .ok()
        .and_then(|zip| image_entries(&zip))
        .and_then(|images| u32::try_from(images.len()).ok());
        if paths::identity(Path::new(&checked.path))?.stamp != checked.stamp {
            return Err(invalid("쪽수를 확인하는 중 파일이 변경되었습니다.").into());
        }
        Ok(count)
    }

    pub fn archive_thumbnail(&self, file_id: &str) -> Result<Option<Vec<u8>>, LibraryError> {
        let mut checked = check(self, file_id)?;
        let cache = CacheFile::open(&self.catalog.database, file_id, true);
        let cached = cache.as_ref().and_then(|file| file.read(&checked.stamp));
        let needs_write = cached.is_none();
        let image = cached.or_else(|| thumbnail(&mut checked.file));
        if paths::identity(Path::new(&checked.path))?.stamp != checked.stamp {
            return Err(invalid("미리보기를 만드는 중 파일이 변경되었습니다.").into());
        }
        if needs_write && let (Some(cache), Some(png)) = (cache, &image) {
            let _ = cache.write(&checked.stamp, png);
        }
        Ok(image)
    }

    pub fn archive_review_samples(
        &self,
        file_id: &str,
    ) -> Result<Vec<(u32, Vec<u8>)>, LibraryError> {
        let mut checked = check(self, file_id)?;
        let samples = preview_samples(&mut checked.file)
            .ok_or_else(|| invalid("압축 파일의 미리보기 페이지를 확인할 수 없습니다."))?;
        if paths::identity(Path::new(&checked.path))?.stamp != checked.stamp {
            return Err(invalid("미리보기를 만드는 중 파일이 변경되었습니다.").into());
        }
        Ok(samples)
    }

    pub fn compare_files(&self, left: &str, right: &str) -> Result<Relation, LibraryError> {
        if left == right {
            return Err(invalid("서로 다른 파일을 선택해주세요.").into());
        }
        let _lock = crate::mutation::lock(&self.catalog.database)?;
        let mut a = check(self, left)?;
        let mut b = check(self, right)?;
        if a.edition == b.edition {
            return Err(invalid("이미 같은 판본에 속한 파일입니다.").into());
        }
        let mut db = self.catalog.database.write()?;
        let ma = match cached(&db, left, &a.stamp)? {
            Some(m) => m,
            None => inspect(&mut a.file, None)?,
        };
        let mb = match cached(&db, right, &b.stamp)? {
            Some(m) => m,
            None => inspect(&mut b.file, None)?,
        };
        let shorter = ma.pages.len().min(mb.pages.len());
        let new_file: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE id IN (?1,?2) AND collection='new')",
            params![left, right],
            |r| r.get(0),
        )?;
        let visual = if new_file && shorter >= 4 && ma.digest != mb.digest {
            compare_zip_pages(&mut a.file, &ma, &mut b.file, &mb, false).ok()
        } else {
            None
        };
        if paths::identity(Path::new(&a.path))?.stamp != a.stamp
            || paths::identity(Path::new(&b.path))?.stamp != b.stamp
        {
            return Err(invalid("비교 중 파일이 변경되었습니다.").into());
        }
        let tx = db.transaction()?;
        store(&tx, left, &a.stamp, &ma)?;
        store(&tx, right, &b.stamp, &mb)?;
        index::bump(&tx)?;
        index::refresh(&tx)?;
        let ba = index::book(&tx, &a.edition)?;
        let bb = index::book(&tx, &b.edition)?;
        let mut p=infer(&ba,&bb).unwrap_or(Proposal{left:ba.id.clone(),right:bb.id.clone(),kind:RelationKind::Related,confidence:"hint".into(),reason:"동일 작품이라는 메타데이터 근거가 없습니다. 내용 비교 결과와 함께 직접 확인해주세요.".into(),proof:None});
        let persisted: Option<String> = tx
            .query_row(
                "SELECT left_edition FROM curation_relations WHERE id=? AND manual=1",
                [pair_key(&a.edition, &b.edition)],
                |r| r.get(0),
            )
            .optional()?;
        if persisted.is_some_and(|left| left != p.left) {
            std::mem::swap(&mut p.left, &mut p.right);
        }
        let flipped = p.left != ba.id;
        let (lm, rm) = if flipped { (&mb, &ma) } else { (&ma, &mb) };
        let lp = lm.pages.iter().map(|p| p.sha.clone()).collect::<Vec<_>>();
        let rp = rm.pages.iter().map(|p| p.sha.clone()).collect::<Vec<_>>();
        let comparison = page_comparison(&lp, &rp);
        let source = p.confidence == "source";
        let matching = infer(&ba, &bb).is_some();
        if comparison.same_content {
            p.kind = RelationKind::Duplicate;
            p.confidence = "content".into();
            p.reason="정렬한 모든 이미지 페이지의 내용 해시가 같습니다. 압축 형식/파일명 차이는 무시했습니다.".into();
        } else if rp.len() > lp.len() && subsequence(&lp, &rp) {
            p.kind = RelationKind::PagesAdded;
            p.confidence = if source { "content" } else { "hint" }.into();
            p.reason="이전 페이지가 순서를 유지한 채 모두 포함되고 새 페이지가 있습니다. 원천 개정 근거가 없으면 동일 작품 여부를 확인해주세요.".into();
        } else if let Some(diff) = visual.as_ref().filter(|diff| {
            let supported = diff.visually_similar
                + diff
                    .rows
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.change,
                            PageChange::Unchanged | PageChange::Reencoded | PageChange::Resolution
                        )
                    })
                    .count();
            supported >= 4 && supported * 2 >= shorter && diff.visually_similar > 0
        }) {
            p.kind = RelationKind::Revised;
            p.confidence = "hint".into();
            p.reason = format!(
                "페이지 순서와 그림을 대조해 유사한 {}쪽을 찾았습니다. 수록 범위와 각 판본의 고유 페이지를 확인해주세요.",
                diff.visually_similar
            );
        } else if source || (matching && comparison.unchanged > 0) {
            p.kind = RelationKind::Revised;
            p.confidence = if source { "content" } else { "hint" }.into();
            p.reason="페이지 파일 내용/개수/순서가 다릅니다. 공통 페이지 수와 변경 후보 수를 확인해주세요.".into();
        } else {
            p.confidence = "hint".into();
            p.reason =
                "같은 내용으로 확인된 페이지가 부족합니다. 서로 다른 작품/후속편일 수 있습니다."
                    .into();
        }
        p.proof = Some(if flipped {
            FileProof {
                left_file: right.into(),
                left_stamp: b.stamp.clone(),
                right_file: left.into(),
                right_stamp: a.stamp.clone(),
            }
        } else {
            FileProof {
                left_file: left.into(),
                left_stamp: a.stamp.clone(),
                right_file: right.into(),
                right_stamp: b.stamp.clone(),
            }
        });
        let id = pair_key(&a.edition, &b.edition);
        let map = BTreeMap::from([(ba.id.clone(), &ba), (bb.id.clone(), &bb)]);
        index::save_proposal(&tx, &id, &p, &map, Some(&comparison))?;
        tx.execute("UPDATE curation_relations SET comparison_json=?,proof_json=?,suggested_kind=?,confidence=?,reason=?,version=version+1 WHERE id=? AND (coalesce(comparison_json,'')<>? OR coalesce(proof_json,'')<>?)",params![serde_json::to_string(&comparison).map_err(CatalogError::from)?,serde_json::to_string(&p.proof).map_err(CatalogError::from)?,p.kind.code(),p.confidence,p.reason,id,serde_json::to_string(&comparison).map_err(CatalogError::from)?,serde_json::to_string(&p.proof).map_err(CatalogError::from)?])?;
        let result = crate::relationships::relation(&tx, &id)?;
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod thumbnail_tests {
    use super::*;
    use image::ImageFormat;
    use std::io::{Seek, Write};

    #[test]
    fn comparison_decodes_webp_at_sample_size_and_rejects_invalid_input() {
        let color = image::Rgba([34, 57, 120, 255]);
        let original = image::RgbaImage::from_pixel(240, 320, color);
        let mut encoded = Cursor::new(Vec::new());
        original.write_to(&mut encoded, ImageFormat::WebP).unwrap();
        let bytes = encoded.get_ref();
        let sample = webp_comparison_sample(bytes, (240, 320)).unwrap();
        assert_eq!(sample.dimensions(), (64, 64));
        assert!(sample.pixels().all(|pixel| *pixel == color));
        assert!(webp_comparison_sample(bytes, (240, 640)).is_none());
        assert!(webp_comparison_sample(&bytes[..bytes.len() / 2], (240, 320)).is_none());
    }

    #[test]
    fn uses_the_first_readable_page_in_natural_order() {
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for (name, red) in [
            ("10.png", 30),
            (".hidden.png", 40),
            ("2.png", 60),
            ("1.png", 0),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            if red == 0 {
                zip.write_all(b"corrupt PNG").unwrap();
            } else {
                let page = image::RgbImage::from_pixel(704, 960, image::Rgb([red, 0, 0]));
                let mut bytes = Cursor::new(Vec::new());
                page.write_to(&mut bytes, ImageFormat::Png).unwrap();
                zip.write_all(bytes.get_ref()).unwrap();
            }
        }
        let mut file = zip.finish().unwrap();
        file.rewind().unwrap();
        let pixels = image::load_from_memory(&thumbnail(&mut file).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(pixels.dimensions(), (352, 480));
        assert_eq!(pixels.get_pixel(0, 0).0, [60, 0, 0]);
    }

    #[test]
    fn samples_at_most_three_noncover_pages_in_natural_order() {
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for n in [10, 1, 8, 5, 3, 2, 6, 4, 7, 9] {
            zip.start_file(format!("{n}.png"), zip::write::SimpleFileOptions::default())
                .unwrap();
            let page = image::RgbImage::from_pixel(12, 18, image::Rgb([n, 0, 0]));
            let mut bytes = Cursor::new(Vec::new());
            page.write_to(&mut bytes, ImageFormat::Png).unwrap();
            zip.write_all(bytes.get_ref()).unwrap();
        }
        let mut file = zip.finish().unwrap();
        file.rewind().unwrap();
        let samples = preview_samples(&mut file).unwrap();
        assert_eq!(
            samples.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            [4, 6, 8]
        );
        for (page, png) in samples {
            let pixels = image::load_from_memory(&png).unwrap().to_rgb8();
            assert_eq!(u32::from(pixels.get_pixel(0, 0).0[0]), page);
        }
    }
}
