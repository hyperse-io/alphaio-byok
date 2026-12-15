//! HTTP client, endpoint resolution, and streaming execution for custom providers.

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::Duration,
};

use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    Error, Result,
    calls::{CallRecorder, is_sensitive_header},
    model::ModelInvocation,
    provider::{ModelEvent, ProviderStream},
};

use super::{
    adapters::{
        self, ProtocolKind,
        system_one::{DecisionRequest, DecisionResponse},
    },
    store::ResolvedCallTarget,
};

const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const STREAM_EVENT_BUFFER: usize = 4096;
const DECISION_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_DECISION_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_DECISION_ERROR_BYTES: usize = 64 * 1024;
/// A probe that has no connection by then says so, as Magpie's
/// `connectWait` does: a dead host costs one wait, not one per probe.
const PROBE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How many times one inference may be sent, first attempt included.
const MAX_ATTEMPTS: usize = 3;
/// No further attempt starts once a turn has spent this long failing, so a
/// relay that answers nothing cannot hold it for three full timeouts.
const RETRY_BUDGET: Duration = Duration::from_mins(5);
const RETRY_DELAY: Duration = Duration::from_millis(400);
const RATE_LIMIT_DELAY: Duration = Duration::from_secs(2);

/// Whether a client talks through the environment's proxy or straight at the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Proxied,
    Direct,
}

#[derive(Default)]
pub(super) struct HttpClients {
    env: OnceLock<reqwest::Client>,
    direct: OnceLock<reqwest::Client>,
    probe_env: OnceLock<reqwest::Client>,
    probe_direct: OnceLock<reqwest::Client>,
}

impl HttpClients {
    pub(super) fn client_for(&self, url: &Url) -> Result<reqwest::Client> {
        let (cell, route) = if is_loopback_host(url) {
            (&self.direct, Route::Direct)
        } else {
            (&self.env, Route::Proxied)
        };
        Self::build(cell, route, HTTP_CONNECT_TIMEOUT)
    }

    /// The client protocol detection probes with: the same proxy policy as
    /// `client_for`, but a probe's own, shorter connection bound.
    pub(super) fn probe_client_for(&self, url: &Url) -> Result<reqwest::Client> {
        let (cell, route) = if is_loopback_host(url) {
            (&self.probe_direct, Route::Direct)
        } else {
            (&self.probe_env, Route::Proxied)
        };
        Self::build(cell, route, PROBE_CONNECT_TIMEOUT)
    }

    fn build(
        cell: &OnceLock<reqwest::Client>,
        route: Route,
        connect: Duration,
    ) -> Result<reqwest::Client> {
        if let Some(client) = cell.get() {
            return Ok(client.clone());
        }
        let builder = reqwest::Client::builder()
            .connect_timeout(connect)
            .pool_idle_timeout(HTTP_POOL_IDLE_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        let builder = match route {
            Route::Proxied => builder,
            Route::Direct => builder.no_proxy(),
        };
        let built = builder
            .build()
            .map_err(|error| Error::context("failed to build HTTP client".into(), error))?;
        Ok(cell.get_or_init(|| built).clone())
    }
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

pub(crate) fn auth_headers(
    protocol: ProtocolKind,
    secret: &str,
    url: &Url,
) -> HashMap<String, String> {
    match protocol {
        ProtocolKind::OpenAiChat | ProtocolKind::OpenAiResponses | ProtocolKind::SystemOne => {
            HashMap::from([("authorization".into(), format!("Bearer {secret}"))])
        }
        ProtocolKind::Anthropic => HashMap::from([("x-api-key".into(), secret.to_owned())]),
        ProtocolKind::Gemini => {
            let mut headers = HashMap::from([("x-goog-api-key".into(), secret.to_owned())]);
            let official = url
                .host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case("generativelanguage.googleapis.com"));
            if !official {
                headers.insert("authorization".into(), format!("Bearer {secret}"));
            }
            headers
        }
    }
}

pub(crate) fn resolve_endpoint(
    base_url: &str,
    protocol: ProtocolKind,
    model: &str,
) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed)
        .map_err(|error| Error::Config(format!("invalid provider base URL: {error}")))?;
    if protocol == ProtocolKind::Gemini {
        return resolve_gemini_endpoint(&parsed, model);
    }
    if protocol == ProtocolKind::SystemOne
        && (trimmed.ends_with("/systemone") || trimmed.ends_with("/decisions"))
    {
        return Ok(trimmed.to_owned());
    }
    let suffix = match protocol {
        ProtocolKind::OpenAiChat => "/chat/completions",
        ProtocolKind::OpenAiResponses => "/responses",
        ProtocolKind::Anthropic => "/messages",
        ProtocolKind::SystemOne => "/systemone",
        ProtocolKind::Gemini => unreachable!("Gemini returned above"),
    };
    if trimmed.ends_with(suffix) {
        return Ok(trimmed.to_owned());
    }
    let path = parsed.path().trim_end_matches('/');
    if path.is_empty() {
        Ok(format!("{trimmed}/v1{suffix}"))
    } else {
        Ok(format!("{trimmed}{suffix}"))
    }
}

fn resolve_gemini_endpoint(parsed: &Url, model: &str) -> Result<String> {
    let model = model.trim().strip_prefix("models/").unwrap_or(model.trim());
    if model.is_empty() {
        return Err(Error::Config("Gemini model ID must not be empty".into()));
    }
    let mut url = parsed.clone();
    let path = parsed.path().trim_end_matches('/').to_owned();
    if path.ends_with(":generateContent") {
        url.set_path(&format!(
            "{}:streamGenerateContent",
            path.strip_suffix(":generateContent").unwrap_or(&path)
        ));
    } else if path.ends_with(":streamGenerateContent") {
        // A complete endpoint already names its model and operation.
    } else if path.contains("/models/") && !path.ends_with("/models") {
        url.set_path(&format!("{path}:streamGenerateContent"));
    } else {
        let versioned =
            path.ends_with("/v1beta") || path.ends_with("/v1") || path.ends_with("/v1alpha");
        let models = path.ends_with("/models");
        let resource = format!("{model}:streamGenerateContent");
        let mut segments = url.path_segments_mut().map_err(|()| {
            Error::Config("Gemini provider base URL cannot contain path segments".into())
        })?;
        segments.pop_if_empty();
        if !versioned && !models {
            segments.push("v1beta").push("models");
        } else if versioned {
            segments.push("models");
        }
        segments.push(&resource);
    }
    if !url.query_pairs().any(|(name, _)| name == "alt") {
        url.query_pairs_mut().append_pair("alt", "sse");
    }
    Ok(url.into())
}

fn resolve_gemini_models_url(parsed: &Url) -> String {
    let path = parsed.path().trim_end_matches('/');
    let root = match path.split_once("/models/") {
        Some((prefix, _)) => prefix,
        None => path.strip_suffix("/models").unwrap_or(path),
    };
    let root = root
        .strip_suffix(":streamGenerateContent")
        .or_else(|| root.strip_suffix(":generateContent"))
        .unwrap_or(root);
    let versioned =
        root.ends_with("/v1beta") || root.ends_with("/v1") || root.ends_with("/v1alpha");
    let models_path = if versioned {
        format!("{root}/models")
    } else {
        format!("{root}/v1beta/models")
    };
    let mut url = parsed.clone();
    url.set_path(&models_path);
    url.set_query(None);
    url.into()
}

pub(crate) fn resolve_models_url(base_url: &str, protocol: ProtocolKind) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed)
        .map_err(|error| Error::Config(format!("invalid provider base URL: {error}")))?;
    if protocol == ProtocolKind::Gemini {
        return Ok(resolve_gemini_models_url(&parsed));
    }
    if trimmed.ends_with("/models") {
        return Ok(trimmed.to_owned());
    }
    for suffix in [
        "/chat/completions",
        "/responses",
        "/messages",
        "/systemone",
        "/decisions",
    ] {
        if let Some(prefix) = trimmed.strip_suffix(suffix) {
            return Ok(format!("{prefix}/models"));
        }
    }
    let path = parsed.path().trim_end_matches('/');
    if path.is_empty() {
        Ok(format!("{trimmed}/v1/models"))
    } else {
        Ok(format!("{trimmed}/models"))
    }
}

pub(super) fn stream_target(
    http: Arc<HttpClients>,
    target: Result<ResolvedCallTarget>,
    mut invocation: ModelInvocation,
    cancellation: CancellationToken,
    recorder: Option<CallRecorder>,
) -> ProviderStream {
    Box::pin(async_stream::try_stream! {
        let target = target?;
        let endpoint = resolve_endpoint(&target.base_url, target.protocol, &target.upstream_model_id)?;
        let url = Url::parse(&endpoint)
            .map_err(|error| Error::Config(format!("invalid provider endpoint URL: {error}")))?;
        let client = http.client_for(&url)?;
        if invocation.request.model.max_output_tokens.is_none() {
            invocation.request.model.max_output_tokens = target.max_output_tokens;
        }
        if invocation.request.model.context_window_tokens.is_none() {
            invocation.request.model.context_window_tokens = target.context_window;
        }
        if let Some(prompt) = target.system_prompt.as_deref() {
            let prompt = prompt.trim();
            let instructions = invocation.request.prompt.instructions.trim();
            invocation.request.prompt.instructions = if instructions.is_empty() {
                prompt.to_owned()
            } else if prompt.is_empty() {
                instructions.to_owned()
            } else {
                format!("{prompt}\n\n{instructions}")
            };
        }
        let prepared = adapters::prepare_stream_request(
            target.protocol,
            &target.upstream_model_id,
            &invocation,
            target
                .headers
                .iter()
                .map(|header| (header.name.clone(), header.value.clone()))
                .collect(),
            target.call_id_policy,
        )?;
        let attempt = Attempt {
            client,
            url,
            target,
            body: prepared.body_text,
            headers: prepared.headers,
            tool_names: prepared.tool_names,
        };
        yield ModelEvent::Start {
            model_call_id: invocation.call_id.clone(),
        };
        let (sender, mut receiver) = mpsc::channel::<Result<ModelEvent>>(STREAM_EVENT_BUFFER);
        let task_cancel = cancellation.clone();
        let task_recorder = recorder.clone();
        let handle = tokio::spawn(async move {
            let outcome = {
                let mut emit = |event: ModelEvent| {
                    let _ = sender.try_send(Ok(event));
                };
                attempt.run(&task_cancel, task_recorder.as_ref(), &mut emit).await
            };
            if let Err(error) = outcome {
                let _ = sender.send(Err(error)).await;
            }
        });
        while let Some(item) = receiver.recv().await {
            yield item?;
        }
        let _ = handle.await;
    })
}

/// One inference request together with what its attempts share: the endpoint,
/// the body, and the keys a resend may rotate through.
struct Attempt {
    client: reqwest::Client,
    url: Url,
    target: ResolvedCallTarget,
    body: String,
    headers: HashMap<String, String>,
    tool_names: adapters::ToolNames,
}

impl Attempt {
    /// Sends the request, resending it while the failures say nothing about
    /// the request itself and the client has not seen output yet.
    async fn run(
        &self,
        cancellation: &CancellationToken,
        recorder: Option<&CallRecorder>,
        emit: &mut (dyn FnMut(ModelEvent) + Send),
    ) -> Result<()> {
        let started = tokio::time::Instant::now();
        let mut body = self.body.clone();
        let mut attempt = 0;
        let mut gate = adapters::EmitGate::new(emit);
        loop {
            let builder = self.request(attempt, &body, recorder).await;
            let failure = match adapters::execute_stream(
                self.target.protocol,
                self.tool_names.clone(),
                builder,
                cancellation,
                recorder,
                adapters::StreamLimits::default(),
                &mut gate,
            )
            .await
            {
                Ok(()) => {
                    gate.finish();
                    return Ok(());
                }
                Err(failure) => failure,
            };
            // A gateway that rejects `stream_options` says so once; the same
            // body without it is what it wanted.
            if let Some(stripped) = without_stream_usage(&failure.error, &body) {
                body = stripped;
                continue;
            }
            // Once the client has seen output, a second copy would read as the
            // model repeating itself; the failure has to surface instead.
            if gate.committed()
                || !may_retry(
                    &failure,
                    attempt,
                    started.elapsed(),
                    self.target.secrets.len(),
                )
            {
                return Err(failure.error);
            }
            gate.discard();
            tokio::time::sleep(retry_delay(&failure.error, attempt)).await;
            attempt += 1;
        }
    }

    async fn request(
        &self,
        attempt: usize,
        body: &str,
        recorder: Option<&CallRecorder>,
    ) -> reqwest::RequestBuilder {
        let mut headers = auth_headers(
            self.target.protocol,
            self.target.secret_for(attempt),
            &self.url,
        );
        for (name, value) in &self.headers {
            headers.insert(name.clone(), value.clone());
        }
        let mut request = self.client.post(self.url.clone());
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        if let Some(recorder) = recorder {
            let redacted = headers
                .iter()
                .filter(|(name, _)| !is_sensitive_header(name))
                .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                .collect();
            let body_json: Value =
                serde_json::from_str(body).unwrap_or_else(|_| Value::String(body.to_owned()));
            recorder.request(Value::Object(redacted), &body_json).await;
        }
        request.body(body.to_owned())
    }
}

/// Whether a failed attempt is worth sending again, with `keys` the number of
/// enabled keys the provider has.
///
/// Only failures that say nothing about the request qualify, and an auth or
/// quota refusal is only worth another attempt when another key exists.
fn may_retry(
    failure: &adapters::ExecError,
    attempt: usize,
    elapsed: Duration,
    keys: usize,
) -> bool {
    if !failure.retryable || attempt + 1 >= MAX_ATTEMPTS || elapsed >= RETRY_BUDGET {
        return false;
    }
    match &failure.error {
        Error::HttpStatus { status, .. } => {
            matches!(status, 408 | 409 | 425 | 429 | 500..=599)
                || (matches!(status, 401..=403) && keys > 1)
        }
        _ => true,
    }
}

/// The same body minus `stream_options`, when the provider rejected that field.
///
/// Compatibility layers built on a partial `OpenAI` schema answer 400 for an
/// unknown field instead of ignoring it, and usage accounting is optional.
fn without_stream_usage(error: &Error, body: &str) -> Option<String> {
    let Error::HttpStatus {
        status,
        body: detail,
    } = error
    else {
        return None;
    };
    if !matches!(status, 400 | 422) {
        return None;
    }
    let detail = detail.to_ascii_lowercase();
    if !detail.contains("stream_options") && !detail.contains("include_usage") {
        return None;
    }
    let mut value: Value = serde_json::from_str(body).ok()?;
    value.as_object_mut()?.remove("stream_options")?;
    Some(value.to_string())
}

fn retry_delay(error: &Error, attempt: usize) -> Duration {
    if matches!(error, Error::HttpStatus { status: 429, .. }) {
        return RATE_LIMIT_DELAY;
    }
    let rounds = u32::try_from(attempt).unwrap_or(u32::MAX).saturating_add(1);
    RETRY_DELAY.saturating_mul(rounds)
}

pub(super) async fn decide_target(
    http: Arc<HttpClients>,
    target: Result<ResolvedCallTarget>,
    mut request: DecisionRequest,
    cancellation: CancellationToken,
    recorder: Option<CallRecorder>,
) -> Result<DecisionResponse> {
    let target = target?;
    if target.protocol != ProtocolKind::SystemOne {
        return Err(Error::Config(format!(
            "model '{}' is not configured for System One protocol",
            target.upstream_model_id
        )));
    }
    let endpoint = resolve_endpoint(&target.base_url, target.protocol, &target.upstream_model_id)?;
    let url = Url::parse(&endpoint)
        .map_err(|error| Error::Config(format!("invalid provider endpoint URL: {error}")))?;
    let client = http.client_for(&url)?;
    if let Some(prompt) = target.system_prompt.as_deref() {
        adapters::system_one::prepend_instructions(&mut request, prompt);
    }
    let body = adapters::system_one::build_body(&target.upstream_model_id, &request);
    let body_text = serde_json::to_string(&body)?;

    let mut headers = HashMap::from([
        ("accept".into(), "application/json".into()),
        ("content-type".into(), "application/json".into()),
    ]);
    for (name, value) in auth_headers(target.protocol, target.secret_for(0), &url) {
        headers.insert(name, value);
    }
    for header in &target.headers {
        headers.insert(header.name.clone(), header.value.clone());
    }

    let mut builder = client.post(url);
    let mut redacted_headers = serde_json::Map::new();
    for (name, value) in &headers {
        builder = builder.header(name, value);
        if !is_sensitive_header(name) {
            redacted_headers.insert(name.clone(), Value::String(value.clone()));
        }
    }
    if let Some(recorder) = &recorder {
        recorder
            .request(Value::Object(redacted_headers), &body)
            .await;
    }

    let mut response = tokio::select! {
        () = cancellation.cancelled() => return Err(Error::Cancelled),
        () = tokio::time::sleep(DECISION_REQUEST_TIMEOUT) => {
            return Err(Error::Provider(format!(
                "System One request timed out after {} seconds",
                DECISION_REQUEST_TIMEOUT.as_secs()
            )));
        }
        response = builder.body(body_text).send() => {
            response.map_err(|error| Error::Provider(format!("System One network request failed: {error}")))?
        }
    };
    let status = response.status().as_u16();
    if let Some(recorder) = &recorder {
        recorder.response_headers(status).await;
    }
    let bytes = read_decision_bytes(&mut response, &cancellation, recorder.as_ref()).await?;
    if !(200..300).contains(&status) {
        let end = bytes.len().min(MAX_DECISION_ERROR_BYTES);
        return Err(Error::HttpStatus {
            status,
            body: String::from_utf8_lossy(&bytes[..end]).into_owned(),
        });
    }
    let parsed = adapters::system_one::parse_response(&bytes)?;
    if let Some(usage) = parsed.usage
        && let Some(recorder) = &recorder
    {
        recorder.usage(usage).await;
    }
    Ok(parsed)
}

async fn read_decision_bytes(
    response: &mut reqwest::Response,
    cancellation: &CancellationToken,
    recorder: Option<&CallRecorder>,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let chunk = tokio::select! {
            () = cancellation.cancelled() => return Err(Error::Cancelled),
            () = tokio::time::sleep(DECISION_REQUEST_TIMEOUT) => {
                return Err(Error::Provider("System One response timed out".into()));
            }
            chunk = response.chunk() => {
                chunk.map_err(|error| Error::Provider(format!("cannot read System One response: {error}")))?
            }
        };
        let Some(chunk) = chunk else { break };
        if body.len().saturating_add(chunk.len()) > MAX_DECISION_BODY_BYTES {
            return Err(Error::Provider(
                "System One response body exceeds 2 MiB limit".into(),
            ));
        }
        if let Some(recorder) = recorder {
            recorder.response_chunk(&chunk).await;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{
            ContentPart, ModelInvocation, ModelRequest, ModelSpec, NativeWebSearch,
            ProjectedContent, ProjectedMessage, PromptSpec, Role,
        },
        providers::{
            AddModelInput, ModelHeader, ProviderStore, adapters::ProtocolKind,
            store::custom_model_id,
        },
    };
    use futures_util::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn resolves_protocol_endpoints_and_models_urls() {
        assert_eq!(
            resolve_endpoint("https://api.openai.com", ProtocolKind::OpenAiChat, "gpt-5").unwrap(),
            "https://api.openai.com/v1/chat/completions"
        );
        assert_eq!(
            resolve_endpoint(
                "https://api.openai.com/v1",
                ProtocolKind::OpenAiResponses,
                "gpt-5"
            )
            .unwrap(),
            "https://api.openai.com/v1/responses"
        );
        assert_eq!(
            resolve_endpoint(
                "https://gateway.example/proxy",
                ProtocolKind::Anthropic,
                "claude"
            )
            .unwrap(),
            "https://gateway.example/proxy/messages"
        );
        assert_eq!(
            resolve_endpoint(
                "https://gateway.example/custom/chat/completions",
                ProtocolKind::OpenAiChat,
                "gpt-5",
            )
            .unwrap(),
            "https://gateway.example/custom/chat/completions"
        );
        assert_eq!(
            resolve_models_url("https://api.openai.com", ProtocolKind::OpenAiChat).unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            resolve_models_url("https://api.openai.com/v1", ProtocolKind::OpenAiChat).unwrap(),
            "https://api.openai.com/v1/models"
        );
        assert_eq!(
            resolve_models_url(
                "https://api.anthropic.com/v1/messages",
                ProtocolKind::Anthropic
            )
            .unwrap(),
            "https://api.anthropic.com/v1/models"
        );
        assert_eq!(
            resolve_endpoint(
                "https://openrouter.ai/api/v1",
                ProtocolKind::SystemOne,
                "model"
            )
            .unwrap(),
            "https://openrouter.ai/api/v1/systemone"
        );
        assert_eq!(
            resolve_endpoint(
                "https://openrouter.ai/api/alpha/decisions",
                ProtocolKind::SystemOne,
                "model",
            )
            .unwrap(),
            "https://openrouter.ai/api/alpha/decisions"
        );
        assert_eq!(
            resolve_endpoint("https://api.typesafe.ai", ProtocolKind::SystemOne, "model").unwrap(),
            "https://api.typesafe.ai/v1/systemone"
        );
        assert_eq!(
            resolve_models_url(
                "https://openrouter.ai/api/v1/systemone",
                ProtocolKind::SystemOne
            )
            .unwrap(),
            "https://openrouter.ai/api/v1/models"
        );
        assert_eq!(
            resolve_models_url(
                "https://openrouter.ai/api/alpha/decisions",
                ProtocolKind::SystemOne
            )
            .unwrap(),
            "https://openrouter.ai/api/alpha/models"
        );
    }

    #[test]
    fn resolves_gemini_endpoints_and_authentication() {
        let official = Url::parse("https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro:streamGenerateContent?alt=sse").unwrap();
        assert_eq!(
            resolve_endpoint(
                "https://generativelanguage.googleapis.com",
                ProtocolKind::Gemini,
                "models/gemini-3-pro",
            )
            .unwrap(),
            official.as_str()
        );
        assert_eq!(
            resolve_endpoint(
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:generateContent",
                ProtocolKind::Gemini,
                "gemini-3-pro",
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            resolve_endpoint(
                "https://relay.example/v1beta/models",
                ProtocolKind::Gemini,
                "gemini-3-flash"
            )
            .unwrap(),
            "https://relay.example/v1beta/models/gemini-3-flash:streamGenerateContent?alt=sse"
        );
        assert_eq!(
            resolve_models_url(
                "https://generativelanguage.googleapis.com/v1beta/models/gemini-3-pro:streamGenerateContent?alt=sse",
                ProtocolKind::Gemini,
            )
            .unwrap(),
            "https://generativelanguage.googleapis.com/v1beta/models"
        );
        let official_headers = auth_headers(ProtocolKind::Gemini, "secret", &official);
        assert_eq!(
            official_headers.get("x-goog-api-key").map(String::as_str),
            Some("secret")
        );
        assert!(!official_headers.contains_key("authorization"));
        let relay = Url::parse("https://relay.example/v1beta/models").unwrap();
        let relay_headers = auth_headers(ProtocolKind::Gemini, "secret", &relay);
        assert_eq!(
            relay_headers.get("authorization").map(String::as_str),
            Some("Bearer secret")
        );
    }

    async fn mock_sse_server(
        expected_path: &'static str,
        response_body: &'static str,
    ) -> (String, tokio::sync::oneshot::Receiver<(String, String)>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0_u8; 8192];
            let read = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..read]).into_owned();
            let first_line = req.lines().next().unwrap_or_default().to_owned();
            assert!(
                first_line.contains(expected_path),
                "unexpected path in {first_line}"
            );
            let _ = tx.send((first_line, req));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
        });
        (format!("http://{addr}"), rx)
    }

    fn sample_invocation(full_model_id: &str) -> ModelInvocation {
        ModelInvocation {
            call_id: "call-1".into(),
            run_id: "run-1".into(),
            conversation_id: "conv-1".into(),
            provider_call_index: 0,
            request: ModelRequest {
                prompt: PromptSpec {
                    instructions: "Be concise".into(),
                    tools: Vec::new(),
                    web_search: NativeWebSearch::Disabled,
                },
                model: ModelSpec::new(full_model_id),
                history: vec![ProjectedMessage {
                    message_id: "m1".into(),
                    role: Role::User,
                    content: ProjectedContent::Parts(vec![ContentPart::Text { text: "hi".into() }]),
                }],
            },
        }
    }

    #[tokio::test]
    async fn streams_custom_provider_with_per_model_protocol_override() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();
        let sse = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5}}}\n\n\
                   event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
                   event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n\
                   event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
                   event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n\
                   event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let (origin, req_rx) = mock_sse_server("/v1/messages", sse).await;
        let (pid, _) = store
            .create_provider(
                "mixed",
                &origin,
                ProtocolKind::OpenAiChat,
                Some("k1"),
                Some("sk-custom-secret-1234"),
            )
            .unwrap();
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: "claude-sonnet-4-5".into(),
                    display_name: "Sonnet".into(),
                    protocol: Some(ProtocolKind::Anthropic),
                    images: true,
                    max_output_tokens: Some(4096),
                    ..AddModelInput::default()
                }],
            )
            .unwrap();

        let full_id = custom_model_id(&pid, "claude-sonnet-4-5");
        let events: Vec<_> = store
            .stream_model(sample_invocation(&full_id), CancellationToken::new(), None)
            .collect()
            .await;
        let texts: Vec<_> = events.into_iter().map(Result::unwrap).collect();
        assert!(matches!(texts[0], ModelEvent::Start { .. }));
        assert!(
            texts
                .iter()
                .any(|e| matches!(e, ModelEvent::TextDelta(t) if t == "hello"))
        );
        let (_line, raw_req) = req_rx.await.unwrap();
        assert!(
            raw_req
                .to_ascii_lowercase()
                .contains("x-api-key: sk-custom-secret-1234")
        );
    }

    #[tokio::test]
    async fn streams_native_gemini_with_model_in_the_url() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();
        let sse = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hello\"}]}}]}\n\n\
                   data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"lookup\",\"args\":{\"q\":\"rust\"}}}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":4,\"candidatesTokenCount\":2,\"totalTokenCount\":6}}\n\n";
        let (origin, req_rx) = mock_sse_server(
            "/v1beta/models/gemini-3-pro:streamGenerateContent?alt=sse",
            sse,
        )
        .await;
        let (pid, _) = store
            .create_provider(
                "gemini",
                &origin,
                ProtocolKind::Gemini,
                Some("k1"),
                Some("sk-gemini-secret"),
            )
            .unwrap();
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: "models/gemini-3-pro".into(),
                    ..AddModelInput::default()
                }],
            )
            .unwrap();
        let full_id = custom_model_id(&pid, "models/gemini-3-pro");
        let mut invocation = sample_invocation(&full_id);
        invocation.request.prompt.tools = vec![crate::model::ToolDefinition {
            name: "lookup".into(),
            description: String::new(),
            parameters: serde_json::json!({"type": "object"}),
        }];
        let events: Vec<ModelEvent> = store
            .stream_model(invocation, CancellationToken::new(), None)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ModelEvent::TextDelta(text) if text == "hello"))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ModelEvent::ToolCallEnd { index: 0 }))
        );
        assert!(events.iter().any(|event| matches!(
            event,
            ModelEvent::Done(crate::provider::FinishReason::ToolUse)
        )));
        let (_line, raw_req) = req_rx.await.unwrap();
        let lower = raw_req.to_ascii_lowercase();
        assert!(
            lower.contains("x-goog-api-key: sk-gemini-secret"),
            "{raw_req}"
        );
        assert!(
            lower.contains("authorization: bearer sk-gemini-secret"),
            "{raw_req}"
        );
        let body = raw_req.split_once("\r\n\r\n").unwrap().1;
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert!(body.get("model").is_none());
        assert!(body.get("stream").is_none());
        assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
        assert_eq!(
            body["tools"][0]["functionDeclarations"][0]["name"],
            "lookup"
        );
    }

    #[tokio::test]
    async fn model_settings_reach_the_upstream_request() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\n\
                   data: [DONE]\n\n";
        let (origin, req_rx) = mock_sse_server("/v1/chat/completions", sse).await;
        let (pid, _) = store
            .create_provider(
                "headers",
                &origin,
                ProtocolKind::OpenAiChat,
                Some("k1"),
                Some("sk-custom-secret-1234"),
            )
            .unwrap();
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: "gpt-5".into(),
                    display_name: "GPT-5".into(),
                    system_prompt: Some("Extra rules".into()),
                    headers: vec![ModelHeader {
                        name: "x-model-header".into(),
                        value: "on".into(),
                    }],
                    ..AddModelInput::default()
                }],
            )
            .unwrap();

        let full_id = custom_model_id(&pid, "gpt-5");
        let events: Vec<_> = store
            .stream_model(sample_invocation(&full_id), CancellationToken::new(), None)
            .collect()
            .await;
        let texts: Vec<_> = events.into_iter().map(Result::unwrap).collect();
        assert!(
            texts
                .iter()
                .any(|e| matches!(e, ModelEvent::TextDelta(t) if t == "hello"))
        );
        let (_line, raw_req) = req_rx.await.unwrap();
        assert!(
            raw_req.to_ascii_lowercase().contains("x-model-header: on"),
            "{raw_req}"
        );
        assert!(raw_req.contains("Extra rules"), "{raw_req}");
        assert!(
            raw_req.find("Extra rules").unwrap() < raw_req.find("Be concise").unwrap(),
            "{raw_req}"
        );
    }

    #[tokio::test]
    async fn decides_system_one_request_with_headers_and_system_prompt() {
        use std::collections::BTreeMap;

        use crate::providers::adapters::system_one::{DecisionAnswer, DecisionQuestion};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0_u8; 16_384];
            let read = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..read]).into_owned();
            let _ = tx.send(req);
            let body = r#"{
                "model":"typesafe/jev-1.14",
                "answers":{
                    "verdict":{
                        "type":"choice",
                        "choice":"allow",
                        "probabilities":{"allow":0.97,"block":0.03},
                        "confidence":0.95
                    }
                },
                "usage":{"prompt_tokens":64,"completion_tokens":0}
            }"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(resp.as_bytes()).await.unwrap();
        });

        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();
        let (pid, _) = store
            .create_provider(
                "openrouter",
                &format!("http://{addr}"),
                ProtocolKind::OpenAiChat,
                Some("k1"),
                Some("sk-or-secret"),
            )
            .unwrap();
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: "typesafe/jev-1.14".into(),
                    display_name: "Jev 1.14".into(),
                    protocol: Some(ProtocolKind::SystemOne),
                    system_prompt: Some("Follow policy".into()),
                    headers: vec![ModelHeader {
                        name: "x-title".into(),
                        value: "AlphaIO BYOK".into(),
                    }],
                    ..AddModelInput::default()
                }],
            )
            .unwrap();

        let full_id = custom_model_id(&pid, "typesafe/jev-1.14");
        let request = DecisionRequest {
            state: serde_json::json!({"command":"git status"}),
            questions: BTreeMap::from([(
                "verdict".to_owned(),
                DecisionQuestion::Choice {
                    instructions: "Allow or block?".to_owned(),
                    criteria: BTreeMap::from([
                        ("allow".to_owned(), "Safe".to_owned()),
                        ("block".to_owned(), "Unsafe".to_owned()),
                    ]),
                },
            )]),
        };
        let response = store
            .decide_model(&full_id, request, CancellationToken::new(), None)
            .await
            .unwrap();
        assert!(matches!(
            response.answers.get("verdict"),
            Some(DecisionAnswer::Choice { selected, .. }) if selected == "allow"
        ));
        assert_eq!(response.usage.and_then(|u| u.input_tokens), Some(64));
        let raw_req = rx.await.unwrap();
        assert!(raw_req.starts_with("POST /v1/systemone "), "{raw_req}");
        assert!(
            raw_req
                .to_ascii_lowercase()
                .contains("authorization: bearer sk-or-secret"),
            "{raw_req}"
        );
        assert!(
            raw_req
                .to_ascii_lowercase()
                .contains("x-title: alphaio byok"),
            "{raw_req}"
        );
        assert!(
            raw_req.contains("Follow policy\\n\\nAllow or block?"),
            "{raw_req}"
        );
    }

    async fn assert_call_id_roundtrip(
        store: &ProviderStore,
        provider_name: &str,
        model_id: &str,
        policy: crate::providers::CallIdPolicy,
        long_id: &str,
        expected_id: &str,
    ) {
        use crate::model::{ToolCallContent, ToolDefinition, ToolResultContent};

        let sse: &'static str = Box::leak(
            format!(
                "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"{long_id}\",\"function\":{{\"name\":\"lookup\",\"arguments\":\"{{}}\"}}}}]}},\"finish_reason\":\"tool_calls\"}}]}}\n\n\
                 data: [DONE]\n\n"
            )
            .into_boxed_str(),
        );
        let (origin, rx) = mock_sse_server("/v1/chat/completions", sse).await;
        let (pid, _) = store
            .create_provider(
                provider_name,
                &origin,
                ProtocolKind::OpenAiChat,
                Some("k1"),
                Some("sk-test"),
            )
            .unwrap();
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: model_id.into(),
                    call_id_policy: policy,
                    ..AddModelInput::default()
                }],
            )
            .unwrap();

        let full_id = custom_model_id(&pid, model_id);
        let mut inv = sample_invocation(&full_id);
        inv.request.prompt.tools = vec![ToolDefinition {
            name: "lookup".into(),
            description: String::new(),
            parameters: serde_json::json!({ "type": "object" }),
        }];
        inv.request.history = vec![
            ProjectedMessage {
                message_id: "m1".into(),
                role: Role::Assistant,
                content: ProjectedContent::Assistant {
                    text: String::new(),
                    thinking: String::new(),
                    replay_state: None,
                    calls: vec![ToolCallContent {
                        index: 0,
                        call_id: long_id.to_owned(),
                        name: "lookup".into(),
                        arguments: serde_json::json!({}),
                        raw_arguments: None,
                    }],
                },
            },
            ProjectedMessage {
                message_id: "m2".into(),
                role: Role::Tool,
                content: ProjectedContent::ToolResult(ToolResultContent {
                    call_id: long_id.to_owned(),
                    name: "lookup".into(),
                    content: "ok".into(),
                    is_error: false,
                    provider_parts: Vec::new(),
                }),
            },
        ];

        let events = store
            .stream_model(inv, CancellationToken::new(), None)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            ModelEvent::ToolCallStart { call_id, .. } if call_id == long_id
        )));
        let (_line, raw_req) = rx.await.unwrap();
        assert!(raw_req.contains(expected_id), "{raw_req}");
        if expected_id != long_id {
            assert!(!raw_req.contains(long_id), "{raw_req}");
        }
    }

    #[tokio::test]
    async fn stream_model_respects_per_model_call_id_policy() {
        let long_id = format!("call_{}_thought_sig_{}", "a".repeat(48), "b".repeat(48));
        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();

        assert_call_id_roundtrip(
            &store,
            "gemini-gw",
            "gemini-2.5-pro",
            crate::providers::CallIdPolicy::Preserve,
            &long_id,
            &long_id,
        )
        .await;
        assert_call_id_roundtrip(
            &store,
            "strict-gw",
            "gpt-4.1",
            crate::providers::CallIdPolicy::Truncate64,
            &long_id,
            &long_id[..64],
        )
        .await;
    }

    /// Serves one canned response per accepted connection, in order, and
    /// reports what each request looked like. `Connection: close` keeps one
    /// response per connection so the client cannot pipeline onto a reused one.
    async fn mock_sequence(
        responses: Vec<String>,
    ) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            for response in responses {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0_u8; 16 * 1024];
                let read = socket.read(&mut buf).await.unwrap_or_default();
                let _ = tx.send(String::from_utf8_lossy(&buf[..read]).into_owned());
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        (format!("http://{addr}"), rx)
    }

    fn http_response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn chat_delta(text: &str) -> String {
        format!(
            "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\ndata: [DONE]\n\n"
        )
    }

    fn store_with_model(
        origin: &str,
        keys: &[(&str, &str)],
        model_id: &str,
    ) -> (tempfile::TempDir, ProviderStore, String) {
        let dir = tempfile::tempdir().unwrap();
        let store = ProviderStore::at(dir.path().join("providers.json")).unwrap();
        let (pid, _) = store
            .create_provider(
                "relay",
                origin,
                ProtocolKind::OpenAiChat,
                Some(keys[0].0),
                Some(keys[0].1),
            )
            .unwrap();
        for (label, secret) in &keys[1..] {
            store.add_key(&pid, label, secret).unwrap();
        }
        store
            .add_models(
                &pid,
                vec![AddModelInput {
                    id: model_id.into(),
                    ..AddModelInput::default()
                }],
            )
            .unwrap();
        let full_id = custom_model_id(&pid, model_id);
        (dir, store, full_id)
    }

    #[tokio::test]
    async fn resends_a_rejected_key_with_the_next_enabled_key() {
        let (origin, mut requests) = mock_sequence(vec![
            http_response(
                "401 Unauthorized",
                r#"{"error":{"message":"invalid api key"}}"#,
            ),
            http_response("200 OK", &chat_delta("hello")),
        ])
        .await;
        let (_dir, store, full_id) = store_with_model(
            &origin,
            &[("primary", "sk-first"), ("backup", "sk-second")],
            "deepseek-chat",
        );

        let events = store
            .stream_model(sample_invocation(&full_id), CancellationToken::new(), None)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ModelEvent::TextDelta(text) if text == "hello"))
        );

        let first = requests.recv().await.unwrap().to_ascii_lowercase();
        let second = requests.recv().await.unwrap().to_ascii_lowercase();
        assert!(first.contains("bearer sk-first"), "{first}");
        assert!(second.contains("bearer sk-second"), "{second}");
    }

    #[tokio::test]
    async fn surfaces_a_request_error_without_resending_it() {
        let (origin, mut requests) = mock_sequence(vec![http_response(
            "400 Bad Request",
            r#"{"error":{"message":"model not found"}}"#,
        )])
        .await;
        let (_dir, store, full_id) =
            store_with_model(&origin, &[("primary", "sk-first")], "missing-model");

        let events = store
            .stream_model(sample_invocation(&full_id), CancellationToken::new(), None)
            .collect::<Vec<_>>()
            .await;
        let error = events
            .into_iter()
            .find_map(std::result::Result::err)
            .expect("the status surfaces");
        // A resend would have reached a closed port and reported a transport
        // failure instead of the status the gateway actually answered with.
        assert_eq!(
            error.to_string(),
            r#"HTTP 400: {"error":{"message":"model not found"}}"#
        );
        assert!(requests.recv().await.is_some());
    }

    #[tokio::test]
    async fn drops_stream_options_when_the_gateway_rejects_that_field() {
        let (origin, mut requests) = mock_sequence(vec![
            http_response(
                "400 Bad Request",
                r#"{"error":{"message":"Unrecognized request argument supplied: stream_options"}}"#,
            ),
            http_response("200 OK", &chat_delta("hello")),
        ])
        .await;
        let (_dir, store, full_id) =
            store_with_model(&origin, &[("primary", "sk-first")], "qwen-max");

        let events = store
            .stream_model(sample_invocation(&full_id), CancellationToken::new(), None)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ModelEvent::TextDelta(text) if text == "hello"))
        );

        let _first = requests.recv().await.unwrap();
        let second = requests.recv().await.unwrap();
        let body = second.split_once("\r\n\r\n").unwrap().1;
        assert!(!body.contains("stream_options"), "{body}");
        assert!(body.contains("\"stream\":true"), "{body}");
    }

    #[test]
    fn retries_only_failures_the_request_can_survive() {
        let status = |code: u16| adapters::ExecError {
            error: Error::HttpStatus {
                status: code,
                body: String::new(),
            },
            retryable: true,
        };
        let now = Duration::ZERO;
        assert!(super::may_retry(&status(429), 0, now, 1));
        assert!(super::may_retry(&status(503), 0, now, 1));
        assert!(!super::may_retry(&status(400), 0, now, 2));
        // A refused key only becomes a different answer with another key.
        assert!(!super::may_retry(&status(401), 0, now, 1));
        assert!(super::may_retry(&status(401), 0, now, 2));
        // The last attempt and the spent budget both stop the loop.
        assert!(!super::may_retry(
            &status(500),
            super::MAX_ATTEMPTS - 1,
            now,
            2
        ));
        assert!(!super::may_retry(&status(500), 0, super::RETRY_BUDGET, 2));
        // A parse failure is the request's own fault.
        let broken = adapters::ExecError {
            error: Error::Protocol("bad frame".into()),
            retryable: false,
        };
        assert!(!super::may_retry(&broken, 0, now, 2));
    }

    #[test]
    fn strips_stream_options_only_when_the_gateway_named_it() {
        let body =
            r#"{"model":"m","messages":[],"stream":true,"stream_options":{"include_usage":true}}"#;
        let named = Error::HttpStatus {
            status: 400,
            body: "Unrecognized request argument supplied: stream_options".into(),
        };
        let stripped = super::without_stream_usage(&named, body).unwrap();
        assert!(!stripped.contains("stream_options"), "{stripped}");
        assert!(stripped.contains("\"stream\":true"), "{stripped}");
        // Already stripped: a second rejection has nothing left to remove.
        assert!(super::without_stream_usage(&named, &stripped).is_none());

        let unrelated = Error::HttpStatus {
            status: 400,
            body: "model not found".into(),
        };
        assert!(super::without_stream_usage(&unrelated, body).is_none());
        let refused = Error::HttpStatus {
            status: 403,
            body: "stream_options is not allowed".into(),
        };
        assert!(super::without_stream_usage(&refused, body).is_none());
    }
}
