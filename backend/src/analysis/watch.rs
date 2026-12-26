use super::AnalysisTrigger;
use crate::Backend;
use crate::cluster::JOB_LOCK_TTL;
use crate::db::server::{ServerId, list_unsuspended_ids};
use chrono::Utc;
use core::time::Duration;
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use tracing::{debug, error, info};

const WATCH_LOCK: &str = "server_analysis_watch";

const WATCH_INTERVAL: Duration = Duration::from_mins(1);

const SEEN_TTL: Duration = Duration::from_hours(24);

const STARTUP_GRACE_MS: i64 = 120_000;

const STATUS_CONCURRENCY: usize = 8;

const RUNNING_LABELS: [&str; 5] = ["running", "degraded", "unhealthy", "starting", "restarting"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SeenState {
    running: bool,
    started: Option<i64>,
    analyzed_start: Option<i64>,
}

fn seen_key(server: ServerId) -> String {
    format!("analysis:seen:{server}")
}

fn next_trigger(
    previous: Option<&SeenState>,
    running: bool,
    started: Option<i64>,
    now_ms: i64,
) -> Option<AnalysisTrigger> {
    let previous = previous?;
    if previous.running && !running {
        return Some(AnalysisTrigger::Stopped);
    }
    let started = started?;
    let settled = now_ms.saturating_sub(started) >= STARTUP_GRACE_MS;
    (running && settled && previous.analyzed_start != Some(started))
        .then_some(AnalysisTrigger::Started)
}

impl Backend {
    async fn watch_server(&self, server_id: ServerId) {
        let Ok(Some(server)) = self.resolve_server(&*self.database, server_id).await else {
            return;
        };
        let Ok(status) = server.node.server_status(server.node_server_id).await else {
            return;
        };

        let running = RUNNING_LABELS.contains(&status.state.label.to_lowercase().as_str());
        let started = running.then_some(status.state.time).flatten();
        let key = seen_key(server_id);
        let previous = self.load_shared::<SeenState>(&key).await.ok().flatten();

        let trigger = next_trigger(
            previous.as_ref(),
            running,
            started,
            Utc::now().timestamp_millis(),
        );
        let mut analyzed_start = previous.and_then(|state| state.analyzed_start);

        if let Some(trigger) = trigger {
            debug!("Analysing server {server_id} after it {trigger:?}");
            if self
                .run_server_analysis(&server, None, trigger)
                .await
                .is_some()
                && trigger == AnalysisTrigger::Started
            {
                analyzed_start = started;
            }
        }

        self.store_shared(
            &key,
            &SeenState {
                running,
                started,
                analyzed_start,
            },
            SEEN_TTL,
        )
        .await;
    }

    async fn watch_servers(&self) -> Result<(), sqlx::Error> {
        let servers = list_unsuspended_ids(&*self.database).await?;
        futures::stream::iter(servers)
            .for_each_concurrent(STATUS_CONCURRENCY, |server| self.watch_server(server))
            .await;
        Ok(())
    }

    pub(crate) fn spawn_server_analysis_watch(&self) {
        let backend = self.clone();
        info!("Watching servers for automatic analysis");

        tokio::task::spawn(async move {
            loop {
                if backend.try_lock(WATCH_LOCK, JOB_LOCK_TTL).await {
                    let guard = backend.hold_lock(WATCH_LOCK.to_owned());

                    if let Err(err) = backend.watch_servers().await {
                        error!("Unable to watch servers for analysis: {err:?}");
                    }

                    drop(guard);
                    backend.release_lock(WATCH_LOCK).await;
                }

                tokio::time::sleep(WATCH_INTERVAL).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    fn seen(running: bool, analyzed_start: Option<i64>) -> SeenState {
        SeenState {
            running,
            started: None,
            analyzed_start,
        }
    }

    #[test]
    fn waits_for_a_first_observation() {
        assert_eq!(next_trigger(None, false, None, NOW), None);
    }

    #[test]
    fn analyses_a_stopped_server() {
        assert_eq!(
            next_trigger(Some(&seen(true, None)), false, None, NOW),
            Some(AnalysisTrigger::Stopped)
        );
    }

    #[test]
    fn analyses_each_start_once_after_startup() {
        let started = NOW - STARTUP_GRACE_MS;
        assert_eq!(
            next_trigger(Some(&seen(true, None)), true, Some(NOW - 1000), NOW),
            None
        );
        assert_eq!(
            next_trigger(Some(&seen(true, None)), true, Some(started), NOW),
            Some(AnalysisTrigger::Started)
        );
        assert_eq!(
            next_trigger(Some(&seen(true, Some(started))), true, Some(started), NOW),
            None
        );
    }
}
