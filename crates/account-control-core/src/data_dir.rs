use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use crate::error::CoreError;

/// Holds a directory's process lock until the last owner closes the file.
pub struct DataDirLock {
    path: PathBuf,
    _file: File,
}

impl DataDirLock {
    pub fn acquire(path: &Path) -> Result<Self, CoreError> {
        Self::try_acquire(path)?.ok_or_else(|| {
            CoreError::Conflict(format!(
                "data directory is already in use: {}",
                path.display()
            ))
        })
    }

    pub fn try_acquire(path: &Path) -> Result<Option<Self>, CoreError> {
        fs::create_dir_all(path)?;
        // Leave the file in place so contenders always lock the same file.
        let lock_path = path.join(".account-control.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;

        match file.try_lock() {
            Ok(()) => Ok(Some(Self {
                path: path.to_path_buf(),
                _file: file,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(CoreError::Io(format!(
                "failed to lock {}: {err}",
                lock_path.display()
            ))),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
