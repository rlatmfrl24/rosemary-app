use std::{fs, path::Path, process::Command};

pub fn stamp(path: &Path) -> String {
    let output=Command::new("node").args(["-e","const s=require('node:fs').lstatSync(process.argv[1],{bigint:true});process.stdout.write([s.dev,s.ino,s.size,s.mtimeNs,s.ctimeNs].join(':'))","--"]).arg(path).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

pub fn replace_preserving_size_and_mtime(path: &Path) {
    let before = fs::metadata(path).unwrap();
    let replacement = path.with_extension("replacement");
    fs::write(&replacement, vec![b'X'; before.len() as usize]).unwrap();
    fs::remove_file(path).unwrap();
    fs::rename(replacement, path).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(before.modified().unwrap()))
        .unwrap();
}
