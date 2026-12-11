use rosemary_core::{Catalog, Library};
use rusqlite::{Connection, params};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(args)
        .arg("--data-dir")
        .arg(dir)
        .output()
        .unwrap()
}
fn json(dir: &Path, args: &[&str]) -> Value {
    let output = run(dir, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
#[test]
fn cli_review_preview_requires_approval_and_persists_the_shared_result() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    let books = dir.path().join("books");
    let store = dir.path().join("store");
    fs::create_dir(&books).unwrap();
    fs::create_dir(&store).unwrap();
    let file = books.join("book.zip");
    fs::write(&file, b"a book").unwrap();
    let c = Catalog::open(data.join("catalog.sqlite")).unwrap();
    let db = Connection::open(data.join("catalog.sqlite")).unwrap();
    let stamp=Command::new("node").args(["-e","const s=require('fs').statSync(process.argv[1],{bigint:true});process.stdout.write([s.dev,s.ino,s.size,s.mtimeNs,s.ctimeNs].join(':'))","--"]).arg(&file).output().unwrap();
    let stamp = String::from_utf8(stamp.stdout).unwrap();
    db.execute_batch("INSERT INTO works(id,display_title) VALUES('w','보관 책');INSERT INTO editions(id,work_id) VALUES('e','w');").unwrap();
    db.execute("INSERT INTO files(id,edition_id,current_path,path_key,root_path,file_size,modified_ns,native_stamp,file_state) VALUES('f','e',?1,?1,?2,6,?3,?4,'available')",params![file.to_string_lossy(),books.to_string_lossy(),stamp.split(':').nth(3).unwrap(),stamp]).unwrap();
    assert_eq!(json(&data, &["review", "f", "keep"])["decision"], "keep");
    let backup = json(&data, &["backup"]);
    json(&data, &["storage", store.to_str().unwrap()]);
    let plan = json(&data, &["retention", "preview", "f"]);
    let id = plan["id"].as_str().unwrap();
    assert!(file.exists());
    assert!(!run(&data, &["retention", "apply", id]).status.success());
    assert!(file.exists());
    let result = json(&data, &["retention", "apply", id, "--approve"]);
    assert_eq!(result["completed"], 1);
    assert!(!file.exists());
    assert_eq!(
        result,
        serde_json::to_value(Library::new(c.clone()).retention_status(id).unwrap()).unwrap()
    );
    assert_eq!(
        c.detail("f").unwrap().path,
        result["items"][0]["targetPath"]
    );
    assert_eq!(json(&data, &["retention", "status", id]), result);
    assert_eq!(json(&data, &["list", "--review", "applied"])["total"], 1);
    assert!(!run(&data, &["review", "f", "delete"]).status.success());
    let recovery = json(
        &data,
        &[
            "recovery",
            "preview",
            backup["path"].as_str().unwrap(),
            books.to_str().unwrap(),
            store.to_str().unwrap(),
        ],
    );
    let recovery_id = recovery["id"].as_str().unwrap();
    assert_eq!(
        json(&data, &["recovery", "list", recovery_id])["items"][0]["status"],
        "verified"
    );
    assert!(
        !run(&data, &["recovery", "apply", recovery_id])
            .status
            .success()
    );
    let offered = json(
        &data,
        &[
            "recovery",
            "file",
            recovery_id,
            "f",
            result["items"][0]["targetPath"].as_str().unwrap(),
        ],
    );
    assert!(offered["selected"].is_null());
    json(
        &data,
        &[
            "recovery",
            "choose",
            recovery_id,
            "f",
            offered["candidates"][0]["id"].as_str().unwrap(),
        ],
    );
    assert_eq!(c.detail("f").unwrap().review_decision, "keep");
    let profiled = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["recovery", "apply", recovery_id, "--approve", "--data-dir"])
        .arg(&data)
        .env("ROSEMARY_RECOVERY_PROFILE", "1")
        .output()
        .unwrap();
    assert!(
        profiled.status.success(),
        "{}",
        String::from_utf8_lossy(&profiled.stderr)
    );
    let restored: Value = serde_json::from_slice(&profiled.stdout).unwrap();
    assert_eq!(restored["state"], "applied");
    let events: Vec<Value> = String::from_utf8_lossy(&profiled.stderr)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|v| v["kind"] == "recovery_profile")
        .collect();
    let complete = events
        .iter()
        .find(|e| e["stage"] == "complete")
        .expect("profiling must expose the real restore stages");
    assert_eq!(complete["verified"], 1);
    assert_eq!(complete["hashed"], 1);
    assert!(events.windows(2).all(
        |pair| pair[0]["elapsedMs"].as_f64().unwrap() <= pair[1]["elapsedMs"].as_f64().unwrap()
    ));
    assert_eq!(
        c.detail("f").unwrap().path,
        result["items"][0]["targetPath"]
    );
    assert_eq!(
        json(&data, &["recovery", "status", recovery_id]),
        serde_json::to_value(
            Library::new(c)
                .recovery_page(recovery_id, 0, 50, true)
                .unwrap()
        )
        .unwrap()
    );
}
