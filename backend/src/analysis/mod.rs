mod jar;
mod mclogs;
mod rules;
mod watch;

use crate::Backend;
use crate::db::server::{Server, ServerId};
use crate::utils::FileResponseExtension as _;
use crate::utils::files::is_regular_file;
use chrono::{DateTime, NaiveDateTime, Utc};
use core::time::Duration;
use daemon_common::service::files::files_service_error::{
    ServerDownloadFileError, ServerListFilesError,
};
use futures::StreamExt as _;
use jar::JarInfo;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use tokio::io::AsyncReadExt as _;
use tracing::warn;

const LOG_DOWNLOAD_LIMIT: u64 = 0x0200_0000;

const LOG_TAIL_BYTES: usize = 0x0040_0000;

const LOG_TAIL_LINES: usize = 25_000;

const CONSOLE_LIMIT: usize = 0x0010_0000;

const JAR_DOWNLOAD_LIMIT: u64 = 0x0400_0000;

const JAR_CONCURRENCY: usize = 4;

const MAX_JARS: usize = 512;

const JAR_CACHE_TTL: Duration = Duration::from_hours(24 * 7);

const RESULT_TTL: Duration = Duration::from_hours(24 * 7);

const LOCK_TTL: Duration = Duration::from_mins(5);

const CRASH_REPORT_MAX_AGE: chrono::TimeDelta = chrono::TimeDelta::days(7);

const CRASH_REPORT_DIRECTORY: &str = "crash-reports";

const MODS_DIRECTORY: &str = "mods";

const MINECRAFT_FEATURE: &str = "minecraft_monitor";

const MOD_FEATURES: [&str; 3] = [
    "minecraft_mods_fabric",
    "minecraft_mods_forge",
    "minecraft_mods_neoforge",
];

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FindingSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FindingCode {
    Mclogs,
    OutOfMemory,
    PortInUse,
    DiskFull,
    Segfault,
    JavaVersion,
    MissingLibrary,
    PermissionDenied,
    ClientModIgnored,
    ClientModUnsupported,
    DuplicateMod,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct FindingLine {
    pub(crate) number: u32,
    pub(crate) content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct AnalysisFinding {
    pub(crate) code: FindingCode,
    pub(crate) severity: FindingSeverity,
    pub(crate) source: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) solutions: Vec<String>,
    pub(crate) params: BTreeMap<String, String>,
    pub(crate) lines: Vec<FindingLine>,
    pub(crate) count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceKind {
    Console,
    Log,
    CrashReport,
    Mods,
    Mclogs,
    Modrinth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceStatus {
    Analyzed,
    Missing,
    TooLarge,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct AnalysisSource {
    pub(crate) kind: SourceKind,
    pub(crate) path: Option<String>,
    pub(crate) status: SourceStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct AnalysisDetail {
    pub(crate) label: String,
    pub(crate) value: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AnalysisTrigger {
    #[default]
    Manual,
    Stopped,
    Started,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct ServerAnalysis {
    pub(crate) analyzed_at: DateTime<Utc>,
    #[serde(default)]
    pub(crate) trigger: AnalysisTrigger,
    pub(crate) findings: Vec<AnalysisFinding>,
    pub(crate) details: Vec<AnalysisDetail>,
    pub(crate) sources: Vec<AnalysisSource>,
}

const CONSOLE_SOURCE: &str = "console";

impl ServerAnalysis {
    #[must_use]
    pub(crate) fn without_console(mut self) -> Self {
        self.findings
            .retain(|finding| !matches!(finding.source.as_deref(), None | Some(CONSOLE_SOURCE)));
        self.sources.retain(|source| {
            source.kind != SourceKind::Console && source.path.as_deref() != Some(CONSOLE_SOURCE)
        });
        self
    }
}

enum Fetched {
    Data(Vec<u8>),
    Missing,
    TooLarge,
    Failed,
}

impl Fetched {
    const fn status(&self) -> SourceStatus {
        match self {
            Self::Data(_) => SourceStatus::Analyzed,
            Self::Missing => SourceStatus::Missing,
            Self::TooLarge => SourceStatus::TooLarge,
            Self::Failed => SourceStatus::Failed,
        }
    }
}

struct Collector {
    findings: Vec<AnalysisFinding>,
    details: Vec<AnalysisDetail>,
    sources: Vec<AnalysisSource>,
}

impl Collector {
    fn source(&mut self, kind: SourceKind, path: Option<&str>, status: SourceStatus) {
        self.sources.push(AnalysisSource {
            kind,
            path: path.map(ToOwned::to_owned),
            status,
        });
    }

    fn add_rule_findings(&mut self, text: &str, source: Option<&str>) {
        for finding in rules::scan(text, source) {
            let known = self
                .findings
                .iter()
                .any(|existing| existing.code == finding.code);
            if !known {
                self.findings.push(finding);
            }
        }
    }

    fn add_details(&mut self, details: Vec<AnalysisDetail>) {
        for detail in details {
            if !self
                .details
                .iter()
                .any(|existing| existing.label == detail.label)
            {
                self.details.push(detail);
            }
        }
    }
}

fn params<const N: usize>(entries: [(&str, String); N]) -> BTreeMap<String, String> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn crash_report_time(name: &str) -> Option<NaiveDateTime> {
    let stamp = name.strip_prefix("crash-")?.get(..19)?;
    NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H.%M.%S").ok()
}

fn jar_cache_key(server: &Server, name: &str, size: u64) -> String {
    format!("analysis:jar:{}:{size}:{name}", server.id)
}

pub(crate) fn analysis_cache_key(server: ServerId) -> String {
    format!("analysis:result:{server}")
}

fn analysis_lock_key(server: ServerId) -> String {
    format!("analysis:lock:{server}")
}

struct ModJar {
    file: String,
    info: JarInfo,
}

impl ModJar {
    fn display_name(&self) -> String {
        self.info
            .name
            .clone()
            .or_else(|| self.info.mod_id.clone())
            .unwrap_or_else(|| self.file.clone())
    }
}

impl Backend {
    async fn fetch_file(server: &Server, path: &str, limit: u64) -> Fetched {
        match server
            .node
            .server_download_file(server.node_server_id, path.to_owned(), Some(limit))
            .await
        {
            Ok(response) => {
                let Some(stream) = response.into_data_stream() else {
                    return Fetched::Failed;
                };
                let mut data = Vec::new();
                match stream.reader().read_to_end(&mut data).await {
                    Ok(_) => Fetched::Data(data),
                    Err(err) => {
                        warn!("Failed to read {path} of server {}: {err:?}", server.id);
                        Fetched::Failed
                    }
                }
            }
            Err(ServerDownloadFileError::FileNotFound) => Fetched::Missing,
            Err(ServerDownloadFileError::FileLimitReached) => Fetched::TooLarge,
            Err(err) => {
                warn!("Failed to download {path} of server {}: {err:?}", server.id);
                Fetched::Failed
            }
        }
    }

    async fn list_regular_files(
        server: &Server,
        directory: &str,
    ) -> Result<Vec<(String, u64)>, SourceStatus> {
        match server
            .node
            .server_list_files(server.node_server_id, directory.to_owned())
            .await
        {
            Ok(entries) => Ok(entries
                .into_iter()
                .filter(|entry| is_regular_file(entry.mode))
                .map(|entry| (entry.name, entry.size))
                .collect()),
            Err(ServerListFilesError::FileNotFound) => Err(SourceStatus::Missing),
            Err(err) => {
                warn!(
                    "Failed to list {directory} of server {}: {err:?}",
                    server.id
                );
                Err(SourceStatus::Failed)
            }
        }
    }

    async fn fetch_console(collector: &mut Collector, server: &Server) -> Option<String> {
        match server.node.server_console(server.node_server_id).await {
            Ok(console) => Some(console),
            Err(err) => {
                warn!(
                    "Failed to read the console of server {}: {err:?}",
                    server.id
                );
                collector.source(SourceKind::Console, None, SourceStatus::Failed);
                None
            }
        }
    }

    async fn analyse_minecraft_log(
        &self,
        collector: &mut Collector,
        text: &str,
        source: &str,
        severity: FindingSeverity,
    ) {
        match mclogs::analyse(&self.http_client, text, source, severity).await {
            Ok(result) => {
                collector.source(SourceKind::Mclogs, Some(source), SourceStatus::Analyzed);
                collector.findings.extend(result.findings);
                collector.add_details(result.details);
            }
            Err(()) => collector.source(SourceKind::Mclogs, Some(source), SourceStatus::Failed),
        }
    }

    async fn analyse_log_files(
        &self,
        collector: &mut Collector,
        server: &Server,
        minecraft: bool,
    ) -> bool {
        let mut analysed_any = false;
        for path in server.template.log_files() {
            let fetched = Self::fetch_file(server, path, LOG_DOWNLOAD_LIMIT).await;
            collector.source(SourceKind::Log, Some(path), fetched.status());
            let Fetched::Data(data) = fetched else {
                continue;
            };
            let text = rules::strip_ansi(&String::from_utf8_lossy(&data));
            let text = rules::tail(&text, LOG_TAIL_BYTES, LOG_TAIL_LINES);
            if text.trim().is_empty() {
                continue;
            }
            analysed_any = true;
            if minecraft {
                self.analyse_minecraft_log(collector, text, path, FindingSeverity::Warning)
                    .await;
            }
            collector.add_rule_findings(text, Some(path));
        }
        analysed_any
    }

    async fn analyse_crash_report(&self, collector: &mut Collector, server: &Server) {
        let files = match Self::list_regular_files(server, CRASH_REPORT_DIRECTORY).await {
            Ok(files) => files,
            Err(SourceStatus::Missing) => return,
            Err(status) => {
                collector.source(
                    SourceKind::CrashReport,
                    Some(CRASH_REPORT_DIRECTORY),
                    status,
                );
                return;
            }
        };

        let cutoff = Utc::now().naive_utc() - CRASH_REPORT_MAX_AGE;
        let Some(latest) = files
            .into_iter()
            .filter_map(|(name, _size)| crash_report_time(&name).map(|time| (time, name)))
            .filter(|(time, _name)| *time >= cutoff)
            .max()
            .map(|(_time, name)| name)
        else {
            return;
        };

        let path = format!("{CRASH_REPORT_DIRECTORY}/{latest}");
        let fetched = Self::fetch_file(server, &path, LOG_DOWNLOAD_LIMIT).await;
        collector.source(SourceKind::CrashReport, Some(&path), fetched.status());
        let Fetched::Data(data) = fetched else {
            return;
        };
        let text = String::from_utf8_lossy(&data);
        let text = rules::tail(&text, LOG_TAIL_BYTES, LOG_TAIL_LINES);
        self.analyse_minecraft_log(collector, text, &path, FindingSeverity::Error)
            .await;
    }

    async fn inspect_jar(&self, server: &Server, name: String, size: u64) -> Option<ModJar> {
        let key = jar_cache_key(server, &name, size);
        if let Ok(Some(info)) = self.load_shared::<JarInfo>(&key).await {
            return Some(ModJar { file: name, info });
        }

        let path = format!("{MODS_DIRECTORY}/{name}");
        let Fetched::Data(data) = Self::fetch_file(server, &path, JAR_DOWNLOAD_LIMIT).await else {
            return None;
        };
        let info = tokio::task::spawn_blocking(move || jar::inspect(&data))
            .await
            .inspect_err(|err| warn!("Jar inspection task failed: {err:?}"))
            .ok()?;
        self.store_shared(&key, &info, JAR_CACHE_TTL).await;
        Some(ModJar { file: name, info })
    }

    async fn analyse_mods(&self, collector: &mut Collector, server: &Server) {
        let files = match Self::list_regular_files(server, MODS_DIRECTORY).await {
            Ok(files) => files,
            Err(status) => {
                collector.source(SourceKind::Mods, Some(MODS_DIRECTORY), status);
                return;
            }
        };

        let jars: Vec<ModJar> = futures::stream::iter(
            files
                .into_iter()
                .filter(|(name, _size)| name.to_lowercase().ends_with(".jar"))
                .take(MAX_JARS),
        )
        .map(|(name, size)| self.inspect_jar(server, name, size))
        .buffer_unordered(JAR_CONCURRENCY)
        .filter_map(core::future::ready)
        .collect()
        .await;
        collector.source(
            SourceKind::Mods,
            Some(MODS_DIRECTORY),
            SourceStatus::Analyzed,
        );

        let mut by_id: BTreeMap<&str, Vec<&ModJar>> = BTreeMap::new();
        for jar in &jars {
            if let Some(id) = jar.info.mod_id.as_deref() {
                by_id.entry(id).or_default().push(jar);
            }
        }
        for duplicates in by_id.values().filter(|entries| entries.len() > 1) {
            let mut files: Vec<&str> = duplicates.iter().map(|jar| jar.file.as_str()).collect();
            files.sort_unstable();
            let name = duplicates
                .first()
                .map_or_else(String::new, |jar| jar.display_name());
            collector.findings.push(AnalysisFinding {
                code: FindingCode::DuplicateMod,
                severity: FindingSeverity::Warning,
                source: Some(MODS_DIRECTORY.to_owned()),
                title: None,
                solutions: Vec::new(),
                params: params([("mod", name), ("files", files.join(", "))]),
                lines: Vec::new(),
                count: u32::try_from(files.len()).unwrap_or(u32::MAX),
            });
        }

        for jar in jars.iter().filter(|jar| jar.info.client_only) {
            collector.findings.push(AnalysisFinding {
                code: FindingCode::ClientModIgnored,
                severity: FindingSeverity::Info,
                source: Some(format!("{MODS_DIRECTORY}/{}", jar.file)),
                title: None,
                solutions: Vec::new(),
                params: params([("mod", jar.display_name()), ("file", jar.file.clone())]),
                lines: Vec::new(),
                count: 1,
            });
        }

        self.analyse_mods_on_modrinth(collector, &jars).await;
    }

    async fn analyse_mods_on_modrinth(&self, collector: &mut Collector, jars: &[ModJar]) {
        let candidates: HashMap<&str, &ModJar> = jars
            .iter()
            .filter(|jar| !jar.info.client_only)
            .map(|jar| (jar.info.sha1.as_str(), jar))
            .collect();
        if candidates.is_empty() {
            return;
        }

        let mut client = self.resource_client();
        let hashes: Vec<String> = candidates.keys().map(|hash| (*hash).to_owned()).collect();
        let identified = match client.identify_modrinth(&hashes).await {
            Ok(identified) => identified,
            Err(err) => {
                warn!("Failed to identify mods on Modrinth: {err:?}");
                collector.source(SourceKind::Modrinth, None, SourceStatus::Failed);
                return;
            }
        };

        let mut files_by_project: HashMap<String, Vec<&ModJar>> = HashMap::new();
        for (hash, (project, _version)) in identified {
            if let Some(jar) = candidates.get(hash.as_str()) {
                files_by_project.entry(project).or_default().push(jar);
            }
        }
        if files_by_project.is_empty() {
            collector.source(SourceKind::Modrinth, None, SourceStatus::Analyzed);
            return;
        }

        let mut ids: Vec<String> = files_by_project.keys().cloned().collect();
        ids.sort_unstable();
        let unsupported = match client.modrinth_server_unsupported(&ids).await {
            Ok(unsupported) => unsupported,
            Err(err) => {
                warn!("Failed to load Modrinth project sides: {err:?}");
                collector.source(SourceKind::Modrinth, None, SourceStatus::Failed);
                return;
            }
        };
        collector.source(SourceKind::Modrinth, None, SourceStatus::Analyzed);

        let mut reported: HashSet<&str> = HashSet::new();
        for project in &unsupported {
            for jar in files_by_project.get(&project.id).into_iter().flatten() {
                if !reported.insert(jar.file.as_str()) {
                    continue;
                }
                let mut entries =
                    params([("mod", project.title.clone()), ("file", jar.file.clone())]);
                if let Some(url) = &project.page_url {
                    entries.insert("url".to_owned(), url.clone());
                }
                collector.findings.push(AnalysisFinding {
                    code: FindingCode::ClientModUnsupported,
                    severity: FindingSeverity::Warning,
                    source: Some(format!("{MODS_DIRECTORY}/{}", jar.file)),
                    title: None,
                    solutions: Vec::new(),
                    params: entries,
                    lines: Vec::new(),
                    count: 1,
                });
            }
        }
    }

    pub(crate) async fn run_server_analysis(
        &self,
        server: &Server,
        trigger: AnalysisTrigger,
    ) -> Option<ServerAnalysis> {
        let lock = analysis_lock_key(server.id);
        if !self.try_lock(&lock, LOCK_TTL).await {
            return None;
        }

        let analysis = self.analyse_server(server, trigger).await;
        self.store_shared(&analysis_cache_key(server.id), &analysis, RESULT_TTL)
            .await;
        self.release_lock(&lock).await;

        Some(analysis)
    }

    async fn analyse_server(&self, server: &Server, trigger: AnalysisTrigger) -> ServerAnalysis {
        let mut collector = Collector {
            findings: Vec::new(),
            details: Vec::new(),
            sources: Vec::new(),
        };

        let features = server
            .template
            .enabled_features(self.cache.clone(), server.template_extra.clone())
            .await
            .inspect_err(|err| {
                warn!(
                    "Failed to read the features of server {}: {err:?}",
                    server.id
                );
            })
            .unwrap_or_default();
        let minecraft = features.contains(MINECRAFT_FEATURE);

        let log_analysed = self
            .analyse_log_files(&mut collector, server, minecraft)
            .await;

        if minecraft {
            self.analyse_crash_report(&mut collector, server).await;
        }

        if let Some(console) = Self::fetch_console(&mut collector, server).await {
            let text = rules::strip_ansi(&console);
            let text = rules::tail(&text, CONSOLE_LIMIT, LOG_TAIL_LINES);
            if text.trim().is_empty() {
                collector.source(SourceKind::Console, None, SourceStatus::Missing);
            } else {
                collector.source(SourceKind::Console, None, SourceStatus::Analyzed);
                if minecraft && !log_analysed {
                    self.analyse_minecraft_log(
                        &mut collector,
                        text,
                        CONSOLE_SOURCE,
                        FindingSeverity::Warning,
                    )
                    .await;
                }
                collector.add_rule_findings(text, None);
            }
        }

        if MOD_FEATURES
            .iter()
            .any(|feature| features.contains(feature))
        {
            self.analyse_mods(&mut collector, server).await;
        }

        collector.findings.sort_by_key(|finding| finding.severity);

        ServerAnalysis {
            analyzed_at: Utc::now(),
            trigger,
            findings: collector.findings,
            details: collector.details,
            sources: collector.sources,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(source: Option<&str>) -> AnalysisFinding {
        AnalysisFinding {
            code: FindingCode::OutOfMemory,
            severity: FindingSeverity::Error,
            source: source.map(ToOwned::to_owned),
            title: None,
            solutions: Vec::new(),
            params: BTreeMap::new(),
            lines: Vec::new(),
            count: 1,
        }
    }

    #[test]
    fn hides_console_findings() {
        let analysis = ServerAnalysis {
            analyzed_at: Utc::now(),
            trigger: AnalysisTrigger::Manual,
            findings: vec![
                finding(None),
                finding(Some(CONSOLE_SOURCE)),
                finding(Some("logs/latest.log")),
            ],
            details: Vec::new(),
            sources: vec![AnalysisSource {
                kind: SourceKind::Console,
                path: None,
                status: SourceStatus::Analyzed,
            }],
        }
        .without_console();
        let sources: Vec<_> = analysis
            .findings
            .iter()
            .map(|finding| finding.source.as_deref())
            .collect();
        assert_eq!(sources, vec![Some("logs/latest.log")]);
        assert!(analysis.sources.is_empty());
    }

    #[test]
    fn parses_crash_report_names() {
        assert!(crash_report_time("crash-2026-12-24_18.03.11-server.txt").is_some());
        assert!(crash_report_time("notes.txt").is_none());
    }
}
