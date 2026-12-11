use crate::CatalogError;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) fn key(path: &Path) -> String {
    let value = path.to_string_lossy();
    if cfg!(windows) {
        value
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .to_lowercase()
    } else {
        value.into_owned()
    }
}
pub(crate) fn inside(root: &Path, file: &Path) -> bool {
    if !root.is_absolute()
        || !file.is_absolute()
        || file
            .components()
            .any(|x| matches!(x, std::path::Component::ParentDir))
    {
        return false;
    }
    let separator = if cfg!(windows) { '\\' } else { '/' };
    key(file).starts_with(&format!(
        "{}{separator}",
        key(root).trim_end_matches(separator)
    ))
}
pub(crate) fn is_archive(path: &Path) -> bool {
    if crate::archive_trash::is_quarantine_path(path) {
        return false;
    }
    path.extension().is_some_and(|extension| {
        ["zip", "rar", "7z", "cbz", "cbr", "cb7"]
            .iter()
            .any(|kind| extension.eq_ignore_ascii_case(kind))
    })
}
pub(crate) fn fingerprint(path: &Path) -> Result<(i64, String), CatalogError> {
    let identity = identity(path)?;
    Ok((identity.size, identity.modified))
}

pub(crate) struct FileIdentity {
    pub stamp: String,
    pub size: i64,
    pub modified: String,
}

pub(crate) fn identity(path: &Path) -> Result<FileIdentity, CatalogError> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_type().is_symlink() {
        return Err(CatalogError::InvalidInput(
            "일반 파일만 열 수 있습니다.".into(),
        ));
    }
    native_identity(path, &m)
}

#[cfg(windows)]
fn native_identity(path: &Path, _metadata: &fs::Metadata) -> Result<FileIdentity, CatalogError> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    };
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(7)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    handle_identity(&file)
}

#[cfg(windows)]
pub(crate) fn handle_identity(file: &fs::File) -> Result<FileIdentity, CatalogError> {
    use std::{
        mem::{MaybeUninit, size_of},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    };
    let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    let mut basic = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    // Both buffers match their Win32 types and the borrowed handle stays open for both reads.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            basic.as_mut_ptr().cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let info = unsafe { info.assume_init() };
    let basic = unsafe { basic.assume_init() };
    let inode = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if basic.FileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || inode == 0
    {
        return Err(CatalogError::InvalidInput(
            "파일 식별 정보를 확인할 수 없습니다.".into(),
        ));
    }
    let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
    let size = i64::try_from(size)
        .map_err(|_| CatalogError::InvalidInput("파일 크기가 너무 큽니다.".into()))?;
    let to_ns = |ticks: i64| ((i128::from(ticks) - 116_444_736_000_000_000) * 100).to_string();
    let modified = to_ns(basic.LastWriteTime);
    let changed = to_ns(basic.ChangeTime);
    Ok(FileIdentity {
        stamp: format!(
            "{}:{inode}:{size}:{modified}:{changed}",
            info.dwVolumeSerialNumber
        ),
        size,
        modified,
    })
}

#[cfg(unix)]
fn native_identity(_path: &Path, m: &fs::Metadata) -> Result<FileIdentity, CatalogError> {
    use std::os::unix::fs::MetadataExt;
    let size = i64::try_from(m.len())
        .map_err(|_| CatalogError::InvalidInput("파일 크기가 너무 큽니다.".into()))?;
    let modified = (i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())).to_string();
    let changed = (i128::from(m.ctime()) * 1_000_000_000 + i128::from(m.ctime_nsec())).to_string();
    Ok(FileIdentity {
        stamp: format!("{}:{}:{size}:{modified}:{changed}", m.dev(), m.ino()),
        size,
        modified,
    })
}
pub(crate) fn checked_path(root: &Path, path: &Path) -> Result<PathBuf, CatalogError> {
    if !inside(root, path) {
        return Err(CatalogError::InvalidInput(
            "파일이 등록된 관리 범위를 벗어났습니다.".into(),
        ));
    }
    let real = fs::canonicalize(path)?;
    let real_root = fs::canonicalize(root)?;
    if !inside(&real_root, &real) {
        return Err(CatalogError::InvalidInput(
            "실제 파일 경로가 관리 범위를 벗어났습니다.".into(),
        ));
    }
    fingerprint(path)?;
    Ok(real)
}
