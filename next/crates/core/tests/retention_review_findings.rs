use rosemary_core::{Catalog, Library, ReviewDecision};
use rusqlite::{Connection, params};
use std::fs;
use tempfile::tempdir;

#[test]
fn preview_reports_each_problem_without_blocking_healthy_selected_books() {
    let d = tempdir().unwrap();
    let c = Catalog::open(d.path().join("data/catalog.sqlite")).unwrap();
    fs::create_dir(d.path().join("books")).unwrap();
    fs::create_dir(d.path().join("store")).unwrap();
    let db = Connection::open(d.path().join("data/catalog.sqlite")).unwrap();
    for id in ["healthy", "missing", "collision"] {
        let p = d.path().join("books").join(format!("{id}.zip"));
        fs::write(&p, b"book").unwrap();
        let output=std::process::Command::new("node").args(["-e","const s=require('fs').statSync(process.argv[1],{bigint:true});process.stdout.write([s.dev,s.ino,s.size,s.mtimeNs,s.ctimeNs].join(':'))","--"]).arg(&p).output().unwrap();
        let stamp = String::from_utf8(output.stdout).unwrap();
        db.execute("INSERT INTO works(id,display_title) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO editions(id,work_id) VALUES(?1,?1)", [id])
            .unwrap();
        db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES(?1,?1,?2,?2,?3,4,?4,?5,'available')",params![id,p.to_string_lossy(),d.path().join("books").to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
    }
    let l = Library::new(c.clone());
    l.set_storage(&d.path().join("store")).unwrap();
    for id in ["healthy", "missing", "collision"] {
        l.save_review(id, &ReviewDecision::Keep).unwrap();
    }
    fs::remove_file(d.path().join("books/missing.zip")).unwrap();
    db.execute(
        "UPDATE files SET file_state='source_moved' WHERE id='missing'",
        [],
    )
    .unwrap();
    let target = d.path().join("store");
    fs::write(target.join("collision.zip"), b"existing").unwrap();
    let plan = l
        .prepare_retention(&["healthy".into(), "missing".into(), "collision".into()])
        .unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.issues.len(), 2);
    assert!(plan.issues.iter().any(|i| i.file_id == "missing"
        && i.title == "missing"
        && i.path.ends_with("missing.zip")));
    assert!(d.path().join("books/healthy.zip").exists());
    let result = l.apply_retention(&plan.id).unwrap();
    assert_eq!(result.completed, 1, "{:?}", result.items);
    assert_eq!(result.issues.len(), 2);
    assert!(d.path().join("books/collision.zip").exists());
    assert_eq!(fs::read(target.join("collision.zip")).unwrap(), b"existing");
    assert_eq!(c.detail("missing").unwrap().review_decision, "keep");
}
