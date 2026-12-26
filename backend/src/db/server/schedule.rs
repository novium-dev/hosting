use crate::db::server::ServerId;
use crate::utils::server::rcon_command;
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use core::str::FromStr as _;
use cron::Schedule;
use daemon_common::service::backup::BackupRetention;
use daemon_common::service::schedule::{ScheduleRunPolicy, ScheduleStep};
use serde::{Deserialize, Serialize};
use sqlx::types::JsonValue;
use sqlx::{PgExecutor, query, query_scalar};

pub const MAX_SERVER_SCHEDULES: i64 = 10;
pub const MAX_SCHEDULE_TASKS: usize = 32;
pub const MAX_SCHEDULE_NAME: usize = 64;

#[derive(
    Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize, sqlx::Type, utoipa::ToSchema,
)]
#[sqlx(type_name = "schedule_policy", rename_all = "lowercase")]
pub enum SchedulePolicy {
    #[serde(rename = "always")]
    Always,
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "stopped")]
    Stopped,
}

impl From<SchedulePolicy> for ScheduleRunPolicy {
    fn from(policy: SchedulePolicy) -> Self {
        match policy {
            SchedulePolicy::Always => Self::Always,
            SchedulePolicy::Running => Self::Running,
            SchedulePolicy::Stopped => Self::Stopped,
        }
    }
}

/// A step as the panel stores it.
///
/// Everything the node understands is passed through untouched; the variants
/// beyond that are the panel's own, and [`ScheduleTask::compile`] lowers them
/// onto the primitives a node can run.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type")]
pub enum ScheduleTask {
    #[serde(rename = "start")]
    Start,
    #[serde(rename = "stop")]
    Stop,
    #[serde(rename = "restart")]
    Restart,
    #[serde(rename = "kill")]
    Kill,
    #[serde(rename = "sleep")]
    Sleep { time: u64 },
    #[serde(rename = "terminal")]
    TerminalCommand { command: String },
    #[serde(rename = "container")]
    ContainerCommand { command: Vec<String> },
    #[serde(rename = "minecraft")]
    MinecraftCommand { command: String },
    #[serde(rename = "backup")]
    Backup {
        #[serde(default)]
        storage: Option<String>,
        #[serde(default)]
        retention: Option<BackupRetention>,
    },
    #[serde(rename = "prune")]
    Prune {
        #[serde(default)]
        storage: Option<String>,
        retention: BackupRetention,
    },
}

impl ScheduleTask {
    pub fn compile(self, backup_limit: Option<u32>) -> ScheduleStep {
        match self {
            Self::Start => ScheduleStep::Start,
            Self::Stop => ScheduleStep::Stop,
            Self::Restart => ScheduleStep::Restart,
            Self::Kill => ScheduleStep::Kill,
            Self::Sleep { time } => ScheduleStep::Sleep { time },
            Self::TerminalCommand { command } => ScheduleStep::TerminalCommand { command },
            Self::ContainerCommand { command } => ScheduleStep::ContainerCommand { command },
            Self::MinecraftCommand { command } => ScheduleStep::ContainerCommand {
                command: rcon_command(
                    command
                        .trim()
                        .trim_start_matches('/')
                        .split_whitespace()
                        .map(str::to_owned),
                ),
            },
            Self::Backup { storage, retention } => ScheduleStep::Backup {
                storage,
                retention,
                limit: backup_limit,
            },
            Self::Prune { storage, retention } => ScheduleStep::Prune { storage, retention },
        }
    }

    pub const fn requires_minecraft(&self) -> bool {
        matches!(self, Self::MinecraftCommand { .. })
    }

    pub const fn requires_container_access(&self) -> bool {
        matches!(self, Self::ContainerCommand { .. })
    }

    pub const fn controls_power(&self) -> bool {
        matches!(self, Self::Start | Self::Stop | Self::Restart | Self::Kill)
    }

    pub const fn runs_console_commands(&self) -> bool {
        matches!(
            self,
            Self::TerminalCommand { .. } | Self::MinecraftCommand { .. }
        )
    }

    pub const fn creates_backups(&self) -> bool {
        matches!(self, Self::Backup { .. })
    }

    pub const fn selects_backup_storage(&self) -> bool {
        matches!(
            self,
            Self::Backup {
                storage: Some(_),
                ..
            } | Self::Prune {
                storage: Some(_),
                ..
            }
        )
    }

    pub const fn removes_backups(&self) -> bool {
        match self {
            Self::Backup { retention, .. } => match retention {
                Some(retention) => !retention.is_noop(),
                None => false,
            },
            Self::Prune { retention, .. } => !retention.is_noop(),
            Self::Start
            | Self::Stop
            | Self::Restart
            | Self::Kill
            | Self::Sleep { .. }
            | Self::TerminalCommand { .. }
            | Self::ContainerCommand { .. }
            | Self::MinecraftCommand { .. } => false,
        }
    }

    pub const fn exceeds_backup_limit(&self, limit: u32) -> bool {
        let Self::Backup { retention, .. } = self else {
            return false;
        };

        match retention {
            Some(retention) => match retention.max_kept() {
                Some(kept) => kept > limit as u64,
                None => true,
            },
            None => true,
        }
    }

    pub fn is_complete(&self) -> bool {
        match self {
            Self::TerminalCommand { command } | Self::MinecraftCommand { command } => {
                !command.trim().is_empty()
            }
            Self::ContainerCommand { command } => {
                command.iter().any(|part| !part.trim().is_empty())
            }
            Self::Prune { retention, .. } => !retention.is_noop(),
            Self::Start
            | Self::Stop
            | Self::Restart
            | Self::Kill
            | Self::Sleep { .. }
            | Self::Backup { .. } => true,
        }
    }
}

pub fn normalize_cron(expression: &str) -> String {
    let expression = expression.trim();

    if expression.split_whitespace().count() == 5 {
        format!("0 {expression}")
    } else {
        expression.to_owned()
    }
}

pub fn parse_cron(expression: &str) -> Option<Schedule> {
    Schedule::from_str(&normalize_cron(expression)).ok()
}

pub fn next_run(expression: &str, timezone: &str) -> Option<DateTime<Utc>> {
    let schedule = parse_cron(expression)?;
    let timezone = Tz::from_str(timezone).ok()?;

    schedule
        .upcoming(timezone)
        .next()
        .map(|time| time.with_timezone(&Utc))
}

fn decode_tasks(tasks: JsonValue) -> Vec<ScheduleTask> {
    serde_json::from_value(tasks).unwrap_or_default()
}

pub struct StoredSchedule {
    pub id: i32,
    pub node_schedule_id: Option<i32>,
    pub name: String,
    pub enabled: bool,
    pub policy: SchedulePolicy,
    pub cron: String,
    pub timezone: String,
    pub tasks: Vec<ScheduleTask>,
}

pub async fn list(
    executor: impl PgExecutor<'_>,
    server: ServerId,
) -> Result<Vec<StoredSchedule>, sqlx::Error> {
    Ok(query!(
        r#"SELECT
            id,
            node_schedule_id,
            name,
            enabled AS "enabled: bool",
            policy AS "policy: SchedulePolicy",
            cron,
            timezone,
            tasks AS "tasks: JsonValue"
           FROM server_schedules
           WHERE server = $1
           ORDER BY id"#,
        &server
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| StoredSchedule {
        id: row.id,
        node_schedule_id: row.node_schedule_id,
        name: row.name,
        enabled: row.enabled,
        policy: row.policy,
        cron: row.cron,
        timezone: row.timezone,
        tasks: decode_tasks(row.tasks),
    })
    .collect())
}

pub struct SynchronizedSchedule {
    pub id: i32,
    pub node_schedule_id: i32,
    pub policy: SchedulePolicy,
    pub cron: String,
    pub timezone: String,
    pub tasks: Vec<ScheduleTask>,
}

pub async fn list_synchronized(
    executor: impl PgExecutor<'_>,
    server: ServerId,
) -> Result<Vec<SynchronizedSchedule>, sqlx::Error> {
    Ok(query!(
        r#"SELECT id, node_schedule_id AS "node_schedule_id!", policy AS "policy: SchedulePolicy",
                  cron, timezone, tasks AS "tasks: JsonValue"
           FROM server_schedules
           WHERE server = $1 AND enabled AND node_schedule_id IS NOT NULL"#,
        &server
    )
    .fetch_all(executor)
    .await?
    .into_iter()
    .map(|row| SynchronizedSchedule {
        id: row.id,
        node_schedule_id: row.node_schedule_id,
        policy: row.policy,
        cron: row.cron,
        timezone: row.timezone,
        tasks: decode_tasks(row.tasks),
    })
    .collect())
}

pub struct RunnableSchedule {
    pub node_schedule_id: Option<i32>,
    pub tasks: Vec<ScheduleTask>,
}

pub async fn find_runnable(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
) -> Result<Option<RunnableSchedule>, sqlx::Error> {
    Ok(query!(
        r#"SELECT node_schedule_id, tasks AS "tasks: JsonValue"
           FROM server_schedules WHERE id = $1 AND server = $2"#,
        id,
        &server
    )
    .fetch_optional(executor)
    .await?
    .map(|row| RunnableSchedule {
        node_schedule_id: row.node_schedule_id,
        tasks: decode_tasks(row.tasks),
    }))
}

pub async fn count(executor: impl PgExecutor<'_>, server: ServerId) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT count(*) AS "count!" FROM server_schedules WHERE server = $1"#,
        &server
    )
    .fetch_one(executor)
    .await
}

pub struct ScheduleFields<'a> {
    pub name: &'a str,
    pub enabled: bool,
    pub policy: SchedulePolicy,
    pub cron: &'a str,
    pub timezone: &'a str,
    pub tasks: &'a [ScheduleTask],
}

impl ScheduleFields<'_> {
    fn tasks_json(&self) -> JsonValue {
        serde_json::to_value(self.tasks).unwrap_or_default()
    }

    pub async fn insert(
        &self,
        executor: impl PgExecutor<'_>,
        server: ServerId,
    ) -> Result<i32, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO server_schedules (server, name, enabled, policy, cron, timezone, tasks)
               VALUES ($1, $2, $3, $4, $5, $6, $7)
               RETURNING id"#,
            &server,
            self.name,
            self.enabled,
            self.policy as SchedulePolicy,
            self.cron,
            self.timezone,
            self.tasks_json(),
        )
        .fetch_one(executor)
        .await
    }

    pub async fn update(
        &self,
        executor: impl PgExecutor<'_>,
        server: ServerId,
        id: i32,
    ) -> Result<Option<Option<i32>>, sqlx::Error> {
        query_scalar!(
            r#"UPDATE server_schedules
               SET name = $1, enabled = $2, policy = $3, cron = $4, timezone = $5, tasks = $6
               WHERE id = $7 AND server = $8
               RETURNING node_schedule_id"#,
            self.name,
            self.enabled,
            self.policy as SchedulePolicy,
            self.cron,
            self.timezone,
            self.tasks_json(),
            id,
            &server,
        )
        .fetch_optional(executor)
        .await
    }
}

pub async fn set_node_schedule(
    executor: impl PgExecutor<'_>,
    id: i32,
    node_schedule_id: Option<i32>,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE server_schedules SET node_schedule_id = $1 WHERE id = $2",
        node_schedule_id,
        id
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(
    executor: impl PgExecutor<'_>,
    server: ServerId,
    id: i32,
) -> Result<Option<Option<i32>>, sqlx::Error> {
    query_scalar!(
        "DELETE FROM server_schedules WHERE id = $1 AND server = $2 RETURNING node_schedule_id",
        id,
        &server
    )
    .fetch_optional(executor)
    .await
}
