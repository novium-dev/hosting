use crate::Backend;
use crate::auth::Authentication;
use crate::auth::permissions::ManagementPermissions;
use crate::db::project::ProjectId;
use crate::db::server::ServerId;
use crate::service::activity::{ActivityEntry, ActivityFilter};
use crate::service::admin::activity::activity_admin_service_error::{
    ListActivityError, UpdateActivityError,
};
use crate::service::*;
use crate::utils::{PageSplit, Paged};
use serde::{Deserialize, Serialize};
use sqlx::query;
use zelus::{define_path_variable, define_query_variable, service};

define_path_variable!(activity_id "The activity log entry ID");
define_query_variable!(event "Only include entries whose event starts with this prefix");
define_query_variable!(actor "Only include entries of this user");
define_query_variable!(server "Only include entries of this server");
define_query_variable!(project "Only include entries of this project that do not belong to one of its servers");

define_error!(activity {
    not_found("The specified activity log entry was not found" NOT_FOUND),
});

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct ActivityUpdate {
    pub(crate) hidden: bool,
}

#[service(path = "/admin/activity", tag = "activity", no_sdk)]
pub(crate) impl ActivityAdminService for Backend {
    /// Lists the activity log of the whole instance, including hidden entries, newest first.
    ///
    /// # Permissions
    /// Requires [`ManagementPermissions::ACTIVITY_VIEW`].
    #[route("", method = GET, raw, query = [ event, actor, server, project ])]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn list_activity(
        &self,
        #[special] auth: Authentication,
        #[special] page: Option<PageSplit>,
        event: Option<String>,
        actor: Option<i32>,
        server: Option<ServerId>,
        project: Option<ProjectId>,
    ) -> Result<Paged<ActivityEntry>, _> {
        auth.require::<_, _, ListActivityError>((), ManagementPermissions::ACTIVITY_VIEW)?;
        Ok(Self::query_activity(
            self,
            &auth,
            page,
            ActivityFilter {
                server,
                project,
                event,
                actor,
            },
        )
        .await?)
    }

    /// Hides an activity log entry from everyone without
    /// [`ManagementPermissions::ACTIVITY_VIEW`], or shows it again.
    ///
    /// # Permissions
    /// Requires [`ManagementPermissions::ACTIVITY_MANAGE`].
    #[route("/{activity_id}", method = PATCH)]
    #[error(auth::{permission_denied, unreachable}, activity::not_found, db::failure <- [sql:*])]
    async fn update_activity(
        &self,
        #[special] auth: Authentication,
        activity_id: i64,
        update: ActivityUpdate,
    ) -> Result<(), _> {
        auth.require::<_, _, UpdateActivityError>((), ManagementPermissions::ACTIVITY_MANAGE)?;
        let result = query!(
            "UPDATE activity_logs SET hidden = $1 WHERE id = $2",
            update.hidden,
            activity_id
        )
        .execute(&*self.database)
        .await?;
        if result.rows_affected() == 0 {
            return Err(UpdateActivityError::ActivityNotFound);
        }
        Ok(())
    }
}
