use rosemary_core::Catalog;
use std::process::Command;
use tempfile::tempdir;
#[test]
fn personal_cli_uses_the_shared_catalog_and_invalid_input_cannot_initialize() {
    let d = tempdir().unwrap();
    let c = Catalog::open(d.path().join("catalog.sqlite")).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rosemary"))
            .args(args)
            .args(["--data-dir", d.path().to_str().unwrap()])
            .output()
            .unwrap()
    };
    assert!(run(&["personal", "follow", "작가", "on"]).status.success());
    assert_eq!(
        c.followed_artists()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect::<Vec<_>>(),
        vec!["작가"]
    );
    let out = run(&["personal", "artists"]);
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        list,
        serde_json::to_value(c.followed_artists().unwrap()).unwrap()
    );
    assert!(run(&["personal", "follow", "작가", "off"]).status.success());
    assert!(c.followed_artists().unwrap().is_empty());
    let missing = d.path().join("missing");
    let result = Command::new(env!("CARGO_BIN_EXE_rosemary"))
        .args([
            "personal",
            "favorite",
            "a",
            "delete",
            "--data-dir",
            missing.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!missing.exists());
}
