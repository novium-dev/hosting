use super::rules::truncate_line;
use super::{AnalysisDetail, AnalysisFinding, FindingCode, FindingLine, FindingSeverity};
use core::time::Duration;
use reqwest::Client;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use std::collections::BTreeMap;
use tracing::warn;

const API: &str = "https://api.mclo.gs/1/analyse";

const TIMEOUT: Duration = Duration::from_secs(20);

const MAX_LINES_PER_FINDING: usize = 8;

#[derive(Debug, Deserialize)]
struct Response {
    analysis: Option<Analysis>,
}

#[derive(Debug, Deserialize)]
struct Analysis {
    #[serde(default)]
    problems: Vec<Problem>,
    #[serde(default)]
    information: Vec<Information>,
}

#[derive(Debug, Deserialize)]
struct Problem {
    message: String,
    #[serde(default)]
    counter: u32,
    entry: Option<Entry>,
    #[serde(default)]
    solutions: Vec<Solution>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    #[serde(default)]
    lines: Vec<Line>,
}

#[derive(Debug, Deserialize)]
struct Line {
    number: u32,
    content: String,
}

#[derive(Debug, Deserialize)]
struct Solution {
    message: String,
}

#[derive(Debug, Deserialize)]
struct Information {
    label: String,
    value: String,
}

pub(super) struct McLogsResult {
    pub(super) findings: Vec<AnalysisFinding>,
    pub(super) details: Vec<AnalysisDetail>,
}

pub(super) async fn analyse(
    client: &Client,
    content: &str,
    source: &str,
    severity: FindingSeverity,
) -> Result<McLogsResult, ()> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("content", content)
        .finish();

    let response = client
        .post(API)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|err| warn!("Failed to contact mclo.gs: {err:?}"))?;

    let status = response.status();
    if !status.is_success() {
        warn!("mclo.gs returned status {status}");
        return Err(());
    }

    let parsed: Response = response
        .json()
        .await
        .map_err(|err| warn!("Failed to parse the mclo.gs response: {err:?}"))?;

    let Some(analysis) = parsed.analysis else {
        return Ok(McLogsResult {
            findings: Vec::new(),
            details: Vec::new(),
        });
    };

    Ok(McLogsResult {
        findings: analysis
            .problems
            .into_iter()
            .map(|problem| AnalysisFinding {
                code: FindingCode::Mclogs,
                severity,
                source: Some(source.to_owned()),
                title: Some(problem.message),
                solutions: problem
                    .solutions
                    .into_iter()
                    .map(|solution| solution.message)
                    .collect(),
                params: BTreeMap::new(),
                lines: problem.entry.map_or_else(Vec::new, |entry| {
                    entry
                        .lines
                        .into_iter()
                        .take(MAX_LINES_PER_FINDING)
                        .map(|line| FindingLine {
                            number: line.number,
                            content: truncate_line(&line.content),
                        })
                        .collect()
                }),
                count: problem.counter.max(1),
            })
            .collect(),
        details: analysis
            .information
            .into_iter()
            .map(|information| AnalysisDetail {
                label: information.label,
                value: information.value,
            })
            .collect(),
    })
}
