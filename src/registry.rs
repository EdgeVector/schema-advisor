//! Fetch and verify the signed public registry rank file, then join listed app
//! schemas for catalog advice. Rank bytes are authenticated with the pinned
//! registry list key. There is no unverified or cached fallback.

use app_identity_crypto::{
    github_repo, verifying_key_from_base64, InterfaceList, LIST_CHANNELS, MAX_LIST_BYTES,
};
use clap::ValueEnum;
use schema_service_core::advice::CatalogSchema;
use schema_service_core::ranking::{rank_document_path, RankDocument};
use schema_types::{expand_manifest_schema, DeclarativeSchemaDefinition};
use serde_json::Value;
use std::collections::BTreeSet;
use std::time::Duration;

/// Pinned registry list / rank verifying key (DEV and PROD share it).
const REGISTRY_LIST_KEY: &str = "3xySKyIR6nD2GjBXq15Jp6UtkasK2+OAhCUEvBd60sw=";

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub(crate) enum Environment {
    Dev,
    #[default]
    Prod,
}

impl Environment {
    fn bucket(self) -> &'static str {
        // Official registry index hosts from LastDB's environments.json.
        match self {
            Self::Dev => "https://lastdb-app-registry-dev-152335099025.s3.us-east-1.amazonaws.com",
            Self::Prod => {
                "https://lastdb-app-registry-prod-152335099025.s3.us-east-1.amazonaws.com"
            }
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Prod => "prod",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub(crate) enum Channel {
    #[default]
    Stable,
    Next,
}

impl Channel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Next => "next",
        }
    }
}

/// Verified rank document plus owned schema definitions for catalog advice.
pub(crate) struct RegistrySnapshot {
    pub(crate) rank: RankDocument,
    definitions: Vec<DeclarativeSchemaDefinition>,
    meta: Vec<CatalogMeta>,
}

struct CatalogMeta {
    app_id: String,
    source: String,
    sha: String,
    channel: String,
    api_version: u32,
    schema_name: String,
}

impl RegistrySnapshot {
    /// Catalog rows with rank evidence attached by schema name.
    pub(crate) fn catalog(&self) -> Vec<CatalogSchema<'_>> {
        let by_name = self.rank.schemas_by_name();
        self.definitions
            .iter()
            .zip(self.meta.iter())
            .map(|(definition, meta)| CatalogSchema {
                definition,
                app_id: meta.app_id.as_str(),
                source: meta.source.as_str(),
                sha: meta.sha.as_str(),
                channel: meta.channel.as_str(),
                api_version: meta.api_version,
                rank: by_name.get(meta.schema_name.as_str()).copied(),
            })
            .collect()
    }
}

pub(crate) struct RegistryClient {
    agent: ureq::Agent,
    environment: Environment,
    channel: Channel,
}

impl RegistryClient {
    pub(crate) fn new(environment: Environment, channel: Channel) -> Self {
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            environment,
            channel,
        }
    }

    /// Fetch and verify `v1/rank/{channel}/api/1.json`. Failures are fatal.
    pub(crate) fn load_rank(&self) -> Result<RankDocument, String> {
        let channel = self.channel.as_str();
        if !LIST_CHANNELS.contains(&channel) {
            return Err(format!("unsupported channel {channel}"));
        }
        let path = rank_document_path(channel);
        let url = format!("{}/v1/rank/{path}", self.environment.bucket());
        let (bytes, signature) = self.fetch_signed(&url)?;
        let trust = verifying_key_from_base64(REGISTRY_LIST_KEY)
            .map_err(|error| format!("pinned registry list key is invalid: {error}"))?;
        RankDocument::load(&bytes, &signature, &trust, channel, 1).map_err(|error| {
            format!(
                "registry rank for {}/{} could not be verified: {error}",
                self.environment.label(),
                channel
            )
        })
    }

    /// Load the verified rank and, when it names schemas, the matching listed
    /// app manifests for `add_catalog_examples`.
    pub(crate) fn load_snapshot(&self) -> Result<RegistrySnapshot, String> {
        let rank = self.load_rank()?;
        if rank.schemas.is_empty() {
            return Ok(RegistrySnapshot {
                rank,
                definitions: Vec::new(),
                meta: Vec::new(),
            });
        }
        let list = self.load_list()?;
        let needed = ranked_app_ids(&rank);
        let mut definitions = Vec::new();
        let mut meta = Vec::new();
        for entry in &list.apps {
            if !needed.contains(entry.app_id.as_str()) {
                continue;
            }
            let manifest = self.fetch_manifest(entry)?;
            let schemas = manifest
                .get("schemas")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    format!(
                        "listed app {} at {} has no schemas array",
                        entry.app_id, entry.sha
                    )
                })?;
            for schema in schemas {
                let prepared = prepare_definition(&entry.app_id, schema).map_err(|error| {
                    format!(
                        "listed app {} schema could not be prepared: {error}",
                        entry.app_id
                    )
                })?;
                if rank.schema(&prepared.name).is_none() {
                    continue;
                }
                meta.push(CatalogMeta {
                    app_id: entry.app_id.clone(),
                    source: entry.source.clone(),
                    sha: entry.sha.clone(),
                    channel: entry.channel.clone(),
                    api_version: entry.api_version,
                    schema_name: prepared.name.clone(),
                });
                definitions.push(prepared);
            }
        }
        let loaded: BTreeSet<_> = meta.iter().map(|row| row.schema_name.as_str()).collect();
        for row in &rank.schemas {
            if !loaded.contains(row.name.as_str()) {
                return Err(format!(
                    "ranked schema {} has no matching listed definition",
                    row.name
                ));
            }
        }
        Ok(RegistrySnapshot {
            rank,
            definitions,
            meta,
        })
    }

    fn load_list(&self) -> Result<InterfaceList, String> {
        let channel = self.channel.as_str();
        let url = format!(
            "{}/v1/lists/{channel}/api/1.json",
            self.environment.bucket()
        );
        let (bytes, signature) = self.fetch_signed(&url)?;
        let trust = verifying_key_from_base64(REGISTRY_LIST_KEY)
            .map_err(|error| format!("pinned registry list key is invalid: {error}"))?;
        InterfaceList::load(&bytes, &signature, &trust, channel, 1).map_err(|error| {
            format!(
                "registry list for {}/{} could not be verified: {error}",
                self.environment.label(),
                channel
            )
        })
    }

    fn fetch_signed(&self, url: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
        let bytes = self.fetch_bytes(url, MAX_LIST_BYTES as u64)?;
        let signature = self.fetch_bytes(&format!("{url}.sig"), MAX_LIST_BYTES as u64)?;
        Ok((bytes, signature))
    }

    fn fetch_manifest(&self, entry: &app_identity_crypto::ListEntry) -> Result<Value, String> {
        let (owner, repo) = github_repo(&entry.source).ok_or_else(|| {
            format!(
                "listed app {} has a source that is not a public GitHub repository",
                entry.app_id
            )
        })?;
        let url = format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/{}/lastdb-app.json",
            entry.sha
        );
        let bytes = self.fetch_bytes(&url, MAX_MANIFEST_BYTES)?;
        serde_json::from_slice(&bytes).map_err(|error| {
            format!(
                "listed app {} manifest at {} is not JSON: {error}",
                entry.app_id, entry.sha
            )
        })
    }

    fn fetch_bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| format!("could not fetch {url}: {error}"))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!("could not fetch {url}: HTTP {status}"));
        }
        response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|error| format!("could not read {url}: {error}"))
    }
}

fn ranked_app_ids(rank: &RankDocument) -> BTreeSet<&str> {
    let mut apps = BTreeSet::new();
    for schema in &rank.schemas {
        for app in &schema.apps {
            apps.insert(app.as_str());
        }
        if let Some((owner, _)) = schema.name.split_once('/') {
            apps.insert(owner);
        }
    }
    apps
}

fn prepare_definition(app_id: &str, entry: &Value) -> Result<DeclarativeSchemaDefinition, String> {
    let mut raw = entry.clone();
    if let Some(object) = raw.as_object_mut() {
        object.remove("retention");
    }
    expand_manifest_schema(&mut raw)?;
    let mut schema: DeclarativeSchemaDefinition = serde_json::from_value(raw)
        .map_err(|error| format!("not a schema declaration: {error}"))?;
    schema.normalize_owned_declaration("app_id", app_id)?;
    Ok(schema)
}

/// JSON view of a verified rank document for `schema-advisor rank`.
pub(crate) fn rank_json(rank: &RankDocument) -> Result<Value, String> {
    serde_json::to_value(rank).map_err(|error| error.to_string())
}

/// Human-readable rank summary.
pub(crate) fn print_rank(rank: &RankDocument) {
    println!(
        "channel={} api_version={} seq={} generated_at={} apps={} schemas={}",
        rank.channel,
        rank.api_version,
        rank.seq,
        rank.generated_at,
        rank.apps.len(),
        rank.schemas.len()
    );
    for app in &rank.apps {
        println!(
            "  app {} score={} dependency={} reader_writer={} adoption={}",
            app.app_id,
            app.score,
            app.links.dependency,
            app.links.reader_writer,
            app.links.adoption
        );
    }
    for schema in &rank.schemas {
        println!(
            "  schema {} score={} apps={} dependency={} reader_writer={} adoption={}",
            schema.name,
            schema.score,
            schema.apps.len(),
            schema.links.dependency,
            schema.links.reader_writer,
            schema.links.adoption
        );
    }
}
