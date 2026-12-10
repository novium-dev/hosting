use reqwest::Client;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use tracing::error;

use crate::templates::games::minecraft::{MinecraftServerModification, VersionBuild, VersionCache};

#[derive(Deserialize)]
pub(crate) struct CanvasAPIBuildsResponse {
    pub(crate) builds: Vec<CanvasAPIBuild>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum CanvasAPIBuildResult {
    Success,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CanvasAPIBuild {
    pub(crate) result: CanvasAPIBuildResult,
    pub(crate) build_number: u16,
    pub(crate) download_url: Option<String>,
    pub(crate) channel_version: String,
}

pub(crate) async fn resolve(
    client: &Client,
    modification: &MinecraftServerModification,
    cache: &mut VersionCache,
    url: &str,
    project_name: &str,
) -> Result<(), ()> {
    let response: CanvasAPIBuildsResponse = client
        .get(format!("{url}api/v2/builds"))
        .query(&[("project", project_name)])
        .send()
        .await
        .inspect_err(|err| {
            error!("Unable to send canvas project {project_name:?} request: {err:?}");
        })
        .map_err(|_err| ())?
        .error_for_status()
        .inspect_err(|err| error!("Unable to get canvas project {project_name:?}: {err:?}"))
        .map_err(|_err| ())?
        .json()
        .await
        .inspect_err(|err| {
            error!("Unable to receive canvas project {project_name:?} response: {err:?}");
        })
        .map_err(|_err| ())?;

    let mut map: HashMap<String, HashSet<u16>> = HashMap::new();
    for build in response.builds {
        if build.result == CanvasAPIBuildResult::Success && build.download_url.is_some() {
            map.entry(build.channel_version)
                .or_default()
                .insert(build.build_number);
        }
    }

    for (ver, builds) in map {
        let Some(cache_entry) = cache.0.get_mut(&ver) else {
            continue;
        };
        let (Some(min), Some(max)) = (builds.iter().min(), builds.iter().max()) else {
            continue;
        };
        let exclude = (*min..=*max)
            .filter(|build| !builds.contains(build))
            .collect();
        cache_entry.3.insert(
            *modification,
            VersionBuild::Range(None, *min, *max, exclude),
        );
    }
    Ok(())
}
