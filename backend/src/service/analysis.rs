use super::*;
use crate::Backend;
use crate::analysis::{AnalysisTrigger, ServerAnalysis, analysis_cache_key};
use crate::auth::Authentication;
use crate::auth::permissions::ServerPermissions;
use crate::db::server::ServerId;
use crate::service::analysis::analysis_service_error::{AnalyzeServerError, ServerAnalysisError};
use zelus::service;

#[service(path = "/server/{server_id}/analysis", tag = "analysis", no_sdk)]
pub(crate) impl AnalysisService for Backend {
    /// The most recent analysis of this server, if one ran in the last week.
    ///
    /// Besides manual runs, the backend analyses a server on its own when it
    /// stops and two minutes after each start, including restarts after a
    /// crash.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::FILES_READ`]. Findings from the console
    /// are only included with [`ServerPermissions::TERMINAL_READ`].
    #[route("", method = GET)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*], server::not_found)]
    async fn server_analysis(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
    ) -> Result<Option<ServerAnalysis>, _> {
        auth.require::<_, _, ServerAnalysisError>(server_id, ServerPermissions::FILES_READ)?;

        let analysis = self
            .load_shared::<ServerAnalysis>(&analysis_cache_key(server_id))
            .await?;
        Ok(analysis.map(|analysis| {
            if auth.has(server_id, ServerPermissions::TERMINAL_READ) {
                analysis
            } else {
                analysis.without_console()
            }
        }))
    }

    /// Looks for the reasons a server crashes or misbehaves.
    ///
    /// Scans the server's buffered console output and the template's log
    /// files for known problems such as running out of memory, ports that
    /// are already taken or a full disk. On Minecraft servers the latest log
    /// and a crash report from the last week are also sent to mclo.gs for
    /// analysis, and installed mods are checked for client-only and duplicate
    /// mods, using their metadata and Modrinth.
    ///
    /// A source that could not be read is listed with its status instead of
    /// failing the analysis. The result is kept for a week and returned by
    /// `GET /server/{id}/analysis`. Refused while another analysis of the
    /// server is running.
    ///
    /// # Permissions
    /// Requires [`ServerPermissions::FILES_READ`]. Findings from the console
    /// are only included with [`ServerPermissions::TERMINAL_READ`].
    #[route("", method = POST)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*], cache::failure <- [redis:*], server::{not_found, unavailable})]
    async fn analyze_server(
        &self,
        #[special] auth: Authentication,
        server_id: ServerId,
    ) -> Result<ServerAnalysis, _> {
        auth.require::<_, _, AnalyzeServerError>(server_id, ServerPermissions::FILES_READ)?;

        let server = self.find_server::<AnalyzeServerError>(server_id).await?;

        let analysis = self
            .run_server_analysis(&server, AnalysisTrigger::Manual)
            .await
            .ok_or(AnalyzeServerError::ServerUnavailable)?;
        Ok(if auth.has(server_id, ServerPermissions::TERMINAL_READ) {
            analysis
        } else {
            analysis.without_console()
        })
    }
}
