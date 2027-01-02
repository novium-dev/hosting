use super::*;
use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::{AdminPermissions, Grant, ProjectPermissions};
use crate::auth::user::normalize_email;
use crate::db::project::{self, Member, Project, ProjectChanges, ProjectId, ProjectQuery};
use crate::db::user;
use crate::logo::{LOGO_MAX_BYTES, LogoFormat};
use crate::service::project::project_service_error::{
    CreateProjectError, DeleteProjectError, DeleteProjectLogoError, GetProjectError,
    ListProjectUsersError, RemoveProjectUserError, SetProjectLogoError, SetProjectUserError,
    UpdateProjectError, UploadProjectLogoError,
};
use crate::utils::name::display_name;
use crate::utils::{PageSplit, PageSplitExtension as _, Paged, SortOrder, search_pattern};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt as _;
use tracing::{error, warn};
use url::Url;
use zelus::types::DataStream;
use zelus::{define_query_variable, service};

define_query_variable!(own "Only include projects owned by or shared with the current user");
define_query_variable!(slug "The project slug to check for availability");

const SLUG_MAX_LENGTH: usize = 64;
const LOGO_URL_MAX_LENGTH: usize = 1024;

const RESERVED_SLUGS: &[&str] = &[
    "accept-invitation",
    "admin",
    "api",
    "auth",
    "create",
    "error",
    "login",
    "logout",
    "novium",
    "onboarding",
    "profile",
    "settings",
    "signin",
    "signout",
    "signup",
    "static",
];

fn is_valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= SLUG_MAX_LENGTH
        && slug
            .chars()
            .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '-')
        && !RESERVED_SLUGS.contains(&slug)
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ProjectInfo {
    pub(crate) id: ProjectId,
    pub(crate) slug: String,
    pub(crate) name: String,
    pub(crate) logo_url: Option<String>,
    pub(crate) owner: i32,
    pub(crate) owner_username: String,
    pub(crate) server_count: i64,
    pub(crate) permissions: Grant,
}

impl ProjectInfo {
    fn new(project: Project, auth: &Authentication) -> Self {
        Self {
            permissions: auth.project_grant(project.id),
            id: project.id,
            slug: project.slug,
            name: project.name,
            logo_url: project.logo_url,
            owner: project.owner,
            owner_username: project.owner_username,
            server_count: project.server_count,
        }
    }
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct ProjectUserInfo {
    pub(crate) id: i32,
    pub(crate) username: String,
    pub(crate) email: String,
    pub(crate) avatar_url: String,
    pub(crate) permissions: Grant,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

impl From<Member> for ProjectUserInfo {
    fn from(member: Member) -> Self {
        Self {
            id: member.id,
            username: member.username,
            email: member.email,
            avatar_url: member.avatar_url.unwrap_or_default(),
            permissions: member.permissions,
            expires_at: member.expires_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct SetProjectLogo {
    pub(crate) url: String,
}

#[derive(Debug, Copy, Clone, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProjectSort {
    Name,
    Slug,
    Owner,
    Servers,
}

impl ProjectSort {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Slug => "slug",
            Self::Owner => "owner",
            Self::Servers => "servers",
        }
    }
}

#[service(path = "/project", tag = "project", no_sdk)]
pub(crate) impl ProjectService for Backend {
    /// Lists projects the current user can access.
    #[route("", method = GET, raw, query = [own, search, sort, order])]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found)]
    async fn list_projects(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
        own: Option<bool>,
        search: Option<String>,
        sort: Option<ProjectSort>,
        order: Option<SortOrder>,
    ) -> Result<Paged<ProjectInfo>, _> {
        let visibility = auth.visible_projects(own.unwrap_or_default());
        let filter = ProjectQuery {
            visibility: &visibility,
            search: search_pattern(search),
            sort: sort.map_or("slug", ProjectSort::as_str),
            desc: order.unwrap_or_default().is_desc(),
        };

        let projects: Vec<_> = project::list(&*self.database, &filter, page)
            .await?
            .into_iter()
            .map(|project| ProjectInfo::new(project, &auth))
            .collect();

        let total = if page.is_some() {
            project::count(&*self.database, &filter).await?
        } else {
            i64::try_from(projects.len()).unwrap_or(i64::MAX)
        };

        Ok(Paged::from_total(page, total, projects))
    }

    /// Creates a new project owned by the current user, or, with
    /// [`AdminPermissions::USER_MANAGE`], another user.
    ///
    /// # Permissions
    /// Requires [`AdminPermissions::USER_MANAGE`] if `owner` is set.
    /// Requires [`AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS`] if this
    /// instance does not let users create projects themselves.
    #[route("", method = PUT)]
    #[error(db::failure <- [sql:*], auth::{unreachable, permission_denied}, project::{slug_invalid, name_invalid}, user::not_found <- [sql:not_found])]
    async fn create_project(
        &self,
        #[special] auth: Authentication,
        slug: String,
        name: String,
        owner: Option<i32>,
    ) -> Result<String, _> {
        if !self.config.projects.self_creation {
            auth.require::<_, _, CreateProjectError>(
                (),
                AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS,
            )?;
        }

        if !is_valid_slug(&slug) {
            return Err(CreateProjectError::ProjectSlugInvalid);
        }
        let name = display_name(&name).ok_or(CreateProjectError::ProjectNameInvalid)?;

        let owner = match owner {
            Some(owner) => {
                auth.require::<_, _, CreateProjectError>((), AdminPermissions::USER_MANAGE)?;
                if !user::exists(&*self.database, owner).await? {
                    return Err(CreateProjectError::UserNotFound);
                }
                owner
            }
            None => auth.user_id().ok_or(CreateProjectError::UserNotFound)?,
        };

        let id = ProjectId::generate();
        project::insert(&*self.database, id, &slug, &name, owner).await?;

        Ok(id.to_string())
    }

    /// Checks whether a project slug is already taken.
    #[route("/check-slug", method = GET, query = [slug])]
    #[error(db::failure <- [sql:*], auth::unreachable)]
    async fn check_project_slug(
        &self,
        #[special] _auth: Authentication,
        slug: String,
    ) -> Result<bool, _> {
        Ok(project::slug_taken(&*self.database, &slug).await?)
    }

    /// Shows a project.
    #[route("/{project_id}", method = GET)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found <- [sql:not_found])]
    async fn get_project(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<ProjectInfo, _> {
        auth.require::<_, _, GetProjectError>(project_id, ProjectPermissions::VIEW)?;

        let project = project::find(&*self.database, project_id)
            .await?
            .ok_or(GetProjectError::ProjectNotFound)?;

        Ok(ProjectInfo::new(project, &auth))
    }

    /// Updates project metadata.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::SETTINGS_MANAGE`].
    /// Requires [`AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS`] to change the
    /// name or the slug if this instance does not let users rename their own projects.
    /// Only the current owner or a holder of [`AdminPermissions::USER_MANAGE`]
    /// may transfer the ownership.
    #[route("/{project_id}", method = PATCH)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found <- [sql:not_found], slug_invalid, name_invalid}, user::not_found <- [sql:foreign_key])]
    async fn update_project(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        slug: Option<String>,
        name: Option<String>,
        owner: Option<i32>,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateProjectError>(project_id, ProjectPermissions::SETTINGS_MANAGE)?;

        if !self.config.projects.self_update && (slug.is_some() || name.is_some()) {
            auth.require::<_, _, UpdateProjectError>(
                (),
                AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS,
            )?;
        }

        if slug.as_deref().is_some_and(|slug| !is_valid_slug(slug)) {
            return Err(UpdateProjectError::ProjectSlugInvalid);
        }

        let name = name
            .map(|name| display_name(&name).ok_or(UpdateProjectError::ProjectNameInvalid))
            .transpose()?;

        if owner.is_some() && !auth.has((), AdminPermissions::USER_MANAGE) {
            let current = project::owner(&*self.database, project_id)
                .await?
                .ok_or(UpdateProjectError::ProjectNotFound)?;
            if auth.user_id() != Some(current) {
                return Err(UpdateProjectError::AuthPermissionDenied);
            }
        }

        let changes = ProjectChanges { slug, name, owner };
        if project::update(&*self.database, project_id, changes).await? {
            Ok(())
        } else {
            Err(UpdateProjectError::ProjectNotFound)
        }
    }

    /// Deletes an empty project.
    #[route("/{project_id}", method = DELETE)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found, not_empty <- [sql:foreign_key]})]
    async fn delete_project(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteProjectError>(project_id, ProjectPermissions::SETTINGS_MANAGE)?;

        let logo_url = project::delete(&*self.database, project_id)
            .await?
            .ok_or(DeleteProjectError::ProjectNotFound)?;

        remove_stored_logo(self, project_id, logo_url).await;

        Ok(())
    }

    /// Sets the project logo to an image hosted under one of the instance's
    /// trusted logo URLs.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::SETTINGS_MANAGE`].
    /// Requires [`AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS`] if this
    /// instance does not let users update their own projects.
    #[route("/{project_id}/logo", method = PUT)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found, logo_url_untrusted})]
    async fn set_project_logo(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        payload: SetProjectLogo,
    ) -> Result<(), _> {
        auth.require::<_, _, SetProjectLogoError>(project_id, ProjectPermissions::SETTINGS_MANAGE)?;

        if !self.config.projects.self_update {
            auth.require::<_, _, SetProjectLogoError>(
                (),
                AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS,
            )?;
        }

        let url = Url::parse(&payload.url)
            .ok()
            .filter(|url| {
                url.as_str().len() <= LOGO_URL_MAX_LENGTH && self.config.logos.is_trusted(url)
            })
            .ok_or(SetProjectLogoError::ProjectLogoUrlUntrusted)?;

        replace_logo(self, project_id, Some(url.as_str()))
            .await?
            .then_some(())
            .ok_or(SetProjectLogoError::ProjectNotFound)
    }

    /// Uploads an image as the project logo and returns its URL.
    ///
    /// The request body is the raw image: PNG, JPEG, GIF or WebP, at most 2 MiB.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::SETTINGS_MANAGE`].
    /// Requires [`AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS`] if this
    /// instance does not let users update their own projects.
    #[route("/{project_id}/logo", method = POST)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found, logo_invalid, logo_upload_disabled, logo_storage_failure})]
    async fn upload_project_logo(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        data: DataStream,
    ) -> Result<String, _> {
        auth.require::<_, _, UploadProjectLogoError>(
            project_id,
            ProjectPermissions::SETTINGS_MANAGE,
        )?;

        if !self.config.projects.self_update {
            auth.require::<_, _, UploadProjectLogoError>(
                (),
                AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS,
            )?;
        }

        let upload = self
            .config
            .logos
            .upload
            .as_ref()
            .ok_or(UploadProjectLogoError::ProjectLogoUploadDisabled)?;
        if !project::exists(&*self.database, project_id).await? {
            return Err(UploadProjectLogoError::ProjectNotFound);
        }

        let limit = u64::try_from(LOGO_MAX_BYTES).unwrap_or(u64::MAX);
        let mut content = Vec::new();
        data.reader()
            .take(limit.saturating_add(1))
            .read_to_end(&mut content)
            .await
            .map_err(|_err| UploadProjectLogoError::ProjectLogoInvalid)?;
        if content.len() > LOGO_MAX_BYTES {
            return Err(UploadProjectLogoError::ProjectLogoInvalid);
        }
        let format =
            LogoFormat::detect(&content).ok_or(UploadProjectLogoError::ProjectLogoInvalid)?;

        let url = upload
            .store(&self.http_client, project_id, format, content)
            .await
            .map_err(|err| {
                error!("Failed to store the logo of project {project_id}: {err:?}");
                UploadProjectLogoError::ProjectLogoStorageFailure
            })?;

        if !replace_logo(self, project_id, Some(&url)).await? {
            return Err(UploadProjectLogoError::ProjectNotFound);
        }

        Ok(url)
    }

    /// Removes the project logo.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::SETTINGS_MANAGE`].
    /// Requires [`AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS`] if this
    /// instance does not let users update their own projects.
    #[route("/{project_id}/logo", method = DELETE)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found)]
    async fn delete_project_logo(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
    ) -> Result<(), _> {
        auth.require::<_, _, DeleteProjectLogoError>(
            project_id,
            ProjectPermissions::SETTINGS_MANAGE,
        )?;

        if !self.config.projects.self_update {
            auth.require::<_, _, DeleteProjectLogoError>(
                (),
                AdminPermissions::INSTANCE_RESTRICTIONS_BYPASS,
            )?;
        }

        replace_logo(self, project_id, None)
            .await?
            .then_some(())
            .ok_or(DeleteProjectLogoError::ProjectNotFound)
    }

    /// Lists project members.
    #[route("/{project_id}/users", method = GET, raw)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::not_found)]
    async fn list_project_users(
        &self,
        #[special] auth: Authentication,
        #[special] mut page: Option<PageSplit>,
        project_id: ProjectId,
    ) -> Result<Paged<ProjectUserInfo>, _> {
        auth.require::<_, _, ListProjectUsersError>(project_id, ProjectPermissions::MEMBERS_VIEW)?;

        if !project::exists(&*self.database, project_id).await? {
            return Err(ListProjectUsersError::ProjectNotFound);
        }

        let owner = project::owner_member(&*self.database, project_id).await?;
        let members = project::members(&*self.database, project_id).await?;

        Ok(core::iter::once(owner)
            .chain(members)
            .map(ProjectUserInfo::from)
            .apply_pagesplit(&mut page)
            .collect_paged(page))
    }

    /// Sets project permissions for a user, identified by email.
    ///
    /// An `expires_at` timestamp limits the membership to that point in time;
    /// omitting it grants access until the member is removed. The project owner
    /// always holds every permission and cannot be changed.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::MEMBERS_MANAGE`]. Both the granted permissions
    /// and the member's current ones may never exceed your own. If your own membership
    /// expires, the grant must expire no later than yours.
    #[route("/{project_id}/users", method = PUT)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found, expiry_invalid, owner_immutable}, user::not_found <- [sql:not_found])]
    async fn set_project_user(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        email: String,
        permissions: Grant,
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<(), _> {
        auth.require::<_, _, SetProjectUserError>(project_id, ProjectPermissions::MEMBERS_MANAGE)?;
        let owner = project::owner(&*self.database, project_id)
            .await?
            .ok_or(SetProjectUserError::ProjectNotFound)?;

        if expires_at.is_some_and(|expires_at| expires_at <= Utc::now()) {
            return Err(SetProjectUserError::ProjectExpiryInvalid);
        }

        let user_id = user::id_by_email(&*self.database, &normalize_email(&email))
            .await?
            .ok_or(SetProjectUserError::UserNotFound)?;

        if user_id == owner {
            return Err(SetProjectUserError::ProjectOwnerImmutable);
        }

        let ceiling = auth.project_grant(project_id);
        let permissions = permissions.with_dependencies().project_scoped();
        let current = project::member_grant(&*self.database, project_id, user_id).await?;
        if !ceiling.contains(permissions) || !ceiling.contains(current) {
            return Err(SetProjectUserError::AuthPermissionDenied);
        }

        if let Some(caller) = auth.user_id()
            && let Some(limit) = project::member_expiry(&*self.database, project_id, caller).await?
            && expires_at.is_none_or(|expires_at| expires_at > limit)
        {
            return Err(SetProjectUserError::AuthPermissionDenied);
        }

        project::set_member(
            &*self.database,
            project_id,
            user_id,
            permissions,
            expires_at,
        )
        .await?;

        Ok(())
    }

    /// Removes a project member.
    ///
    /// The project owner cannot be removed.
    ///
    /// # Permissions
    /// Requires [`ProjectPermissions::MEMBERS_MANAGE`]. The member's permissions may
    /// never exceed your own.
    #[route("/{project_id}/users/{user_id}", method = DELETE)]
    #[error(db::failure <- [sql:*], auth::{permission_denied, unreachable}, project::{not_found, owner_immutable})]
    async fn remove_project_user(
        &self,
        #[special] auth: Authentication,
        project_id: ProjectId,
        user_id: i32,
    ) -> Result<(), _> {
        auth.require::<_, _, RemoveProjectUserError>(
            project_id,
            ProjectPermissions::MEMBERS_MANAGE,
        )?;

        let owner = project::owner(&*self.database, project_id)
            .await?
            .ok_or(RemoveProjectUserError::ProjectNotFound)?;
        if owner == user_id {
            return Err(RemoveProjectUserError::ProjectOwnerImmutable);
        }

        let current = project::member_grant(&*self.database, project_id, user_id).await?;
        if !auth.project_grant(project_id).contains(current) {
            return Err(RemoveProjectUserError::AuthPermissionDenied);
        }

        project::remove_member(&*self.database, project_id, user_id).await?;

        Ok(())
    }
}

async fn replace_logo(
    backend: &Backend,
    project_id: ProjectId,
    logo_url: Option<&str>,
) -> Result<bool, sqlx::Error> {
    let Some(previous) = project::replace_logo(&*backend.database, project_id, logo_url).await?
    else {
        return Ok(false);
    };

    if previous.as_deref() != logo_url {
        remove_stored_logo(backend, project_id, previous).await;
    }

    Ok(true)
}

async fn remove_stored_logo(backend: &Backend, project_id: ProjectId, logo_url: Option<String>) {
    let (Some(upload), Some(logo_url)) = (backend.config.logos.upload.as_ref(), logo_url) else {
        return;
    };

    if let Err(err) = upload
        .remove(&backend.http_client, project_id, &logo_url)
        .await
    {
        warn!("Failed to remove the stored logo of project {project_id}: {err:?}");
    }
}
