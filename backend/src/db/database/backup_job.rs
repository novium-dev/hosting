use crate::db::Change;
use chrono::{DateTime, Utc};
use daemon_common::service::backup::BackupRetention;
use sqlx::types::Json;
use sqlx::{PgExecutor, query};
use uuid::Uuid;

pub struct BackupJobRow {
    pub enabled: bool,
    pub cron: String,
    pub timezone: String,
    pub retention: BackupRetention,
    pub next_run: Option<DateTime<Utc>>,
    pub last_run: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
}

pub async fn find(
    executor: impl PgExecutor<'_>,
    instance: Uuid,
    database: Uuid,
) -> Result<Option<BackupJobRow>, sqlx::Error> {
    Ok(query!(
        r#"SELECT enabled, cron, timezone, retention AS "retention: Json<BackupRetention>",
               next_run, last_run, last_error
           FROM database_backup_jobs
           WHERE instance = $1 AND database = $2"#,
        instance,
        database
    )
    .fetch_optional(executor)
    .await?
    .map(|row| BackupJobRow {
        enabled: row.enabled,
        cron: row.cron,
        timezone: row.timezone,
        retention: row.retention.0,
        next_run: row.next_run,
        last_run: row.last_run,
        last_error: row.last_error,
    }))
}

pub struct NewBackupJob<'a> {
    pub instance: Uuid,
    pub database: Uuid,
    pub enabled: bool,
    pub cron: &'a str,
    pub timezone: &'a str,
    pub retention: BackupRetention,
    pub next_run: Option<DateTime<Utc>>,
}

impl NewBackupJob<'_> {
    pub async fn upsert(self, executor: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
        query!(
            r#"INSERT INTO database_backup_jobs
                   (instance, database, enabled, cron, timezone, retention, next_run)
               VALUES ($1, $2, $3, $4, $5, $6, $7)
               ON CONFLICT (instance, database) DO UPDATE
               SET enabled = EXCLUDED.enabled, cron = EXCLUDED.cron,
                   timezone = EXCLUDED.timezone, retention = EXCLUDED.retention,
                   next_run = EXCLUDED.next_run"#,
            self.instance,
            self.database,
            self.enabled,
            self.cron,
            self.timezone,
            Json(self.retention) as _,
            self.next_run
        )
        .execute(executor)
        .await?;
        Ok(())
    }
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    instance: Uuid,
    database: Uuid,
) -> Result<(), sqlx::Error> {
    query!(
        "DELETE FROM database_backup_jobs WHERE instance = $1 AND database = $2",
        instance,
        database
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub struct DueJob {
    pub instance: Uuid,
    pub database: Uuid,
    pub cron: String,
    pub timezone: String,
    pub retention: BackupRetention,
    pub next_run: Option<DateTime<Utc>>,
    pub prune_pending: bool,
    pub host: Uuid,
}

pub async fn due(
    executor: impl PgExecutor<'_>,
    now: DateTime<Utc>,
) -> Result<Vec<DueJob>, sqlx::Error> {
    Ok(query!(
        r#"SELECT database_backup_jobs.instance, database_backup_jobs.database,
               database_backup_jobs.cron, database_backup_jobs.timezone,
               database_backup_jobs.retention AS "retention: Json<BackupRetention>",
               database_backup_jobs.next_run, database_backup_jobs.prune_pending,
               database_instances.host
           FROM database_backup_jobs
           JOIN database_instances ON database_instances.id = database_backup_jobs.instance
           WHERE database_backup_jobs.enabled
             AND (database_backup_jobs.prune_pending OR database_backup_jobs.next_run <= $1)"#,
        now
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| DueJob {
        instance: row.instance,
        database: row.database,
        cron: row.cron,
        timezone: row.timezone,
        retention: row.retention.0,
        next_run: row.next_run,
        prune_pending: row.prune_pending,
        host: row.host,
    })
    .collect())
}

pub struct JobRun {
    pub prune_pending: bool,
    pub next_run: Option<DateTime<Utc>>,
    pub ran_at: Option<DateTime<Utc>>,
    pub last_error: Change<&'static str>,
}

impl JobRun {
    pub async fn record(
        self,
        executor: impl PgExecutor<'_>,
        instance: Uuid,
        database: Uuid,
    ) -> Result<(), sqlx::Error> {
        let set_error = self.last_error.is_set();
        query!(
            r#"UPDATE database_backup_jobs
               SET prune_pending = $3,
                   next_run = $4,
                   last_run = COALESCE($5, last_run),
                   last_error = CASE WHEN $6 THEN $7 ELSE last_error END
               WHERE instance = $1 AND database = $2"#,
            instance,
            database,
            self.prune_pending,
            self.next_run,
            self.ran_at,
            set_error,
            self.last_error.value()
        )
        .execute(executor)
        .await?;
        Ok(())
    }
}
