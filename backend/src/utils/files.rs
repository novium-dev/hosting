use crate::service::error_file_already_exists::FromFileAlreadyExists;
use crate::service::error_file_is_directory::FromFileIsDirectory;
use crate::service::error_file_not_directory::FromFileNotDirectory;
use crate::service::error_file_not_found::FromFileNotFound;
use crate::service::error_file_quota_exceeded::FromFileQuotaExceeded;
use crate::service::error_file_sandbox_violated::FromFileSandboxViolated;
use crate::service::error_file_storage_unavailable::FromFileStorageUnavailable;
use crate::service::error_node_failure::FromNodeFailure;
use daemon_common::files::FileMode;
use daemon_common::service::files::files_service_error::{
    ServerCopyFileError, ServerCreateDirectoryError, ServerDeleteFileError, ServerListFilesError,
    ServerRenameFileError, ServerStatFileError,
};
use tracing::error;

const FILE_TYPE_MASK: u32 = 0xF000;

pub const fn is_regular_file(mode: u32) -> bool {
    mode & FILE_TYPE_MASK == FileMode::REG.bits()
}

pub const fn is_directory(mode: u32) -> bool {
    mode & FILE_TYPE_MASK == FileMode::DIR.bits()
}

fn node_failure<E: FromNodeFailure>(action: &str, err: impl core::fmt::Debug) -> E {
    error!("Failed to {action}: {err:?}");
    <E as FromNodeFailure>::from()
}

pub fn list_failure<E>(err: ServerListFilesError) -> E
where
    E: FromNodeFailure
        + FromFileStorageUnavailable
        + FromFileNotFound
        + FromFileSandboxViolated
        + FromFileNotDirectory,
{
    match err {
        ServerListFilesError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerListFilesError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerListFilesError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerListFilesError::FileNotDirectory => <E as FromFileNotDirectory>::from(),
        ServerListFilesError::Communication(_)
        | ServerListFilesError::AuthInvalid
        | ServerListFilesError::StorageNotFound
        | ServerListFilesError::StorageFailure
        | ServerListFilesError::SqlFailure => node_failure("list files", err),
    }
}

pub fn stat_failure<E>(err: ServerStatFileError) -> E
where
    E: FromNodeFailure + FromFileStorageUnavailable + FromFileNotFound + FromFileSandboxViolated,
{
    match err {
        ServerStatFileError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerStatFileError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerStatFileError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerStatFileError::Communication(_)
        | ServerStatFileError::AuthInvalid
        | ServerStatFileError::StorageNotFound
        | ServerStatFileError::StorageFailure
        | ServerStatFileError::SqlFailure => node_failure("stat file", err),
    }
}

pub fn rename_failure<E>(err: ServerRenameFileError) -> E
where
    E: FromNodeFailure
        + FromFileStorageUnavailable
        + FromFileNotFound
        + FromFileSandboxViolated
        + FromFileAlreadyExists,
{
    match err {
        ServerRenameFileError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerRenameFileError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerRenameFileError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerRenameFileError::FileAlreadyExists => <E as FromFileAlreadyExists>::from(),
        ServerRenameFileError::Communication(_)
        | ServerRenameFileError::AuthInvalid
        | ServerRenameFileError::StorageNotFound
        | ServerRenameFileError::StorageFailure
        | ServerRenameFileError::SqlFailure => node_failure("rename file", err),
    }
}

pub fn copy_failure<E>(err: ServerCopyFileError) -> E
where
    E: FromNodeFailure
        + FromFileStorageUnavailable
        + FromFileNotFound
        + FromFileSandboxViolated
        + FromFileIsDirectory
        + FromFileQuotaExceeded,
{
    match err {
        ServerCopyFileError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerCopyFileError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerCopyFileError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerCopyFileError::FileIsDirectory => <E as FromFileIsDirectory>::from(),
        ServerCopyFileError::StorageQuotaReached => <E as FromFileQuotaExceeded>::from(),
        ServerCopyFileError::Communication(_)
        | ServerCopyFileError::AuthInvalid
        | ServerCopyFileError::StorageNotFound
        | ServerCopyFileError::StorageFailure
        | ServerCopyFileError::SqlFailure => node_failure("copy file", err),
    }
}

pub fn delete_failure<E>(err: ServerDeleteFileError) -> E
where
    E: FromNodeFailure
        + FromFileStorageUnavailable
        + FromFileNotFound
        + FromFileSandboxViolated
        + FromFileNotDirectory
        + FromFileIsDirectory,
{
    match err {
        ServerDeleteFileError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerDeleteFileError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerDeleteFileError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerDeleteFileError::FileNotDirectory => <E as FromFileNotDirectory>::from(),
        ServerDeleteFileError::FileIsDirectory => <E as FromFileIsDirectory>::from(),
        ServerDeleteFileError::Communication(_)
        | ServerDeleteFileError::AuthInvalid
        | ServerDeleteFileError::StorageNotFound
        | ServerDeleteFileError::StorageFailure
        | ServerDeleteFileError::SqlFailure => node_failure("delete file", err),
    }
}

pub fn create_directory_failure<E>(err: ServerCreateDirectoryError) -> E
where
    E: FromNodeFailure
        + FromFileStorageUnavailable
        + FromFileNotFound
        + FromFileSandboxViolated
        + FromFileAlreadyExists
        + FromFileQuotaExceeded,
{
    match err {
        ServerCreateDirectoryError::StorageMutexLocked => <E as FromFileStorageUnavailable>::from(),
        ServerCreateDirectoryError::FileNotFound => <E as FromFileNotFound>::from(),
        ServerCreateDirectoryError::FileSandboxViolated => <E as FromFileSandboxViolated>::from(),
        ServerCreateDirectoryError::FileAlreadyExists => <E as FromFileAlreadyExists>::from(),
        ServerCreateDirectoryError::StorageQuotaReached => <E as FromFileQuotaExceeded>::from(),
        ServerCreateDirectoryError::Communication(_)
        | ServerCreateDirectoryError::AuthInvalid
        | ServerCreateDirectoryError::StorageNotFound
        | ServerCreateDirectoryError::StorageFailure
        | ServerCreateDirectoryError::SqlFailure => node_failure("create directory", err),
    }
}
