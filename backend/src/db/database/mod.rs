use crate::Backend;
use crate::db::project::ProjectId;
use core::str::FromStr as _;
use database_agent_common::sdk::DatabaseAgentSDK;
use database_agent_common::types::DatabaseType;
use sqlx::PgConnection;
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

pub mod backup_job;
pub mod host;
pub mod instance;

pub const MAX_PROJECT_INSTANCES: i64 = 4;

#[derive(Clone)]
pub struct BackendDatabaseHost {
    pub id: Uuid,
    pub display: String,
    pub groups: Vec<i32>,
    pub public_host: String,
    pub maintenance: bool,
    pub ports: HashMap<DatabaseType, u16>,
    pub sdk: Arc<DatabaseAgentSDK>,
}

impl BackendDatabaseHost {
    pub fn port(&self, kind: DatabaseType) -> u16 {
        self.ports
            .get(&kind)
            .copied()
            .unwrap_or_else(|| kind.default_port())
    }
}

pub struct ProjectInstance {
    pub id: Uuid,
    pub kind: DatabaseType,
    pub display: String,
    pub created: chrono::DateTime<chrono::Utc>,
    pub backup_limit: Option<u32>,
    pub host: Arc<BackendDatabaseHost>,
}

impl Backend {
    pub(crate) async fn load_database_hosts(
        &self,
        conn: &mut PgConnection,
    ) -> Result<(), sqlx::Error> {
        let mut ports = host::ports(&mut *conn).await?;

        let mut hosts = HashMap::new();
        for row in host::list(&mut *conn).await? {
            let sdk = DatabaseAgentSDK::builder()
                .with_identifier(row.id)
                .with_root_key(Arc::clone(&self.root_key))
                .with_backend_key(Arc::clone(&self.key))
                .with_url(Url::parse(&row.url).map_err(|err| sqlx::Error::Decode(Box::new(err)))?)
                .build();

            hosts.insert(
                row.id,
                Arc::new(BackendDatabaseHost {
                    id: row.id,
                    display: row.display,
                    groups: row.groups,
                    public_host: row.public_host,
                    maintenance: row.maintenance,
                    ports: ports.remove(&row.id).unwrap_or_default(),
                    sdk: Arc::new(sdk),
                }),
            );
        }

        *self.database_hosts.write().await = hosts;

        Ok(())
    }

    pub async fn database_host(&self, id: Uuid) -> Option<Arc<BackendDatabaseHost>> {
        self.database_hosts.read().await.get(&id).cloned()
    }

    pub async fn project_instances<E: From<sqlx::Error>>(
        &self,
        project: ProjectId,
        instance: Option<Uuid>,
    ) -> Result<Vec<ProjectInstance>, E> {
        let rows = instance::list_for_project(&*self.database, project, instance).await?;
        let hosts = self.database_hosts.read().await;

        Ok(rows
            .into_iter()
            .filter_map(|row| {
                Some(ProjectInstance {
                    id: row.id,
                    kind: DatabaseType::from_str(&row.kind).ok()?,
                    display: row.display,
                    created: row.created,
                    backup_limit: row.backup_limit.map(i32::cast_unsigned),
                    host: Arc::clone(hosts.get(&row.host)?),
                })
            })
            .collect())
    }

    pub async fn pick_database_host<E: From<sqlx::Error>>(
        &self,
        project: ProjectId,
    ) -> Result<Option<Arc<BackendDatabaseHost>>, E> {
        let groups = instance::project_groups(&*self.database, project).await?;
        let candidates = host::available_by_load(&*self.database).await?;
        let hosts = self.database_hosts.read().await;

        let mut available = candidates.iter().filter_map(|id| hosts.get(id));
        let first = available.clone().next().cloned();
        let preferred = available
            .find(|host| host.groups.iter().any(|group| groups.contains(group)))
            .cloned();
        drop(hosts);

        Ok(preferred.or(first))
    }
}
