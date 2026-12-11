use crate::{LibraryError, paths};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

pub(crate) fn hash(file: &mut File) -> Result<String, LibraryError> {
    file.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 131072];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}
pub(crate) fn locked_file(path: &Path, remove: bool) -> Result<File, LibraryError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .access_mode(0x80000000 | if remove { DELETE } else { 0 })
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(not(windows))]
    let _ = remove;
    let file = options.open(path)?;
    paths::identity(path)?;
    Ok(file)
}
pub(crate) fn copy(source: &mut File, target: &Path) -> Result<String, LibraryError> {
    let mut options = OpenOptions::new();
    options.write(true).read(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    let mut output = options.open(target)?;
    source.seek(SeekFrom::Start(0))?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 131072];
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n])?;
        digest.update(&buffer[..n]);
    }
    output.sync_all()?;
    let expected = format!("{:x}", digest.finalize());
    if hash(&mut output)? != expected {
        return Err(LibraryError::Invalid(
            "복사한 파일의 해시가 다릅니다. 원본을 보존했습니다.".into(),
        ));
    }
    Ok(expected)
}

#[cfg(windows)]
pub(crate) fn publish(file: &File, _source: &Path, target: &Path) -> Result<(), LibraryError> {
    use std::{
        mem::{offset_of, size_of},
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    let name: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let bytes = offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2;
    let mut buffer = vec![0u64; bytes.max(size_of::<FILE_RENAME_INFO>()).div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // Win32 path conversion needs the NUL in the buffer, outside FileNameLength.
    let ok = unsafe {
        (*info).FileNameLength = ((name.len() - 1) * 2) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            bytes as u32,
        )
    };
    if ok == 0 {
        return Err(LibraryError::Invalid(format!(
            "복사본 게시 실패 ({}): {}",
            target.display(),
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}
#[cfg(not(windows))]
pub(crate) fn publish(_file: &File, source: &Path, target: &Path) -> Result<(), LibraryError> {
    fs::hard_link(source, target)?;
    fs::remove_file(source)?;
    Ok(())
}
#[cfg(windows)]
pub(crate) fn remove(file: File, _path: &Path) -> Result<(), LibraryError> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // Delete the verified open file, without resolving its path again.
    let ok = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    drop(file);
    Ok(())
}
#[cfg(not(windows))]
pub(crate) fn remove(_file: File, path: &Path) -> Result<(), LibraryError> {
    fs::remove_file(path)?;
    Ok(())
}

pub(crate) struct Directories {
    _files: Vec<File>,
}
pub(crate) fn directories(path: &Path, create: bool) -> Result<Directories, LibraryError> {
    guard_directories(path, create, false)
}
pub(crate) fn read_only_directories(path: &Path) -> Result<Directories, LibraryError> {
    guard_directories(path, false, true)
}
fn guard_directories(
    path: &Path,
    create: bool,
    read_only: bool,
) -> Result<Directories, LibraryError> {
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err(LibraryError::Invalid(
            "저장 경로는 절대 경로여야 합니다.".into(),
        ));
    }
    let mut files = Vec::new();
    let mut chain: Vec<_> = path.ancestors().filter(|p| p.is_absolute()).collect();
    chain.reverse();
    for directory in chain {
        if create && !directory.exists() {
            match fs::create_dir(directory) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !create && !directory.exists() {
            break;
        }
        let meta = fs::symlink_metadata(directory)?;
        #[cfg(windows)]
        let link = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let link = meta.file_type().is_symlink();
        if !meta.is_dir() || link {
            return Err(LibraryError::Invalid(
                "저장 경로에 링크 또는 일반 폴더가 아닌 항목이 있습니다.".into(),
            ));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
                FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
            };
            let file = OpenOptions::new()
                // Attribute-only directory handles do not enforce the delete-sharing restriction.
                .access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
                .share_mode(FILE_SHARE_READ | if read_only { 0 } else { FILE_SHARE_WRITE })
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(directory)?;
            directory_stamp_handle(&file)?;
            files.push(file);
        }
    }
    Ok(Directories { _files: files })
}
#[cfg(windows)]
fn directory_stamp_handle(file: &File) -> Result<String, LibraryError> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        GetFileInformationByHandle,
    };
    let mut info = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // The handle stays open while Win32 fills its exact information structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let info = unsafe { info.assume_init() };
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0
    {
        return Err(LibraryError::Invalid(
            "저장 경로의 링크를 허용하지 않습니다.".into(),
        ));
    }
    Ok(format!(
        "{}:{}",
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)
    ))
}
pub(crate) fn directory_stamp(path: &Path) -> Result<String, LibraryError> {
    let _guard = directories(path, false)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
        };
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(7)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        directory_stamp_handle(&file)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path)?;
        Ok(format!("{}:{}", m.dev(), m.ino()))
    }
}

pub(crate) fn same_node(left: &str, right: &str) -> bool {
    left.split(':').take(2).eq(right.split(':').take(2))
}
