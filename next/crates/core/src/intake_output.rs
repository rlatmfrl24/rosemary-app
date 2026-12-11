use crate::intake_catalog::is_zip;
use crate::intake_folder::{archive_paths, gallery_suffix};
use crate::intake_http::invalid;
use crate::{CatalogError, normalize, paths};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) fn reported_archive(task: &Value) -> Option<&Path> {
    let single_file = |key: &str| {
        task[key]
            .as_array()
            .filter(|files| files.len() == 1)
            .and_then(|files| files[0].as_str())
    };
    [
        task["archivePath"].as_str(),
        task["name_zip"].as_str(),
        single_file("filenames"),
        single_file("names"),
    ]
    .into_iter()
    .flatten()
    .map(Path::new)
    .find(|path| is_zip(path))
}

pub(super) struct DownloadArchives<'a> {
    pub root: &'a Path,
    pub downloader: &'a Path,
    pub paths: Option<Vec<PathBuf>>,
}

fn title_key(value: &str) -> String {
    normalize(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl DownloadArchives<'_> {
    pub fn find(
        &mut self,
        reported: Option<&Path>,
        gallery: &str,
        titles: &[&str],
    ) -> Result<PathBuf, CatalogError> {
        if let Some(raw) = reported {
            let path = self.downloader.join(raw);
            if paths::inside(self.root, &path) && path.try_exists()? {
                return Ok(path);
            }
        }
        let reported_name = reported
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .map(normalize);
        let title_keys: Vec<_> = titles
            .iter()
            .filter(|title| !title.trim().is_empty())
            .map(|title| title_key(title))
            .collect();
        let files = match &mut self.paths {
            Some(files) => files,
            None => self.paths.insert(archive_paths(self.root)?),
        };
        let mut matched = files.iter().filter(|path| {
            let name_matches = reported_name.as_ref().is_some_and(|expected| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| normalize(name) == *expected)
            });
            name_matches
                || path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .and_then(gallery_suffix)
                    .is_some_and(|(title, id)| {
                        id == gallery && title_keys.contains(&title_key(title))
                    })
        });
        let path = matched.next().ok_or_else(|| {
            invalid("다운로드 폴더에서 일치하는 ZIP/CBZ 압축 파일을 찾지 못했습니다.")
        })?;
        if matched.next().is_some() {
            return Err(invalid(
                "다운로드 폴더에 일치하는 압축 파일이 여러 개 있습니다. 파일을 직접 선택해주세요.",
            ));
        }
        Ok(path.clone())
    }
}
