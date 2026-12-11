use rosemary_core::{Catalog, Library};
use rusqlite::{Connection, params};
use std::{fs, path::Path, time::UNIX_EPOCH};
use tempfile::tempdir;

fn register(db_path: &Path, path: &Path, root: &Path) {
    let metadata = fs::metadata(path).unwrap();
    let modified = metadata
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        .to_string();
    let db = Connection::open(db_path).unwrap();
    db.execute_batch("INSERT INTO works(id,display_title) VALUES('w','title'); INSERT INTO editions(id,work_id) VALUES('e','w');").unwrap();
    db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,file_state) VALUES('f','e',?1,?1,?2,?3,?4,'available')",params![path.to_string_lossy(),root.to_string_lossy(),metadata.len() as i64,modified]).unwrap();
}
#[test]
fn rejects_unknown_or_changed_file() {
    let d = tempdir().unwrap();
    let path = d.path().join("book.zip");
    fs::write(&path, b"archive").unwrap();
    let catalog_path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&catalog_path).unwrap();
    register(&catalog_path, &path, d.path());
    let library = Library::new(c);
    assert!(library.open_file("unknown").is_err());
    fs::write(&path, b"replaced archive").unwrap();
    assert!(library.open_file("f").is_err());
}
#[test]
fn rejects_paths_outside_registered_roots() {
    let d = tempdir().unwrap();
    let root = d.path().join("books");
    fs::create_dir(&root).unwrap();
    let file = d.path().join("outside.zip");
    fs::write(&file, b"archive").unwrap();
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    register(&path, &file, &root);
    assert!(Library::new(c).open_file("f").is_err());
}
#[cfg(windows)]
#[test]
fn rejects_junction_outside_registered_root() {
    let d = tempdir().unwrap();
    let root = d.path().join("books");
    let outside = d.path().join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("book.zip"), b"archive").unwrap();
    let link = root.join("link");
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success()
    );
    let file = link.join("book.zip");
    let path = d.path().join("catalog.sqlite");
    let c = Catalog::open(&path).unwrap();
    register(&path, &file, &root);
    assert!(Library::new(c).open_file("f").is_err());
    fs::remove_dir(link).unwrap();
}
