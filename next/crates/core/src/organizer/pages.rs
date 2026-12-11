use super::*;
use image::{
    DynamicImage, EncodableLayout, ImageDecoder, ImageReader, Limits, imageops::FilterType,
};
use sha2::{Digest, Sha256};
use std::io::{BufReader, Cursor, Read};
use zip::ZipArchive;

type Zip = ZipArchive<BufReader<std::fs::File>>;
type Verdict = std::result::Result<(bool, Reason, String), String>;
type Pair = (usize, usize);

pub(super) fn compare_groups(
    dir: &Path,
    books: &[Book],
    pairs: BTreeSet<Pair>,
) -> Result<BTreeMap<Pair, Verdict>> {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    let mut units = crate::curation_index::Union::new(
        pairs
            .iter()
            .flat_map(|&(a, b)| [books[a].id.clone(), books[b].id.clone()]),
    );
    for &(a, b) in &pairs {
        units.join(&books[a].id, &books[b].id);
    }
    let total = pairs.len();
    let mut buckets = BTreeMap::<String, Vec<Pair>>::new();
    for (a, b) in pairs {
        buckets
            .entry(units.root(&books[a].id))
            .or_default()
            .push((a, b));
    }
    let mut groups: Vec<_> = buckets.into_values().collect();
    groups.sort_by_key(|g| {
        g.iter()
            .map(|&(a, b)| i128::from(books[a].size) + i128::from(books[b].size))
            .sum::<i128>()
    });
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get().clamp(1, 6))
        .min(groups.len());
    let queue = Mutex::new(groups);
    let count = AtomicUsize::new(0);
    let path = dir.join("runs.sqlite");
    let init = Connection::open(&path)?;
    init.execute_batch("CREATE TABLE IF NOT EXISTS comparisons_v2(a TEXT,b TEXT,languages TEXT,verdict TEXT,PRIMARY KEY(a,b,languages))")?;
    drop(init);
    report("개정판 대조", 0, total);
    std::thread::scope(|scope| -> Result<_> {
        let mut handles = vec![];
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Result<_> {
                let db = Connection::open(&path)?;
                db.busy_timeout(std::time::Duration::from_secs(30))?;
                let mut cache = Cache::new(Some(&db));
                let mut results = Vec::new();
                loop {
                    let group = queue
                        .lock()
                        .map_err(|_| invalid("검사 작업 큐 오류"))?
                        .pop();
                    let Some(group) = group else { break };
                    for (a, b) in group {
                        let verdict = cache.cached_verdict(&db, &books[a], &books[b])?;
                        results.push(((a, b), verdict));
                        report(
                            "개정판 대조",
                            count.fetch_add(1, Ordering::Relaxed) + 1,
                            total,
                        );
                    }
                }
                Ok(results)
            }));
        }
        let mut all = BTreeMap::new();
        for h in handles {
            all.extend(
                h.join()
                    .map_err(|_| invalid("페이지 검사 스레드가 종료되었습니다."))??,
            );
        }
        Ok(all)
    })
}
#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    idx: usize,
    name: String,
    crc: u32,
    size: u64,
}
#[derive(Clone, Serialize, Deserialize)]
struct Directory {
    images: Vec<Entry>,
    extras: Vec<Entry>,
}
#[derive(Clone)]
struct Pixels {
    w: u32,
    h: u32,
    digest: [u8; 32],
    sample: Vec<u8>,
    profile: Vec<u8>,
    wide: bool,
}
struct Opened<'a> {
    book: &'a Book,
    _g: crate::transfer::Directories,
    zip: Zip,
    dir: Directory,
}
pub(super) struct Cache<'a> {
    db: Option<&'a Connection>,
    directories: BTreeMap<String, Directory>,
    sha: BTreeMap<(String, usize), [u8; 32]>,
    pixels: BTreeMap<(String, usize), Pixels>,
    dimensions: BTreeMap<(String, usize), (u32, u32)>,
}
impl<'a> Cache<'a> {
    fn cached_verdict(&mut self, db: &Connection, left: &Book, right: &Book) -> Result<Verdict> {
        if let Err(error) = inventory::open(left).and_then(|_| inventory::open(right)) {
            return Ok(Err(error.to_string()));
        }
        let languages = json(&(&left.language, &right.language))?;
        let saved: Option<String> = db
            .query_row(
                "SELECT verdict FROM comparisons_v2 WHERE a=? AND b=? AND languages=?",
                params![left.stamp, right.stamp, languages],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(saved) = saved {
            return decode(&saved);
        }
        let checked = self.compare(left, right).map_err(|error| error.to_string());
        let cacheable = match &checked {
            Ok(_) => true,
            Err(message) => {
                (message.starts_with("기존 ") && message.ends_with("순서를 확인할 수 없습니다."))
                    || ["부록 ", "개선된 페이지", "페이지마다 "]
                        .iter()
                        .any(|prefix| message.starts_with(prefix))
            }
        };
        if cacheable {
            db.execute(
                "INSERT OR REPLACE INTO comparisons_v2 VALUES(?,?,?,?)",
                params![left.stamp, right.stamp, languages, json(&checked)?],
            )?;
        }
        Ok(checked)
    }

    pub fn new(db: Option<&'a Connection>) -> Self {
        Self {
            db,
            directories: BTreeMap::new(),
            sha: BTreeMap::new(),
            pixels: BTreeMap::new(),
            dimensions: BTreeMap::new(),
        }
    }
    fn open<'b>(&mut self, b: &'b Book) -> Result<Opened<'b>> {
        let (_g, file) = inventory::open(b)?;
        let mut zip = ZipArchive::new(BufReader::with_capacity(131072, file)).map_err(invalid)?;
        if zip.has_duplicate_names() {
            return Err(invalid(
                "중복된 ZIP 항목명이 있어 모든 원화를 대조할 수 없습니다.",
            ));
        }
        let dir = if let Some(d) = self.directories.get(&b.stamp) {
            d.clone()
        } else {
            let data: Option<String> = if let Some(db) = self.db {
                db.query_row(
                    "SELECT data FROM page_cache WHERE stamp=?",
                    [&b.stamp],
                    |r| r.get(0),
                )
                .optional()?
            } else {
                None
            };
            let d = if let Some(s) = data {
                decode(&s)?
            } else {
                if zip.len() > 100000 {
                    return Err(invalid("압축 항목 수가 검증 범위를 넘었습니다."));
                }
                let mut images = vec![];
                let mut extras = vec![];
                let mut names = BTreeSet::new();
                for i in 0..zip.len() {
                    let e = zip.by_index(i).map_err(invalid)?;
                    if e.is_dir() {
                        continue;
                    }
                    let name = e.name().map_err(invalid)?.into_owned();
                    if !names.insert(name.clone()) {
                        return Err(invalid("같은 이름의 압축 항목이 여러 개입니다."));
                    }
                    let entry = Entry {
                        idx: i,
                        name: name.clone(),
                        size: e.size(),
                        crc: e.crc32(),
                    };
                    let ext = Path::new(&name)
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if [
                        "jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "tif", "tiff", "jxl",
                    ]
                    .contains(&ext.as_str())
                    {
                        images.push(entry)
                    } else {
                        extras.push(entry)
                    }
                }
                images.sort_by(|a, b| {
                    crate::archive::natural(&a.name, &b.name).then(a.name.cmp(&b.name))
                });
                extras.sort_by(|a, b| a.name.cmp(&b.name));
                if images.is_empty() {
                    return Err(invalid("비교할 이미지 페이지가 없습니다."));
                }
                let d = Directory { images, extras };
                if let Some(db) = self.db {
                    db.execute(
                        "INSERT OR REPLACE INTO page_cache VALUES(?,?)",
                        params![b.stamp, json(&d)?],
                    )?;
                }
                d
            };
            self.directories.insert(b.stamp.clone(), d.clone());
            d
        };
        Ok(Opened {
            book: b,
            _g,
            zip,
            dir,
        })
    }
    fn sha(&mut self, z: &mut Opened<'_>, e: &Entry) -> Result<[u8; 32]> {
        let key = (z.book.stamp.clone(), e.idx);
        if let Some(s) = self.sha.get(&key) {
            return Ok(*s);
        }
        let bytes = data(z, e)?;
        let h = Sha256::digest(&bytes).into();
        self.sha.insert(key, h);
        Ok(h)
    }
    fn dimensions(&mut self, z: &mut Opened<'_>, e: &Entry) -> Result<(u32, u32)> {
        let key = (z.book.stamp.clone(), e.idx);
        if let Some(&size) = self.dimensions.get(&key) {
            return Ok(size);
        }
        let mut prefix = Vec::new();
        z.zip
            .by_index(e.idx)
            .map_err(invalid)?
            .take(65536)
            .read_to_end(&mut prefix)?;
        let dimensions = |bytes: Vec<u8>| -> Result<_> {
            ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()?
                .into_dimensions()
                .map_err(invalid)
        };
        let size = dimensions(prefix).or_else(|_| dimensions(data(z, e)?))?;
        self.dimensions.insert(key, size);
        Ok(size)
    }
    fn pixels(&mut self, z: &mut Opened<'_>, e: &Entry) -> Result<Pixels> {
        let key = (z.book.stamp.clone(), e.idx);
        if let Some(p) = self.pixels.get(&key) {
            return Ok(p.clone());
        }
        let (img, profile) = decode_image(z, e)?;
        let w = img.width();
        let h = img.height();
        let wide = img.color().bits_per_pixel() > 8 * u16::from(img.color().channel_count());
        // A u32 box sum overflows on large bright 16-bit scans. Use the
        // floating-point resampler for their coarse filter only.
        let sample = if wide {
            img.resize_exact(8, 8, FilterType::Triangle)
        } else {
            img.thumbnail_exact(8, 8)
        }
        .into_rgb8()
        .into_raw();
        let p = Pixels {
            w,
            h,
            profile,
            digest: pixel_digest(img, wide),
            wide,
            sample,
        };
        self.pixels.insert(key, p.clone());
        Ok(p)
    }
    fn match_page<'b>(
        &mut self,
        a: &mut Opened<'b>,
        x: &Entry,
        b: &mut Opened<'b>,
        y: &Entry,
    ) -> Result<Option<(bool, i8)>> {
        if x.size == y.size && x.crc == y.crc && self.sha(a, x)? == self.sha(b, y)? {
            return Ok(Some((true, 0)));
        }
        let (aw, ah) = self.dimensions(a, x)?;
        let (bw, bh) = self.dimensions(b, y)?;
        let plausible = |w, h| {
            (i64::from(aw) * i64::from(h) - i64::from(ah) * i64::from(w)).unsigned_abs()
                <= u64::from(aw.max(ah).max(w).max(h))
        };
        // Orientation may exchange axes, so reject only if neither aspect ratio can align.
        if !plausible(bw, bh) && !plausible(bh, bw) {
            return Ok(None);
        }
        let u = self.pixels(a, x)?;
        let v = self.pixels(b, y)?;
        if u.profile != v.profile || u.wide != v.wide {
            return Ok(None);
        }
        if (u.w, u.h) == (v.w, v.h) {
            return Ok((u.digest == v.digest).then_some((false, 0)));
        }
        let (larger, entry, low, sign) = if u.w >= v.w && u.h >= v.h {
            (a, x, &v, -1)
        } else if v.w >= u.w && v.h >= u.h {
            (b, y, &u, 1)
        } else {
            return Ok(None);
        };
        if (i64::from(u.w) * i64::from(v.h) - i64::from(u.h) * i64::from(v.w)).unsigned_abs()
            > u64::from(u.w.max(u.h).max(v.w).max(v.h))
        {
            return Ok(None);
        }
        if u.sample
            .iter()
            .zip(&v.sample)
            .map(|(a, b)| usize::from(a.abs_diff(*b)))
            .sum::<usize>()
            > u.sample.len() * 12
        {
            return Ok(None);
        }
        let (image, _) = decode_image(larger, entry)?;
        for filter in [FilterType::Triangle, FilterType::Nearest] {
            let sha = pixel_digest(image.resize_exact(low.w, low.h, filter), low.wide);
            if sha == low.digest {
                return Ok(Some((false, sign)));
            }
        }
        Ok(None)
    }
    pub fn compare(&mut self, left: &Book, right: &Book) -> Result<(bool, Reason, String)> {
        // A decoder failure belongs to this archive pair. Other pairs can
        // complete, and the same fail-closed rule applies before deletion.
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.compare_pages(left, right)
        }))
        .map_err(|_| invalid("이미지 디코더 오류로 이 두 파일의 대조를 보류했습니다."))?
    }
    fn compare_pages(&mut self, left: &Book, right: &Book) -> Result<(bool, Reason, String)> {
        if !left.language.is_empty()
            && !right.language.is_empty()
            && crate::normalize(&left.language) != crate::normalize(&right.language)
        {
            return Err(invalid("판본의 언어가 다릅니다."));
        }
        let mut a = self.open(left)?;
        let mut b = self.open(right)?;
        let (a, b, flipped) = if a.dir.images.len() <= b.dir.images.len() {
            (&mut a, &mut b, false)
        } else {
            (&mut b, &mut a, true)
        };
        if a.dir.extras.len() != b.dir.extras.len() {
            return Err(invalid("부록 구성이 다릅니다."));
        }
        for (x, y) in a.dir.extras.clone().iter().zip(b.dir.extras.clone().iter()) {
            if x.name != y.name
                || x.size != y.size
                || x.crc != y.crc
                || self.sha(a, x)? != self.sha(b, y)?
            {
                return Err(invalid("부록 내용이 다릅니다."));
            }
        }
        let (small, large) = (a.dir.images.clone(), b.dir.images.clone());
        // A full ordered sequence of identical page bytes avoids speculative image decodes.
        // CRC/size only select candidates. The uncompressed SHA-256 proves every match.
        let mut raw_positions = Vec::with_capacity(small.len());
        let mut next = 0;
        for (i, x) in small.iter().enumerate() {
            let end = large.len() - (small.len() - i) + 1;
            let mut chosen = None;
            for (j, y) in large.iter().enumerate().take(end).skip(next) {
                if (x.crc, x.size) == (y.crc, y.size) && self.sha(a, x)? == self.sha(b, y)? {
                    chosen = Some(j);
                    break;
                }
            }
            let Some(j) = chosen else { break };
            raw_positions.push(j);
            next = j + 1;
        }
        let raw_sequence = raw_positions.len() == small.len();
        let mut cursor = 0;
        let mut all_raw = true;
        let mut lower = false;
        let mut higher = false;
        let mut matched = BTreeSet::new();
        let mut resolution = None;
        for (i, x) in small.iter().enumerate() {
            if raw_sequence {
                matched.insert(raw_positions[i]);
                continue;
            }
            let end = large.len() - (small.len() - i) + 1;
            let mut found = false;
            // Raw equality over the full shorter sequence is definitive even with different ZIP packaging.
            for (j, y) in large.iter().enumerate().take(end).skip(cursor) {
                if let Some((raw, sign)) = self.match_page(a, x, b, y)? {
                    all_raw &= raw;
                    lower |= sign < 0;
                    higher |= sign > 0;
                    if sign != 0 && resolution.is_none() {
                        let x = self.pixels(a, x)?;
                        let y = self.pixels(b, y)?;
                        let (s, t) = if sign < 0 { (y, x) } else { (x, y) };
                        resolution = Some(format!("{}쪽 {}×{} → {}×{}", i + 1, s.w, s.h, t.w, t.h));
                    }
                    cursor = j + 1;
                    matched.insert(j);
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(invalid(format!(
                    "기존 {}쪽의 동일 내용 또는 순서를 확인할 수 없습니다.",
                    i + 1
                )));
            }
        }
        if large.len() > small.len() {
            for (j, e) in large.iter().enumerate() {
                if !matched.contains(&j) {
                    decode_image(b, e)?;
                }
            }
            return Ok((
                flipped,
                Reason::Pages,
                format!(
                    "{}쪽 전체를 같은 순서로 포함 · {}쪽으로 증가",
                    small.len(),
                    large.len()
                ),
            ));
        }
        if lower != higher {
            return Ok((
                if flipped { higher } else { lower },
                Reason::Resolution,
                format!(
                    "{}쪽 내용과 순서 일치 · {}",
                    small.len(),
                    resolution.unwrap_or_default()
                ),
            ));
        }
        if all_raw && a.dir.extras.is_empty() && left.size != right.size {
            return Ok((
                left.size < right.size,
                Reason::Repacked,
                format!(
                    "{}쪽 바이트·순서 일치 · 부록 없음 · {} → {}바이트",
                    small.len(),
                    left.size.max(right.size),
                    left.size.min(right.size)
                ),
            ));
        }
        Err(invalid(if lower {
            "페이지마다 해상도 우위가 다릅니다."
        } else {
            "개선된 페이지 또는 더 작은 동일 콘텐츠 압축이 없습니다."
        }))
    }
}
fn data(z: &mut Opened<'_>, e: &Entry) -> Result<Vec<u8>> {
    const LIMIT: u64 = 128 * 1024 * 1024;
    let mut entry = z.zip.by_index(e.idx).map_err(invalid)?;
    if entry.size() != e.size || e.size > LIMIT {
        return Err(invalid("페이지 크기를 안전하게 검증할 수 없습니다."));
    }
    let mut bytes = Vec::with_capacity(e.size as usize);
    entry.by_ref().take(e.size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != e.size {
        return Err(invalid("압축 페이지 크기가 변경되었습니다."));
    }
    Ok(bytes)
}
fn pixel_digest(img: DynamicImage, wide: bool) -> [u8; 32] {
    if wide {
        Sha256::digest(img.into_rgba16().as_raw().as_slice().as_bytes()).into()
    } else {
        Sha256::digest(img.into_rgba8().as_raw()).into()
    }
}
fn decode_image(z: &mut Opened<'_>, e: &Entry) -> Result<(DynamicImage, Vec<u8>)> {
    let bytes = data(z, e)?;
    let static_image = match image::guess_format(&bytes).map_err(invalid)? {
        image::ImageFormat::Png => !image::codecs::png::PngDecoder::new(Cursor::new(&bytes))
            .map_err(invalid)?
            .is_apng()
            .map_err(invalid)?,
        image::ImageFormat::WebP => !image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes))
            .map_err(invalid)?
            .has_animation(),
        image::ImageFormat::Jpeg => {
            bytes.ends_with(&[0xff, 0xd9])
                && !bytes
                    .windows(4)
                    .any(|w| w == b"MPF\0" || w == [0xff, 0xd9, 0xff, 0xd8])
        }
        _ => false,
    };
    if !static_image {
        return Err(invalid(
            "단일 정지 이미지로 확인할 수 없어 페이지 바이트 일치만 인정합니다.",
        ));
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(18000);
    limits.max_image_height = Some(18000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut dec = reader.into_decoder().map_err(invalid)?;
    if dec.total_bytes() > 256 * 1024 * 1024 {
        return Err(invalid("이미지 크기가 비교 범위를 넘었습니다."));
    }
    let profile = dec.icc_profile().map_err(invalid)?.unwrap_or_default();
    let orientation = dec.orientation().map_err(invalid)?;
    let mut img = DynamicImage::from_decoder(dec).map_err(invalid)?;
    img.apply_orientation(orientation);
    Ok((img, profile))
}
