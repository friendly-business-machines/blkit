//! Deployment-owned adapters. No adapter receives a graph, storage key or process instance.
use super::*;
use std::{collections::BTreeMap, future::Future, pin::Pin};

#[derive(Clone, Serialize)]
pub struct Binding {
    pub backend: String,
    pub destination: String,
    pub model: String,
    pub max_tokens: u32,
    pub max_request: usize,
    pub max_response: usize,
    pub max_files: usize,
    pub max_file_bytes: usize,
}

/// Non-secret cloud settings that distinguish reservations at the same URL.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
#[serde(tag = "auth", rename_all = "snake_case")]
pub enum CloudIdentity {
    ApiKey,
    EntraToken,
    Sigv4 { region: String },
}

impl Binding {
    pub fn new(backend: &str, destination: &str, model: &str) -> Self {
        Self {
            backend: backend.into(),
            destination: destination.into(),
            model: model.into(),
            max_tokens: MAX_TOKENS,
            max_request: MAX_REQUEST,
            max_response: MAX_RESPONSE,
            max_files: MAX_FILES,
            max_file_bytes: MAX_FILE_BYTES,
        }
    }
    fn validate(&self) -> Result<(), String> {
        if [&self.backend, &self.destination, &self.model]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 2048 || s.chars().any(char::is_control))
            || self.max_request == 0
            || self.max_response == 0
            || self.max_tokens == 0
        {
            return Err("invalid AI deployment binding".into());
        }
        Ok(())
    }
}

pub(super) type ServiceKey = (&'static str, &'static str, &'static str);

impl Contract {
    pub(super) fn key(&self) -> ServiceKey {
        (self.namespace, self.version, self.service)
    }
}
#[derive(Default, Clone)]
pub struct Registry {
    services: BTreeMap<ServiceKey, Arc<dyn Adapter>>,
    #[cfg(all(
        any(feature = "attachment-local", feature = "attachment-cloud"),
        any(feature = "local-persistence", feature = "remote-persistence")
    ))]
    pub(crate) reader: Option<Arc<crate::attachment_reader::AttachmentReader>>,
}

impl Registry {
    #[cfg(all(
        any(feature = "attachment-local", feature = "attachment-cloud"),
        any(feature = "local-persistence", feature = "remote-persistence")
    ))]
    pub fn with_reader(mut self, reader: crate::attachment_reader::AttachmentReader) -> Self {
        self.reader = Some(Arc::new(reader));
        self
    }

    pub(crate) async fn selected(
        &self,
        instance: &str,
        request: Option<&str>,
        index: u32,
        remaining: usize,
    ) -> Result<(String, Vec<u8>), Reason> {
        #[cfg(all(
            any(feature = "attachment-local", feature = "attachment-cloud"),
            any(feature = "local-persistence", feature = "remote-persistence")
        ))]
        if let Some(reader) = &self.reader {
            return reader.selected(instance, request, index, remaining).await;
        }
        let _ = (instance, request, index, remaining);
        Err(Reason::Storage)
    }
    pub fn insert(&mut self, key: ServiceKey, adapter: Arc<dyn Adapter>) -> Result<(), String> {
        adapter.binding().validate()?;
        if self.services.contains_key(&key) {
            return Err("duplicate AI service binding".into());
        }
        self.services.insert(key, adapter);
        Ok(())
    }

    pub fn resolve(&self, contract: &Contract) -> Result<Arc<dyn Adapter>, String> {
        self.services
            .get(&contract.key())
            .cloned()
            .ok_or_else(|| format!("unconfigured AI service {}", contract.service))
    }
}

pub trait Adapter: Send + Sync {
    /// Stable deployment identity excluding credentials.
    fn binding(&self) -> Binding;
    /// Additional immutable destination settings, excluding keys and file paths.
    fn cloud_identity(&self) -> Option<&CloudIdentity> {
        None
    }
    fn send(&self, request: Request) -> Pin<Box<dyn Future<Output = Reply> + Send + '_>>;
}

pub struct File {
    pub port: &'static str,
    pub media: String,
    pub bytes: Vec<u8>,
}

pub struct Request {
    pub peer: [&'static str; 3],
    pub prompt: &'static str,
    pub schema: &'static str,
    pub values: serde_json::Value,
    pub files: Vec<File>,
    pub max_tokens: u32,
}

struct Limit(usize);
impl std::io::Write for Limit {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(buf.len())
            .ok_or(std::io::ErrorKind::FileTooLarge)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Binding {
    pub(super) fn check_files(&self, files: &[File]) -> Result<(), Reason> {
        if files.len() > self.max_files.min(MAX_FILES) {
            return Err(Reason::InvalidInput);
        }
        let size = files.iter().map(|file| file.bytes.len()).sum::<usize>();
        if size > self.max_file_bytes.min(MAX_FILE_BYTES) {
            return Err(Reason::RequestLimit);
        }
        Ok(())
    }
}

impl Request {
    pub fn new(
        contract: &Contract,
        node: &'static str,
        values: serde_json::Value,
        files: Vec<File>,
        binding: &Binding,
    ) -> Result<Self, Reason> {
        if !values.is_object()
            || contract.prompt.trim().is_empty()
            || contract.timeout.is_zero()
            || contract.reads_files == files.is_empty()
        {
            return Err(Reason::InvalidInput);
        }
        binding.check_files(&files)?;
        // Account for escaped strings, metadata and inline base64 without allocating encoded files.
        // Each provider also checks its final protocol body before transmission.
        let mut limit = Limit(binding.max_request.min(MAX_REQUEST));
        let mut metadata = Vec::with_capacity(files.len());
        for file in &files {
            let encoded = file.bytes.len().div_ceil(3) * 4;
            limit.0 = limit.0.checked_sub(encoded).ok_or(Reason::RequestLimit)?;
            metadata.push((file.port, &file.media, ""));
        }
        serde_json::to_writer(
            &mut limit,
            &(
                contract.prompt,
                contract.schema,
                &values,
                metadata,
                binding.max_tokens,
            ),
        )
        .map_err(|_| Reason::RequestLimit)?;
        Ok(Self {
            peer: [contract.namespace, contract.version, node],
            prompt: contract.prompt,
            schema: contract.schema,
            values,
            files,
            max_tokens: binding.max_tokens.min(MAX_TOKENS),
        })
    }
}

pub use super::{Observation, Reason, Usage};
/// Normalised reply. Raw provider messages have no diagnostic field.
pub struct Reply {
    pub body: Vec<u8>,
    pub status: Option<u16>,
    pub reason: Option<Reason>,
    pub usage: Usage,
}
impl Reply {
    pub fn completed(body: Vec<u8>) -> Self {
        Self {
            body,
            status: None,
            reason: None,
            usage: Usage::default(),
        }
    }
    pub fn error(reason: Reason, status: Option<u16>) -> Self {
        Self {
            body: vec![],
            status,
            reason: Some(reason),
            usage: Usage::default(),
        }
    }
}

impl Reply {
    pub fn decode<D: GraphData>(
        &self,
        call: &Inference<D>,
        limit: usize,
    ) -> Result<Answer<D::Output<Task>>, Reason> {
        if let Some(reason) = self.reason {
            return Err(reason);
        }
        if let Some(status) = self.status.filter(|status| !(200..300).contains(status)) {
            return Err(match status {
                401 | 403 => Reason::Authentication,
                429 => Reason::RateLimited,
                408 | 500..=599 => Reason::Interrupted,
                _ => Reason::Rejected,
            });
        }
        if self.body.len() > limit.min(MAX_RESPONSE) {
            return Err(Reason::ResponseLimit);
        }
        call.decode_response(&self.body)
            .map_err(|code| match code.as_str() {
                "response_limit" => Reason::ResponseLimit,
                _ => Reason::InvalidResponse,
            })
    }
}

impl Registry {
    async fn check_storage(&self, produces: bool) -> Result<(), String> {
        #[cfg(all(
            any(feature = "attachment-local", feature = "attachment-cloud"),
            any(feature = "local-persistence", feature = "remote-persistence")
        ))]
        if let Some(reader) = &self.reader {
            if produces {
                reader.objects.probe_generated().await?;
            }
            return Ok(());
        }
        let _ = produces;
        Err("missing AI file storage".into())
    }

    pub async fn install(
        &self,
        definitions: impl crate::compiled_graph::IntoExecutables,
    ) -> Result<Vec<crate::compiled_graph::Executable>, String> {
        let mut graphs = definitions.executables();
        let mut reads = false;
        let mut produces = false;
        for graph in &mut graphs {
            for contract in graph.scope.contracts() {
                self.resolve(&contract)?;
                reads |= contract.reads_files;
                produces |= contract.produces_files;
            }
            graph.scope.install_inference(self.clone());
        }
        if reads || produces {
            self.check_storage(produces).await?;
        }
        Ok(graphs)
    }
}

/// Load just the verification service from one supplied file. No process
/// settings are overlaid and no credentials are opened for another backend.
///
/// # Errors
/// Returns an error if the file cannot be read, the backend does not match,
/// the service or credentials are invalid, or trust or client setup fails.
#[cfg(feature = "inference-worker")]
pub fn isolated(backend: &str, file: &std::path::Path) -> Result<Arc<dyn Adapter>, String> {
    let env =
        crate::environment::Environment::load(Some(file), std::iter::empty::<(&str, &str)>())?;
    if env.get("BLKIT_AI_VERIFY_BACKEND").ok().flatten() != Some(backend) {
        return Err("missing or mismatched verification backend".into());
    }
    let key = ("verification", "1", "verify");
    super::live::services([key], &env)?
        .services
        .remove(&key)
        .ok_or_else(|| "missing verification service".into())
}

/// Resolve only the services in the generated worker's inventory.
///
/// # Errors
/// Returns an error if the settings file cannot be read, required bindings
/// or credentials are invalid, or trust or client setup fails.
#[cfg(feature = "inference-worker")]
pub fn live(
    definitions: &[crate::compiled_graph::Executable],
    env_file: Option<&std::path::Path>,
) -> Result<Registry, String> {
    let env = crate::environment::Environment::load(env_file, std::env::vars_os())?;
    super::live::registry(definitions, &env)
}

/// Use the same immutable settings snapshot as the remote worker.
///
/// # Errors
/// Returns an error for missing or invalid bindings or credentials, or
/// if trust or client setup fails.
#[cfg(all(feature = "inference-worker", feature = "remote-persistence"))]
pub fn remote(
    definitions: &[crate::compiled_graph::Executable],
    config: &crate::postgres_config::EffectivePostgresConfig,
) -> Result<Registry, String> {
    super::live::registry(definitions, &config.values)
}

#[cfg(all(
    feature = "mock-inference",
    feature = "local-persistence",
    feature = "attachment-local"
))]
pub async fn offline(
    definitions: Vec<crate::compiled_graph::Executable>,
    store: crate::runtime::LocalStore,
    objects: crate::attachment_store::AttachmentStore,
) -> Result<Vec<crate::compiled_graph::Executable>, String> {
    struct Offline;
    impl Adapter for Offline {
        fn binding(&self) -> Binding {
            Binding::new("mock", "offline", "fixture")
        }
        fn send(&self, _: Request) -> Pin<Box<dyn Future<Output = Reply> + Send + '_>> {
            Box::pin(async { Reply::error(Reason::Rejected, None) })
        }
    }
    let mut registry = Registry::default().with_reader(
        crate::attachment_reader::AttachmentReader::local(store, objects),
    );
    for graph in &definitions {
        for contract in graph.scope.contracts() {
            registry
                .services
                .entry(contract.key())
                .or_insert_with(|| Arc::new(Offline));
        }
    }
    registry.install(definitions).await
}
