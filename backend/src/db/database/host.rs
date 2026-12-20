use core::str::FromStr as _;
use database_agent_common::types::DatabaseType;
use sqlx::{PgConnection, PgExecutor, query, query_as, query_scalar};
use std::collections::HashMap;
use uuid::Uuid;

pub struct HostRow {
    pub id: Uuid,
    pub display: String,
    pub url: String,
    pub public_host: String,
    pub maintenance: bool,
    pub groups: Vec<i32>,
    pub instance_count: i64,
}

pub async fn list(executor: impl PgExecutor<'_>) -> Result<Vec<HostRow>, sqlx::Error> {
    query_as!(
        HostRow,
        r#"SELECT id, display, url, public_host,
               maintenance AS "maintenance: bool",
               ARRAY(SELECT group_id FROM database_host_groups WHERE host = database_hosts.id)
                   AS "groups!",
               (SELECT COUNT(*) FROM database_instances WHERE database_instances.host = database_hosts.id)
                   AS "instance_count!"
           FROM database_hosts
           ORDER BY display"#
    )
    .fetch_all(executor)
    .await
}

pub async fn ports(
    executor: impl PgExecutor<'_>,
) -> Result<HashMap<Uuid, HashMap<DatabaseType, u16>>, sqlx::Error> {
    let mut ports: HashMap<Uuid, HashMap<DatabaseType, u16>> = HashMap::new();
    for row in query!("SELECT host, kind, port FROM database_host_ports")
        .fetch_all(executor)
        .await?
    {
        if let (Ok(kind), Ok(port)) = (DatabaseType::from_str(&row.kind), u16::try_from(row.port)) {
            ports.entry(row.host).or_default().insert(kind, port);
        }
    }
    Ok(ports)
}

pub struct NewHost<'a> {
    pub id: Uuid,
    pub display: &'a str,
    pub url: &'a str,
    pub public_host: &'a str,
}

impl NewHost<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
        query!(
            "INSERT INTO database_hosts (id, display, url, public_host) VALUES ($1, $2, $3, $4)",
            self.id,
            self.display,
            self.url,
            self.public_host
        )
        .execute(executor)
        .await?;
        Ok(())
    }
}

#[derive(Default)]
pub struct HostChanges {
    pub display: Option<String>,
    pub url: Option<String>,
    pub public_host: Option<String>,
    pub maintenance: Option<bool>,
}

impl HostChanges {
    pub async fn update(
        &self,
        executor: impl PgExecutor<'_>,
        id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let updated = query!(
            "UPDATE database_hosts SET
                 display = COALESCE($2, display),
                 url = COALESCE($3, url),
                 public_host = COALESCE($4, public_host),
                 maintenance = COALESCE($5, maintenance)
             WHERE id = $1",
            id,
            self.display,
            self.url,
            self.public_host,
            self.maintenance
        )
        .execute(executor)
        .await?;
        Ok(updated.rows_affected() > 0)
    }
}

pub async fn replace_groups(
    conn: &mut PgConnection,
    host: Uuid,
    groups: &[i32],
) -> Result<(), sqlx::Error> {
    query!("DELETE FROM database_host_groups WHERE host = $1", host)
        .execute(&mut *conn)
        .await?;
    query!(
        "INSERT INTO database_host_groups (host, group_id) SELECT DISTINCT $1::uuid, UNNEST($2::integer[])",
        host,
        groups
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn replace_ports(
    conn: &mut PgConnection,
    host: Uuid,
    ports: &HashMap<DatabaseType, u16>,
) -> Result<(), sqlx::Error> {
    let (kinds, numbers): (Vec<String>, Vec<i32>) = ports
        .iter()
        .map(|(kind, port)| (kind.as_str().to_owned(), i32::from(*port)))
        .unzip();

    query!("DELETE FROM database_host_ports WHERE host = $1", host)
        .execute(&mut *conn)
        .await?;
    query!(
        "INSERT INTO database_host_ports (host, kind, port)
         SELECT $1, kind, port FROM UNNEST($2::text[], $3::integer[]) AS ports (kind, port)",
        host,
        &kinds,
        &numbers
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn instance_count(executor: impl PgExecutor<'_>, host: Uuid) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM database_instances WHERE host = $1"#,
        host
    )
    .fetch_one(executor)
    .await
}

pub async fn delete(executor: impl PgExecutor<'_>, id: Uuid) -> Result<bool, sqlx::Error> {
    let deleted = query!("DELETE FROM database_hosts WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(deleted.rows_affected() > 0)
}

pub async fn available_by_load(executor: impl PgExecutor<'_>) -> Result<Vec<Uuid>, sqlx::Error> {
    query_scalar!(
        r#"SELECT id FROM database_hosts
           WHERE maintenance = false
           ORDER BY (SELECT COUNT(*) FROM database_instances WHERE database_instances.host = database_hosts.id)"#
    )
    .fetch_all(executor)
    .await
}

pub async fn add_existing_groups(
    executor: impl PgExecutor<'_>,
    host: Uuid,
    groups: &[i32],
) -> Result<(), sqlx::Error> {
    query!(
        "INSERT INTO database_host_groups (host, group_id) SELECT $1, id FROM groups WHERE id = ANY($2)",
        host,
        groups
    )
    .execute(executor)
    .await?;
    Ok(())
}
