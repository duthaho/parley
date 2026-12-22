//! Credential-free, pinned model downloads. Core owns the root and shutdown.
use crate::error::{invalid, network_error, timeout_error};
use crate::{ProviderError, ProviderErrorKind};
use futures_util::StreamExt;
use reqwest::{Client, Url};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{io::AsyncReadExt, task::JoinHandle, time::Instant};

#[derive(Debug, PartialEq, Eq)]
pub struct ModelSource {
    pub host: &'static str,
    pub repo: &'static str,
}
pub const MODEL_SOURCES: &[ModelSource] = &[ModelSource {
    host: "huggingface.co",
    repo: "ggerganov/whisper.cpp",
}];
pub const MAX_MODEL_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const STALL: Duration = Duration::from_secs(30);
const COOLDOWN: Duration = Duration::from_secs(30);

#[derive(PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub url: &'static str,
    pub sha256: [u8; 32],
    pub size: u64,
}
impl ModelSpec {
    /// Validate before any filesystem or socket access. Adapter specs are static.
    pub fn validate(&self) -> Result<(), ProviderError> {
        if !valid_id(self.id) || self.size == 0 || self.size > MAX_MODEL_BYTES {
            return Err(invalid());
        }
        initial_url(self.url).map(|_| ())
    }
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.contains("..")
        && (id.as_bytes()[0].is_ascii_lowercase() || id.as_bytes()[0].is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}
fn initial_url(raw: &str) -> Result<Url, ProviderError> {
    let matched = MODEL_SOURCES.iter().any(|source| {
        let prefix = format!("https://{}/{}/resolve/", source.host, source.repo);
        let Some(rest) = raw.strip_prefix(&prefix) else {
            return false;
        };
        let Some((sha, file)) = rest.split_once('/') else {
            return false;
        };
        sha.len() == 40
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && !file.is_empty()
            && file.len() <= 128
            && !file.contains("..")
            && (file.as_bytes()[0].is_ascii_alphanumeric() || b"_-".contains(&file.as_bytes()[0]))
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    });
    if !matched {
        return Err(invalid());
    }
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if url.as_str() != raw {
        return Err(invalid());
    }
    redirect_url(&url)?;
    Ok(url)
}
fn redirect_url(url: &Url) -> Result<(), ProviderError> {
    let Some(url::Host::Domain(host)) = url.host() else {
        return Err(invalid());
    };
    let host = host.to_ascii_lowercase();
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || host.ends_with('.')
        || host.split('.').any(|label| label.starts_with("xn--"))
        || !(host == "huggingface.co"
            || host.ends_with(".hf.co")
            || host.ends_with(".huggingface.co"))
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelState {
    Ready,
    Downloading { bytes_done: u64, bytes_total: u64 },
    Failed { code: &'static str },
}
pub struct VerifiedModel {
    path: PathBuf,
}
impl VerifiedModel {
    pub fn path(&self) -> &Path {
        &self.path
    }
}
struct Entry {
    spec: &'static ModelSpec,
    state: ModelState,
    failed_at: Option<Instant>,
    task: Option<JoinHandle<()>>,
}
struct Shared {
    root: PathBuf,
    entries: Mutex<HashMap<(String, &'static str), Entry>>,
    stopping: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    endpoint: Option<Url>,
}
/// Cloneable namespace into one process-owned registry. Tasks hold only this
/// registry, never a provider instance. Construct once in core, then scope it.
#[derive(Clone)]
pub struct ModelStore {
    shared: Arc<Shared>,
    adapter: String,
}
impl ModelStore {
    /// Core supplies `<app_data_dir>/models`. No adapter-supplied write path.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, ProviderError> {
        let root = root.into();
        private_directory(&root)?;
        Ok(Self {
            shared: Arc::new(Shared {
                root,
                entries: Mutex::new(HashMap::new()),
                stopping: std::sync::atomic::AtomicBool::new(false),
                #[cfg(test)]
                endpoint: None,
            }),
            adapter: String::new(),
        })
    }
    pub fn for_adapter(&self, adapter: &str) -> Result<Self, ProviderError> {
        if !valid_id(adapter) {
            return Err(invalid());
        }
        private_directory(&self.shared.root.join(adapter))?;
        Ok(Self {
            shared: self.shared.clone(),
            adapter: adapter.to_owned(),
        })
    }
    fn validate(&self, spec: &ModelSpec) -> Result<(), ProviderError> {
        spec.validate()?;
        if !valid_id(&self.adapter) {
            return Err(invalid());
        }
        Ok(())
    }
    fn directory(&self) -> PathBuf {
        self.shared.root.join(&self.adapter)
    }
    fn path(&self, spec: &ModelSpec) -> PathBuf {
        self.directory().join(format!("{}.bin", spec.id))
    }
    /// Nonblocking: verification/download happens in a task independent of caller.
    pub fn ensure(&self, spec: &'static ModelSpec) -> Result<ModelState, ProviderError> {
        self.validate(spec)?;
        let mut entries = self.shared.entries.lock().map_err(|_| io_error())?;
        if self
            .shared
            .stopping
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return Err(io_error());
        }
        let key = (self.adapter.clone(), spec.id);
        if let Some(entry) = entries.get(&key) {
            if entry.spec != spec {
                return Err(invalid());
            }
            if entry.failed_at.is_none_or(|at| at.elapsed() < COOLDOWN) {
                return Ok(entry.state.clone());
            }
        }
        let handle = tokio::runtime::Handle::try_current().map_err(|_| io_error())?;
        let state = ModelState::Downloading {
            bytes_done: 0,
            bytes_total: spec.size,
        };
        entries.insert(
            key.clone(),
            Entry {
                spec,
                state: state.clone(),
                failed_at: None,
                task: None,
            },
        );
        let store = self.clone();
        let task = handle.spawn(async move {
            let result = store.prepare(spec).await;
            if let Ok(mut entries) = store.shared.entries.lock()
                && let Some(entry) = entries.get_mut(&key)
            {
                match result {
                    Ok(()) => {
                        entry.state = ModelState::Ready;
                        entry.failed_at = None;
                    }
                    Err(error) => {
                        entry.state = ModelState::Failed { code: error.code() };
                        entry.failed_at = Some(Instant::now());
                    }
                }
            }
        });
        entries
            .get_mut(&(self.adapter.clone(), spec.id))
            .expect("inserted entry")
            .task = Some(task);
        Ok(state)
    }
    pub fn state(&self, spec: &'static ModelSpec) -> ModelState {
        if self.validate(spec).is_err() {
            return ModelState::Failed {
                code: "PROVIDER_CONFIG_INVALID",
            };
        }
        self.shared
            .entries
            .lock()
            .ok()
            .and_then(|entries| {
                entries.get(&(self.adapter.clone(), spec.id)).map(|entry| {
                    if entry.spec == spec {
                        entry.state.clone()
                    } else {
                        ModelState::Failed {
                            code: "PROVIDER_CONFIG_INVALID",
                        }
                    }
                })
            })
            .unwrap_or(ModelState::Failed {
                code: "PROVIDER_MODEL_DOWNLOADING",
            })
    }
    /// Hash on every call. Deletion failure never permits loading a bad model.
    pub async fn open(&self, spec: &'static ModelSpec) -> Result<VerifiedModel, ProviderError> {
        self.validate(spec)?;
        {
            let entries = self.shared.entries.lock().map_err(|_| io_error())?;
            if entries
                .get(&(self.adapter.clone(), spec.id))
                .is_some_and(|entry| entry.spec != spec)
            {
                return Err(invalid());
            }
        }
        let path = self.path(spec);
        let result = verify(&path, spec).await;
        if let Err(error) = result {
            // On Windows a reader can prevent deletion. Still fail closed (L1).
            if error.kind == ProviderErrorKind::InvalidConfig {
                let _ = std::fs::remove_file(&path);
            }
            if let Ok(mut entries) = self.shared.entries.lock()
                && let Some(entry) = entries.get_mut(&(self.adapter.clone(), spec.id))
                && matches!(entry.state, ModelState::Ready)
            {
                entry.state = ModelState::Failed { code: error.code() };
                entry.failed_at = Some(Instant::now());
            }
            return Err(error);
        }
        Ok(VerifiedModel { path })
    }
    /// Terminal shutdown. Abort is the cancellation signal; joining guarantees
    /// the synchronous part-file guard ran. L2 requires async completion.
    pub async fn cancel_all(&self) -> Result<(), ProviderError> {
        let tasks: Vec<_> = {
            let mut entries = self.shared.entries.lock().map_err(|_| io_error())?;
            self.shared
                .stopping
                .store(true, std::sync::atomic::Ordering::SeqCst);
            entries
                .values_mut()
                .filter_map(|entry| {
                    let task = entry.task.take()?;
                    task.abort();
                    if matches!(entry.state, ModelState::Downloading { .. }) {
                        entry.state = ModelState::Failed {
                            code: "PROVIDER_ERROR",
                        };
                        entry.failed_at = Some(Instant::now());
                    }
                    Some(task)
                })
                .collect()
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            for task in tasks {
                let _ = task.await;
            }
        })
        .await
        .map_err(|_| timeout_error())
    }
    async fn prepare(&self, spec: &'static ModelSpec) -> Result<(), ProviderError> {
        // Only this model's stale parts; no active same-model task can coexist.
        for item in std::fs::read_dir(self.directory()).map_err(|_| io_error())? {
            let item = item.map_err(|_| io_error())?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name
                .strip_prefix(&format!("{}.", spec.id))
                .and_then(|suffix| suffix.strip_suffix(".part"))
                .is_some_and(|suffix| !suffix.contains('.'))
            {
                std::fs::remove_file(item.path()).map_err(|_| io_error())?;
            }
        }
        if self.path(spec).try_exists().map_err(|_| io_error())? {
            match self.open(spec).await {
                Ok(_) => return Ok(()),
                Err(error) if error.kind == ProviderErrorKind::InvalidConfig => {}
                Err(error) => return Err(error),
            }
        }
        self.download(spec).await
    }
    async fn download(&self, spec: &'static ModelSpec) -> Result<(), ProviderError> {
        #[allow(unused_mut)]
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd();
        #[cfg(test)]
        if self.shared.endpoint.is_some() {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|_| network_error())?;
        let mut url = initial_url(spec.url)?;
        #[cfg(test)]
        if let Some(endpoint) = &self.shared.endpoint {
            url = endpoint.clone();
        }
        let mut hops = 0;
        let response = loop {
            self.check_hop(&url)?;
            let response = tokio::time::timeout(
                STALL,
                client
                    .get(url.clone())
                    .header(reqwest::header::ACCEPT_ENCODING, "identity")
                    .send(),
            )
            .await
            .map_err(|_| timeout_error())?
            .map_err(|e| {
                if e.is_timeout() {
                    timeout_error()
                } else {
                    network_error()
                }
            })?;
            if response.status().is_redirection() {
                if hops == 5 {
                    return Err(invalid());
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)?;
                url = url.join(location).map_err(|_| invalid())?;
                self.check_hop(&url)?;
                hops += 1;
                continue;
            }
            if !response.status().is_success() {
                return Err(io_error());
            }
            if response
                .content_length()
                .is_some_and(|size| size != spec.size)
            {
                return Err(invalid());
            }
            break response;
        };
        let path = self
            .directory()
            .join(format!("{}.{}.part", spec.id, uuid::Uuid::new_v4()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        // Synchronous writes make cancellation cleanup deterministic even on
        // Windows: no detached tokio filesystem worker retains an open handle.
        let file = options.open(&path).map_err(|_| io_error())?;
        let mut part = Part {
            file: Some(file),
            path,
        };
        let mut hash = Sha256::new();
        let mut done = 0;
        let mut stream = response.bytes_stream();
        let mut deadline = Instant::now() + STALL;
        while let Some(chunk) = tokio::time::timeout_at(deadline, stream.next())
            .await
            .map_err(|_| timeout_error())?
        {
            let chunk = chunk.map_err(|_| network_error())?;
            if chunk.is_empty() {
                continue;
            }
            deadline = Instant::now() + STALL;
            done += chunk.len() as u64;
            if done > spec.size {
                return Err(invalid());
            }
            std::io::Write::write_all(part.file.as_mut().expect("open part"), &chunk)
                .map_err(|_| io_error())?;
            hash.update(&chunk);
            if let Ok(mut entries) = self.shared.entries.lock()
                && let Some(entry) = entries.get_mut(&(self.adapter.clone(), spec.id))
            {
                entry.state = ModelState::Downloading {
                    bytes_done: done,
                    bytes_total: spec.size,
                };
            }
        }
        let actual: [u8; 32] = hash.finalize().into();
        if done != spec.size || actual != spec.sha256 {
            return Err(invalid());
        }
        part.file
            .as_ref()
            .expect("open part")
            .sync_all()
            .map_err(|_| io_error())?;
        part.file.take();
        std::fs::rename(&part.path, self.path(spec)).map_err(|_| io_error())?;
        Ok(())
    }
    fn check_hop(&self, url: &Url) -> Result<(), ProviderError> {
        #[cfg(test)]
        if self
            .shared
            .endpoint
            .as_ref()
            .is_some_and(|endpoint| url.origin() == endpoint.origin())
        {
            return Ok(());
        }
        redirect_url(url)
    }
}
struct Part {
    file: Option<std::fs::File>,
    path: PathBuf,
}
impl Drop for Part {
    fn drop(&mut self) {
        self.file.take();
        let _ = std::fs::remove_file(&self.path);
    }
}
async fn verify(path: &Path, spec: &ModelSpec) -> Result<(), ProviderError> {
    let meta = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            invalid()
        } else {
            io_error()
        }
    })?;
    if !meta.is_file() || meta.len() != spec.size {
        return Err(invalid());
    }
    let mut file = tokio::fs::File::open(path).await.map_err(|_| io_error())?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut done = 0;
    loop {
        let count = file.read(&mut buffer).await.map_err(|_| io_error())?;
        if count == 0 {
            break;
        }
        done += count as u64;
        if done > spec.size {
            return Err(invalid());
        }
        hash.update(&buffer[..count]);
    }
    let actual: [u8; 32] = hash.finalize().into();
    if done != spec.size || actual != spec.sha256 {
        return Err(invalid());
    }
    Ok(())
}
fn io_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Model storage operation failed",
    )
}
/// Core uses this also for existing namespaces. Symlinks are rejected.
pub fn private_directory(path: &Path) -> Result<(), ProviderError> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path).map_err(|_| io_error())?;
    if !std::fs::symlink_metadata(path)
        .map_err(|_| io_error())?
        .is_dir()
    {
        return Err(io_error());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| io_error())?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Build a fresh DACL with inheritance disabled and only the current SID.
        // Passing the path in the child environment avoids script interpolation.
        let status = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "$ErrorActionPreference='Stop'; $sid=[System.Security.Principal.WindowsIdentity]::GetCurrent().User; $acl=New-Object System.Security.AccessControl.DirectorySecurity; $acl.SetOwner($sid); $acl.SetAccessRuleProtection($true,$false); $rule=New-Object System.Security.AccessControl.FileSystemAccessRule($sid,'FullControl','ContainerInherit,ObjectInherit','None','Allow'); $acl.AddAccessRule($rule); Set-Acl -LiteralPath $env:PARLEY_MODEL_DIRECTORY -AclObject $acl"])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW for the desktop process
            .env("PARLEY_MODEL_DIRECTORY", path).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status().map_err(|_| io_error())?;
        if !status.success() {
            return Err(io_error());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
