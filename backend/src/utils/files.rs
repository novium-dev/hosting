use crate::service::error_file_already_exists::FromFileAlreadyExists;
use crate::service::error_file_compression_unsupported::FromFileCompressionUnsupported;
use crate::service::error_file_is_directory::FromFileIsDirectory;
use crate::service::error_file_not_directory::FromFileNotDirectory;
use crate::service::error_file_not_found::FromFileNotFound;
use crate::service::error_file_quota_exceeded::FromFileQuotaExceeded;
use crate::service::error_file_sandbox_violated::FromFileSandboxViolated;
use crate::service::error_file_storage_unavailable::FromFileStorageUnavailable;
use crate::service::error_node_failure::FromNodeFailure;
use daemon_common::files::FileMode;
use daemon_common::service::files::files_service_error::{
    ServerChmodError, ServerChownError, ServerCopyFileError, ServerCreateArchiveError,
    ServerCreateDirectoryError, ServerDeleteFileError, ServerListFilesError, ServerRenameFileError,
    ServerStatFileError, ServerSymlinkError, ServerUnpackArchiveError,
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

macro_rules! file_failure {
    (
        $name:ident($error:ident, $action:literal)
        { $($variant:ident => $from:ident),* $(,)? }
        node { $($node:ident),* $(,)? }
    ) => {
        pub fn $name<E>(err: $error) -> E
        where
            E: FromNodeFailure $(+ $from)*,
        {
            match err {
                $($error::$variant => <E as $from>::from(),)*
                $error::Communication(_) $(| $error::$node)* => node_failure($action, err),
            }
        }
    };
}

file_failure! {
    list_failure(ServerListFilesError, "list files") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileNotDirectory => FromFileNotDirectory,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    stat_failure(ServerStatFileError, "stat file") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    rename_failure(ServerRenameFileError, "rename file") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileAlreadyExists => FromFileAlreadyExists,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    copy_failure(ServerCopyFileError, "copy file") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileIsDirectory => FromFileIsDirectory,
        StorageQuotaReached => FromFileQuotaExceeded,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    delete_failure(ServerDeleteFileError, "delete file") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileNotDirectory => FromFileNotDirectory,
        FileIsDirectory => FromFileIsDirectory,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    create_directory_failure(ServerCreateDirectoryError, "create directory") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileAlreadyExists => FromFileAlreadyExists,
        StorageQuotaReached => FromFileQuotaExceeded,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    symlink_failure(ServerSymlinkError, "create symlink") {
        StorageMutexLocked => FromFileStorageUnavailable,
        StorageQuotaReached => FromFileQuotaExceeded,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileAlreadyExists => FromFileAlreadyExists,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    chmod_failure(ServerChmodError, "change file mode") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, StorageQuotaReached, SqlFailure }
}

file_failure! {
    chown_failure(ServerChownError, "change file owner") {
        StorageMutexLocked => FromFileStorageUnavailable,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, StorageQuotaReached, SqlFailure }
}

file_failure! {
    archive_failure(ServerCreateArchiveError, "create archive") {
        StorageMutexLocked => FromFileStorageUnavailable,
        StorageQuotaReached => FromFileQuotaExceeded,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        FileIsDirectory => FromFileIsDirectory,
        CompressionUnsupported => FromFileCompressionUnsupported,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}

file_failure! {
    unpack_failure(ServerUnpackArchiveError, "unpack archive") {
        StorageMutexLocked => FromFileStorageUnavailable,
        StorageQuotaReached => FromFileQuotaExceeded,
        FileNotFound => FromFileNotFound,
        FileSandboxViolated => FromFileSandboxViolated,
        CompressionUnsupported => FromFileCompressionUnsupported,
    }
    node { AuthInvalid, StorageNotFound, StorageFailure, SqlFailure }
}
