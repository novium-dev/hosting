pub mod data;

use crate::config::AgentConfig;
use crate::utils::restrict_permissions;
use anyhow::Context as _;
use core::str::FromStr as _;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

async fn restrict_store_files(database: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = OsString::from(database.as_os_str());
        name.push(suffix);
        let path = PathBuf::from(name);

        match restrict_permissions(&path, 0o600).await {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!("failed to restrict {}: {err}", path.display()),
        }
    }
}

pub struct Store {
    read: SqlitePool,
    write: SqlitePool,
}

impl Store {
    pub async fn open(config: &AgentConfig) -> anyhow::Result<Self> {
        if let Some(parent) = config.data_dir.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        tokio::fs::create_dir_all(&config.data_dir)
            .await
            .with_context(|| format!("failed to create {}", config.data_dir.display()))?;

        let options = SqliteConnectOptions::from_str(&config.store.url)
            .context("invalid store url")?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);

        let write = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options.clone())
            .await
            .context("failed to open the store for writing")?;

        sqlx::migrate!("./migrations")
            .run(&write)
            .await
            .context("failed to migrate the store")?;

        restrict_store_files(options.get_filename()).await;

        let read = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(options.read_only(true))
            .await
            .context("failed to open the store for reading")?;

        Ok(Self { read, write })
    }

    pub const fn read(&self) -> &SqlitePool {
        &self.read
    }

    pub const fn write(&self) -> &SqlitePool {
        &self.write
    }
}
