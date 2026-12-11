use crate::{CatalogError, database::Database};
use std::{
    fs::{File, OpenOptions, TryLockError},
    thread,
    time::{Duration, Instant},
};

pub(crate) fn lock(db: &Database) -> Result<File, CatalogError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(db.path.with_extension("mutation.lock"))?;
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if started.elapsed() < Duration::from_secs(2) => {
                // Settings and background projections can briefly overlap the next user action.
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                return Err(CatalogError::InvalidInput(format!(
                    "다른 파일 작업이 진행 중입니다. 완료 후 다시 시도해주세요. ({e})"
                )));
            }
        }
    }
}
