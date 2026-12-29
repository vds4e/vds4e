//! OCI (Open Container Initiative) artifact client for device packages.
//!
//! Implements the OCI Distribution Specification for pushing and pulling
//! device package archives to/from registries such as ghcr.io.

use std::{
    collections::HashMap,
    fs,
    io::Write as _,
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use vds_core::device_package::DevicePackage;

use crate::{
    package::{MAX_PACKAGE_BYTES, extract_device_package, pack_device_package},
    sha256::{sha256_file, sha256_hex},
};

const DEFAULT_REGISTRY: &str = "ghcr.io";
/// Seconds one registry request may take.
const REQUEST_TIMEOUT_SECONDS: &str = "120";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

pub const OCI_MANIFEST_MEDIA_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
pub const VDS4E_CONFIG_MEDIA_TYPE: &str = "application/vnd.vds4e.device-package.config.v1+json";
pub const VDS4E_LAYER_MEDIA_TYPE: &str = "application/vnd.vds4e.device-package.layer.v1.tar+gzip";

/// Parsed OCI reference (e.g. `ghcr.io/org/my-device:0.1.0`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OciReference {
    pub registry: String,
    pub repository: String,
    pub tag: String,
}

impl OciReference {
    /// Parses an image reference string.
    ///
    /// # Errors
    /// Returns an error if the reference is empty or invalid.
    pub fn parse(reference: &str) -> Result<Self, String> {
        let reference = reference.trim();
        if reference.is_empty() {
            return Err("OCI reference cannot be empty".to_owned());
        }

        let (image_part, tag) = match reference.rsplit_once(':') {
            Some((rest, tag)) if !rest.is_empty() && !tag.contains('/') => (rest, tag),
            _ => (reference, "latest"),
        };

        let parts: Vec<&str> = image_part.split('/').collect();
        let (registry, repository) = if parts.len() > 1
            && (parts[0].contains('.') || parts[0].contains(':') || parts[0] == "localhost")
        {
            (parts[0].to_owned(), parts[1..].join("/"))
        } else {
            (DEFAULT_REGISTRY.to_owned(), image_part.to_owned())
        };

        if repository.is_empty() {
            return Err(format!("invalid OCI repository in '{reference}'"));
        }

        Ok(Self {
            registry,
            repository,
            tag: tag.to_owned(),
        })
    }

    #[must_use]
    pub fn full_name(&self) -> String {
        format!("{}/{}:{}", self.registry, self.repository, self.tag)
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OciDescriptor {
    pub media_type: String,
    pub size: u64,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<HashMap<String, String>>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OciManifest {
    pub schema_version: u32,
    pub media_type: String,
    pub config: OciDescriptor,
    pub layers: Vec<OciDescriptor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<HashMap<String, String>>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Eq, PartialEq)]
pub struct DevicePackageConfig {
    pub id: String,
    pub version: String,
    pub bus: String,
    pub display_name: String,
}

/// Resolves a token from parameter, environment variables, or `.env` file.
#[must_use]
pub fn resolve_token(token: Option<&str>) -> Option<String> {
    if let Some(t) = token.map(str::trim).filter(|s| !s.is_empty()) {
        return Some((*t).to_owned());
    }
    if let Ok(t) = std::env::var("VDS_REGISTRY_TOKEN")
        && !t.trim().is_empty()
    {
        return Some(t.trim().to_owned());
    }
    if let Ok(t) = std::env::var("GITHUB_TOKEN")
        && !t.trim().is_empty()
    {
        return Some(t.trim().to_owned());
    }
    if let Ok(content) = fs::read_to_string(".env") {
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'').trim();
                if (key == "VDS_REGISTRY_TOKEN" || key == "GITHUB_TOKEN" || key == "CR_PAT")
                    && !val.is_empty()
                {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

/// Selects the credential to present to one registry.
///
/// Ambient credentials (environment, `.env`) are GitHub tokens, so they are only
/// ever sent to `ghcr.io`; any other host needs an explicit `--token`.
fn registry_credential(registry: &str, explicit: Option<&str>) -> Option<String> {
    let explicit = explicit.map(str::trim).filter(|token| !token.is_empty());
    if registry == DEFAULT_REGISTRY {
        resolve_token(explicit)
    } else {
        explicit.map(str::to_owned)
    }
}

/// Whether the registry is this machine, written literally. Only then is plain
/// HTTP used, as other OCI clients do.
fn is_loopback_registry(registry: &str) -> bool {
    if let Ok(address) = registry.parse::<SocketAddr>() {
        return address.ip().is_loopback();
    }
    let (host, port) = registry
        .split_once(':')
        .map_or((registry, None), |(host, port)| (host, Some(port)));
    port.is_none_or(|port| port.parse::<u16>().is_ok())
        && (host == "localhost"
            || host
                .parse::<Ipv4Addr>()
                .is_ok_and(|address| address.is_loopback()))
}

fn registry_url(registry: &str) -> String {
    let scheme = if is_loopback_registry(registry) {
        "http"
    } else {
        "https"
    };
    format!("{scheme}://{registry}")
}

/// A curl command restricted to the protocols allowed for `registry`.
fn curl(registry: &str) -> Command {
    let protocols = if is_loopback_registry(registry) {
        "=http,https"
    } else {
        "=https"
    };
    let mut command = Command::new("curl");
    command
        .args(["--silent", "--show-error", "--globoff"])
        .args(["--proto", protocols, "--proto-redir", protocols])
        .args(["--max-time", REQUEST_TIMEOUT_SECONDS]);
    if is_loopback_registry(registry) {
        command.args(["--noproxy", "*"]);
    }
    command
}

enum Credential<'a> {
    Basic(&'a str, &'a str),
    Bearer(&'a str),
}

impl Credential<'_> {
    /// The credential as a curl config line.
    fn config(&self) -> Result<String, String> {
        let (option, value) = match self {
            Self::Basic(user, token) => ("user", format!("{user}:{token}")),
            Self::Bearer(token) => ("header", format!("Authorization: Bearer {token}")),
        };
        if value.chars().any(char::is_control) {
            return Err("the registry credential contains control characters".to_owned());
        }
        let value = value.replace('\\', "\\\\").replace('"', "\\\"");
        Ok(format!("{option} = \"{value}\"\n"))
    }
}

/// Runs curl. A credential is passed as a config on stdin, because other local
/// users can read process arguments.
fn run_curl(command: &mut Command, credential: Option<&Credential>) -> Result<Output, String> {
    let failed = |err: std::io::Error| format!("failed to invoke curl: {err}");
    let config = credential.map(Credential::config).transpose()?;
    if config.is_some() {
        command.args(["--config", "-"]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let (Some(mut stdin), Some(config)) = (child.stdin.take(), config) {
        stdin.write_all(config.as_bytes()).map_err(failed)?;
    }
    child.wait_with_output().map_err(failed)
}

struct Response {
    status: u16,
    body: Vec<u8>,
}

impl Response {
    /// A short excerpt of the body for error messages.
    fn excerpt(&self) -> String {
        let text = String::from_utf8_lossy(&self.body);
        let excerpt = text.trim().chars().take(200).collect::<String>();
        format!("HTTP {} {excerpt}", self.status)
    }
}

/// Performs one request and reports the final HTTP status.
fn request(
    command: &mut Command,
    url: &str,
    credential: Option<&Credential>,
) -> Result<Response, String> {
    command.args(["--write-out", "\n%{http_code}"]).arg(url);
    let output = run_curl(command, credential)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let mut body = output.stdout;
    let split = body.iter().rposition(|byte| *byte == b'\n').unwrap_or(0);
    let status = std::str::from_utf8(&body[split..])
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .ok_or_else(|| "curl did not report an HTTP status".to_owned())?;
    body.truncate(split);
    Ok(Response { status, body })
}

/// A private temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("vds4e-oci-{}", unique()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|err| format!("failed to create '{}': {err}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A name no other call or process uses.
fn unique() -> String {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let next = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{next}", std::process::id())
}

/// Fetches an authentication Bearer token for accessing an OCI repository.
/// `None` means the registry has no token service and is used anonymously.
///
/// # Errors
/// Returns an error if the token request fails.
pub fn fetch_bearer_token(
    reference: &OciReference,
    actions: &str,
    token: Option<&str>,
) -> Result<Option<String>, String> {
    let token_url = format!(
        "{}/token?service={}&scope=repository:{}:{actions}",
        registry_url(&reference.registry),
        reference.registry,
        reference.repository,
    );
    let auth_token = registry_credential(&reference.registry, token);
    let username = reference.repository.split('/').next().unwrap_or("token");
    let credential = auth_token
        .as_deref()
        .map(|token| Credential::Basic(username, token));
    let response = request(
        &mut curl(&reference.registry),
        &token_url,
        credential.as_ref(),
    )?;
    match response.status {
        200..=299 => Ok(serde_json::from_slice::<serde_json::Value>(&response.body)
            .ok()
            .and_then(|json| Some(json.get("token")?.as_str()?.to_owned()))),
        404 => Ok(None),
        _ => Err(format!(
            "authentication to {} failed: {}",
            reference.registry,
            response.excerpt()
        )),
    }
}

/// The manifest published under the reference, or `None` when there is none.
fn fetch_manifest(
    target: &OciReference,
    bearer_token: Option<&str>,
    treat_denied_as_missing: bool,
) -> Result<Option<OciManifest>, String> {
    let url = format!(
        "{}/v2/{}/manifests/{}",
        registry_url(&target.registry),
        target.repository,
        target.tag
    );
    let mut command = curl(&target.registry);
    command
        .arg("--location")
        .args(["--max-filesize", &MAX_MANIFEST_BYTES.to_string()])
        .arg("-H")
        .arg(format!("Accept: {OCI_MANIFEST_MEDIA_TYPE}"));
    let failed = |reason: String| {
        format!(
            "failed to fetch manifest for {}: {reason}",
            target.full_name()
        )
    };
    let response = request(
        &mut command,
        &url,
        bearer_token.map(Credential::Bearer).as_ref(),
    )
    .map_err(failed)?;
    match response.status {
        200 => serde_json::from_slice(&response.body)
            .map(Some)
            .map_err(|err| format!("invalid OCI manifest received: {err}")),
        404 => Ok(None),
        403 if treat_denied_as_missing => Ok(None),
        _ => Err(failed(response.excerpt())),
    }
}

/// Downloads the package layer of a manifest and verifies its digest.
fn download_layer(
    target: &OciReference,
    manifest: &OciManifest,
    archive: &Path,
    bearer_token: Option<&str>,
) -> Result<(), String> {
    let layer = package_layer(manifest)?;
    if layer.size > MAX_PACKAGE_BYTES {
        return Err(format!(
            "package layer is {} bytes; the limit is {MAX_PACKAGE_BYTES}",
            layer.size
        ));
    }
    // The digest becomes part of a URL: accept nothing but its own form.
    let expected = layer
        .digest
        .strip_prefix("sha256:")
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| format!("unsupported layer digest '{}'", layer.digest))?;
    let url = format!(
        "{}/v2/{}/blobs/{}",
        registry_url(&target.registry),
        target.repository,
        layer.digest
    );
    let mut command = curl(&target.registry);
    command
        .arg("--location")
        .args(["--max-filesize", &MAX_PACKAGE_BYTES.to_string()])
        .arg("--output")
        .arg(archive);
    let failed = |reason: String| format!("failed to download blob {}: {reason}", layer.digest);
    let response = request(
        &mut command,
        &url,
        bearer_token.map(Credential::Bearer).as_ref(),
    )
    .map_err(failed)?;
    if response.status != 200 {
        return Err(failed(format!("HTTP {}", response.status)));
    }
    let actual = sha256_file(archive)?;
    if actual != expected {
        return Err(format!(
            "digest mismatch! expected sha256:{expected}, got sha256:{actual}"
        ));
    }
    Ok(())
}

fn package_layer(manifest: &OciManifest) -> Result<&OciDescriptor, String> {
    manifest
        .layers
        .iter()
        .find(|l| l.media_type == VDS4E_LAYER_MEDIA_TYPE || l.media_type.contains("tar+gzip"))
        .ok_or_else(|| "no device package layer (.tar.gz) found in manifest".to_owned())
}

/// Whether two extracted packages hold the same files with the same content.
/// Archive bytes may differ between `tar` and `gzip` versions; files may not.
fn same_files(left: &Path, right: &Path) -> std::io::Result<bool> {
    let names = |directory: &Path| {
        let mut names = fs::read_dir(directory)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        names.sort();
        Ok::<_, std::io::Error>(names)
    };
    let entries = names(left)?;
    if entries != names(right)? {
        return Ok(false);
    }
    for name in entries {
        let (left, right) = (left.join(&name), right.join(&name));
        let same = match (left.is_dir(), right.is_dir()) {
            (true, true) => same_files(&left, &right)?,
            (false, false) => fs::read(&left)? == fs::read(&right)?,
            _ => false,
        };
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

fn package_annotations(config: &DevicePackageConfig) -> HashMap<String, String> {
    let mut annotations = HashMap::new();
    annotations.insert(
        "org.opencontainers.image.title".to_owned(),
        format!("{}-{}.tar.gz", config.id, config.version),
    );
    annotations.insert(
        "org.opencontainers.image.version".to_owned(),
        config.version.clone(),
    );
    annotations.insert("dev.vds4e.package.id".to_owned(), config.id.clone());
    annotations.insert("dev.vds4e.package.bus".to_owned(), config.bus.clone());
    let source_repo = std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|repo| !repo.trim().is_empty())
        .map_or_else(
            || "https://github.com/vds4e/vds4e".to_owned(),
            |repo| format!("https://github.com/{}", repo.trim()),
        );
    annotations.insert("org.opencontainers.image.source".to_owned(), source_repo);
    annotations
}

/// Pushes a device package (either as directory or .tar.gz archive) to an OCI registry.
/// A tag that already holds the same files is left as it is.
///
/// # Errors
/// Returns an error if packaging, authentication, or blob/manifest upload fails,
/// or the tag already holds different content.
pub fn push_device_package(
    target: &OciReference,
    source_path: &Path,
    token: Option<&str>,
) -> Result<(), String> {
    let scratch = Scratch::new()?;
    let archive_path = if source_path.is_dir() {
        pack_device_package(source_path, Some(&scratch.0))?
    } else {
        source_path.to_path_buf()
    };

    let layer_size = fs::metadata(&archive_path)
        .map_err(|err| format!("failed to get archive size: {err}"))?
        .len();
    let layer_checksum = sha256_file(&archive_path)?;
    let layer_digest = format!("sha256:{layer_checksum}");

    // Inspect package to build config
    let local = scratch.0.join("local");
    extract_device_package(&archive_path, &local)?;
    let pkg = DevicePackage::load(&local).map_err(|err| err.to_string())?;
    let manifest = pkg.manifest();

    let config = DevicePackageConfig {
        id: manifest.metadata.id.clone(),
        version: manifest.metadata.version.clone(),
        bus: manifest.spec.bus.kind.as_str().to_owned(),
        display_name: manifest.metadata.display_name.clone(),
    };

    let config_json = serde_json::to_vec(&config).map_err(|err| err.to_string())?;
    let config_size = config_json.len() as u64;
    let config_digest = format!("sha256:{}", sha256_hex(&config_json));

    let bearer_token = fetch_bearer_token(target, "pull,push", token)?;

    if let Some(published) = fetch_manifest(target, bearer_token.as_deref(), true)? {
        if package_layer(&published)?.digest != layer_digest {
            let archive = scratch.0.join("published.tar.gz");
            let extracted = scratch.0.join("published");
            download_layer(target, &published, &archive, bearer_token.as_deref())?;
            extract_device_package(&archive, &extracted)?;
            if !same_files(&local, &extracted).map_err(|err| err.to_string())? {
                return Err(format!(
                    "{} is already published with different content; publish a new version",
                    target.full_name()
                ));
            }
        }
        println!(
            "{} is already published with the same content",
            target.full_name()
        );
        return Ok(());
    }

    println!("uploading layer {layer_digest} ({layer_size} bytes)...");
    upload_blob(
        target,
        &layer_digest,
        &archive_path,
        bearer_token.as_deref(),
    )?;

    println!("uploading config {config_digest}...");
    let config_file = scratch.0.join("config.json");
    fs::write(&config_file, &config_json).map_err(|err| err.to_string())?;
    upload_blob(
        target,
        &config_digest,
        &config_file,
        bearer_token.as_deref(),
    )?;
    // Create OCI Manifest
    let annotations = package_annotations(&config);
    let oci_manifest = OciManifest {
        schema_version: 2,
        media_type: OCI_MANIFEST_MEDIA_TYPE.to_owned(),
        config: OciDescriptor {
            media_type: VDS4E_CONFIG_MEDIA_TYPE.to_owned(),
            size: config_size,
            digest: config_digest,
            annotations: None,
        },
        layers: vec![OciDescriptor {
            media_type: VDS4E_LAYER_MEDIA_TYPE.to_owned(),
            size: layer_size,
            digest: layer_digest,
            annotations: Some(annotations.clone()),
        }],
        annotations: Some(annotations),
    };

    let manifest_bytes = serde_json::to_vec_pretty(&oci_manifest).map_err(|err| err.to_string())?;
    let manifest_file = scratch.0.join("manifest.json");
    fs::write(&manifest_file, manifest_bytes).map_err(|err| err.to_string())?;
    upload_manifest(target, &manifest_file, bearer_token.as_deref())?;

    println!("successfully published {}", target.full_name());
    Ok(())
}

/// Where to send blob bytes, and whether the registry credential may go there.
fn upload_location(registry: &str, location: &str) -> Result<(String, bool), String> {
    let base = registry_url(registry);
    if location.starts_with('/') {
        return Ok((format!("{base}{location}"), true));
    }
    let same_origin = location
        .strip_prefix(&base)
        .is_some_and(|rest| rest.starts_with('/'));
    let encrypted = location.starts_with("https://");
    if same_origin || encrypted {
        Ok((location.to_owned(), same_origin))
    } else {
        Err(format!(
            "registry asked for an unsafe upload to '{location}'"
        ))
    }
}

fn upload_blob(
    target: &OciReference,
    digest: &str,
    file_path: &Path,
    bearer_token: Option<&str>,
) -> Result<(), String> {
    let credential = bearer_token.map(Credential::Bearer);
    let blobs = format!(
        "{}/v2/{}/blobs",
        registry_url(&target.registry),
        target.repository
    );

    // 1. Check if blob already exists
    let mut cmd = curl(&target.registry);
    cmd.arg("--head").arg("--location");
    if request(&mut cmd, &format!("{blobs}/{digest}"), credential.as_ref())?.status == 200 {
        println!("blob {digest} already exists on registry");
        return Ok(());
    }

    // 2. Initiate upload
    let mut cmd = curl(&target.registry);
    cmd.arg("--include")
        .args(["-X", "POST", "-H", "Content-Length: 0"]);
    let response = request(&mut cmd, &format!("{blobs}/uploads/"), credential.as_ref())
        .map_err(|err| format!("failed to initiate blob upload: {err}"))?;
    if matches!(response.status, 401 | 403) {
        return Err(format!(
            "{} denied write access to {} (HTTP {}); the token needs write access to this \
             package, also when the package already exists as a private one",
            target.registry, target.repository, response.status
        ));
    }
    if !(200..300).contains(&response.status) {
        return Err(format!(
            "failed to initiate blob upload: {}",
            response.excerpt()
        ));
    }
    let header_text = String::from_utf8_lossy(&response.body);
    let location = header_text
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("location").then(|| value.trim())
        })
        .ok_or_else(|| {
            format!(
                "registry did not return upload Location header: {}",
                response.excerpt()
            )
        })?;
    let (upload_url, authorize) = upload_location(&target.registry, location)?;
    let separator = if upload_url.contains('?') { '&' } else { '?' };
    let complete_url = format!("{upload_url}{separator}digest={digest}");

    // 3. Monolithic PUT upload
    let mut cmd = curl(&target.registry);
    cmd.args(["-X", "PUT", "-H", "Content-Type: application/octet-stream"])
        .arg("--data-binary")
        .arg(format!("@{}", file_path.display()));
    let response = request(
        &mut cmd,
        &complete_url,
        credential.as_ref().filter(|_| authorize),
    )
    .map_err(|err| format!("failed to upload blob {digest}: {err}"))?;
    if !(200..300).contains(&response.status) {
        return Err(format!(
            "failed to upload blob {digest}: {}",
            response.excerpt()
        ));
    }
    Ok(())
}

fn upload_manifest(
    target: &OciReference,
    manifest_file: &Path,
    bearer_token: Option<&str>,
) -> Result<(), String> {
    let manifest_url = format!(
        "{}/v2/{}/manifests/{}",
        registry_url(&target.registry),
        target.repository,
        target.tag
    );
    let mut cmd = curl(&target.registry);
    cmd.args(["-X", "PUT", "-H"])
        .arg(format!("Content-Type: {OCI_MANIFEST_MEDIA_TYPE}"))
        .arg("--data-binary")
        .arg(format!("@{}", manifest_file.display()));
    let response = request(
        &mut cmd,
        &manifest_url,
        bearer_token.map(Credential::Bearer).as_ref(),
    )
    .map_err(|err| format!("manifest upload failed: {err}"))?;
    if !(200..300).contains(&response.status) {
        return Err(format!("manifest upload failed: {}", response.excerpt()));
    }
    Ok(())
}

/// Pulls a package from an OCI registry into an output directory, which must be
/// absent or empty. The directory is filled completely or not at all.
///
/// # Errors
/// Returns an error if the output directory holds files, or the manifest or
/// layer cannot be fetched or verified.
pub fn pull_device_package(
    target: &OciReference,
    output_dir: &Path,
    token: Option<&str>,
) -> Result<PathBuf, String> {
    let occupied = output_dir.symlink_metadata().is_ok()
        && fs::read_dir(output_dir).map_or(true, |mut entries| entries.next().is_some());
    if occupied {
        return Err(format!(
            "'{}' already exists and is not empty; remove it or choose another directory",
            output_dir.display()
        ));
    }

    let bearer_token = fetch_bearer_token(target, "pull", token)?;
    let manifest = fetch_manifest(target, bearer_token.as_deref(), false)?
        .ok_or_else(|| format!("{} was not found", target.full_name()))?;
    let scratch = Scratch::new()?;
    let archive = scratch.0.join("layer.tar.gz");
    download_layer(target, &manifest, &archive, bearer_token.as_deref())?;

    // Extracted beside the destination so that one rename publishes it.
    let parent = output_dir
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = parent.join(format!(".vds4e-pull-{}", unique()));
    let published = extract_device_package(&archive, &staging).and_then(|()| {
        fs::rename(&staging, output_dir)
            .map_err(|err| format!("failed to create '{}': {err}", output_dir.display()))
    });
    if let Err(error) = published {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    println!(
        "pulled {} into {}",
        target.full_name(),
        output_dir.display()
    );
    Ok(output_dir.to_path_buf())
}

/// Installs an OCI device package into a project and optionally registers it in `vds-server.yaml`.
///
/// # Errors
/// Returns an error if pulling fails or the configuration cannot be updated.
pub fn install_device_package(
    target: &OciReference,
    dest_dir: Option<&Path>,
    config_path: Option<&Path>,
    token: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(explicit) = config_path
        && !explicit.exists()
    {
        return Err(format!(
            "config file '{}' does not exist",
            explicit.display()
        ));
    }
    let base_dir = dest_dir.map_or_else(
        || {
            PathBuf::from("device-models")
                .join(target.repository.split('/').next_back().unwrap_or("device"))
        },
        Path::to_path_buf,
    );

    println!(
        "installing {} to {}...",
        target.full_name(),
        base_dir.display()
    );
    let installed = pull_device_package(target, &base_dir, token)?;

    let target_config = config_path.map_or_else(
        || PathBuf::from("config/vds-server.yaml"),
        Path::to_path_buf,
    );
    if target_config.exists() {
        register_package(&target_config, &base_dir.display().to_string())?;
    }

    Ok(installed)
}

/// Adds the package to the `device_packages` block list of a server configuration,
/// or says what to add when the file has no such list.
fn register_package(config: &Path, package: &str) -> Result<(), String> {
    let text = fs::read_to_string(config)
        .map_err(|err| format!("failed to read config '{}': {err}", config.display()))?;
    let entry = |line: &str| {
        line.trim()
            .strip_prefix("- ")
            .map(|value| value.trim().trim_matches(['"', '\'']).to_owned())
    };
    if text.lines().filter_map(entry).any(|value| value == package) {
        println!("'{package}' is already registered in {}", config.display());
        return Ok(());
    }
    let mut lines: Vec<&str> = text.lines().collect();
    let item = format!("  - \"{package}\"");
    let Some(list) = lines
        .iter()
        .position(|line| line.trim_end() == "device_packages:")
    else {
        println!(
            "not registered: add \"{package}\" to device_packages in {}",
            config.display()
        );
        return Ok(());
    };
    lines.insert(list + 1, &item);
    fs::write(config, lines.join("\n") + "\n")
        .map_err(|err| format!("failed to update config '{}': {err}", config.display()))?;
    println!("registered '{package}' in {}", config.display());
    Ok(())
}

/// Summary information for a published package on GitHub Container Registry.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct RegistryPackageInfo {
    pub name: String,
    pub html_url: Option<String>,
    pub package_type: Option<String>,
}

/// Lists all published VDS4E packages under a GitHub user or organization.
///
/// # Errors
/// Returns an error if querying the GitHub Packages API fails.
pub fn list_packages(owner: &str, token: Option<&str>) -> Result<Vec<RegistryPackageInfo>, String> {
    let auth_token = resolve_token(token);

    let query = |url: String| {
        let mut command = curl("api.github.com");
        command
            .arg("--location")
            .args(["-H", "User-Agent: vds4e"])
            .args(["-H", "Accept: application/vnd.github+json"]);
        request(
            &mut command,
            &url,
            auth_token.as_deref().map(Credential::Bearer).as_ref(),
        )
    };
    let mut response = query(format!(
        "https://api.github.com/users/{owner}/packages?package_type=container"
    ))?;
    if response.status != 200 {
        response = query(format!(
            "https://api.github.com/orgs/{owner}/packages?package_type=container"
        ))?;
    }
    if response.status != 200 {
        return Err(format!(
            "failed to list packages for '{owner}': {}",
            response.excerpt()
        ));
    }
    let json_text = String::from_utf8_lossy(&response.body);

    let all_packages: Vec<RegistryPackageInfo> = serde_json::from_str(&json_text)
        .map_err(|err| format!("failed to parse GitHub packages response: {err}"))?;

    let vds_packages: Vec<RegistryPackageInfo> = all_packages
        .into_iter()
        .filter(|pkg| pkg.name.starts_with("vds4e-") || pkg.name.contains("device"))
        .collect();

    if vds_packages.is_empty() {
        println!("no VDS4E packages found for '{owner}'");
    } else {
        println!("{:<32} {:<50}", "PACKAGE", "IMAGE");
        println!("{:-<32} {:-<50}", "", "");
        for pkg in &vds_packages {
            let image_ref = format!("ghcr.io/{owner}/{}", pkg.name);
            println!("{:<32} {:<50}", pkg.name, image_ref);
        }
    }

    Ok(vds_packages)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead as _, BufReader, Read as _},
        net::{TcpListener, TcpStream},
        sync::{Arc, Mutex},
    };

    use super::*;

    #[test]
    fn ambient_credentials_never_reach_other_registries() {
        for registry in [
            "evil.example",
            "ghcr.io.evil.example",
            "localhost",
            "GHCR.IO",
        ] {
            assert_eq!(registry_credential(registry, None), None, "{registry}");
            assert_eq!(registry_credential(registry, Some(" ")), None, "{registry}");
        }
        assert_eq!(
            registry_credential("registry.example", Some("explicit")).as_deref(),
            Some("explicit")
        );
    }

    #[test]
    fn parses_various_oci_references() {
        let parsed = OciReference::parse("ghcr.io/vds4e/at24c256:0.1.0").expect("valid ref");
        assert_eq!(parsed.registry, "ghcr.io");
        assert_eq!(parsed.repository, "vds4e/at24c256");
        assert_eq!(parsed.tag, "0.1.0");

        let default_reg = OciReference::parse("vds4e/at24c256:latest").expect("valid ref");
        assert_eq!(default_reg.registry, "ghcr.io");
        assert_eq!(default_reg.repository, "vds4e/at24c256");
        assert_eq!(default_reg.tag, "latest");

        let custom_port =
            OciReference::parse("localhost:5000/sensors/bme280:v1").expect("valid ref");
        assert_eq!(custom_port.registry, "localhost:5000");
        assert_eq!(custom_port.repository, "sensors/bme280");
        assert_eq!(custom_port.tag, "v1");
    }

    #[test]
    fn serializes_and_deserializes_oci_manifest() {
        let manifest = OciManifest {
            schema_version: 2,
            media_type: OCI_MANIFEST_MEDIA_TYPE.to_owned(),
            config: OciDescriptor {
                media_type: VDS4E_CONFIG_MEDIA_TYPE.to_owned(),
                size: 100,
                digest: "sha256:1111".to_owned(),
                annotations: None,
            },
            layers: vec![OciDescriptor {
                media_type: VDS4E_LAYER_MEDIA_TYPE.to_owned(),
                size: 5000,
                digest: "sha256:2222".to_owned(),
                annotations: None,
            }],
            annotations: None,
        };

        let json = serde_json::to_string(&manifest).expect("serialize manifest");
        assert!(json.contains("schemaVersion"));
        assert!(json.contains("mediaType"));

        let deserialized: OciManifest = serde_json::from_str(&json).expect("deserialize manifest");
        assert_eq!(deserialized, manifest);
    }

    #[test]
    fn plain_http_is_limited_to_literal_loopback_registries() {
        for registry in [
            "127.0.0.1",
            "127.0.0.1:5000",
            "[::1]:5000",
            "localhost:5000",
        ] {
            assert!(registry_url(registry).starts_with("http://"), "{registry}");
        }
        for registry in [
            "ghcr.io",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "127.0.0.1:80@evil.example",
            "10.0.0.1:5000",
        ] {
            assert!(registry_url(registry).starts_with("https://"), "{registry}");
        }
    }

    #[test]
    fn credentials_become_escaped_config_lines() {
        assert_eq!(
            Credential::Basic("user", "a\"b\\c").config().unwrap(),
            "user = \"user:a\\\"b\\\\c\"\n"
        );
        assert!(Credential::Bearer("a\nurl = x").config().is_err());
    }

    #[test]
    fn the_credential_does_not_follow_a_foreign_upload_location() {
        assert!(upload_location("ghcr.io", "/v2/x").unwrap().1);
        assert!(
            upload_location("ghcr.io", "https://ghcr.io/v2/x")
                .unwrap()
                .1
        );
        assert!(
            !upload_location("ghcr.io", "https://ghcr.io.evil/x")
                .unwrap()
                .1
        );
        assert!(upload_location("ghcr.io", "http://ghcr.io/x").is_err());
    }

    /// Requests seen by the fixture: method, path and `Authorization` header.
    type Log = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

    #[derive(Default)]
    struct Store {
        blobs: HashMap<String, Vec<u8>>,
        manifests: HashMap<String, Vec<u8>>,
    }

    /// An in-process OCI registry on 127.0.0.1, enough for this client.
    struct Registry {
        address: SocketAddr,
        store: Arc<Mutex<Store>>,
        log: Log,
    }

    impl Registry {
        fn start(token_service: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let address = listener.local_addr().expect("address");
            let registry = Self {
                address,
                store: Arc::default(),
                log: Arc::default(),
            };
            let (store, log) = (Arc::clone(&registry.store), Arc::clone(&registry.log));
            std::thread::spawn(move || {
                for stream in listener.incoming().filter_map(Result::ok) {
                    let (store, log) = (Arc::clone(&store), Arc::clone(&log));
                    std::thread::spawn(move || serve(stream, token_service, &store, &log));
                }
            });
            registry
        }

        fn reference(&self, tag: &str) -> OciReference {
            OciReference::parse(&format!("{}/fixture/vds4e-spidev:{tag}", self.address))
                .expect("reference")
        }

        fn uploads(&self) -> usize {
            let log = self.log.lock().expect("log");
            log.iter().filter(|(method, ..)| method == "PUT").count()
        }
    }

    fn serve(stream: TcpStream, token_service: bool, store: &Mutex<Store>, log: &Log) {
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut stream = stream;
        let mut line = String::new();
        reader.read_line(&mut line).expect("request line");
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let path = parts.next().unwrap_or_default().to_owned();
        let mut headers = HashMap::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("header");
            let Some((name, value)) = header.trim().split_once(':') else {
                break;
            };
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
        if headers.contains_key("expect") {
            stream
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .expect("continue");
        }
        let length = headers
            .get("content-length")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).expect("body");
        log.lock().expect("log").push((
            method.clone(),
            path.clone(),
            headers.get("authorization").cloned(),
        ));

        let mut store = store.lock().expect("store");
        let last = path
            .rsplit(['/', '='])
            .next()
            .unwrap_or_default()
            .to_owned();
        let found = |body: Option<&Vec<u8>>| {
            body.map_or((404, "", Vec::new()), |body| (200, "", body.clone()))
        };
        let (status, extra, reply) = if path.starts_with("/token") {
            if token_service {
                (200, "", br#"{"token":"fixture-bearer"}"#.to_vec())
            } else {
                (404, "", Vec::new())
            }
        } else if method == "POST" && path.starts_with("/v2/read-only/") {
            (403, "", Vec::new())
        } else if method == "POST" {
            (202, "Location: /v2/upload/1\r\n", Vec::new())
        } else if method == "PUT" && path.contains("/manifests/") {
            store.manifests.insert(last, body);
            (201, "", Vec::new())
        } else if method == "PUT" {
            store.blobs.insert(last, body);
            (201, "", Vec::new())
        } else if path.contains("/manifests/") {
            found(store.manifests.get(&last))
        } else {
            found(store.blobs.get(&last))
        };
        let header = format!(
            "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
            reply.len()
        );
        // The client may hang up early, e.g. after a HEAD.
        let _ = stream.write_all(header.as_bytes());
        if method != "HEAD" {
            let _ = stream.write_all(&reply);
        }
    }

    fn example() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../device-models/examples/generic-spidev")
    }

    #[test]
    fn push_pull_and_install_against_a_local_registry() {
        let registry = Registry::start(true);
        let target = registry.reference("1.0.0");
        let scratch = Scratch::new().expect("scratch");
        push_device_package(&target, &example(), Some("explicit-token")).expect("push");

        let pulled = scratch.0.join("pulled");
        pull_device_package(&target, &pulled, Some("explicit-token")).expect("pull");
        assert!(same_files(&pulled, &example()).expect("compare"));

        let config = scratch.0.join("vds-server.yaml");
        fs::write(&config, "device_packages:\n").expect("config");
        let installed = scratch.0.join("project");
        install_device_package(
            &target,
            Some(&installed),
            Some(&config),
            Some("explicit-token"),
        )
        .expect("install");
        assert!(installed.join("device-package.yaml").is_file());
        let config = fs::read_to_string(config).expect("config");
        assert!(
            config.contains(&installed.display().to_string()),
            "{config}"
        );

        for (_, path, authorization) in registry.log.lock().expect("log").iter() {
            let authorization = authorization.as_deref().expect("authorized request");
            let expected = if path.starts_with("/token") {
                "Basic "
            } else {
                "Bearer fixture-bearer"
            };
            assert!(authorization.starts_with(expected), "{path}");
        }
    }

    #[test]
    fn a_local_registry_gets_no_ambient_credential() {
        let registry = Registry::start(false);
        let target = registry.reference("1.0.0");
        let scratch = Scratch::new().expect("scratch");
        push_device_package(&target, &example(), None).expect("push");
        pull_device_package(&target, &scratch.0.join("out"), None).expect("pull");
        let log = registry.log.lock().expect("log");
        assert!(
            log.iter()
                .all(|(.., authorization)| authorization.is_none())
        );
    }

    #[test]
    fn registering_a_package_keeps_the_configuration_valid() {
        let scratch = Scratch::new().expect("scratch");
        let config = scratch.0.join("vds-server.yaml");
        let register = |text: &str| {
            fs::write(&config, text).expect("write");
            register_package(&config, "models/foo").expect("register");
            fs::read_to_string(&config).expect("read")
        };
        // A longer name is another package.
        assert_eq!(
            register("device_packages:\n  - \"models/foo-bar\"\n"),
            "device_packages:\n  - \"models/foo\"\n  - \"models/foo-bar\"\n"
        );
        // Unchanged: already listed, or a list this edit cannot extend safely.
        for text in [
            "device_packages:\n  - models/foo\n",
            "device_packages: [models/bar]\n",
        ] {
            assert_eq!(register(text), text);
        }
    }

    #[test]
    fn a_denied_upload_names_the_missing_write_access() {
        let registry = Registry::start(true);
        let mut target = registry.reference("1.0.0");
        target.repository = "read-only/vds4e-spidev".to_owned();
        let error = push_device_package(&target, &example(), Some("explicit-token"))
            .expect_err("the registry refuses uploads");
        assert!(
            error.contains("denied write access to read-only/vds4e-spidev (HTTP 403)"),
            "{error}"
        );
        assert_eq!(registry.uploads(), 0);
    }

    #[test]
    fn a_published_version_is_never_replaced() {
        let registry = Registry::start(false);
        let target = registry.reference("1.0.0");
        let scratch = Scratch::new().expect("scratch");
        push_device_package(&target, &example(), None).expect("push");
        let published = registry.store.lock().expect("store").manifests["1.0.0"].clone();
        let uploads = registry.uploads();

        // Rerun with identical content: nothing is uploaded.
        push_device_package(&target, &example(), None).expect("rerun");
        assert_eq!(registry.uploads(), uploads);

        // Same files in an archive with other bytes, as another `tar` would.
        let archive = scratch.0.join("other.tar.gz");
        let status = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(example())
            .arg(".")
            .status()
            .expect("tar");
        assert!(status.success());
        push_device_package(&target, &archive, None).expect("same files");
        assert_eq!(registry.uploads(), uploads);

        let changed = scratch.0.join("changed");
        extract_device_package(&archive, &changed).expect("extract");
        fs::write(changed.join("docs/extra.md"), "changed").expect("change");
        let error = push_device_package(&target, &changed, None).expect_err("must not replace");
        assert!(error.contains("different content"), "{error}");
        assert_eq!(registry.uploads(), uploads);
        assert_eq!(
            registry.store.lock().expect("store").manifests["1.0.0"],
            published
        );
    }

    #[test]
    fn pull_rejects_a_digest_mismatch_and_never_overwrites() {
        let registry = Registry::start(false);
        let target = registry.reference("1.0.0");
        let scratch = Scratch::new().expect("scratch");
        push_device_package(&target, &example(), None).expect("push");

        let mine = scratch.0.join("mine");
        fs::create_dir(&mine).expect("directory");
        fs::write(mine.join("notes"), "mine").expect("file");
        let error = pull_device_package(&target, &mine, None).expect_err("occupied");
        assert!(error.contains("not empty"), "{error}");
        assert_eq!(
            fs::read_to_string(mine.join("notes")).expect("kept"),
            "mine"
        );

        for blob in registry.store.lock().expect("store").blobs.values_mut() {
            blob.push(0);
        }
        let output = scratch.0.join("out");
        let error = pull_device_package(&target, &output, None).expect_err("tampered");
        assert!(error.contains("digest mismatch"), "{error}");
        assert!(!output.exists());
    }
}
