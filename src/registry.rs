//! Fetch and verify the signed public registry rank file, then join listed app
//! schemas for catalog advice. Rank bytes are authenticated with the pinned
//! registry list key. There is no unverified or cached fallback.

use app_identity_crypto::{
    github_repo, is_entry_revoked, load_interface_list, load_interface_list_bundle,
    verifying_key_from_base64, InterfaceList, LIST_CHANNELS, MAX_LIST_BYTES,
    MAX_SIGNED_INDEX_BYTES,
};
use clap::ValueEnum;
use schema_service_core::advice::CatalogSchema;
use schema_service_core::ranking::{rank_bundle_path, rank_document_path, RankDocument};
use schema_types::{expand_manifest_schema, DeclarativeSchemaDefinition};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Pinned registry list / rank verifying key (DEV and PROD share it).
const REGISTRY_LIST_KEY: &str = "3xySKyIR6nD2GjBXq15Jp6UtkasK2+OAhCUEvBd60sw=";
const PROD_REGISTRY_BUCKET: &str =
    "https://lastdb-app-registry-prod-152335099025.s3.us-east-1.amazonaws.com";
const DEV_ENVIRONMENTS_JSON_ENV: &str = "LASTDB_DEV_ENVIRONMENTS_JSON";
const DEV_ENVIRONMENTS_FILE_ENV: &str = "LASTDB_DEV_ENVIRONMENTS_FILE";
const DEV_REGISTRY_BUCKET_ENV: &str = "LASTDB_DEV_REGISTRY_BUCKET";
const MAX_DEV_CONFIG_BYTES: usize = 64 * 1024;

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, ValueEnum)]
pub(crate) enum Environment {
    Dev,
    #[default]
    Prod,
}

impl Environment {
    fn resolve_endpoint(self) -> Result<(String, String), String> {
        match self {
            Self::Prod => Ok((
                PROD_REGISTRY_BUCKET.to_owned(),
                REGISTRY_LIST_KEY.to_owned(),
            )),
            Self::Dev => resolve_dev_endpoint(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Prod => "prod",
        }
    }
}

fn bucket_from_url(raw: &str, source: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return Err(format!("{source} must start with https://"));
    };
    if rest.is_empty()
        || rest
            .chars()
            .any(|c| c.is_whitespace() || c == '?' || c == '#')
    {
        return Err(format!("{source} must be a valid https:// URL"));
    }
    let Some((authority, _)) = rest.split_once('/') else {
        if rest.contains('@') {
            return Err(format!("{source} must include a valid host"));
        }
        return Ok(trimmed.to_owned());
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(format!("{source} must include a valid host"));
    }
    if let Some(root) = trimmed.strip_suffix("/v1/lists") {
        return Ok(root.to_owned());
    }
    Err(format!(
        "{source} must be an https:// origin or end with /v1/lists"
    ))
}

fn expand_tilde(path: &Path) -> Result<PathBuf, String> {
    let Some(raw) = path.to_str().filter(|s| *s == "~" || s.starts_with("~/")) else {
        return Ok(path.to_path_buf());
    };
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            format!("cannot expand ~ in {DEV_ENVIRONMENTS_FILE_ENV}: HOME is not set")
        })?;
    Ok(if let Some(rest) = raw.strip_prefix("~/") {
        PathBuf::from(home).join(rest)
    } else {
        PathBuf::from(home)
    })
}

fn default_dev_config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("lastdb").join("dev-environments.json"))
}

fn read_dev_config_file(path: &Path, required: bool) -> Result<Option<String>, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !required => {
            return Ok(None);
        }
        Err(error) => {
            return Err(format!(
                "could not read DEV environments file {}: {error}",
                path.display()
            ));
        }
    };
    if !metadata.is_file() || metadata.len() > MAX_DEV_CONFIG_BYTES as u64 {
        return Err(format!(
            "DEV environments file {} must be a bounded regular file",
            path.display()
        ));
    }
    let file = OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_DEV_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.len() > MAX_DEV_CONFIG_BYTES {
        return Err(format!(
            "DEV environments file {} exceeds size limit",
            path.display()
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        format!(
            "DEV environments file {} is not valid UTF-8",
            path.display()
        )
    })?;
    Ok((!text.trim().is_empty()).then_some(text))
}

fn load_dev_config_json() -> Result<Option<String>, String> {
    match std::env::var(DEV_ENVIRONMENTS_JSON_ENV) {
        Ok(raw) => {
            if !raw.trim().is_empty() {
                return Ok(Some(raw));
            }
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(format!("{DEV_ENVIRONMENTS_JSON_ENV} is not valid UTF-8"));
        }
    }
    if let Some(raw_file) = std::env::var_os(DEV_ENVIRONMENTS_FILE_ENV) {
        if !raw_file.is_empty() {
            let path = expand_tilde(Path::new(&raw_file))?;
            return read_dev_config_file(&path, true);
        }
    }
    let Some(default_path) = default_dev_config_path() else {
        return Ok(None);
    };
    read_dev_config_file(&default_path, false)
}

fn resolve_dev_endpoint() -> Result<(String, String), String> {
    let explicit_bucket = match std::env::var(DEV_REGISTRY_BUCKET_ENV) {
        Ok(raw) => {
            let trimmed = raw.trim();
            (!trimmed.is_empty())
                .then(|| bucket_from_url(trimmed, DEV_REGISTRY_BUCKET_ENV))
                .transpose()?
        }
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(format!("{DEV_REGISTRY_BUCKET_ENV} is not valid UTF-8"));
        }
    };

    let Some(raw_json) = load_dev_config_json()? else {
        if let Some(bucket) = explicit_bucket {
            return Ok((bucket, REGISTRY_LIST_KEY.to_owned()));
        }
        return Err(format!(
            "DEV registry endpoint is not configured; set {DEV_ENVIRONMENTS_JSON_ENV} (or {DEV_REGISTRY_BUCKET_ENV} / ~/.config/lastdb/dev-environments.json)"
        ));
    };

    let parsed: Value = serde_json::from_str(&raw_json)
        .map_err(|_| format!("{DEV_ENVIRONMENTS_JSON_ENV} is not valid JSON"))?;
    let entry = if let Some(envs) = parsed.get("environments") {
        envs.as_object()
            .and_then(|map| map.get("dev"))
            .and_then(Value::as_object)
            .ok_or_else(|| {
                format!("{DEV_ENVIRONMENTS_JSON_ENV} is missing an environments.dev object")
            })?
    } else {
        parsed
            .as_object()
            .ok_or_else(|| format!("{DEV_ENVIRONMENTS_JSON_ENV} must be a JSON object"))?
    };

    let bucket = match explicit_bucket {
        Some(bucket) => bucket,
        None => {
            let index = entry
                .get("registry_index")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    format!("{DEV_ENVIRONMENTS_JSON_ENV} is missing dev registry_index")
                })?;
            bucket_from_url(index, "DEV registry_index")?
        }
    };
    let list_key = entry
        .get("registry_list_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(REGISTRY_LIST_KEY)
        .to_owned();
    Ok((bucket, list_key))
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

    /// Fetch and verify `v1/rank/{channel}/api/1/rank.signed.json`, falling back
    /// to `v1/rank/{channel}/api/1.json` + `.sig` when the atomic bundle is absent.
    pub(crate) fn load_rank(&self) -> Result<RankDocument, String> {
        let channel = self.channel.as_str();
        if !LIST_CHANNELS.contains(&channel) {
            return Err(format!("unsupported channel {channel}"));
        }
        let (bucket, list_key) = self.environment.resolve_endpoint()?;
        let trust = verifying_key_from_base64(&list_key)
            .map_err(|error| format!("pinned registry list key is invalid: {error}"))?;
        let bundle_url = format!("{bucket}/v1/rank/{}", rank_bundle_path(channel));
        match self.fetch_bytes_optional(&bundle_url, MAX_SIGNED_INDEX_BYTES as u64)? {
            Some(envelope_bytes) => RankDocument::load_bundle(&envelope_bytes, &trust, channel, 1),
            None => {
                let path = rank_document_path(channel);
                let url = format!("{bucket}/v1/rank/{path}");
                let (bytes, signature) = self.fetch_signed(&url)?;
                RankDocument::load(&bytes, &signature, &trust, channel, 1)
            }
        }
        .map_err(|error| {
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
        let mut skipped_apps = BTreeSet::new();
        for entry in &list.apps {
            if !needed.contains(entry.app_id.as_str()) {
                continue;
            }
            if entry.audience.as_deref() == Some("private") {
                skipped_apps.insert(entry.app_id.as_str());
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
            let skipped = row
                .apps
                .iter()
                .any(|app| skipped_apps.contains(app.as_str()))
                || row
                    .name
                    .split_once('/')
                    .is_some_and(|(owner, _)| skipped_apps.contains(owner));
            if !loaded.contains(row.name.as_str()) && !skipped {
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
        let (bucket, list_key) = self.environment.resolve_endpoint()?;
        let channel = self.channel.as_str();
        let trust = verifying_key_from_base64(&list_key)
            .map_err(|error| format!("pinned registry list key is invalid: {error}"))?;
        let bundle_url = format!("{bucket}/v1/lists/{channel}/api/1/releases.signed.json");
        let mut list = match self
            .fetch_bytes_optional(&bundle_url, MAX_SIGNED_INDEX_BYTES as u64)?
        {
            Some(envelope_bytes) => load_interface_list_bundle(&envelope_bytes, &trust, channel, 1),
            None => {
                let url = format!("{bucket}/v1/lists/{channel}/api/1.json");
                let (bytes, signature) = self.fetch_signed(&url)?;
                load_interface_list(&bytes, &signature, &trust, channel, 1)
            }
        }
        .map_err(|error| {
            format!(
                "registry list for {}/{} could not be verified: {error}",
                self.environment.label(),
                channel
            )
        })?;
        let revocations = list.revocations.clone();
        list.apps
            .retain(|entry| !is_entry_revoked(entry, &revocations));
        Ok(list)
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

    fn fetch_bytes_optional(&self, url: &str, limit: u64) -> Result<Option<Vec<u8>>, String> {
        let mut response = self
            .agent
            .get(url)
            .call()
            .map_err(|error| format!("could not fetch {url}: {error}"))?;
        let status = response.status().as_u16();
        if matches!(status, 403 | 404) {
            return Ok(None);
        }
        if status != 200 {
            return Err(format!("could not fetch {url}: HTTP {status}"));
        }
        response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map(Some)
            .map_err(|error| format!("could not read {url}: {error}"))
    }

    fn fetch_bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        self.fetch_bytes_optional(url, limit)?
            .ok_or_else(|| format!("could not fetch {url}: HTTP not found or forbidden"))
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
    let namespace = match schema.name.trim().split_once('/') {
        Some((namespace, _)) => namespace.to_owned(),
        None => app_id.to_owned(),
    };
    schema.normalize_owned_declaration("app_id", &namespace)?;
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
