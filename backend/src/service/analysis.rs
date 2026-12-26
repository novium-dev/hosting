use super::*;
use crate::Backend;
use crate::analysis::{ServerAnalysis, analysis_cache_key, analysis_lock_key};
use crate::auth::Authentication;
use crate::auth::permissions::ServerPermissions;
use crate::db::server::ServerId;
use crate::service::analysis::analysis_service_error::{AnalyzeServerError, ServerAnalysisError};
use core::time::Duration;
use serde::Deserialize;
use zelus::service;

const RESULT_TTL: Duration = Duration::from_hours(24 * 7);

const LOCK_TTL: Duration = Duration::from_mins(5);

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub(crate) struct AnalyzeServerPayload {
    #[serde(default)]
    console: Option<String>,
}

#[service(path = "/server/{server_id}/analysis", tag = "analysis", no_sdk)]
pub(crate) impl AnalysisService for Backend {
    /// The most recent analysis of this server, if one ran in the last week.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::FILES_READ`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*], server::not_found)]
    async fn server_analysis(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
    ) -> Result<Option<ServerAnalysis>, _> {
        auth.require::<_, _, ServerAnalysisError>(server_id, ServerPermissions::FILES_READ)?;

        Ok(self
            .load_shared::<ServerAnalysis>(&analysis_cache_key(server_id))
            .await?)
    }

    /// Looks for the reasons a server crashes or misbehaves.
    ///
    /// Scans the template's log files and the console output passed in
    /// `console` for known problems such as running out of memory, ports that
    /// are already taken or a full disk. On Minecraft servers the latest log
    /// and a crash report from the last week are also sent to mclo.gs for
    /// analysis, and installed mods are checked for client-only and duplicate
    /// mods, using their metadata and Modrinth.
    ///
    /// A source that could not be read is listed with its status instead of
    /// failing the analysis. The result is kept for a week and returned by
    /// `GET /server/{id}/analysis`.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::FILES_READ`].
    #[route("", method = POST)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*], server::{not_found, unavailable})]
    async fn analyze_server(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
        payload: AnalyzeServerPayload,
    ) -> Result<ServerAnalysis, _> {
        auth.require::<_, _, AnalyzeServerError>(server_id, ServerPermissions::FILES_READ)?;

        let server = self.find_server::<AnalyzeServerError>(server_id).await?;

        let lock = analysis_lock_key(server_id);
        if !self.try_lock(&lock, LOCK_TTL).await {
            return Err(AnalyzeServerError::ServerUnavailable);
        }

        let analysis = self.analyse_server(&server, payload.console).await;
        self.store_shared(&analysis_cache_key(server_id), &analysis, RESULT_TTL)
            .await;
        self.release_lock(&lock).await;

        Ok(analysis)
    }
}
