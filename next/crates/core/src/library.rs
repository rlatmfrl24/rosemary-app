use crate::{Catalog, CatalogError, paths};
use rusqlite::OptionalExtension;
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}
impl From<rusqlite::Error> for LibraryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Catalog(error.into())
    }
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerSettings {
    pub path: String,
    pub exists: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerLaunch {
    pub file_id: String,
    pub process_id: u32,
}
pub struct Library {
    pub(crate) catalog: Catalog,
}
fn viewer_command(executable: &Path, archive: &Path) -> Command {
    let mut command = Command::new(executable);
    command
        .arg(archive)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(directory) = executable.parent() {
        command.current_dir(directory);
    }
    command
}
impl Library {
    pub fn new(catalog: Catalog) -> Self {
        Self { catalog }
    }
    pub fn viewer_settings(&self) -> Result<ViewerSettings, CatalogError> {
        let db = self.catalog.database.read()?;
        let configured: Option<String> = db
            .query_row(
                "SELECT value FROM app_settings WHERE key='viewer_path'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let path = configured.unwrap_or_else(|| {
            std::env::var_os("ProgramFiles")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("C:/Program Files"))
                .join("BandiView/BandiView.exe")
                .to_string_lossy()
                .into_owned()
        });
        Ok(ViewerSettings {
            exists: Path::new(&path).is_file(),
            path,
        })
    }
    pub fn set_viewer(&self, path: &Path) -> Result<ViewerSettings, CatalogError> {
        let _lock = crate::mutation::lock(&self.catalog.database)?;
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
        {
            return Err(CatalogError::InvalidInput(
                "반디뷰 실행 파일의 절대 경로를 선택해주세요.".into(),
            ));
        }
        paths::fingerprint(path)?;
        self.catalog.database.write()?.execute("INSERT INTO app_settings(key,value) VALUES('viewer_path',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[path.to_string_lossy().as_ref()])?;
        self.viewer_settings()
    }
    pub(crate) fn checked_entry(&self, file_id: &str) -> Result<crate::CatalogEntry, LibraryError> {
        let entry = self.catalog.detail(file_id)?;
        Self::validate_registered_entry(&entry)?;
        Ok(entry)
    }
    pub(crate) fn validate_registered_entry(
        entry: &crate::CatalogEntry,
    ) -> Result<(), LibraryError> {
        if entry.file_state != "available" {
            return Err(LibraryError::Invalid(
                "등록한 파일인지 확인할 수 없어 열지 않았습니다. 미확인 장서는 다시 가져오고, 충돌한 연결은 별도 확인이 필요합니다.".into(),
            ));
        }
        let root = entry
            .root_path
            .as_deref()
            .ok_or_else(|| LibraryError::Invalid("등록된 관리 경로가 없습니다.".into()))?;
        let path = Path::new(&entry.path);
        paths::checked_path(Path::new(root), path)?;
        let identity = paths::identity(path)?;
        if Some(identity.size) != entry.file_size
            || Some(identity.modified.as_str()) != entry.modified_ns.as_deref()
            || Some(identity.stamp.as_str()) != entry.native_stamp.as_deref()
        {
            return Err(LibraryError::Invalid(
                "등록 후 파일이 변경되었습니다. 기존 연결을 보존했으며 열지 않았습니다.".into(),
            ));
        }
        Ok(())
    }
    pub fn open_file(&self, file_id: &str) -> Result<ViewerLaunch, LibraryError> {
        let entry = self.checked_entry(file_id)?;
        let path = Path::new(&entry.path);
        self.launch_archive(path, file_id)
    }
    pub(crate) fn launch_archive(
        &self,
        path: &Path,
        file_id: &str,
    ) -> Result<ViewerLaunch, LibraryError> {
        let viewer = self.viewer_settings()?;
        if !viewer.exists {
            return Err(LibraryError::Invalid(
                "반디뷰 실행 파일을 찾지 못했습니다. 실행 파일을 선택해주세요.".into(),
            ));
        }
        let child = viewer_command(Path::new(&viewer.path), path).spawn()?;
        Ok(ViewerLaunch {
            file_id: file_id.into(),
            process_id: child.id(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn passes_archive_as_one_argument() {
        let archive = Path::new("C:/books/한글 공백 \"quoted\" & book.zip");
        let command = viewer_command(
            Path::new("C:/Program Files/BandiView/BandiView.exe"),
            archive,
        );
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![archive.as_os_str()]
        );
        assert_eq!(
            command.get_current_dir(),
            Some(Path::new("C:/Program Files/BandiView"))
        );
    }

    #[test]
    fn viewer_has_independent_standard_streams() {
        let output = viewer_command(&std::env::current_exe().unwrap(), Path::new("--help"))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(
            output.stdout.is_empty() && output.stderr.is_empty(),
            "external viewer must not retain the parent's pipes"
        );
    }
}
