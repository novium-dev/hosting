use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, ProjectPermissions};
use crate::db::project::{self, ProjectId};
use crate::db::route;
use crate::db::route::domain::{self, NewProjectDomain, ProjectRouteDomain, RouteDomain};
use crate::routes::acme::delegation_record;
use crate::routes::verify::{VerifyError, generate_token, verification_record};
use crate::routes::{RouteKind, RouteRecord, is_valid_domain};
use crate::service::domain::project_domain_service_error::{
    CreateProjectDomainError, DeleteProjectDomainError, ListProjectDomainsError,
    ListRouteDomainsError, VerifyProjectDomainError,
};
use crate::service::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zelus::service;

const MAX_PROJECT_DOMAINS: i64 = 10;

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the domain's flags in the api response"
)]
pub(crate) struct RouteDomainInfo {
    pub(crate) id: i32,
    pub(crate) domain: String,
    pub(crate) https: bool,
    pub(crate) private: bool,
    pub(crate) custom: bool,
    pub(crate) http_available: bool,
    pub(crate) tcp_available: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct DomainCertificateInfo {
    pub(crate) issued_at: Option<DateTime<Utc>>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
    pub(crate) error: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ProjectDomainInfo {
    pub(crate) id: i32,
    pub(crate) domain: String,
    pub(crate) verified: bool,
    pub(crate) verified_at: Option<DateTime<Utc>>,
    pub(crate) last_checked_at: Option<DateTime<Utc>>,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) records: Vec<RouteRecord>,
    pub(crate) certificate: Option<DomainCertificateInfo>,
}

impl ProjectDomainInfo {
    fn new(domain: ProjectRouteDomain, challenge_zone: Option<&str>) -> Self {
        let mut records = Vec::new();

        if domain.verified_at.is_none() {
            records.push(verification_record(
                &domain.domain,
                &domain.verification_token,
            ));
        }

        if let Some(zone) = challenge_zone {
            records.push(delegation_record(&domain.domain, zone));
        }

        let certificate = (domain.certificate_expires_at.is_some()
            || domain.certificate_error.is_some())
        .then_some(DomainCertificateInfo {
            issued_at: domain.certificate_issued_at,
            expires_at: domain.certificate_expires_at,
            error: domain.certificate_error,
        });

        Self {
            id: domain.id,
            verified: domain.verified_at.is_some(),
            verified_at: domain.verified_at,
            last_checked_at: domain.verify_checked_at,
            created_at: domain.created_at,
            domain: domain.domain,
            records,
            certificate,
        }
    }
}

impl Backend {
    fn project_domain_info(&self, domain: ProjectRouteDomain) -> ProjectDomainInfo {
        ProjectDomainInfo::new(
            domain,
            self.config
                .routes
                .acme
                .as_ref()
                .map(|acme| acme.challenge_zone.as_str()),
        )
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, utoipa::ToSchema)]
pub(crate) struct ProjectDomainPayload {
    pub(crate) domain: String,
}

fn overlaps(domain: &str, other: &str) -> bool {
    domain == other
        || domain.ends_with(&format!(".{other}"))
        || other.ends_with(&format!(".{domain}"))
}

impl Backend {
    fn route_domain_info(&self, domain: RouteDomain) -> RouteDomainInfo {
        let custom = !domain.is_platform();
        RouteDomainInfo {
            http_available: if custom {
                self.config.routes.edge.is_some()
            } else {
                self.route_backends.supports(RouteKind::Http) && domain.pangolin_domain_id.is_some()
            },
            tcp_available: custom
                || (self.route_backends.supports(RouteKind::Tcp)
                    && domain.cloudflare_zone_id.is_some()),
            custom,
            id: domain.id,
            domain: domain.domain,
            https: domain.https,
            private: domain.private,
        }
    }
}

#[service(path = "/project/{project_id}/domains", tag = "route", no_sdk)]
pub(crate) impl ProjectDomainService for Backend {
    /// Lists the project's own domains.
    ///
    /// `records` lists the DNS records the domain needs: the TXT record proving ownership while
    /// it is unverified and, when certificates are enabled, the CNAME delegating its ACME
    /// challenges. Certificates are issued for the domain and its wildcard with the email of the
    /// user who added the domain as the ACME contact. Each route on the domain lists its own
    /// records.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, project::not_found, db::failure <- [sql:*])]
    async fn list_project_domains(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<Vec<ProjectDomainInfo>, _> {
        auth.require::<_, _, ListProjectDomainsError>(project_id, ProjectPermissions::VIEW)?;

        Ok(domain::list_for_project(&*self.database, project_id)
            .await?
            .into_iter()
            .map(|domain| self.project_domain_info(domain))
            .collect())
    }

    /// Lists the route domains that can be used for new routes.
    ///
    /// `http_available` and `tcp_available` tell which kinds of routes the domain can carry:
    /// HTTP routes need Pangolin and a linked Pangolin domain, TCP routes need Cloudflare and a
    /// resolved zone for the domain. On a project's own domain HTTP routes need the edge, and TCP
    /// routes are always available since their records are created by the domain's owner.
    ///
    /// Private domains are only listed when the project has been granted access to them,
    /// or when the caller holds [`AdminPermissions::DOMAINS_VIEW`]. The project's own verified
    /// domains are listed with `custom` set.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::VIEW`].
    #[route("/available", method = GET)]
    #[error(auth::{permission_denied, unreachable}, project::not_found, db::failure <- [sql:*])]
    async fn list_route_domains(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<Vec<RouteDomainInfo>, _> {
        auth.require::<_, _, ListRouteDomainsError>(project_id, ProjectPermissions::VIEW)?;

        let all = auth.has((), AdminPermissions::DOMAINS_VIEW);
        let granted = domain::granted_to(&*self.database, project_id).await?;

        Ok(domain::list(&*self.database)
            .await?
            .into_iter()
            .filter(|domain| {
                domain.project.map_or_else(
                    || all || !domain.private || granted.contains(&domain.id),
                    |owner| domain.verified && owner == project_id,
                )
            })
            .map(|domain| self.route_domain_info(domain))
            .collect())
    }

    /// Adds a domain the project owns.
    ///
    /// The domain stays unverified until the returned TXT record is found in DNS. Pending
    /// domains are checked periodically and removed when they are not verified within a week.
    /// A project may add up to ten domains, or more with
    /// [`AdminPermissions::LIMITS_BYPASS`].
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::DOMAINS_MANAGE`].
    #[route("", method = PUT)]
    #[error(
        auth::{permission_denied, unreachable},
        project::not_found <- [sql:foreign_key],
        route::{domain_invalid, domain_exists, domain_reserved, domain_claimed, domain_limit_exceeded},
        db::failure <- [sql:*]
    )]
    async fn create_project_domain(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        payload: ProjectDomainPayload,
    ) -> Result<ProjectDomainInfo, _> {
        auth.require::<_, _, CreateProjectDomainError>(
            project_id,
            ProjectPermissions::DOMAINS_MANAGE,
        )?;

        let domain = payload.domain.trim().trim_end_matches('.').to_lowercase();
        if !is_valid_domain(&domain) {
            return Err(CreateProjectDomainError::RouteDomainInvalid);
        }

        let domains = domain::list(&*self.database).await?;

        if domains
            .iter()
            .any(|other| other.is_platform() && overlaps(&domain, &other.domain))
        {
            return Err(CreateProjectDomainError::RouteDomainReserved);
        }

        if domains
            .iter()
            .any(|other| other.verified && other.domain == domain)
        {
            return Err(CreateProjectDomainError::RouteDomainClaimed);
        }

        let mut tx = self.database.begin().await?;

        if !project::lock(&mut *tx, project_id).await? {
            return Err(CreateProjectDomainError::ProjectNotFound);
        }

        if !auth.has((), AdminPermissions::LIMITS_BYPASS)
            && domain::count_for_project(&mut *tx, project_id).await? >= MAX_PROJECT_DOMAINS
        {
            return Err(CreateProjectDomainError::RouteDomainLimitExceeded);
        }

        let id = NewProjectDomain {
            domain: &domain,
            project: project_id,
            created_by: auth.user_id(),
            verification_token: &generate_token(),
        }
        .insert(&mut *tx)
        .await?
        .ok_or(CreateProjectDomainError::RouteDomainExists)?;

        tx.commit().await?;

        domain::find_for_project(&*self.database, project_id, id)
            .await?
            .map(|domain| self.project_domain_info(domain))
            .ok_or(CreateProjectDomainError::DbFailure)
    }

    /// Checks the domain's verification record right away instead of waiting for the
    /// periodic check.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::DOMAINS_MANAGE`].
    #[route("/{domain_id}/verify", method = POST)]
    #[error(
        auth::{permission_denied, unreachable},
        project::not_found,
        route::{domain_not_found, domain_unverified, domain_claimed, backend_unavailable},
        db::failure <- [sql:*]
    )]
    async fn verify_project_domain(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        domain_id: i32,
    ) -> Result<ProjectDomainInfo, _> {
        auth.require::<_, _, VerifyProjectDomainError>(
            project_id,
            ProjectPermissions::DOMAINS_MANAGE,
        )?;

        if domain::find_for_project(&*self.database, project_id, domain_id)
            .await?
            .is_none()
        {
            return Err(VerifyProjectDomainError::RouteDomainNotFound);
        }

        self.verify_route_domain(domain_id)
            .await
            .map_err(|err| match err {
                VerifyError::Missing => VerifyProjectDomainError::RouteDomainUnverified,
                VerifyError::Claimed => VerifyProjectDomainError::RouteDomainClaimed,
                VerifyError::Unavailable => VerifyProjectDomainError::RouteBackendUnavailable,
                VerifyError::Database => VerifyProjectDomainError::DbFailure,
            })?;

        domain::find_for_project(&*self.database, project_id, domain_id)
            .await?
            .map(|domain| self.project_domain_info(domain))
            .ok_or(VerifyProjectDomainError::RouteDomainNotFound)
    }

    /// Removes one of the project's domains.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::DOMAINS_MANAGE`].
    #[route("/{domain_id}", method = DELETE)]
    #[error(
        auth::{permission_denied, unreachable},
        project::not_found,
        route::{domain_not_found, domain_in_use},
        db::failure <- [sql:*]
    )]
    async fn delete_project_domain(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        domain_id: i32,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteProjectDomainError>(
            project_id,
            ProjectPermissions::DOMAINS_MANAGE,
        )?;

        if domain::find_for_project(&*self.database, project_id, domain_id)
            .await?
            .is_none()
        {
            return Err(DeleteProjectDomainError::RouteDomainNotFound);
        }

        if route::count_for_domain(&*self.database, domain_id).await? > 0 {
            return Err(DeleteProjectDomainError::RouteDomainInUse);
        }

        domain::delete_for_project(&*self.database, project_id, domain_id).await?;

        self.sync_edge().await;

        Ok(())
    }
}
