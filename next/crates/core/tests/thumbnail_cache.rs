use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use rosemary_core::{Catalog, Intake, IntakeSettings, Library, ReadingQueueQuery};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
mod common;

fn archive(path: &Path, color: u8) {
    let picture = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 80, Rgb([color, 35, 50])));
    let mut png = Cursor::new(Vec::new());
    picture.write_to(&mut png, ImageFormat::Png).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    zip.start_file("1.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(png.get_ref()).unwrap();
    zip.finish().unwrap();
}

fn setup() -> (TempDir, Catalog, PathBuf, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path().join("catalog.sqlite")).unwrap();
    let new = dir.path().join("new");
    fs::create_dir(&new).unwrap();
    archive(&new.join("one.zip"), 20);
    archive(&new.join("two.zip"), 205);
    let intake = Intake::new(catalog.clone());
    intake
        .configure(IntakeSettings {
            download_root: dir.path().to_string_lossy().into_owned(),
            cursor_url: "https://e-hentai.org/g/100/aaaaaaaaaa/".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(intake.sync_review_folder(None).unwrap().registered, 2);
    let ids = catalog
        .reading_queue(&ReadingQueueQuery::default())
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.entry.file_id)
        .collect::<Vec<_>>();
    (dir, catalog, new, ids)
}

fn cache(dir: &Path, id: &str) -> PathBuf {
    dir.join("thumbnail-cache-v1")
        .join(format!("{:x}.preview", Sha256::digest(id.as_bytes())))
}

#[test]
fn cached_preview_survives_reopen_and_a_corrupt_entry_is_rebuilt() {
    let (dir, catalog, _new, ids) = setup();
    let l = Library::new(catalog);
    let original = l.archive_thumbnail(&ids[0]).unwrap().unwrap();
    let path = cache(dir.path(), &ids[0]);
    let stored = fs::read(&path).unwrap();
    let stamp = common::stamp(&path);
    let opened = Library::new(Catalog::open_existing(dir.path().join("catalog.sqlite")).unwrap());
    assert_eq!(
        opened.archive_thumbnail(&ids[0]).unwrap(),
        Some(original.clone())
    );
    assert_eq!(common::stamp(&path), stamp);

    let mut damaged = stored.clone();
    *damaged.last_mut().unwrap() ^= 0xff;
    fs::write(&path, damaged).unwrap();
    assert_eq!(opened.archive_thumbnail(&ids[0]).unwrap(), Some(original));
    assert_eq!(fs::read(path).unwrap(), stored);
}

#[test]
fn changed_archive_is_checked_and_only_the_reconnected_preview_is_rebuilt() {
    let (dir, catalog, new, ids) = setup();
    let l = Library::new(catalog.clone());
    let preview = l.archive_thumbnail(&ids[0]).unwrap().unwrap();
    l.archive_thumbnail(&ids[1]).unwrap().unwrap();
    let old_cache = cache(dir.path(), &ids[0]);
    let other_cache = cache(dir.path(), &ids[1]);
    let old_stamp = common::stamp(&old_cache);
    let untouched_stamp = common::stamp(&other_cache);
    let backup = l.create_backup().unwrap();
    let original = PathBuf::from(catalog.detail(&ids[0]).unwrap().path);
    let recovered = new.join("recovered");
    fs::create_dir(&recovered).unwrap();
    let moved = recovered.join(original.file_name().unwrap());
    fs::copy(&original, &moved).unwrap();
    common::replace_preserving_size_and_mtime(&original);
    assert!(l.archive_thumbnail(&ids[0]).is_err());
    assert_eq!(common::stamp(&old_cache), old_stamp);

    let recovery = l
        .prepare_recovery(Path::new(&backup.path), std::slice::from_ref(&new))
        .unwrap();
    let page = l.recovery_page(&recovery.id, 0, 50, false).unwrap();
    let record = page.items.iter().find(|r| r.file_id == ids[0]).unwrap();
    let actual = moved.canonicalize().unwrap();
    let choice = record
        .candidates
        .iter()
        .find(|candidate| Path::new(&candidate.path) == actual)
        .unwrap();
    l.choose_recovery_candidate(&recovery.id, &ids[0], Some(&choice.id))
        .unwrap();
    assert_eq!(l.apply_recovery(&recovery.id).unwrap().state, "applied");
    assert_eq!(Path::new(&catalog.detail(&ids[0]).unwrap().path), actual);
    assert_eq!(l.archive_thumbnail(&ids[0]).unwrap(), Some(preview));
    assert_ne!(common::stamp(&old_cache), old_stamp);
    l.archive_thumbnail(&ids[1]).unwrap().unwrap();
    assert_eq!(common::stamp(&other_cache), untouched_stamp);
}

#[cfg(windows)]
#[test]
fn permanent_deletion_also_removes_the_saved_preview() {
    let (dir, catalog, _new, ids) = setup();
    let l = Library::new(catalog);
    l.archive_thumbnail(&ids[0]).unwrap().unwrap();
    let path = cache(dir.path(), &ids[0]);
    assert!(path.exists());
    let confirmation = l.prepare_new_archive_deletion(&ids[0]).unwrap();
    l.delete_new_archive(&ids[0], &confirmation.fingerprint)
        .unwrap();
    assert!(!path.exists());
    assert!(l.archive_thumbnail(&ids[0]).is_err());
}
