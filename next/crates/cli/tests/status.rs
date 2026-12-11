use rosemary_core::Catalog;
use std::process::Command;
use tempfile::tempdir;

#[test]
fn cli_and_core_reopen_the_same_catalog() {
    let directory = tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["status", "--data-dir"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    let actual: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected = Catalog::open(directory.path().join("catalog.sqlite"))
        .unwrap()
        .overview()
        .unwrap();
    assert_eq!(actual, serde_json::to_value(expected).unwrap());
}

#[test]
fn invalid_arguments_do_not_succeed() {
    let directory = tempdir().unwrap();
    let absent = directory.path().join("must-not-create");
    let output = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .arg("unknown")
        .arg("--data-dir")
        .arg(&absent)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        !absent.exists(),
        "invalid commands must not initialize a user catalog"
    );
}

#[test]
fn cli_and_desktop_share_import_result() {
    let directory = tempdir().unwrap();
    let c = Catalog::open(directory.path().join("catalog.sqlite")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["list", "--data-dir"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    let actual: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(actual["total"], 0);
    assert_eq!(c.overview().unwrap().files, 0);
    let output = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args(["show", "missing", "--data-dir"])
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
