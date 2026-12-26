use crate::db::project::ProjectId;
use chrono::{DateTime, Utc};
use sqlx::{PgExecutor, query, query_as, query_scalar};

#[derive(Debug, Clone)]
pub struct RouteDomain {
    pub id: i32,
    pub domain: String,
    pub pangolin_domain_id: Option<String>,
    pub cloudflare_zone_id: Option<String>,
    pub https: bool,
    pub private: bool,
    pub project: Option<ProjectId>,
    pub verified: bool,
}

impl RouteDomain {
    pub const fn is_platform(&self) -> bool {
        self.project.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct ProjectRouteDomain {
    pub id: i32,
    pub domain: String,
    pub verification_token: String,
    pub verified_at: Option<DateTime<Utc>>,
    pub verify_checked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub certificate_issued_at: Option<DateTime<Utc>>,
    pub certificate_expires_at: Option<DateTime<Utc>>,
    pub certificate_error: Option<String>,
}

pub async fn list(executor: impl PgExecutor<'_>) -> Result<Vec<RouteDomain>, sqlx::Error> {
    query_as!(
        RouteDomain,
        r#"SELECT id, domain, pangolin_domain_id, cloudflare_zone_id, https, private,
                  project AS "project: ProjectId",
                  (verified_at IS NOT NULL) AS "verified!"
           FROM route_domains
           ORDER BY domain"#
    )
    .fetch_all(executor)
    .await
}

pub async fn find(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Option<RouteDomain>, sqlx::Error> {
    query_as!(
        RouteDomain,
        r#"SELECT id, domain, pangolin_domain_id, cloudflare_zone_id, https, private,
                  project AS "project: ProjectId",
                  (verified_at IS NOT NULL) AS "verified!"
           FROM route_domains
           WHERE id = $1"#,
        id
    )
    .fetch_optional(executor)
    .await
}

pub async fn list_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<Vec<ProjectRouteDomain>, sqlx::Error> {
    query_as!(
        ProjectRouteDomain,
        r#"SELECT route_domains.id, route_domains.domain,
                  route_domains.verification_token AS "verification_token!",
                  route_domains.verified_at, route_domains.verify_checked_at,
                  route_domains.created_at,
                  certificates.issued_at AS "certificate_issued_at?",
                  certificates.expires_at AS "certificate_expires_at?",
                  certificates.last_error AS "certificate_error?"
           FROM route_domains
           LEFT JOIN route_domain_certificates certificates
               ON certificates.domain = route_domains.id
           WHERE route_domains.project = $1
           ORDER BY route_domains.domain"#,
        &project
    )
    .fetch_all(executor)
    .await
}

pub async fn find_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    id: i32,
) -> Result<Option<ProjectRouteDomain>, sqlx::Error> {
    query_as!(
        ProjectRouteDomain,
        r#"SELECT route_domains.id, route_domains.domain,
                  route_domains.verification_token AS "verification_token!",
                  route_domains.verified_at, route_domains.verify_checked_at,
                  route_domains.created_at,
                  certificates.issued_at AS "certificate_issued_at?",
                  certificates.expires_at AS "certificate_expires_at?",
                  certificates.last_error AS "certificate_error?"
           FROM route_domains
           LEFT JOIN route_domain_certificates certificates
               ON certificates.domain = route_domains.id
           WHERE route_domains.project = $1 AND route_domains.id = $2"#,
        &project,
        id
    )
    .fetch_optional(executor)
    .await
}

pub async fn count_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<i64, sqlx::Error> {
    query_scalar!(
        r#"SELECT COUNT(*) AS "count!" FROM route_domains WHERE project = $1"#,
        &project
    )
    .fetch_one(executor)
    .await
}

pub struct NewPlatformDomain<'a> {
    pub domain: &'a str,
    pub pangolin_domain_id: Option<&'a str>,
    pub https: bool,
    pub private: bool,
}

impl NewPlatformDomain<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<Option<i32>, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO route_domains (domain, pangolin_domain_id, https, private)
               VALUES ($1, $2, $3, $4)
               ON CONFLICT (domain) WHERE project IS NULL OR verified_at IS NOT NULL DO NOTHING
               RETURNING id"#,
            self.domain,
            self.pangolin_domain_id,
            self.https,
            self.private,
        )
        .fetch_optional(executor)
        .await
    }
}

pub struct NewProjectDomain<'a> {
    pub domain: &'a str,
    pub project: ProjectId,
    pub created_by: Option<i32>,
    pub verification_token: &'a str,
}

impl NewProjectDomain<'_> {
    pub async fn insert(&self, executor: impl PgExecutor<'_>) -> Result<Option<i32>, sqlx::Error> {
        query_scalar!(
            r#"INSERT INTO route_domains (domain, project, created_by, verification_token)
               VALUES ($1, $2, $3, $4)
               ON CONFLICT (project, domain) WHERE project IS NOT NULL DO NOTHING
               RETURNING id"#,
            self.domain,
            &self.project,
            self.created_by,
            self.verification_token,
        )
        .fetch_optional(executor)
        .await
    }
}

pub struct DomainSettings {
    pub pangolin_domain_id: Option<String>,
    pub https: bool,
    pub private: bool,
}

impl DomainSettings {
    pub async fn update(
        &self,
        executor: impl PgExecutor<'_>,
        id: i32,
    ) -> Result<bool, sqlx::Error> {
        let updated = query!(
            "UPDATE route_domains SET pangolin_domain_id = $1, https = $2, private = $3 WHERE id = $4",
            self.pangolin_domain_id,
            self.https,
            self.private,
            id,
        )
        .execute(executor)
        .await?;
        Ok(updated.rows_affected() > 0)
    }
}

pub async fn set_zone(
    executor: impl PgExecutor<'_>,
    id: i32,
    zone: &str,
) -> Result<(), sqlx::Error> {
    query!(
        "UPDATE route_domains SET cloudflare_zone_id = $1 WHERE id = $2",
        zone,
        id,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn delete(executor: impl PgExecutor<'_>, id: i32) -> Result<(), sqlx::Error> {
    query!("DELETE FROM route_domains WHERE id = $1", id)
        .execute(executor)
        .await?;
    Ok(())
}

pub async fn delete_for_project(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
    id: i32,
) -> Result<(), sqlx::Error> {
    query!(
        "DELETE FROM route_domains WHERE id = $1 AND project = $2",
        id,
        &project
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn projects(
    executor: impl PgExecutor<'_>,
    id: i32,
) -> Result<Vec<ProjectId>, sqlx::Error> {
    query_scalar!(
        r#"SELECT project AS "project: ProjectId" FROM route_domain_projects WHERE domain = $1"#,
        id
    )
    .fetch_all(executor)
    .await
}

pub async fn granted_to(
    executor: impl PgExecutor<'_>,
    project: ProjectId,
) -> Result<Vec<i32>, sqlx::Error> {
    query_scalar!(
        "SELECT domain FROM route_domain_projects WHERE project = $1",
        &project
    )
    .fetch_all(executor)
    .await
}

pub async fn is_granted(
    executor: impl PgExecutor<'_>,
    id: i32,
    project: ProjectId,
) -> Result<bool, sqlx::Error> {
    query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM route_domain_projects WHERE domain = $1 AND project = $2
           ) AS "granted!""#,
        id,
        &project
    )
    .fetch_one(executor)
    .await
}

pub async fn grant(
    executor: impl PgExecutor<'_>,
    id: i32,
    project: ProjectId,
) -> Result<(), sqlx::Error> {
    query!(
        r#"INSERT INTO route_domain_projects (domain, project)
           VALUES ($1, $2)
           ON CONFLICT (domain, project) DO NOTHING"#,
        id,
        &project,
    )
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn revoke(
    executor: impl PgExecutor<'_>,
    id: i32,
    project: ProjectId,
) -> Result<(), sqlx::Error> {
    query!(
        "DELETE FROM route_domain_projects WHERE domain = $1 AND project = $2",
        id,
        &project,
    )
    .execute(executor)
    .await?;
    Ok(())
}
