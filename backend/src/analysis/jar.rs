use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest as _, Sha1};
use std::io::{Cursor, Read as _};
use zip::ZipArchive;

const MAX_METADATA_SIZE: u64 = 0x0010_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct JarInfo {
    pub(super) sha1: String,
    pub(super) mod_id: Option<String>,
    pub(super) name: Option<String>,
    pub(super) client_only: bool,
}

struct Metadata {
    mod_id: Option<String>,
    name: Option<String>,
    client_only: bool,
}

fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Option<String> {
    let entry = archive.by_name(name).ok()?;
    let mut content = String::new();
    entry
        .take(MAX_METADATA_SIZE)
        .read_to_string(&mut content)
        .ok()?;
    Some(content)
}

fn string_at(value: &Value, path: &[&str]) -> Option<String> {
    path.iter()
        .try_fold(value, |current, key| current.get(key))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn fabric(content: &str) -> Option<Metadata> {
    let value: Value = serde_json::from_str(content).ok()?;
    Some(Metadata {
        mod_id: string_at(&value, &["id"]),
        name: string_at(&value, &["name"]),
        client_only: string_at(&value, &["environment"]).as_deref() == Some("client"),
    })
}

fn quilt(content: &str) -> Option<Metadata> {
    let value: Value = serde_json::from_str(content).ok()?;
    Some(Metadata {
        mod_id: string_at(&value, &["quilt_loader", "id"]),
        name: string_at(&value, &["quilt_loader", "metadata", "name"]),
        client_only: string_at(&value, &["minecraft", "environment"]).as_deref() == Some("client"),
    })
}

fn forge(content: &str) -> Option<Metadata> {
    let table: toml::Table = content.parse().ok()?;
    let first = table
        .get("mods")
        .and_then(toml::Value::as_array)
        .and_then(|mods| mods.first());
    let text = |key: &str| {
        first
            .and_then(|entry| entry.get(key))
            .and_then(toml::Value::as_str)
            .map(ToOwned::to_owned)
    };
    Some(Metadata {
        mod_id: text("modId"),
        name: text("displayName"),
        client_only: table
            .get("clientSideOnly")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false),
    })
}

fn metadata(bytes: &[u8]) -> Option<Metadata> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;

    if let Some(found) = read_entry(&mut archive, "fabric.mod.json").and_then(|raw| fabric(&raw)) {
        return Some(found);
    }
    if let Some(found) = read_entry(&mut archive, "quilt.mod.json").and_then(|raw| quilt(&raw)) {
        return Some(found);
    }
    ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"]
        .into_iter()
        .find_map(|name| {
            let raw = read_entry(&mut archive, name)?;
            forge(&raw)
        })
}

pub(super) fn inspect(bytes: &[u8]) -> JarInfo {
    let sha1 = hex::encode(Sha1::digest(bytes));
    match metadata(bytes) {
        Some(found) => JarInfo {
            sha1,
            mod_id: found.mod_id,
            name: found.name,
            client_only: found.client_only,
        },
        None => JarInfo {
            sha1,
            mod_id: None,
            name: None,
            client_only: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_fabric_environment() {
        let found = fabric(r#"{"id":"sodium","name":"Sodium","environment":"client"}"#);
        assert!(found.as_ref().is_some_and(|meta| meta.client_only));
        assert_eq!(
            found.and_then(|meta| meta.mod_id).as_deref(),
            Some("sodium")
        );
    }

    #[test]
    fn reads_forge_client_side_only() {
        let found = forge(
            "clientSideOnly = true\n[[mods]]\nmodId = \"oculus\"\ndisplayName = \"Oculus\"\n",
        );
        assert!(found.as_ref().is_some_and(|meta| meta.client_only));
        assert_eq!(found.and_then(|meta| meta.name).as_deref(), Some("Oculus"));
    }

    #[test]
    fn treats_universal_mods_as_server_compatible() {
        let found = quilt(r#"{"quilt_loader":{"id":"qsl"},"minecraft":{"environment":"*"}}"#);
        assert!(found.is_some_and(|meta| !meta.client_only));
    }
}
