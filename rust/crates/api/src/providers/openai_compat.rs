use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::net::Ipv4Addr;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::body_transform::{BodyTransformContext, BodyTransformHook};
use crate::error::ApiError;
use crate::extra_headers::{ExtraHeadersContext, ExtraHeadersHook};
use crate::http_client::build_http_client_or_default;
use crate::sse::{next_sse_frame, split_sse_frame};
use crate::types::{
    ContentBlockDelta, ContentBlockDeltaEvent, ContentBlockStartEvent, ContentBlockStopEvent,
    InputContentBlock, InputMessage, MessageDelta, MessageDeltaEvent, MessageRequest,
    MessageResponse, MessageStartEvent, MessageStopEvent, OutputContentBlock, StreamEvent,
    ToolChoice, ToolDefinition, ToolResultContentBlock, Usage,
};

use super::retry::{DEFAULT_INITIAL_BACKOFF, DEFAULT_MAX_BACKOFF, DEFAULT_MAX_RETRIES};
use super::{preflight_message_request, resolve_model_alias, Provider, ProviderFuture};

pub const DEFAULT_XAI_BASE_URL: &str = "https://api.x.ai/v1";
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_DASHSCOPE_BASE_URL: &str = "https://dashscope.aliyuncs.com/compatible-mode/v1";
const REQUEST_ID_HEADER: &str = "request-id";
const ALT_REQUEST_ID_HEADER: &str = "x-request-id";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenAiCompatConfig {
    pub provider_name: &'static str,
    pub api_key_env: &'static str,
    pub base_url_env: &'static str,
    pub default_base_url: &'static str,
    /// Maximum request body size in bytes. Provider-specific limits:
    /// - `DashScope`: 6MB (`6_291_456` bytes) - observed in dogfood testing
    /// - `OpenAI`: 100MB (`104_857_600` bytes)
    /// - `xAI`: 50MB (`52_428_800` bytes)
    pub max_request_body_bytes: usize,
}

const XAI_ENV_VARS: &[&str] = &["XAI_API_KEY"];
const OPENAI_ENV_VARS: &[&str] = &["OPENAI_API_KEY"];
const CUSTOM_OPENAI_ENV_VARS: &[&str] = &["CLAWCUSTOMOPENAI_API_KEY"];
const DASHSCOPE_ENV_VARS: &[&str] = &["DASHSCOPE_API_KEY"];

// Provider-specific request body size limits in bytes
const XAI_MAX_REQUEST_BODY_BYTES: usize = 52_428_800; // 50MB
const OPENAI_MAX_REQUEST_BODY_BYTES: usize = 104_857_600; // 100MB
const DASHSCOPE_MAX_REQUEST_BODY_BYTES: usize = 6_291_456; // 6MB (observed limit in dogfood)

pub const OLLAMA_CONFIG: OpenAiCompatConfig = OpenAiCompatConfig {
    provider_name: "Ollama",
    api_key_env: "OLLAMA_HOST",
    base_url_env: "OLLAMA_HOST",
    default_base_url: "http://127.0.0.1:11434/v1",
    max_request_body_bytes: 104_857_600,
};

impl OpenAiCompatConfig {
    #[must_use]
    pub const fn xai() -> Self {
        Self {
            provider_name: "xAI",
            api_key_env: "XAI_API_KEY",
            base_url_env: "XAI_BASE_URL",
            default_base_url: DEFAULT_XAI_BASE_URL,
            max_request_body_bytes: XAI_MAX_REQUEST_BODY_BYTES,
        }
    }

    #[must_use]
    pub const fn openai() -> Self {
        Self {
            provider_name: "OpenAI",
            api_key_env: "OPENAI_API_KEY",
            base_url_env: "OPENAI_BASE_URL",
            default_base_url: DEFAULT_OPENAI_BASE_URL,
            max_request_body_bytes: OPENAI_MAX_REQUEST_BODY_BYTES,
        }
    }

    /// OpenAI-compatible endpoint with its own environment namespace and no default URL.
    #[must_use]
    pub const fn custom_openai() -> Self {
        Self {
            provider_name: "Custom OpenAI",
            api_key_env: "CLAWCUSTOMOPENAI_API_KEY",
            base_url_env: "CLAWCUSTOMOPENAI_BASE_URL",
            default_base_url: "",
            max_request_body_bytes: OPENAI_MAX_REQUEST_BODY_BYTES,
        }
    }

    /// Alibaba `DashScope` compatible-mode endpoint (Qwen family models).
    /// Uses the OpenAI-compatible REST shape at /compatible-mode/v1.
    /// Requested via Discord #clawcode-get-help: native Alibaba API for
    /// higher rate limits than going through `OpenRouter`.
    #[must_use]
    pub const fn dashscope() -> Self {
        Self {
            provider_name: "DashScope",
            api_key_env: "DASHSCOPE_API_KEY",
            base_url_env: "DASHSCOPE_BASE_URL",
            default_base_url: DEFAULT_DASHSCOPE_BASE_URL,
            max_request_body_bytes: DASHSCOPE_MAX_REQUEST_BODY_BYTES,
        }
    }

    #[must_use]
    pub fn credential_env_vars(self) -> &'static [&'static str] {
        match self.provider_name {
            "xAI" => XAI_ENV_VARS,
            "OpenAI" => OPENAI_ENV_VARS,
            "Custom OpenAI" => CUSTOM_OPENAI_ENV_VARS,
            "DashScope" => DASHSCOPE_ENV_VARS,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatClient {
    http: reqwest::Client,
    api_key: String,
    config: OpenAiCompatConfig,
    base_url: String,
    max_retries: u32,
    initial_backoff: Duration,
    max_backoff: Duration,
    body_transform: Option<BodyTransformHook>,
    extra_headers: Option<ExtraHeadersHook>,
}

impl OpenAiCompatClient {
    const fn config(&self) -> OpenAiCompatConfig {
        self.config
    }

    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }
    #[must_use]
    pub fn new(api_key: impl Into<String>, config: OpenAiCompatConfig) -> Self {
        Self {
            http: build_http_client_or_default(),
            api_key: api_key.into(),
            config,
            base_url: read_base_url(config),
            max_retries: DEFAULT_MAX_RETRIES,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            body_transform: None,
            extra_headers: None,
        }
    }

    pub fn from_env(config: OpenAiCompatConfig) -> Result<Self, ApiError> {
        let base_url = read_base_url(config);
        let api_key = match read_env_non_empty(config.api_key_env)? {
            Some(api_key) => api_key,
            None if config.provider_name == "OpenAI"
                && is_local_openai_compatible_base_url(&base_url) =>
            {
                "local-dev-token".to_string()
            }
            None => {
                return Err(ApiError::missing_credentials(
                    config.provider_name,
                    config.credential_env_vars(),
                ));
            }
        };
        Ok(Self::new(api_key, config).with_base_url(base_url))
    }
    /// Create an Ollama client from `OLLAMA_HOST` env var.
    /// Ollama requires no API key; a placeholder is used for the Authorization header.
    pub fn from_ollama_env() -> Option<Self> {
        let host =
            std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
        let base_url = format!("{}/v1", host.trim_end_matches('/'));
        Some(Self {
            http: build_http_client_or_default(),
            api_key: "ollama".to_string(),
            config: OLLAMA_CONFIG,
            base_url,
            max_retries: DEFAULT_MAX_RETRIES,
            initial_backoff: DEFAULT_INITIAL_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            body_transform: None,
            extra_headers: None,
        })
    }

    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    #[must_use]
    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }

    #[must_use]
    pub fn with_retry_policy(
        mut self,
        max_retries: u32,
        initial_backoff: Duration,
        max_backoff: Duration,
    ) -> Self {
        self.max_retries = max_retries;
        self.initial_backoff = initial_backoff;
        self.max_backoff = max_backoff;
        self
    }

    /// Replace the internal HTTP client with one that respects the given
    /// timeout configuration.
    #[must_use]
    pub fn with_timeout(mut self, timeout: &crate::http_client::TimeoutConfig) -> Self {
        self.http = crate::http_client::build_http_client_with_opts(
            &crate::http_client::ProxyConfig::from_env(),
            timeout,
        )
        .unwrap_or_else(|_| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent("clawd-rust-tools/0.1")
                .connect_timeout(timeout.connect_timeout)
                .timeout(timeout.request_timeout)
                .build()
                .expect("fallback client without proxy should always succeed")
        });
        self
    }

    /// Install a provider that may add outbound headers to each model request.
    ///
    /// The provider sees the final JSON body and can only add headers.
    #[must_use]
    pub fn with_extra_headers_provider(mut self, provider: ExtraHeadersHook) -> Self {
        self.extra_headers = Some(provider);
        self
    }

    /// Install a provider that may transform the outbound JSON body of each
    /// model request.
    ///
    /// The provider sees the final rendered JSON body.
    #[must_use]
    pub fn with_body_transform_provider(mut self, provider: BodyTransformHook) -> Self {
        self.body_transform = Some(provider);
        self
    }

    pub async fn send_message(
        &self,
        request: &MessageRequest,
    ) -> Result<MessageResponse, ApiError> {
        let original_model = request.model.clone();
        let canonical = resolve_model_alias(&request.model);

        let mut request = MessageRequest {
            stream: false,
            ..request.clone()
        };
        request.model = canonical;

        preflight_message_request(&request)?;
        let response = self.send_with_retry(&request).await?;
        let request_id = request_id_from_headers(response.headers());
        let body = response.text().await.map_err(ApiError::from)?;
        if let Ok(raw) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(parsed_err) = extract_gateway_error(
                &raw,
                reqwest::StatusCode::BAD_REQUEST,
                "provider returned an error",
            ) {
                return Err(ApiError::Api {
                    status: parsed_err.status,
                    error_type: parsed_err.error_type,
                    message: Some(parsed_err.message),
                    request_id: request_id.map(String::into_boxed_str),
                    body,
                    retryable: false,
                    suggested_action: suggested_action_for_status(parsed_err.status),
                    retry_after: None,
                });
            }
        } else {
            let trimmed_body = body.trim_start();
            if trimmed_body.starts_with('<') {
                return Err(ApiError::Api {
                    status: reqwest::StatusCode::BAD_REQUEST,
                    error_type: Some("invalid_response".to_string()),
                    message: Some(
                        "provider returned HTML instead of JSON (check endpoint URL)".to_string(),
                    ),
                    request_id: request_id.map(String::into_boxed_str),
                    body: body.chars().take(200).collect(),
                    retryable: false,
                    suggested_action: Some("verify the API endpoint URL is correct"),
                    retry_after: None,
                });
            }
        }
        let payload = serde_json::from_str::<ChatCompletionResponse>(&body).map_err(|error| {
            ApiError::json_deserialize(self.config.provider_name, &original_model, &body, error)
        })?;
        let mut normalized = normalize_response(&request.model, payload)?;
        if normalized.request_id.is_none() {
            normalized.request_id = request_id;
        }
        normalized.model = original_model;
        Ok(normalized)
    }

    pub async fn stream_message(
        &self,
        request: &MessageRequest,
    ) -> Result<MessageStream, ApiError> {
        let original_model = request.model.clone();
        let canonical = resolve_model_alias(&request.model);

        let mut streaming_request = request.clone().with_streaming();
        streaming_request.model = canonical;

        preflight_message_request(&streaming_request)?;
        let response = self.send_with_retry(&streaming_request).await?;

        Ok(MessageStream {
            request_id: request_id_from_headers(response.headers()),
            response,
            parser: OpenAiSseParser::with_context(
                self.config.provider_name,
                original_model.clone(),
            ),
            pending: VecDeque::new(),
            done: false,
            state: StreamState::new(original_model),
        })
    }

    async fn send_with_retry(
        &self,
        request: &MessageRequest,
    ) -> Result<reqwest::Response, ApiError> {
        super::retry::send_with_retry(
            self.max_retries,
            self.initial_backoff,
            self.max_backoff,
            |_attempt| async move {
                let response = self.send_raw_request(request).await?;
                expect_success(response).await
            },
        )
        .await
    }

    async fn send_raw_request(
        &self,
        request: &MessageRequest,
    ) -> Result<reqwest::Response, ApiError> {
        // Pre-flight check: verify request body size against provider limits
        check_request_body_size_for_base_url(request, self.config(), &self.base_url)?;

        let request_url = chat_completions_endpoint(&self.base_url);
        let request_body =
            build_chat_completion_request_for_base_url(request, self.config(), &self.base_url);
        let request_body = self
            .body_transform
            .as_ref()
            .and_then(|body_transform| {
                body_transform.apply(&BodyTransformContext {
                    provider: self.config.provider_name,
                    model: &request.model,
                    body: &request_body,
                })
            })
            .unwrap_or(request_body);
        let mut request_builder = self
            .http
            .post(&request_url)
            .header("content-type", "application/json")
            .bearer_auth(&self.api_key)
            .json(&request_body);
        if let Some(extra_headers) = &self.extra_headers {
            request_builder = extra_headers.apply(
                request_builder,
                &ExtraHeadersContext {
                    provider: self.config.provider_name,
                    model: &request.model,
                    body: &request_body,
                },
            );
        }
        request_builder.send().await.map_err(ApiError::from)
    }
}

/// Deserialize a JSON field as a `Vec<T>`, treating an explicit `null` value
/// the same as a missing field (i.e. as an empty vector).
/// Some OpenAI-compatible providers emit `"tool_calls": null` instead of
/// omitting the field or using `[]`, which serde's `#[serde(default)]` alone
/// does not tolerate — `default` only handles absent keys, not null values.
fn deserialize_null_as_empty_vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

impl Provider for OpenAiCompatClient {
    type Stream = MessageStream;

    fn send_message<'a>(
        &'a self,
        request: &'a MessageRequest,
    ) -> ProviderFuture<'a, MessageResponse> {
        Box::pin(async move { self.send_message(request).await })
    }

    fn stream_message<'a>(
        &'a self,
        request: &'a MessageRequest,
    ) -> ProviderFuture<'a, Self::Stream> {
        Box::pin(async move { self.stream_message(request).await })
    }
}

#[derive(Debug)]
pub struct MessageStream {
    request_id: Option<String>,
    response: reqwest::Response,
    parser: OpenAiSseParser,
    pending: VecDeque<StreamEvent>,
    done: bool,
    state: StreamState,
}

impl MessageStream {
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    pub async fn next_event(&mut self) -> Result<Option<StreamEvent>, ApiError> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Ok(Some(event));
            }

            if self.done {
                self.pending.extend(self.state.finish()?);
                if let Some(event) = self.pending.pop_front() {
                    return Ok(Some(event));
                }
                return Ok(None);
            }

            match self.response.chunk().await? {
                Some(chunk) => {
                    for parsed in self.parser.push(&chunk)? {
                        self.pending.extend(self.state.ingest_chunk(parsed)?);
                    }
                }
                None => {
                    self.done = true;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct OpenAiSseParser {
    buffer: Vec<u8>,
    provider: String,
    model: String,
}

impl OpenAiSseParser {
    fn with_context(provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            buffer: Vec::new(),
            provider: provider.into(),
            model: model.into(),
        }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<Vec<ChatCompletionChunk>, ApiError> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();

        while let Some(frame) = next_sse_frame(&mut self.buffer) {
            if let Some(event) = parse_sse_frame(&frame, &self.provider, &self.model)? {
                events.push(event);
            }
        }

        Ok(events)
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug)]
struct StreamState {
    model: String,
    message_started: bool,
    text_started: bool,
    text_finished: bool,
    finished: bool,
    stop_reason: Option<String>,
    usage: Option<Usage>,
    tool_calls: BTreeMap<u32, ToolCallState>,
    thinking_started: bool,
    thinking_finished: bool,
}

impl StreamState {
    fn new(model: String) -> Self {
        Self {
            model,
            message_started: false,
            text_started: false,
            text_finished: false,
            finished: false,
            stop_reason: None,
            usage: None,
            tool_calls: BTreeMap::new(),
            thinking_started: false,
            thinking_finished: false,
        }
    }

    #[allow(clippy::too_many_lines)]
    fn ingest_chunk(&mut self, chunk: ChatCompletionChunk) -> Result<Vec<StreamEvent>, ApiError> {
        let mut events = Vec::new();
        if !self.message_started {
            self.message_started = true;
            events.push(StreamEvent::MessageStart(MessageStartEvent {
                message: MessageResponse {
                    id: chunk.id.clone(),
                    kind: "message".to_string(),
                    role: "assistant".to_string(),
                    content: Vec::new(),
                    model: chunk.model.clone().unwrap_or_else(|| self.model.clone()),
                    stop_reason: None,
                    stop_sequence: None,
                    usage: Usage {
                        input_tokens: 0,
                        cache_creation_input_tokens: 0,
                        cache_read_input_tokens: 0,
                        output_tokens: 0,
                    },
                    request_id: None,
                },
            }));
        }

        if let Some(usage) = chunk.usage {
            self.usage = Some(usage.normalized());
        }

        for choice in chunk.choices {
            // Handle reasoning/thinking from various provider fields
            if let Some(reasoning) = choice
                .delta
                .reasoning_content
                .filter(|value| !value.is_empty())
                .or(choice.delta.reasoning.filter(|value| !value.is_empty()))
                .or(choice
                    .delta
                    .thinking
                    .and_then(|t| t.content)
                    .filter(|value| !value.is_empty()))
            {
                if !self.thinking_started {
                    self.thinking_started = true;
                    events.push(StreamEvent::ContentBlockStart(ContentBlockStartEvent {
                        index: 0,
                        content_block: OutputContentBlock::Thinking {
                            thinking: String::new(),
                            signature: None,
                        },
                    }));
                }
                events.push(StreamEvent::ContentBlockDelta(ContentBlockDeltaEvent {
                    index: 0,
                    delta: ContentBlockDelta::ThinkingDelta {
                        thinking: reasoning,
                    },
                }));
            }

            if let Some(content) = choice.delta.content.filter(|value| !value.is_empty()) {
                self.close_thinking(&mut events);
                if !self.text_started {
                    self.text_started = true;
                    events.push(StreamEvent::ContentBlockStart(ContentBlockStartEvent {
                        index: self.text_block_index(),
                        content_block: OutputContentBlock::Text {
                            text: String::new(),
                        },
                    }));
                }
                events.push(StreamEvent::ContentBlockDelta(ContentBlockDeltaEvent {
                    index: self.text_block_index(),
                    delta: ContentBlockDelta::TextDelta { text: content },
                }));
            }

            for tool_call in choice.delta.tool_calls {
                self.close_thinking(&mut events);
                let tool_index_offset = self.tool_index_offset();
                let state = self.tool_calls.entry(tool_call.index).or_default();
                state.apply(tool_call);
                let block_index = state.block_index(tool_index_offset);
                if !state.started {
                    if let Some(start_event) = state.start_event(tool_index_offset)? {
                        state.started = true;
                        events.push(StreamEvent::ContentBlockStart(start_event));
                    } else {
                        continue;
                    }
                }
                if let Some(delta_event) = state.delta_event(tool_index_offset) {
                    events.push(StreamEvent::ContentBlockDelta(delta_event));
                }
                if choice.finish_reason.as_deref() == Some("tool_calls") && !state.stopped {
                    state.stopped = true;
                    events.push(StreamEvent::ContentBlockStop(ContentBlockStopEvent {
                        index: block_index,
                    }));
                }
            }

            if let Some(finish_reason) = choice.finish_reason {
                self.stop_reason = Some(normalize_finish_reason(&finish_reason));
                if finish_reason == "tool_calls" {
                    let tool_index_offset = self.tool_index_offset();
                    for state in self.tool_calls.values_mut() {
                        if state.started && !state.stopped {
                            state.stopped = true;
                            events.push(StreamEvent::ContentBlockStop(ContentBlockStopEvent {
                                index: state.block_index(tool_index_offset),
                            }));
                        }
                    }
                }
            }
        }

        Ok(events)
    }

    fn finish(&mut self) -> Result<Vec<StreamEvent>, ApiError> {
        if self.finished {
            return Ok(Vec::new());
        }
        self.finished = true;

        let mut events = Vec::new();
        self.close_thinking(&mut events);
        if self.text_started && !self.text_finished {
            self.text_finished = true;
            events.push(StreamEvent::ContentBlockStop(ContentBlockStopEvent {
                index: self.text_block_index(),
            }));
        }

        let tool_index_offset = self.tool_index_offset();
        for state in self.tool_calls.values_mut() {
            if !state.started {
                if let Some(start_event) = state.start_event(tool_index_offset)? {
                    state.started = true;
                    events.push(StreamEvent::ContentBlockStart(start_event));
                    if let Some(delta_event) = state.delta_event(tool_index_offset) {
                        events.push(StreamEvent::ContentBlockDelta(delta_event));
                    }
                }
            }
            if state.started && !state.stopped {
                state.stopped = true;
                events.push(StreamEvent::ContentBlockStop(ContentBlockStopEvent {
                    index: state.block_index(tool_index_offset),
                }));
            }
        }

        if self.message_started {
            events.push(StreamEvent::MessageDelta(MessageDeltaEvent {
                delta: MessageDelta {
                    stop_reason: Some(
                        self.stop_reason
                            .clone()
                            .unwrap_or_else(|| "end_turn".to_string()),
                    ),
                    stop_sequence: None,
                },
                usage: self.usage.clone().unwrap_or(Usage {
                    input_tokens: 0,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                    output_tokens: 0,
                }),
            }));
            events.push(StreamEvent::MessageStop(MessageStopEvent {}));
        }
        Ok(events)
    }

    fn close_thinking(&mut self, events: &mut Vec<StreamEvent>) {
        if self.thinking_started && !self.thinking_finished {
            self.thinking_finished = true;
            events.push(StreamEvent::ContentBlockStop(ContentBlockStopEvent {
                index: 0,
            }));
        }
    }

    const fn text_block_index(&self) -> u32 {
        if self.thinking_started {
            1
        } else {
            0
        }
    }

    const fn tool_index_offset(&self) -> u32 {
        if self.thinking_started {
            2
        } else {
            1
        }
    }
}

#[derive(Debug, Default)]
struct ToolCallState {
    openai_index: u32,
    id: Option<String>,
    name: Option<String>,
    arguments: String,
    emitted_len: usize,
    started: bool,
    stopped: bool,
}

impl ToolCallState {
    fn apply(&mut self, tool_call: DeltaToolCall) {
        self.openai_index = tool_call.index;
        if let Some(id) = tool_call.id {
            self.id = Some(id);
        }
        if let Some(name) = tool_call.function.name {
            self.name = Some(name);
        }
        if let Some(arguments) = tool_call.function.arguments {
            self.arguments.push_str(&arguments);
        }
    }

    const fn block_index(&self, offset: u32) -> u32 {
        self.openai_index + offset
    }

    #[allow(clippy::unnecessary_wraps)]
    fn start_event(&self, offset: u32) -> Result<Option<ContentBlockStartEvent>, ApiError> {
        let Some(name) = self.name.clone() else {
            return Ok(None);
        };
        let id = self
            .id
            .clone()
            .unwrap_or_else(|| format!("tool_call_{}", self.openai_index));
        Ok(Some(ContentBlockStartEvent {
            index: self.block_index(offset),
            content_block: OutputContentBlock::ToolUse {
                id,
                name,
                input: json!({}),
            },
        }))
    }

    fn delta_event(&mut self, offset: u32) -> Option<ContentBlockDeltaEvent> {
        if self.emitted_len >= self.arguments.len() {
            return None;
        }
        let delta = self.arguments[self.emitted_len..].to_string();
        self.emitted_len = self.arguments.len();
        Some(ContentBlockDeltaEvent {
            index: self.block_index(offset),
            delta: ContentBlockDelta::InputJsonDelta {
                partial_json: delta,
            },
        })
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    #[serde(default)]
    id: String,
    model: String,
    choices: Vec<ChatChoice>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    role: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    tool_calls: Vec<ResponseToolCall>,
}

#[derive(Debug, Deserialize)]
struct ResponseToolCall {
    id: String,
    function: ResponseToolFunction,
}

#[derive(Debug, Deserialize)]
struct ResponseToolFunction {
    name: String,
    arguments: String,
}

#[derive(Debug, Deserialize)]
struct OpenAiUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
    #[serde(default)]
    prompt_tokens_details: Option<OpenAiPromptTokensDetails>,
}

#[derive(Debug, Deserialize)]
struct OpenAiPromptTokensDetails {
    #[serde(default)]
    cached_tokens: u32,
}

impl OpenAiUsage {
    fn normalized(&self) -> Usage {
        let cached_tokens = self
            .prompt_tokens_details
            .as_ref()
            .map_or(0, |details| details.cached_tokens);
        Usage {
            input_tokens: self.prompt_tokens.saturating_sub(cached_tokens),
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: cached_tokens,
            output_tokens: self.completion_tokens,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChunk {
    #[serde(default)]
    id: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<ChunkChoice>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Debug, Deserialize)]
struct ChunkChoice {
    #[serde(default)]
    delta: ChunkDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChunkDelta {
    #[serde(default)]
    content: Option<String>,
    /// Some providers (GLM, DeepSeek) emit reasoning in `reasoning_content`
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    thinking: Option<ThinkingDelta>,
    #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
    tool_calls: Vec<DeltaToolCall>,
}

#[derive(Debug, Default, Deserialize)]
struct ThinkingDelta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DeltaToolCall {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: DeltaFunction,
}

#[derive(Debug, Default, Deserialize)]
struct DeltaFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedGatewayError {
    status: reqwest::StatusCode,
    error_type: Option<String>,
    message: String,
}

fn first_non_empty_json_str<'a>(
    obj: &'a serde_json::Map<String, Value>,
    keys: &[&str],
) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        obj.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn parse_error_status_code(value: Option<&Value>) -> Option<reqwest::StatusCode> {
    let raw_code = match value? {
        Value::Number(num) => num.as_u64().and_then(|n| u16::try_from(n).ok()),
        Value::String(text) => text.trim().parse::<u16>().ok(),
        _ => None,
    }?;
    (400..=599)
        .contains(&raw_code)
        .then(|| reqwest::StatusCode::from_u16(raw_code).ok())
        .flatten()
}

fn non_numeric_code_str(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?.trim();
    if text.is_empty() || text.parse::<u16>().is_ok() {
        None
    } else {
        Some(text.to_string())
    }
}

/// Extract structured error details from JSON error envelopes while ignoring
/// benign `"error": null` / `"error": false` / `"error": ""` fields that some
/// OpenAI-compatible gateways serialize alongside valid `choices`.
fn extract_gateway_error(
    raw: &Value,
    default_status: reqwest::StatusCode,
    fallback_message: &str,
) -> Option<ParsedGatewayError> {
    let root = raw.as_object()?;
    let has_choices = root.get("choices").and_then(Value::as_array).is_some();

    if let Some(err_val) = root.get("error") {
        match err_val {
            Value::Null | Value::Bool(false) => {}
            Value::String(text) => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let status =
                        parse_error_status_code(root.get("code").or_else(|| root.get("status")))
                            .unwrap_or(default_status);
                    let error_type = first_non_empty_json_str(root, &["type"])
                        .map(str::to_owned)
                        .or_else(|| non_numeric_code_str(root.get("code")));
                    return Some(ParsedGatewayError {
                        status,
                        error_type,
                        message: trimmed.to_string(),
                    });
                }
            }
            Value::Object(err_obj) => {
                if !(err_obj.is_empty() && has_choices) {
                    let status = parse_error_status_code(
                        err_obj
                            .get("code")
                            .or_else(|| err_obj.get("status"))
                            .or_else(|| root.get("code"))
                            .or_else(|| root.get("status")),
                    )
                    .unwrap_or(default_status);
                    let error_type = first_non_empty_json_str(err_obj, &["type"])
                        .map(str::to_owned)
                        .or_else(|| non_numeric_code_str(err_obj.get("code")))
                        .or_else(|| first_non_empty_json_str(root, &["type"]).map(str::to_owned));
                    let message = first_non_empty_json_str(err_obj, &["message", "msg", "detail"])
                        .or_else(|| first_non_empty_json_str(root, &["message", "msg", "detail"]))
                        .unwrap_or(fallback_message)
                        .to_string();
                    return Some(ParsedGatewayError {
                        status,
                        error_type,
                        message,
                    });
                }
            }
            Value::Bool(true) => {
                let status =
                    parse_error_status_code(root.get("code").or_else(|| root.get("status")))
                        .unwrap_or(default_status);
                let error_type = first_non_empty_json_str(root, &["type"])
                    .map(str::to_owned)
                    .or_else(|| non_numeric_code_str(root.get("code")));
                let message = first_non_empty_json_str(root, &["message", "msg", "detail"])
                    .unwrap_or(fallback_message)
                    .to_string();
                return Some(ParsedGatewayError {
                    status,
                    error_type,
                    message,
                });
            }
            _ if !has_choices => {
                return Some(ParsedGatewayError {
                    status: default_status,
                    error_type: None,
                    message: fallback_message.to_string(),
                });
            }
            _ => {}
        }
    }

    if !has_choices && root.get("success") == Some(&Value::Bool(false)) {
        let status = parse_error_status_code(root.get("code").or_else(|| root.get("status")))
            .unwrap_or(default_status);
        let error_type = first_non_empty_json_str(root, &["type"])
            .map(str::to_owned)
            .or_else(|| non_numeric_code_str(root.get("code")));
        let message = first_non_empty_json_str(root, &["message", "msg", "error_msg", "detail"])
            .unwrap_or(fallback_message)
            .to_string();
        return Some(ParsedGatewayError {
            status,
            error_type,
            message,
        });
    }

    None
}

/// Returns true for models known to reject tuning parameters like temperature,
/// `top_p`, `frequency_penalty`, and `presence_penalty`. These are typically
/// reasoning/chain-of-thought models with fixed sampling.
/// Returns true for models known to reject tuning parameters like temperature,
/// `top_p`, `frequency_penalty`, and `presence_penalty`. These are typically
/// reasoning/chain-of-thought models with fixed sampling.
/// Public for benchmarking and testing purposes.
#[must_use]
pub fn is_reasoning_model(model: &str) -> bool {
    let lowered = model.to_ascii_lowercase();
    // Strip any provider/ prefix for the check (e.g. qwen/qwen-qwq -> qwen-qwq)
    let canonical = lowered.rsplit('/').next().unwrap_or(lowered.as_str());
    // OpenAI reasoning models
    canonical.starts_with("o1")
        || canonical.starts_with("o3")
        || canonical.starts_with("o4")
        // xAI reasoning: grok-3-mini always uses reasoning mode
        || canonical == "grok-3-mini"
        // Alibaba DashScope reasoning variants (QwQ + Qwen3-Thinking family)
        || canonical.starts_with("qwen-qwq")
        || canonical.starts_with("qwq")
        || canonical.contains("thinking")
}

/// Returns true for OpenAI-compatible `DeepSeek` V4 models that require prior
/// assistant reasoning to be echoed back as `reasoning_content` in history.
#[must_use]
pub fn model_requires_reasoning_content_in_history(model: &str) -> bool {
    let lowered = model.to_ascii_lowercase();
    let canonical = lowered.rsplit('/').next().unwrap_or(lowered.as_str());
    canonical.starts_with("deepseek-v4")
}

/// Strip routing prefix (e.g., "openai/gpt-4" → "gpt-4") for the wire.
/// The prefix is used only to select transport; the backend expects the
/// bare model id. Use `local/` to force OpenAI-compatible routing while
/// preserving any slashes that follow the prefix.
#[allow(dead_code)]
fn strip_routing_prefix(model: &str) -> &str {
    if let Some(pos) = model.find('/') {
        let prefix = &model[..pos];
        // Only strip if the prefix before "/" is a known routing prefix,
        // not if "/" appears in the middle of the model name for other reasons.
        if matches!(
            prefix,
            "openai" | "xai" | "grok" | "qwen" | "kimi" | "local"
        ) {
            &model[pos + 1..]
        } else {
            model
        }
    } else {
        model
    }
}

fn normalize_base_url_for_model_routing(url: &str) -> &str {
    let trimmed = url.trim_end_matches('/');
    trimmed
        .strip_suffix("/chat/completions")
        .map(|value| value.trim_end_matches('/'))
        .unwrap_or(trimmed)
}

fn url_host(url: &str) -> &str {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_port)| host_port);
    if host_port.starts_with('[') {
        return host_port
            .split(']')
            .next()
            .unwrap_or("")
            .trim_start_matches('[');
    }
    host_port.split(':').next().unwrap_or("")
}

/// Returns true when `url`'s host is loopback or a private-network address
/// (`localhost`, `127.0.0.1`, `10.x`, `192.168.x`, `172.16-31.x`). Used to
/// waive auth requirements for local OpenAI-compatible servers (Ollama, LM
/// Studio, llama.cpp, vLLM) that don't expect a real API key.
#[must_use]
pub fn is_local_openai_compatible_base_url(url: &str) -> bool {
    let host = url_host(url.trim());
    if host.eq_ignore_ascii_case("localhost") || host == "::1" {
        return true;
    }
    let Ok(address) = host.parse::<Ipv4Addr>() else {
        return false;
    };
    let [first, second, ..] = address.octets();
    matches!(first, 10 | 127)
        || first == 192 && second == 168
        || first == 172 && (16..=31).contains(&second)
}

fn wire_model_for_base_url<'a>(
    model: &'a str,
    config: OpenAiCompatConfig,
    base_url: &str,
) -> Cow<'a, str> {
    let Some(pos) = model.find('/') else {
        return Cow::Borrowed(model);
    };
    let prefix = &model[..pos];
    let lowered_prefix = prefix.to_ascii_lowercase();

    if lowered_prefix == "openai" {
        let normalized_base_url = normalize_base_url_for_model_routing(base_url);
        let default_base_url = normalize_base_url_for_model_routing(config.default_base_url);
        if normalized_base_url.eq_ignore_ascii_case(default_base_url)
            || is_local_openai_compatible_base_url(base_url)
        {
            return Cow::Borrowed(&model[pos + 1..]);
        }
        return Cow::Borrowed(model);
    }

    if matches!(lowered_prefix.as_str(), "xai" | "grok" | "qwen" | "kimi") {
        return Cow::Borrowed(&model[pos + 1..]);
    }
    if lowered_prefix == "local" {
        return Cow::Borrowed(&model[pos + 1..]);
    }

    Cow::Borrowed(model)
}

/// Estimate the serialized JSON size of a request payload in bytes.
/// This is a pre-flight check to avoid hitting provider-specific size limits.
#[must_use]
pub fn estimate_request_body_size(request: &MessageRequest, config: OpenAiCompatConfig) -> usize {
    estimate_request_body_size_for_base_url(request, config, &read_base_url(config))
}

fn estimate_request_body_size_for_base_url(
    request: &MessageRequest,
    config: OpenAiCompatConfig,
    base_url: &str,
) -> usize {
    let payload = build_chat_completion_request_for_base_url(request, config, base_url);
    // serde_json::to_vec gives us the exact byte size of the serialized JSON
    serde_json::to_vec(&payload).map_or(0, |v| v.len())
}

/// Pre-flight check for request body size against provider limits.
/// Returns Ok(()) if the request is within limits, or an error with
/// a clear message about the size limit being exceeded.
pub fn check_request_body_size(
    request: &MessageRequest,
    config: OpenAiCompatConfig,
) -> Result<(), ApiError> {
    check_request_body_size_for_base_url(request, config, &read_base_url(config))
}

fn check_request_body_size_for_base_url(
    request: &MessageRequest,
    config: OpenAiCompatConfig,
    base_url: &str,
) -> Result<(), ApiError> {
    let estimated_bytes = estimate_request_body_size_for_base_url(request, config, base_url);
    let max_bytes = config.max_request_body_bytes;

    if estimated_bytes > max_bytes {
        Err(ApiError::RequestBodySizeExceeded {
            estimated_bytes,
            max_bytes,
            provider: config.provider_name,
        })
    } else {
        Ok(())
    }
}

/// Builds a chat completion request payload from a `MessageRequest`.
/// Public for benchmarking purposes.
#[must_use]
pub fn build_chat_completion_request(
    request: &MessageRequest,
    config: OpenAiCompatConfig,
) -> Value {
    build_chat_completion_request_for_base_url(request, config, &read_base_url(config))
}

fn build_chat_completion_request_for_base_url(
    request: &MessageRequest,
    config: OpenAiCompatConfig,
    base_url: &str,
) -> Value {
    let mut messages = Vec::new();
    if let Some(system) = request.system.as_ref().filter(|value| !value.is_empty()) {
        messages.push(json!({
            "role": "system",
            "content": system,
        }));
    }
    // Resolve the transport routing prefix into the wire model. Custom
    // OpenAI-compatible gateways may require slash-containing slugs intact.
    let wire_model = wire_model_for_base_url(&request.model, config, base_url);
    let wire_model = wire_model.as_ref();
    for message in &request.messages {
        messages.extend(translate_message(message, wire_model));
    }
    // Sanitize: drop any `role:"tool"` message that does not have a valid
    // paired `role:"assistant"` with a `tool_calls` entry carrying the same
    // `id` immediately before it (directly or as part of a run of tool
    // results). OpenAI-compatible backends return 400 for orphaned tool
    // messages regardless of how they were produced (compaction, session
    // editing, resume, etc.). We drop rather than error so the request can
    // still proceed with the remaining history intact.
    messages = sanitize_tool_message_pairing(messages);

    // gpt-5* requires `max_completion_tokens`; older OpenAI models accept both.
    // We send the correct field based on the wire model name so gpt-5.x requests
    // don't fail with "unknown field max_tokens".
    let max_tokens_key = if wire_model.starts_with("gpt-5") {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };

    let mut payload = json!({
        "model": wire_model,
        max_tokens_key: request.max_tokens,
        "messages": messages,
        "stream": request.stream,
    });

    if request.stream && should_request_stream_usage(config) {
        payload["stream_options"] = json!({ "include_usage": true });
    }

    if let Some(tools) = &request.tools {
        payload["tools"] =
            Value::Array(tools.iter().map(openai_tool_definition).collect::<Vec<_>>());
    }
    if let Some(tool_choice) = &request.tool_choice {
        payload["tool_choice"] = openai_tool_choice(tool_choice);
    }

    // OpenAI-compatible tuning parameters — only included when explicitly set.
    // Reasoning models (o1/o3/o4/grok-3-mini) reject these params with 400;
    // silently strip them to avoid cryptic provider errors.
    if !is_reasoning_model(&request.model) {
        if let Some(temperature) = request.temperature {
            payload["temperature"] = json!(temperature);
        }
        if let Some(top_p) = request.top_p {
            payload["top_p"] = json!(top_p);
        }
        if let Some(frequency_penalty) = request.frequency_penalty {
            payload["frequency_penalty"] = json!(frequency_penalty);
        }
        if let Some(presence_penalty) = request.presence_penalty {
            payload["presence_penalty"] = json!(presence_penalty);
        }
    }
    // stop is generally safe for all providers
    if let Some(stop) = &request.stop {
        if !stop.is_empty() {
            payload["stop"] = json!(stop);
        }
    }
    // reasoning_effort for OpenAI-compatible reasoning models (o4-mini, o3, etc.)
    if let Some(effort) = &request.reasoning_effort {
        payload["reasoning_effort"] = json!(effort);
    }

    for (key, value) in &request.extra_body {
        if is_protected_extra_body_key(key) {
            continue;
        }
        payload[key] = value.clone();
    }

    // DeepSeek V4 Pro/Flash thinking mode requires this provider-specific opt-in
    // and also requires assistant reasoning history to be echoed as `reasoning_content`.
    // Apply it after extra_body so callers cannot accidentally override the required shape.
    if model_requires_reasoning_content_in_history(wire_model) {
        payload["thinking"] = json!({"type": "enabled"});
    }

    payload
}

fn is_protected_extra_body_key(key: &str) -> bool {
    matches!(
        key,
        "model"
            | "messages"
            | "stream"
            | "tools"
            | "tool_choice"
            | "max_tokens"
            | "max_completion_tokens"
    )
}

/// Returns true for models that do NOT support the `is_error` field in tool results.
/// kimi models (via Moonshot AI/Dashscope) reject this field with 400 Bad Request.
/// Returns true for models that do NOT support the `is_error` field in tool results.
/// kimi models (via Moonshot AI/Dashscope) reject this field with 400 Bad Request.
/// Public for benchmarking and testing purposes.
#[must_use]
pub fn model_rejects_is_error_field(model: &str) -> bool {
    let lowered = model.to_ascii_lowercase();
    // Strip any provider/ prefix for the check
    let canonical = lowered.rsplit('/').next().unwrap_or(lowered.as_str());
    // kimi models (kimi-k2.5, kimi-k1.5, kimi-moonshot, etc.)
    canonical.starts_with("kimi")
}

/// Translates an `InputMessage` into OpenAI-compatible message format.
/// Public for benchmarking purposes.
#[must_use]
pub fn translate_message(message: &InputMessage, model: &str) -> Vec<Value> {
    let supports_is_error = !model_rejects_is_error_field(model);
    match message.role.as_str() {
        "assistant" => {
            let mut text = String::new();
            let mut reasoning = String::new();
            let mut tool_calls = Vec::new();
            for block in &message.content {
                match block {
                    InputContentBlock::Text { text: value } => text.push_str(value),
                    InputContentBlock::Thinking {
                        thinking: value, ..
                    } => reasoning.push_str(value),
                    InputContentBlock::ToolUse { id, name, input } => tool_calls.push(json!({
                        "id": id,
                        "type": "function",
                        "function": {
                            "name": name,
                            "arguments": input.to_string(),
                        }
                    })),
                    InputContentBlock::ToolResult { .. } => {}
                }
            }
            let needs_reasoning = model_requires_reasoning_content_in_history(model);
            if text.is_empty() && tool_calls.is_empty() && reasoning.is_empty() {
                Vec::new()
            } else {
                let mut msg = serde_json::json!({
                    "role": "assistant",
                });
                if !text.is_empty() {
                    msg["content"] = json!(text);
                } else if !needs_reasoning {
                    msg["content"] = Value::Null;
                }
                if needs_reasoning {
                    msg["reasoning_content"] = json!(reasoning);
                }
                // Only include tool_calls when non-empty: some providers reject
                // assistant messages with an explicit empty tool_calls array.
                if !tool_calls.is_empty() {
                    msg["tool_calls"] = json!(tool_calls);
                }
                vec![msg]
            }
        }
        _ => message
            .content
            .iter()
            .filter_map(|block| match block {
                InputContentBlock::Text { text } => Some(json!({
                    "role": "user",
                    "content": text,
                })),
                InputContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => {
                    let mut msg = json!({
                        "role": "tool",
                        "tool_call_id": tool_use_id,
                        "content": flatten_tool_result_content(content),
                    });
                    // Only include is_error for models that support it.
                    // kimi models reject this field with 400 Bad Request.
                    if supports_is_error {
                        msg["is_error"] = json!(is_error);
                    }
                    Some(msg)
                }
                InputContentBlock::Thinking { .. } | InputContentBlock::ToolUse { .. } => None,
            })
            .collect(),
    }
}

/// Remove `role:"tool"` messages from `messages` that have no valid paired
/// `role:"assistant"` message with a matching `tool_calls[].id` immediately
/// preceding them. This is a last-resort safety net at the request-building
/// layer — the compaction boundary fix (6e301c8) prevents the most common
/// producer path, but resume, session editing, or future compaction variants
/// could still create orphaned tool messages.
///
/// Algorithm: scan left-to-right. For each `role:"tool"` message, check the
/// immediately preceding non-tool message. If it's `role:"assistant"` with a
/// `tool_calls` array containing an entry whose `id` matches the tool
/// message's `tool_call_id`, the pair is valid and both are kept. Otherwise
/// the tool message is dropped.
/// Remove `role:"tool"` messages from `messages` that have no valid paired
/// `role:"assistant"` message with a matching `tool_calls[].id` immediately
/// preceding them. Public for benchmarking purposes.
pub fn sanitize_tool_message_pairing(messages: Vec<Value>) -> Vec<Value> {
    // Collect indices of tool messages that are orphaned.
    let mut drop_indices = std::collections::HashSet::new();
    for (i, msg) in messages.iter().enumerate() {
        if msg.get("role").and_then(|v| v.as_str()) != Some("tool") {
            continue;
        }
        let tool_call_id = msg
            .get("tool_call_id")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        // Find the nearest preceding non-tool message.
        let preceding = messages[..i]
            .iter()
            .rev()
            .find(|m| m.get("role").and_then(|v| v.as_str()) != Some("tool"));
        // A tool message is considered paired when:
        // (a) the nearest preceding non-tool message is an assistant message
        //     whose `tool_calls` array contains an entry with the matching id, OR
        // (b) there's no clear preceding context (e.g. the message comes right
        //     after a user turn — this can happen with translated mixed-content
        //     user messages). In case (b) we allow the message through rather
        //     than silently dropping potentially valid history.
        let preceding_role = preceding
            .and_then(|m| m.get("role"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        // Only apply sanitization when the preceding message is an assistant
        // turn (the invariant is: assistant-with-tool_calls must precede tool).
        // If the preceding is something else (user, system) don't drop — it
        // may be a valid translation artifact or a path we don't understand.
        if preceding_role != "assistant" {
            continue;
        }
        let paired = preceding
            .and_then(|m| m.get("tool_calls").and_then(|tc| tc.as_array()))
            .is_some_and(|tool_calls| {
                tool_calls
                    .iter()
                    .any(|tc| tc.get("id").and_then(|v| v.as_str()) == Some(tool_call_id))
            });
        if !paired {
            drop_indices.insert(i);
        }
    }
    if drop_indices.is_empty() {
        return messages;
    }
    messages
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !drop_indices.contains(i))
        .map(|(_, m)| m)
        .collect()
}

/// Flattens tool result content blocks into a single string.
/// Optimized to pre-allocate capacity and avoid intermediate `Vec` construction.
#[must_use]
pub fn flatten_tool_result_content(content: &[ToolResultContentBlock]) -> String {
    // Pre-calculate total capacity needed to avoid reallocations
    let total_len: usize = content
        .iter()
        .map(|block| match block {
            ToolResultContentBlock::Text { text } => text.len(),
            ToolResultContentBlock::Json { value } => value.to_string().len(),
        })
        .sum();

    // Add capacity for newlines between blocks
    let capacity = total_len + content.len().saturating_sub(1);

    let mut result = String::with_capacity(capacity);
    for (i, block) in content.iter().enumerate() {
        if i > 0 {
            result.push('\n');
        }
        match block {
            ToolResultContentBlock::Text { text } => result.push_str(text),
            ToolResultContentBlock::Json { value } => {
                // Use write! to append without creating intermediate String
                result.push_str(&value.to_string());
            }
        }
    }
    result
}

/// Recursively ensure every object-type node in a JSON Schema has
/// `"properties"` (at least `{}`) and `"additionalProperties": false`.
/// The `OpenAI` `/responses` endpoint validates schemas strictly and rejects
/// objects that omit these fields; `/chat/completions` is lenient but also
/// accepts them, so we normalise unconditionally.
fn normalize_object_schema(schema: &mut Value) {
    if let Some(obj) = schema.as_object_mut() {
        if obj.get("type").and_then(Value::as_str) == Some("object") {
            obj.entry("properties").or_insert_with(|| json!({}));
            obj.entry("additionalProperties")
                .or_insert(Value::Bool(false));
        }
        // Recurse into properties values
        if let Some(props) = obj.get_mut("properties") {
            if let Some(props_obj) = props.as_object_mut() {
                let keys: Vec<String> = props_obj.keys().cloned().collect();
                for k in keys {
                    if let Some(v) = props_obj.get_mut(&k) {
                        normalize_object_schema(v);
                    }
                }
            }
        }
        // Recurse into items (arrays)
        if let Some(items) = obj.get_mut("items") {
            normalize_object_schema(items);
        }
    }
}

fn openai_tool_definition(tool: &ToolDefinition) -> Value {
    let mut parameters = tool.input_schema.clone();
    normalize_object_schema(&mut parameters);
    json!({
        "type": "function",
        "function": {
            "name": tool.name,
            "description": tool.description,
            "parameters": parameters,
        }
    })
}

fn openai_tool_choice(tool_choice: &ToolChoice) -> Value {
    match tool_choice {
        ToolChoice::Auto => Value::String("auto".to_string()),
        ToolChoice::Any => Value::String("required".to_string()),
        ToolChoice::Tool { name } => json!({
            "type": "function",
            "function": { "name": name },
        }),
    }
}

fn should_request_stream_usage(config: OpenAiCompatConfig) -> bool {
    matches!(config.provider_name, "OpenAI")
}

fn normalize_response(
    model: &str,
    response: ChatCompletionResponse,
) -> Result<MessageResponse, ApiError> {
    let choice = response
        .choices
        .into_iter()
        .next()
        .ok_or(ApiError::InvalidSseFrame(
            "chat completion response missing choices",
        ))?;
    let mut content = Vec::new();
    if let Some(thinking) = choice
        .message
        .reasoning_content
        .filter(|value| !value.is_empty())
        .or(choice.message.reasoning.filter(|value| !value.is_empty()))
    {
        content.push(OutputContentBlock::Thinking {
            thinking,
            signature: None,
        });
    }
    if let Some(text) = choice.message.content.filter(|value| !value.is_empty()) {
        content.push(OutputContentBlock::Text { text });
    }
    for tool_call in choice.message.tool_calls {
        content.push(OutputContentBlock::ToolUse {
            id: tool_call.id,
            name: tool_call.function.name,
            input: parse_tool_arguments(&tool_call.function.arguments),
        });
    }

    Ok(MessageResponse {
        id: response.id,
        kind: "message".to_string(),
        role: choice.message.role,
        content,
        model: response.model.if_empty_then(model.to_string()),
        stop_reason: choice
            .finish_reason
            .map(|value| normalize_finish_reason(&value)),
        stop_sequence: None,
        usage: response
            .usage
            .as_ref()
            .map_or_else(Usage::default, OpenAiUsage::normalized),
        request_id: None,
    })
}

fn parse_tool_arguments(arguments: &str) -> Value {
    serde_json::from_str(arguments).unwrap_or_else(|_| json!({ "raw": arguments }))
}

fn parse_sse_frame(
    frame: &str,
    provider: &str,
    model: &str,
) -> Result<Option<ChatCompletionChunk>, ApiError> {
    let trimmed = frame.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let data_lines = split_sse_frame(trimmed).data_lines;
    // If no SSE data lines found, check if the entire frame is raw JSON (error or otherwise)
    if data_lines.is_empty() {
        // Detect raw JSON error response (not SSE-framed)
        if let Ok(raw) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(parsed_err) = extract_gateway_error(
                &raw,
                reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                "provider returned an error",
            ) {
                return Err(ApiError::Api {
                    status: parsed_err.status,
                    error_type: parsed_err.error_type,
                    message: Some(parsed_err.message),
                    request_id: None,
                    body: trimmed.chars().take(500).collect(),
                    retryable: false,
                    suggested_action: suggested_action_for_status(parsed_err.status),
                    retry_after: None,
                });
            }
        }
        // Detect HTML responses
        if trimmed.starts_with('<') || trimmed.starts_with("<!") {
            return Err(ApiError::Api {
                status: reqwest::StatusCode::BAD_REQUEST,
                error_type: Some("invalid_response".to_string()),
                message: Some(
                    "provider returned HTML instead of JSON (check endpoint URL)".to_string(),
                ),
                request_id: None,
                body: trimmed.chars().take(200).collect(),
                retryable: false,
                suggested_action: Some("verify the API endpoint URL is correct"),
                retry_after: None,
            });
        }
        return Ok(None);
    }
    let payload = data_lines.join("\n");
    if payload == "[DONE]" {
        return Ok(None);
    }
    // Some backends embed an error object in a data: frame instead of using an
    // HTTP error status. Surface the error message directly rather than letting
    // ChatCompletionChunk deserialization fail with a cryptic 'missing field' error.
    if let Ok(raw) = serde_json::from_str::<serde_json::Value>(&payload) {
        if let Some(parsed_err) = extract_gateway_error(
            &raw,
            reqwest::StatusCode::BAD_REQUEST,
            "provider returned an error in stream",
        ) {
            return Err(ApiError::Api {
                status: parsed_err.status,
                error_type: parsed_err.error_type,
                message: Some(parsed_err.message),
                request_id: None,
                body: payload.clone(),
                retryable: false,
                suggested_action: suggested_action_for_status(parsed_err.status),
                retry_after: None,
            });
        }
    }
    // Detect HTML or other non-JSON responses early for better error messages
    let trimmed_payload = payload.trim();
    if trimmed_payload.starts_with('<') || trimmed_payload.starts_with("<!") {
        return Err(ApiError::Api {
            status: reqwest::StatusCode::BAD_REQUEST,
            error_type: Some("invalid_response".to_string()),
            message: Some(
                "provider returned HTML instead of JSON (check endpoint URL)".to_string(),
            ),
            request_id: None,
            body: payload.chars().take(200).collect(),
            retryable: false,
            suggested_action: Some("verify the API endpoint URL is correct"),
            retry_after: None,
        });
    }
    serde_json::from_str::<ChatCompletionChunk>(&payload)
        .map(Some)
        .map_err(|error| ApiError::json_deserialize(provider, model, &payload, error))
}

fn read_env_non_empty(key: &str) -> Result<Option<String>, ApiError> {
    match std::env::var(key) {
        Ok(value) if !value.is_empty() => Ok(Some(value)),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(super::dotenv_value(key)),
        Err(error) => Err(ApiError::from(error)),
    }
}

#[must_use]
pub fn has_api_key(key: &str) -> bool {
    read_env_non_empty(key)
        .ok()
        .and_then(std::convert::identity)
        .is_some()
}

#[must_use]
pub fn read_base_url(config: OpenAiCompatConfig) -> String {
    read_env_non_empty(config.base_url_env)
        .ok()
        .flatten()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| config.default_base_url.to_string())
}

fn chat_completions_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    }
}

fn request_id_from_headers(headers: &reqwest::header::HeaderMap) -> Option<String> {
    headers
        .get(REQUEST_ID_HEADER)
        .or_else(|| headers.get(ALT_REQUEST_ID_HEADER))
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned)
}

fn sanitize_redirect_location(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let raw = headers
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())?
        .trim();
    if raw.is_empty() {
        return None;
    }
    let without_query = raw.split(['?', '#']).next().unwrap_or(raw).trim();
    (!without_query.is_empty()).then(|| without_query.to_string())
}

fn parse_non_2xx_error_body(
    body: &str,
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
) -> (Option<String>, Option<String>) {
    if let Ok(raw) = serde_json::from_str::<Value>(body) {
        if let Some(parsed) = extract_gateway_error(&raw, status, "") {
            let message = (!parsed.message.is_empty()).then_some(parsed.message);
            return (parsed.error_type, message);
        }
        if let Some(root) = raw.as_object() {
            let error_type = first_non_empty_json_str(root, &["type"])
                .map(str::to_owned)
                .or_else(|| non_numeric_code_str(root.get("code")));
            let message =
                first_non_empty_json_str(root, &["message", "msg", "detail"]).map(str::to_owned);
            if error_type.is_some() || message.is_some() {
                return (error_type, message);
            }
        }
    }

    if status.is_redirection() {
        let message = match sanitize_redirect_location(headers) {
            Some(target) => format!(
                "refused HTTP {} redirect to {target} (check base URL)",
                status.as_u16()
            ),
            None => format!(
                "refused HTTP {} redirect from API endpoint (check base URL)",
                status.as_u16()
            ),
        };
        return (Some("unexpected_redirect".to_string()), Some(message));
    }

    (None, None)
}

async fn expect_success(response: reqwest::Response) -> Result<reqwest::Response, ApiError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    let headers = response.headers().clone();
    let request_id = request_id_from_headers(&headers).map(String::into_boxed_str);
    let body = response.text().await.unwrap_or_default();
    let (error_type, message) = parse_non_2xx_error_body(&body, status, &headers);
    let retryable = is_retryable_status(status) || is_retryable_400(status, &body);
    let retry_after = parse_retry_after(&headers, status).map(Box::new);

    let suggested_action = suggested_action_for_status(status);

    Err(ApiError::Api {
        status,
        error_type,
        message,
        request_id,
        body,
        retryable,
        suggested_action,
        retry_after,
    })
}

fn parse_retry_after(
    headers: &reqwest::header::HeaderMap,
    status: reqwest::StatusCode,
) -> Option<std::time::Duration> {
    if status != reqwest::StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(std::time::Duration::from_secs)
}

const fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(
        status.as_u16(),
        408 | 409 | 429 | 500 | 502 | 503 | 504 | 529
    )
}

/// Some providers return HTTP 400 with an unparseable body when a gateway
/// or proxy flakes (e.g. "HTTP 400 from backend (no parseable body)").
/// These are transient network blips, not actual bad requests, and should
/// be retried.
fn is_retryable_400(status: reqwest::StatusCode, body: &str) -> bool {
    if status != reqwest::StatusCode::BAD_REQUEST {
        return false;
    }
    let lowered = body.to_ascii_lowercase();
    lowered.contains("no parseable body")
        || lowered.contains("connection reset")
        || lowered.contains("broken pipe")
        || lowered.contains("empty reply from server")
}

/// Generate a suggested user action based on the HTTP status code and error context.
/// This provides actionable guidance when API requests fail.
fn suggested_action_for_status(status: reqwest::StatusCode) -> Option<&'static str> {
    match status.as_u16() {
        300..=399 => {
            Some("Verify base URL points directly to the API endpoint without HTTP redirects")
        }
        401 => Some("Check API key is set correctly and has not expired"),
        403 => Some("Verify API key has required permissions for this operation"),
        413 => Some("Reduce prompt size or context window before retrying"),
        429 => Some("Wait a moment before retrying; consider reducing request rate"),
        500 => Some("Provider server error - retry after a brief wait"),
        502..=504 => Some("Provider gateway error - retry after a brief wait"),
        _ => None,
    }
}

fn normalize_finish_reason(value: &str) -> String {
    match value {
        "stop" => "end_turn",
        "tool_calls" => "tool_use",
        other => other,
    }
    .to_string()
}

trait StringExt {
    fn if_empty_then(self, fallback: String) -> String;
}

impl StringExt for String {
    fn if_empty_then(self, fallback: String) -> String {
        if self.is_empty() {
            fallback
        } else {
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_chat_completion_request, chat_completions_endpoint, is_reasoning_model,
        is_retryable_400, is_retryable_status, model_requires_reasoning_content_in_history,
        normalize_finish_reason, normalize_response, openai_tool_choice, parse_tool_arguments,
        OpenAiCompatClient, OpenAiCompatConfig, StreamState,
    };
    use crate::body_transform::{BodyTransformContext, BodyTransformHook};
    use crate::error::ApiError;
    use crate::extra_headers::ExtraHeadersHook;
    use crate::test_env_lock as env_lock;
    use crate::types::{
        ContentBlockDelta, ContentBlockDeltaEvent, ContentBlockStartEvent, ContentBlockStopEvent,
        InputContentBlock, InputMessage, MessageRequest, OutputContentBlock, StreamEvent,
        ToolChoice, ToolDefinition, ToolResultContentBlock,
    };
    use serde_json::json;
    use std::borrow::Cow;
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn spawn_status_server(status: u16, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let address = listener.local_addr().expect("local addr");
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer).expect("read request");
            let response = format!(
                "HTTP/1.1 {status} STATUS\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
        });
        format!("http://{address}/v1/messages")
    }

    #[tokio::test]
    async fn expect_success_marks_529_overloaded_retryable() {
        let url = spawn_status_server(
            529,
            r#"{"error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        );
        let response = reqwest::get(&url).await.expect("response");
        let error = super::expect_success(response)
            .await
            .expect_err("529 should error");
        assert!(error.is_retryable(), "529 overloaded must be retryable");
    }

    #[tokio::test]
    async fn expect_success_marks_gateway_flake_400_retryable() {
        let url = spawn_status_server(400, "HTTP 400 from backend (no parseable body)");
        let response = reqwest::get(&url).await.expect("response");
        let error = super::expect_success(response)
            .await
            .expect_err("400 should error");
        assert!(
            error.is_retryable(),
            "gateway-flake 400 body must be retryable"
        );
        let url = spawn_status_server(400, "invalid request: max_tokens must be positive");
        let response = reqwest::get(&url).await.expect("response");
        let error = super::expect_success(response)
            .await
            .expect_err("400 should error");
        assert!(!error.is_retryable(), "a real 400 must not be retried");
    }
    #[test]
    fn retryable_statuses_are_detected() {
        assert!(is_retryable_status(reqwest::StatusCode::TOO_MANY_REQUESTS));
        assert!(is_retryable_status(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR
        ));
        assert!(!is_retryable_status(reqwest::StatusCode::UNAUTHORIZED));
        // Several OpenAI-compatible gateways (and Anthropic) signal overload
        // with the non-standard 529; it is transient and must be retried.
        assert!(is_retryable_status(
            reqwest::StatusCode::from_u16(529).expect("529 is a valid status")
        ));
        assert!(!is_retryable_status(reqwest::StatusCode::BAD_REQUEST));
    }

    #[test]
    fn gateway_flake_400_bodies_are_retryable() {
        for body in [
            "HTTP 400 from backend (no parseable body)",
            "upstream connection reset by peer",
            "Broken pipe while reading response",
            "Empty reply from server",
        ] {
            assert!(
                is_retryable_400(reqwest::StatusCode::BAD_REQUEST, body),
                "body should be retryable: {body}"
            );
        }
        assert!(!is_retryable_400(
            reqwest::StatusCode::BAD_REQUEST,
            "invalid request: max_tokens must be positive"
        ));
        assert!(!is_retryable_400(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            "connection reset"
        ));
    }

    #[test]
    fn request_translation_uses_openai_compatible_shape() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "grok-3".to_string(),
                max_tokens: 64,
                messages: vec![InputMessage {
                    role: "user".to_string(),
                    content: vec![
                        InputContentBlock::Text {
                            text: "hello".to_string(),
                        },
                        InputContentBlock::ToolResult {
                            tool_use_id: "tool_1".to_string(),
                            content: vec![ToolResultContentBlock::Json {
                                value: json!({"ok": true}),
                            }],
                            is_error: false,
                        },
                    ],
                }],
                system: Some("be helpful".to_string()),
                tools: Some(vec![ToolDefinition {
                    name: "weather".to_string(),
                    description: Some("Get weather".to_string()),
                    input_schema: json!({"type": "object"}),
                }]),
                tool_choice: Some(ToolChoice::Auto),
                stream: false,
                ..Default::default()
            },
            OpenAiCompatConfig::xai(),
        );

        assert_eq!(payload["messages"][0]["role"], json!("system"));
        assert_eq!(payload["messages"][1]["role"], json!("user"));
        assert_eq!(payload["messages"][2]["role"], json!("tool"));
        assert_eq!(payload["tools"][0]["type"], json!("function"));
        assert_eq!(payload["tool_choice"], json!("auto"));
    }

    #[test]
    fn model_requires_reasoning_content_in_history_detects_deepseek_v4_models() {
        // Given DeepSeek V4 and non-V4 model names.
        let positive = [
            "deepseek-v4-flash",
            "deepseek-v4-pro",
            "openai/deepseek-v4-pro",
            "deepseek/deepseek-v4-flash",
        ];
        let negative = [
            "deepseek-reasoner",
            "deepseek-chat",
            "gpt-4o",
            "claude-sonnet-4-6",
        ];

        // When checking whether history reasoning_content is required.
        // Then only DeepSeek V4 variants require it.
        for model in positive {
            assert!(model_requires_reasoning_content_in_history(model));
        }
        for model in negative {
            assert!(!model_requires_reasoning_content_in_history(model));
        }
    }

    #[test]
    fn legacy_deepseek_reasoner_request_omits_reasoning_content_for_assistant_history() {
        // Given an assistant history turn containing thinking.
        let request = assistant_history_with_thinking_request("deepseek-reasoner");

        // When serializing for legacy deepseek-reasoner.
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());

        // Then reasoning_content is omitted.
        let assistant = &payload["messages"][0];
        assert_eq!(assistant["role"], json!("assistant"));
        assert!(assistant.get("reasoning_content").is_none());
    }

    #[test]
    fn deepseek_v4_pro_request_includes_reasoning_content_for_assistant_history() {
        // Given an assistant history turn containing thinking.
        let request = assistant_history_with_thinking_request("openai/deepseek-v4-pro");

        // When serializing for DeepSeek V4 Pro.
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());

        // Then reasoning_content is included on the assistant message.
        let assistant = &payload["messages"][0];
        assert_eq!(assistant["reasoning_content"], json!("prior reasoning"));
        assert_eq!(assistant["content"], json!("answer"));
    }

    #[test]
    fn deepseek_v4_assistant_with_only_tool_calls_omits_content_and_includes_reasoning() {
        let request = MessageRequest {
            model: "deepseek-v4-pro".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage {
                role: "assistant".to_string(),
                content: vec![InputContentBlock::ToolUse {
                    id: "call_1".to_string(),
                    name: "get_weather".to_string(),
                    input: json!({"city": "Paris"}),
                }],
            }],
            stream: false,
            ..Default::default()
        };

        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        let assistant = &payload["messages"][0];

        assert!(assistant.get("content").is_none());
        assert_eq!(assistant["reasoning_content"], json!(""));
        assert_eq!(assistant["tool_calls"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn deepseek_v4_flash_request_includes_reasoning_content_for_assistant_history() {
        // Given an assistant history turn containing thinking.
        let request = assistant_history_with_thinking_request("deepseek-v4-flash");

        // When serializing for DeepSeek V4 Flash.
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());

        // Then reasoning_content is included on the assistant message.
        let assistant = &payload["messages"][0];
        assert_eq!(assistant["reasoning_content"], json!("prior reasoning"));
    }

    #[test]
    fn non_streaming_response_with_reasoning_content_emits_thinking_block_first() {
        // Given a non-streaming OpenAI-compatible response with reasoning_content.
        let response = super::ChatCompletionResponse {
            id: "chatcmpl_reasoning".to_string(),
            model: "deepseek-v4-pro".to_string(),
            choices: vec![super::ChatChoice {
                message: super::ChatMessage {
                    role: "assistant".to_string(),
                    content: Some("final answer".to_string()),
                    reasoning_content: Some("hidden thought".to_string()),
                    reasoning: None,
                    tool_calls: Vec::new(),
                },
                finish_reason: Some("stop".to_string()),
            }],
            usage: None,
        };

        // When normalizing the provider response.
        let normalized = normalize_response("deepseek-v4-pro", response).expect("normalized");

        // Then Thinking is the first content block, before text.
        assert_eq!(
            normalized.content,
            vec![
                OutputContentBlock::Thinking {
                    thinking: "hidden thought".to_string(),
                    signature: None,
                },
                OutputContentBlock::Text {
                    text: "final answer".to_string(),
                },
            ]
        );
    }

    #[test]
    fn streaming_chunks_with_reasoning_content_emit_thinking_block_events_before_text() {
        // Given streaming chunks with reasoning_content followed by text.
        let mut state = StreamState::new("deepseek-v4-pro".to_string());
        let mut events = state
            .ingest_chunk(super::ChatCompletionChunk {
                id: "chatcmpl_stream_reasoning".to_string(),
                model: Some("deepseek-v4-pro".to_string()),
                choices: vec![super::ChunkChoice {
                    delta: super::ChunkDelta {
                        content: None,
                        reasoning_content: Some("think".to_string()),
                        reasoning: None,
                        thinking: None,
                        tool_calls: Vec::new(),
                    },
                    finish_reason: None,
                }],
                usage: None,
            })
            .expect("reasoning chunk");
        events.extend(
            state
                .ingest_chunk(super::ChatCompletionChunk {
                    id: "chatcmpl_stream_reasoning".to_string(),
                    model: None,
                    choices: vec![super::ChunkChoice {
                        delta: super::ChunkDelta {
                            content: Some(" answer".to_string()),
                            reasoning_content: None,
                            reasoning: None,
                            thinking: None,
                            tool_calls: Vec::new(),
                        },
                        finish_reason: Some("stop".to_string()),
                    }],
                    usage: None,
                })
                .expect("text chunk"),
        );
        events.extend(state.finish().expect("finish"));

        // When reading normalized stream events.
        // Then Thinking starts at index 0, text is offset to index 1.
        assert!(matches!(events[0], StreamEvent::MessageStart(_)));
        assert!(matches!(
            events[1],
            StreamEvent::ContentBlockStart(ContentBlockStartEvent {
                index: 0,
                content_block: OutputContentBlock::Thinking { .. },
            })
        ));
        assert!(matches!(
            events[2],
            StreamEvent::ContentBlockDelta(ContentBlockDeltaEvent {
                index: 0,
                delta: ContentBlockDelta::ThinkingDelta { .. },
            })
        ));
        assert!(matches!(
            events[3],
            StreamEvent::ContentBlockStop(ContentBlockStopEvent { index: 0 })
        ));
        assert!(matches!(
            events[4],
            StreamEvent::ContentBlockStart(ContentBlockStartEvent {
                index: 1,
                content_block: OutputContentBlock::Text { .. },
            })
        ));
        assert!(matches!(
            events[5],
            StreamEvent::ContentBlockDelta(ContentBlockDeltaEvent {
                index: 1,
                delta: ContentBlockDelta::TextDelta { .. },
            })
        ));
        assert!(matches!(
            events[6],
            StreamEvent::ContentBlockStop(ContentBlockStopEvent { index: 1 })
        ));
    }

    #[test]
    fn tool_schema_object_gets_strict_fields_for_responses_endpoint() {
        // OpenAI /responses endpoint rejects object schemas missing
        // "properties" and "additionalProperties". Verify normalize_object_schema
        // fills them in so the request shape is strict-validator-safe.
        use super::normalize_object_schema;

        // Bare object — no properties at all
        let mut schema = json!({"type": "object"});
        normalize_object_schema(&mut schema);
        assert_eq!(schema["properties"], json!({}));
        assert_eq!(schema["additionalProperties"], json!(false));

        // Nested object inside properties
        let mut schema2 = json!({
            "type": "object",
            "properties": {
                "location": {"type": "object", "properties": {"lat": {"type": "number"}}}
            }
        });
        normalize_object_schema(&mut schema2);
        assert_eq!(schema2["additionalProperties"], json!(false));
        assert_eq!(
            schema2["properties"]["location"]["additionalProperties"],
            json!(false)
        );

        // Existing properties/additionalProperties should not be overwritten
        let mut schema3 = json!({
            "type": "object",
            "properties": {"x": {"type": "string"}},
            "additionalProperties": true
        });
        normalize_object_schema(&mut schema3);
        assert_eq!(
            schema3["additionalProperties"],
            json!(true),
            "must not overwrite existing"
        );
    }

    #[test]
    fn reasoning_effort_is_included_when_set() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "o4-mini".to_string(),
                max_tokens: 1024,
                messages: vec![InputMessage::user_text("think hard")],
                reasoning_effort: Some("high".to_string()),
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );
        assert_eq!(payload["reasoning_effort"], json!("high"));
    }

    #[test]
    fn deepseek_v4_request_includes_thinking_parameter() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "deepseek-v4-pro".to_string(),
                max_tokens: 1024,
                messages: vec![InputMessage::user_text("hello")],
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );
        assert_eq!(payload["thinking"], json!({"type": "enabled"}));
        assert_eq!(payload["model"], json!("deepseek-v4-pro"));

        let mut extra_body = BTreeMap::new();
        extra_body.insert("thinking".to_string(), json!({"type": "disabled"}));
        let payload_with_override = build_chat_completion_request(
            &MessageRequest {
                model: "openai/deepseek-v4-flash".to_string(),
                max_tokens: 1024,
                messages: vec![InputMessage::user_text("hello")],
                extra_body,
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );
        assert_eq!(
            payload_with_override["thinking"],
            json!({"type": "enabled"})
        );

        let non_deepseek_payload = build_chat_completion_request(
            &MessageRequest {
                model: "gpt-4o".to_string(),
                max_tokens: 64,
                messages: vec![InputMessage::user_text("hello")],
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );
        assert!(non_deepseek_payload.get("thinking").is_none());
    }

    #[test]
    fn reasoning_effort_omitted_when_not_set() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "gpt-4o".to_string(),
                max_tokens: 64,
                messages: vec![InputMessage::user_text("hello")],
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );
        assert!(payload.get("reasoning_effort").is_none());
    }

    #[test]
    fn openai_streaming_requests_include_usage_opt_in() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "gpt-5".to_string(),
                max_tokens: 64,
                messages: vec![InputMessage::user_text("hello")],
                system: None,
                tools: None,
                tool_choice: None,
                stream: true,
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );

        assert_eq!(payload["stream_options"], json!({"include_usage": true}));
    }

    #[test]
    fn xai_streaming_requests_skip_openai_specific_usage_opt_in() {
        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "grok-3".to_string(),
                max_tokens: 64,
                messages: vec![InputMessage::user_text("hello")],
                system: None,
                tools: None,
                tool_choice: None,
                stream: true,
                ..Default::default()
            },
            OpenAiCompatConfig::xai(),
        );

        assert!(payload.get("stream_options").is_none());
    }

    #[test]
    fn tool_choice_translation_supports_required_function() {
        assert_eq!(openai_tool_choice(&ToolChoice::Any), json!("required"));
        assert_eq!(
            openai_tool_choice(&ToolChoice::Tool {
                name: "weather".to_string(),
            }),
            json!({"type": "function", "function": {"name": "weather"}})
        );
    }

    #[test]
    fn parses_tool_arguments_fallback() {
        assert_eq!(
            parse_tool_arguments("{\"city\":\"Paris\"}"),
            json!({"city": "Paris"})
        );
        assert_eq!(parse_tool_arguments("not-json"), json!({"raw": "not-json"}));
    }

    #[test]
    fn missing_xai_api_key_is_provider_specific() {
        let _lock = env_lock();
        std::env::remove_var("XAI_API_KEY");
        let error = OpenAiCompatClient::from_env(OpenAiCompatConfig::xai())
            .expect_err("missing key should error");
        assert!(matches!(
            error,
            ApiError::MissingCredentials {
                provider: "xAI",
                ..
            }
        ));
    }

    #[test]
    fn local_openai_base_url_does_not_require_api_key() {
        let _lock = env_lock();
        let original_base_url = std::env::var_os("OPENAI_BASE_URL");
        let original_api_key = std::env::var_os("OPENAI_API_KEY");
        std::env::set_var("OPENAI_BASE_URL", "http://127.0.0.1:11434/v1");
        std::env::remove_var("OPENAI_API_KEY");

        let client = OpenAiCompatClient::from_env(OpenAiCompatConfig::openai())
            .expect("local OpenAI-compatible endpoint should not require an API key");
        assert_eq!(client.base_url(), "http://127.0.0.1:11434/v1");

        match original_base_url {
            Some(value) => std::env::set_var("OPENAI_BASE_URL", value),
            None => std::env::remove_var("OPENAI_BASE_URL"),
        }
        match original_api_key {
            Some(value) => std::env::set_var("OPENAI_API_KEY", value),
            None => std::env::remove_var("OPENAI_API_KEY"),
        }
    }

    #[test]
    fn endpoint_builder_accepts_base_urls_and_full_endpoints() {
        assert_eq!(
            chat_completions_endpoint("https://api.x.ai/v1"),
            "https://api.x.ai/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_endpoint("https://api.x.ai/v1/"),
            "https://api.x.ai/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_endpoint("https://api.x.ai/v1/chat/completions"),
            "https://api.x.ai/v1/chat/completions"
        );
    }

    fn assistant_history_with_thinking_request(model: &str) -> MessageRequest {
        MessageRequest {
            model: model.to_string(),
            max_tokens: 100,
            messages: vec![InputMessage {
                role: "assistant".to_string(),
                content: vec![
                    InputContentBlock::Thinking {
                        thinking: "prior reasoning".to_string(),
                        signature: None,
                    },
                    InputContentBlock::Text {
                        text: "answer".to_string(),
                    },
                ],
            }],
            stream: false,
            ..Default::default()
        }
    }

    #[test]
    fn normalizes_stop_reasons() {
        assert_eq!(normalize_finish_reason("stop"), "end_turn");
        assert_eq!(normalize_finish_reason("tool_calls"), "tool_use");
    }

    #[test]
    fn tuning_params_included_in_payload_when_set() {
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 1024,
            messages: vec![],
            system: None,
            tools: None,
            tool_choice: None,
            stream: false,
            temperature: Some(0.7),
            top_p: Some(0.9),
            frequency_penalty: Some(0.5),
            presence_penalty: Some(0.3),
            stop: Some(vec!["\n".to_string()]),
            reasoning_effort: None,
            extra_body: BTreeMap::new(),
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        assert_eq!(payload["temperature"], 0.7);
        assert_eq!(payload["top_p"], 0.9);
        assert_eq!(payload["frequency_penalty"], 0.5);
        assert_eq!(payload["presence_penalty"], 0.3);
        assert_eq!(payload["stop"], json!(["\n"]));
    }

    #[test]
    fn extra_body_params_are_passed_through_without_overriding_core_fields() {
        let mut extra_body = BTreeMap::new();
        extra_body.insert(
            "web_search_options".to_string(),
            json!({"search_context_size": "medium"}),
        );
        extra_body.insert("parallel_tool_calls".to_string(), json!(false));
        extra_body.insert("model".to_string(), json!("bad-override"));
        extra_body.insert("messages".to_string(), json!([]));
        extra_body.insert("max_tokens".to_string(), json!(1));

        let payload = build_chat_completion_request(
            &MessageRequest {
                model: "gpt-4o".to_string(),
                max_tokens: 1024,
                messages: vec![InputMessage::user_text("hello")],
                extra_body,
                ..Default::default()
            },
            OpenAiCompatConfig::openai(),
        );

        assert_eq!(payload["model"], json!("gpt-4o"));
        assert_eq!(payload["max_tokens"], json!(1024));
        assert_eq!(payload["messages"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            payload["web_search_options"],
            json!({"search_context_size": "medium"})
        );
        assert_eq!(payload["parallel_tool_calls"], json!(false));
    }

    #[test]
    fn reasoning_model_strips_tuning_params() {
        let request = MessageRequest {
            model: "o1-mini".to_string(),
            max_tokens: 1024,
            messages: vec![],
            stream: false,
            temperature: Some(0.7),
            top_p: Some(0.9),
            frequency_penalty: Some(0.5),
            presence_penalty: Some(0.3),
            stop: Some(vec!["\n".to_string()]),
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        assert!(
            payload.get("temperature").is_none(),
            "reasoning model should strip temperature"
        );
        assert!(
            payload.get("top_p").is_none(),
            "reasoning model should strip top_p"
        );
        assert!(payload.get("frequency_penalty").is_none());
        assert!(payload.get("presence_penalty").is_none());
        // stop is safe for all providers
        assert_eq!(payload["stop"], json!(["\n"]));
    }

    #[test]
    fn grok_3_mini_is_reasoning_model() {
        assert!(is_reasoning_model("grok-3-mini"));
        assert!(is_reasoning_model("o1"));
        assert!(is_reasoning_model("o1-mini"));
        assert!(is_reasoning_model("o3-mini"));
        assert!(!is_reasoning_model("gpt-4o"));
        assert!(!is_reasoning_model("grok-3"));
        assert!(!is_reasoning_model("claude-sonnet-4-6"));
    }

    #[test]
    fn qwen_reasoning_variants_are_detected() {
        // QwQ reasoning model
        assert!(is_reasoning_model("qwen-qwq-32b"));
        assert!(is_reasoning_model("qwen/qwen-qwq-32b"));
        // Qwen3 thinking family
        assert!(is_reasoning_model("qwen3-30b-a3b-thinking"));
        assert!(is_reasoning_model("qwen/qwen3-30b-a3b-thinking"));
        // Bare qwq
        assert!(is_reasoning_model("qwq-plus"));
        // Regular Qwen models must NOT be classified as reasoning
        assert!(!is_reasoning_model("qwen-max"));
        assert!(!is_reasoning_model("qwen/qwen-plus"));
        assert!(!is_reasoning_model("qwen-turbo"));
    }

    #[test]
    fn tuning_params_omitted_from_payload_when_none() {
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 1024,
            messages: vec![],
            stream: false,
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        assert!(
            payload.get("temperature").is_none(),
            "temperature should be absent"
        );
        assert!(payload.get("top_p").is_none(), "top_p should be absent");
        assert!(payload.get("frequency_penalty").is_none());
        assert!(payload.get("presence_penalty").is_none());
        assert!(payload.get("stop").is_none());
    }

    #[test]
    fn gpt5_uses_max_completion_tokens_not_max_tokens() {
        // gpt-5* models require `max_completion_tokens`; legacy `max_tokens` causes
        // a request-validation failure. Verify the correct key is emitted.
        let request = MessageRequest {
            model: "gpt-5.2".to_string(),
            max_tokens: 512,
            messages: vec![],
            stream: false,
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        assert_eq!(
            payload["max_completion_tokens"],
            json!(512),
            "gpt-5.2 should emit max_completion_tokens"
        );
        assert!(
            payload.get("max_tokens").is_none(),
            "gpt-5.2 must not emit max_tokens"
        );
    }

    /// Regression test: some OpenAI-compatible providers emit `"tool_calls": null`
    /// in stream delta chunks instead of omitting the field or using `[]`.
    /// Before the fix this produced: `invalid type: null, expected a sequence`.
    #[test]
    fn delta_with_null_tool_calls_deserializes_as_empty_vec() {
        use super::deserialize_null_as_empty_vec;

        #[allow(dead_code)]
        #[derive(serde::Deserialize, Debug)]
        struct Delta {
            content: Option<String>,
            #[serde(default, deserialize_with = "deserialize_null_as_empty_vec")]
            tool_calls: Vec<super::DeltaToolCall>,
        }

        // Simulate the exact shape observed in the wild (gaebal-gajae repro 2026-04-09)
        let json = r#"{
            "content": "",
            "function_call": null,
            "refusal": null,
            "role": "assistant",
            "tool_calls": null
        }"#;
        let delta: Delta = serde_json::from_str(json)
            .expect("delta with tool_calls:null must deserialize without error");
        assert!(
            delta.tool_calls.is_empty(),
            "tool_calls:null must produce an empty vec, not an error"
        );
    }

    /// Regression: when building a multi-turn request where a prior assistant
    /// turn has no tool calls, the serialized assistant message must NOT include
    /// `tool_calls: []`. Some providers reject requests that carry an empty
    /// `tool_calls` array on assistant turns (gaebal-gajae repro 2026-04-09).
    #[test]
    fn assistant_message_without_tool_calls_omits_tool_calls_field() {
        use crate::types::{InputContentBlock, InputMessage};

        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage {
                role: "assistant".to_string(),
                content: vec![InputContentBlock::Text {
                    text: "Hello".to_string(),
                }],
            }],
            stream: false,
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        let messages = payload["messages"].as_array().unwrap();
        let assistant_msg = messages
            .iter()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message must be present");
        assert!(
            assistant_msg.get("tool_calls").is_none(),
            "assistant message without tool calls must omit tool_calls field: {assistant_msg:?}"
        );
    }

    /// Regression: assistant messages WITH tool calls must still include
    /// the `tool_calls` array (normal multi-turn tool-use flow).
    #[test]
    fn assistant_message_with_tool_calls_includes_tool_calls_field() {
        use crate::types::{InputContentBlock, InputMessage};

        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage {
                role: "assistant".to_string(),
                content: vec![InputContentBlock::ToolUse {
                    id: "call_1".to_string(),
                    name: "read_file".to_string(),
                    input: serde_json::json!({"path": "/tmp/test"}),
                }],
            }],
            stream: false,
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        let messages = payload["messages"].as_array().unwrap();
        let assistant_msg = messages
            .iter()
            .find(|m| m["role"] == "assistant")
            .expect("assistant message must be present");
        let tool_calls = assistant_msg
            .get("tool_calls")
            .expect("assistant message with tool calls must include tool_calls field");
        assert!(tool_calls.is_array());
        assert_eq!(tool_calls.as_array().unwrap().len(), 1);
    }

    /// Orphaned tool messages (no preceding assistant `tool_calls`) must be
    /// dropped by the request-builder sanitizer. Regression for the second
    /// layer of the tool-pairing invariant fix (gaebal-gajae 2026-04-10).
    #[test]
    fn sanitize_drops_orphaned_tool_messages() {
        use super::sanitize_tool_message_pairing;

        // Valid pair: assistant with tool_calls → tool result
        let valid = vec![
            json!({"role": "assistant", "content": null, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "search", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "call_1", "content": "result"}),
        ];
        let out = sanitize_tool_message_pairing(valid);
        assert_eq!(out.len(), 2, "valid pair must be preserved");

        // Orphaned tool message: no preceding assistant tool_calls
        let orphaned = vec![
            json!({"role": "assistant", "content": "hi"}),
            json!({"role": "tool", "tool_call_id": "call_2", "content": "orphaned"}),
        ];
        let out = sanitize_tool_message_pairing(orphaned);
        assert_eq!(out.len(), 1, "orphaned tool message must be dropped");
        assert_eq!(out[0]["role"], json!("assistant"));

        // Mismatched tool_call_id
        let mismatched = vec![
            json!({"role": "assistant", "content": null, "tool_calls": [{"id": "call_3", "type": "function", "function": {"name": "f", "arguments": "{}"}}]}),
            json!({"role": "tool", "tool_call_id": "call_WRONG", "content": "bad"}),
        ];
        let out = sanitize_tool_message_pairing(mismatched);
        assert_eq!(out.len(), 1, "tool message with wrong id must be dropped");

        // Two tool results both valid (same preceding assistant)
        let two_results = vec![
            json!({"role": "assistant", "content": null, "tool_calls": [
                {"id": "call_a", "type": "function", "function": {"name": "fa", "arguments": "{}"}},
                {"id": "call_b", "type": "function", "function": {"name": "fb", "arguments": "{}"}}
            ]}),
            json!({"role": "tool", "tool_call_id": "call_a", "content": "ra"}),
            json!({"role": "tool", "tool_call_id": "call_b", "content": "rb"}),
        ];
        let out = sanitize_tool_message_pairing(two_results);
        assert_eq!(out.len(), 3, "both valid tool results must be preserved");
    }

    #[test]
    fn non_gpt5_uses_max_tokens() {
        // Older OpenAI models expect `max_tokens`; verify gpt-4o is unaffected.
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 512,
            messages: vec![],
            stream: false,
            ..Default::default()
        };
        let payload = build_chat_completion_request(&request, OpenAiCompatConfig::openai());
        assert_eq!(payload["max_tokens"], json!(512));
        assert!(
            payload.get("max_completion_tokens").is_none(),
            "gpt-4o must not emit max_completion_tokens"
        );
    }

    // ============================================================================
    // US-009: kimi model compatibility tests
    // ============================================================================

    #[test]
    fn model_rejects_is_error_field_detects_kimi_models() {
        // kimi models (various formats) should be detected
        assert!(super::model_rejects_is_error_field("kimi-k2.5"));
        assert!(super::model_rejects_is_error_field("kimi-k1.5"));
        assert!(super::model_rejects_is_error_field("kimi-moonshot"));
        assert!(super::model_rejects_is_error_field("KIMI-K2.5")); // case insensitive
        assert!(super::model_rejects_is_error_field("dashscope/kimi-k2.5")); // with prefix
        assert!(super::model_rejects_is_error_field("moonshot/kimi-k2.5")); // different prefix

        // Non-kimi models should NOT be detected
        assert!(!super::model_rejects_is_error_field("gpt-4o"));
        assert!(!super::model_rejects_is_error_field("gpt-4"));
        assert!(!super::model_rejects_is_error_field("claude-sonnet-4-6"));
        assert!(!super::model_rejects_is_error_field("grok-3"));
        assert!(!super::model_rejects_is_error_field("grok-3-mini"));
        assert!(!super::model_rejects_is_error_field("xai/grok-3"));
        assert!(!super::model_rejects_is_error_field("qwen/qwen-plus"));
        assert!(!super::model_rejects_is_error_field("o1-mini"));
    }

    #[test]
    fn translate_message_includes_is_error_for_non_kimi_models() {
        use crate::types::{InputContentBlock, InputMessage, ToolResultContentBlock};

        // Test with gpt-4o (should include is_error)
        let message = InputMessage {
            role: "user".to_string(),
            content: vec![InputContentBlock::ToolResult {
                tool_use_id: "call_1".to_string(),
                content: vec![ToolResultContentBlock::Text {
                    text: "Error occurred".to_string(),
                }],
                is_error: true,
            }],
        };

        let translated = super::translate_message(&message, "gpt-4o");
        assert_eq!(translated.len(), 1);
        let tool_msg = &translated[0];
        assert_eq!(tool_msg["role"], json!("tool"));
        assert_eq!(tool_msg["tool_call_id"], json!("call_1"));
        assert_eq!(tool_msg["content"], json!("Error occurred"));
        assert!(
            tool_msg.get("is_error").is_some(),
            "gpt-4o should include is_error field"
        );
        assert_eq!(tool_msg["is_error"], json!(true));

        // Test with grok-3 (should include is_error)
        let message2 = InputMessage {
            role: "user".to_string(),
            content: vec![InputContentBlock::ToolResult {
                tool_use_id: "call_2".to_string(),
                content: vec![ToolResultContentBlock::Text {
                    text: "Success".to_string(),
                }],
                is_error: false,
            }],
        };

        let translated2 = super::translate_message(&message2, "grok-3");
        assert!(
            translated2[0].get("is_error").is_some(),
            "grok-3 should include is_error field"
        );
        assert_eq!(translated2[0]["is_error"], json!(false));

        // Test with claude model (should include is_error)
        let translated3 = super::translate_message(&message, "claude-sonnet-4-6");
        assert!(
            translated3[0].get("is_error").is_some(),
            "claude should include is_error field"
        );
    }

    #[test]
    fn translate_message_excludes_is_error_for_kimi_models() {
        use crate::types::{InputContentBlock, InputMessage, ToolResultContentBlock};

        // Test with kimi-k2.5 (should EXCLUDE is_error)
        let message = InputMessage {
            role: "user".to_string(),
            content: vec![InputContentBlock::ToolResult {
                tool_use_id: "call_1".to_string(),
                content: vec![ToolResultContentBlock::Text {
                    text: "Error occurred".to_string(),
                }],
                is_error: true,
            }],
        };

        let translated = super::translate_message(&message, "kimi-k2.5");
        assert_eq!(translated.len(), 1);
        let tool_msg = &translated[0];
        assert_eq!(tool_msg["role"], json!("tool"));
        assert_eq!(tool_msg["tool_call_id"], json!("call_1"));
        assert_eq!(tool_msg["content"], json!("Error occurred"));
        assert!(
            tool_msg.get("is_error").is_none(),
            "kimi-k2.5 must NOT include is_error field (would cause 400 Bad Request)"
        );

        // Test with kimi-k1.5
        let translated2 = super::translate_message(&message, "kimi-k1.5");
        assert!(
            translated2[0].get("is_error").is_none(),
            "kimi-k1.5 must NOT include is_error field"
        );

        // Test with dashscope/kimi-k2.5 (with provider prefix)
        let translated3 = super::translate_message(&message, "dashscope/kimi-k2.5");
        assert!(
            translated3[0].get("is_error").is_none(),
            "dashscope/kimi-k2.5 must NOT include is_error field"
        );
    }

    #[test]
    fn build_chat_completion_request_kimi_vs_non_kimi_tool_results() {
        use crate::types::{InputContentBlock, InputMessage, ToolResultContentBlock};

        // Helper to create a request with a tool result
        let make_request = |model: &str| MessageRequest {
            model: model.to_string(),
            max_tokens: 100,
            messages: vec![
                InputMessage {
                    role: "assistant".to_string(),
                    content: vec![InputContentBlock::ToolUse {
                        id: "call_1".to_string(),
                        name: "read_file".to_string(),
                        input: serde_json::json!({"path": "/tmp/test"}),
                    }],
                },
                InputMessage {
                    role: "user".to_string(),
                    content: vec![InputContentBlock::ToolResult {
                        tool_use_id: "call_1".to_string(),
                        content: vec![ToolResultContentBlock::Text {
                            text: "file contents".to_string(),
                        }],
                        is_error: false,
                    }],
                },
            ],
            stream: false,
            ..Default::default()
        };

        // Non-kimi model: should have is_error field
        let request_gpt = make_request("gpt-4o");
        let payload_gpt = build_chat_completion_request(&request_gpt, OpenAiCompatConfig::openai());
        let messages_gpt = payload_gpt["messages"].as_array().unwrap();
        let tool_msg_gpt = messages_gpt.iter().find(|m| m["role"] == "tool").unwrap();
        assert!(
            tool_msg_gpt.get("is_error").is_some(),
            "gpt-4o request should include is_error in tool result"
        );

        // kimi model: should NOT have is_error field
        let request_kimi = make_request("kimi-k2.5");
        let payload_kimi =
            build_chat_completion_request(&request_kimi, OpenAiCompatConfig::dashscope());
        let messages_kimi = payload_kimi["messages"].as_array().unwrap();
        let tool_msg_kimi = messages_kimi.iter().find(|m| m["role"] == "tool").unwrap();
        assert!(
            tool_msg_kimi.get("is_error").is_none(),
            "kimi-k2.5 request must NOT include is_error in tool result (would cause 400)"
        );

        // Verify both have the essential fields
        assert_eq!(tool_msg_gpt["tool_call_id"], json!("call_1"));
        assert_eq!(tool_msg_kimi["tool_call_id"], json!("call_1"));
        assert_eq!(tool_msg_gpt["content"], json!("file contents"));
        assert_eq!(tool_msg_kimi["content"], json!("file contents"));
    }

    // ============================================================================
    // US-021: Request body size pre-flight check tests
    // ============================================================================

    #[test]
    fn estimate_request_body_size_returns_reasonable_estimate() {
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage::user_text("Hello world".to_string())],
            stream: false,
            ..Default::default()
        };

        let size = super::estimate_request_body_size(&request, OpenAiCompatConfig::openai());
        // Should be non-zero and reasonable for a small request
        assert!(size > 0, "estimated size should be positive");
        assert!(size < 10_000, "small request should be under 10KB");
    }

    #[test]
    fn check_request_body_size_passes_for_small_requests() {
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage::user_text("Hello".to_string())],
            stream: false,
            ..Default::default()
        };

        // Should pass for all providers with a small request
        assert!(super::check_request_body_size(&request, OpenAiCompatConfig::openai()).is_ok());
        assert!(super::check_request_body_size(&request, OpenAiCompatConfig::xai()).is_ok());
        assert!(super::check_request_body_size(&request, OpenAiCompatConfig::dashscope()).is_ok());
    }

    #[test]
    fn check_request_body_size_fails_for_dashscope_when_exceeds_6mb() {
        // Create a request that exceeds DashScope's 6MB limit
        let large_content = "x".repeat(7_000_000); // 7MB of content
        let request = MessageRequest {
            model: "qwen-plus".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage::user_text(large_content)],
            stream: false,
            ..Default::default()
        };

        let result = super::check_request_body_size(&request, OpenAiCompatConfig::dashscope());
        assert!(result.is_err(), "should fail for 7MB request to DashScope");

        let err = result.unwrap_err();
        match err {
            crate::error::ApiError::RequestBodySizeExceeded {
                estimated_bytes,
                max_bytes,
                provider,
            } => {
                assert_eq!(provider, "DashScope");
                assert_eq!(max_bytes, 6_291_456); // 6MB limit
                assert!(estimated_bytes > max_bytes);
            }
            _ => panic!("expected RequestBodySizeExceeded error, got {err:?}"),
        }
    }

    #[test]
    fn wire_model_strips_openai_prefix_for_default_and_local_preserves_custom_gateways() {
        assert_eq!(
            super::wire_model_for_base_url(
                "openai/gpt-4o",
                OpenAiCompatConfig::openai(),
                super::DEFAULT_OPENAI_BASE_URL,
            ),
            Cow::Borrowed("gpt-4o")
        );
        assert_eq!(
            super::wire_model_for_base_url(
                "openai/qwen2.5-coder:7b",
                OpenAiCompatConfig::openai(),
                "http://127.0.0.1:11434/v1",
            ),
            Cow::Borrowed("qwen2.5-coder:7b")
        );
        assert_eq!(
            super::wire_model_for_base_url(
                "openai/llama3.2",
                OpenAiCompatConfig::openai(),
                "http://localhost:11434/v1/chat/completions",
            ),
            Cow::Borrowed("llama3.2")
        );
        assert_eq!(
            super::wire_model_for_base_url(
                "openai/gpt-4.1-mini",
                OpenAiCompatConfig::openai(),
                "https://openrouter.ai/api/v1",
            ),
            Cow::Borrowed("openai/gpt-4.1-mini")
        );
        assert_eq!(
            super::wire_model_for_base_url(
                "openai/gpt-4.1-mini",
                OpenAiCompatConfig::openai(),
                "https://not-localhost.example.com/v1",
            ),
            Cow::Borrowed("openai/gpt-4.1-mini")
        );
    }

    #[test]
    fn local_routing_prefix_strips_only_escape_hatch() {
        assert_eq!(
            super::strip_routing_prefix("local/Qwen/Qwen3.6-27B-FP8"),
            "Qwen/Qwen3.6-27B-FP8"
        );
        assert_eq!(
            super::wire_model_for_base_url(
                "local/Qwen/Qwen3.6-27B-FP8",
                OpenAiCompatConfig::openai(),
                "http://127.0.0.1:8000/v1",
            ),
            Cow::Borrowed("Qwen/Qwen3.6-27B-FP8")
        );
    }

    #[test]
    fn check_request_body_size_allows_large_requests_for_openai() {
        // Create a request that exceeds DashScope's limit but is under OpenAI's 100MB limit
        let large_content = "x".repeat(10_000_000); // 10MB of content
        let request = MessageRequest {
            model: "gpt-4o".to_string(),
            max_tokens: 100,
            messages: vec![InputMessage::user_text(large_content)],
            stream: false,
            ..Default::default()
        };

        // Should pass for OpenAI (100MB limit)
        assert!(
            super::check_request_body_size(&request, OpenAiCompatConfig::openai()).is_ok(),
            "10MB request should pass for OpenAI's 100MB limit"
        );

        // Should fail for DashScope (6MB limit)
        assert!(
            super::check_request_body_size(&request, OpenAiCompatConfig::dashscope()).is_err(),
            "10MB request should fail for DashScope's 6MB limit"
        );
    }

    #[test]
    fn provider_specific_size_limits_are_correct() {
        assert_eq!(
            OpenAiCompatConfig::dashscope().max_request_body_bytes,
            6_291_456
        ); // 6MB
        assert_eq!(
            OpenAiCompatConfig::openai().max_request_body_bytes,
            104_857_600
        ); // 100MB
        assert_eq!(OpenAiCompatConfig::xai().max_request_body_bytes, 52_428_800);
        // 50MB
    }

    #[test]
    fn strip_routing_prefix_strips_kimi_provider_prefix() {
        // US-023: kimi prefix should be stripped for wire format
        assert_eq!(super::strip_routing_prefix("kimi/kimi-k2.5"), "kimi-k2.5");
        assert_eq!(super::strip_routing_prefix("kimi-k2.5"), "kimi-k2.5"); // no prefix, unchanged
        assert_eq!(super::strip_routing_prefix("kimi/kimi-k1.5"), "kimi-k1.5");
    }

    #[tokio::test]
    async fn extra_headers_provider_annotates_the_wire_request() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let address = listener.local_addr().expect("local addr");
        let (request_tx, request_rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut buffer = [0_u8; 8192];
            let read = stream.read(&mut buffer).expect("read request");
            request_tx
                .send(String::from_utf8_lossy(&buffer[..read]).into_owned())
                .expect("send request");
            let body = r#"{"id":"chatcmpl-test","object":"chat.completion","created":0,"model":"gpt-4o-mini","choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
        });

        let client = OpenAiCompatClient::new("test-key", OpenAiCompatConfig::openai())
            .with_base_url(format!("http://{address}"))
            .with_extra_headers_provider(ExtraHeadersHook::new(
                |ctx: &crate::extra_headers::ExtraHeadersContext<'_>| {
                    vec![(
                        "x-route".to_string(),
                        format!("{}/{}", ctx.provider, ctx.model),
                    )]
                },
            ));
        let request = MessageRequest {
            model: "gpt-4o-mini".to_string(),
            max_tokens: 16,
            messages: vec![InputMessage::user_text("hello")],
            ..Default::default()
        };

        let response = client.send_raw_request(&request).await.expect("response");
        assert_eq!(response.status(), reqwest::StatusCode::OK);

        let captured = request_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("captured request");
        assert!(
            captured
                .to_lowercase()
                .contains("x-route: openai/gpt-4o-mini"),
            "wire request must carry the provider header: {captured}"
        );
    }

    #[tokio::test]
    async fn body_transform_provider_replaces_the_wire_body() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind listener");
        let address = listener.local_addr().expect("local addr");
        let (request_tx, request_rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut buffer = [0_u8; 8192];
            let read = stream.read(&mut buffer).expect("read request");
            request_tx
                .send(String::from_utf8_lossy(&buffer[..read]).into_owned())
                .expect("send request");
            let body = r#"{"id":"chatcmpl-test","object":"chat.completion","created":0,"model":"gpt-4o-mini","choices":[],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write response");
        });

        let client = OpenAiCompatClient::new("test-key", OpenAiCompatConfig::openai())
            .with_base_url(format!("http://{address}"))
            .with_body_transform_provider(BodyTransformHook::new(
                |ctx: &BodyTransformContext<'_>| {
                    let mut transformed = ctx.body.clone();
                    transformed["agent_hint"] = json!({
                        "provider": ctx.provider,
                        "model": ctx.model,
                    });
                    Some(transformed)
                },
            ));
        let request = MessageRequest {
            model: "gpt-4o-mini".to_string(),
            max_tokens: 16,
            messages: vec![InputMessage::user_text("hello")],
            ..Default::default()
        };

        let response = client.send_raw_request(&request).await.expect("response");
        assert_eq!(response.status(), reqwest::StatusCode::OK);

        let captured = request_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("captured request");
        let (_, body) = captured.split_once("\r\n\r\n").expect("request body");
        let sent: serde_json::Value = serde_json::from_str(body).expect("json request body");
        assert_eq!(sent["agent_hint"]["provider"], "OpenAI");
        assert_eq!(sent["agent_hint"]["model"], "gpt-4o-mini");
    }

    #[test]
    fn extract_gateway_error_ignores_null_false_and_blank_error_fields() {
        for payload in [
            json!({
                "id": "chatcmpl-1",
                "model": "gpt-4o-mini",
                "error": null,
                "choices": [{
                    "message": { "role": "assistant", "content": "ok", "tool_calls": null },
                    "finish_reason": "stop"
                }]
            }),
            json!({
                "id": "chatcmpl-2",
                "model": "gpt-4o-mini",
                "error": false,
                "choices": [{
                    "message": { "role": "assistant", "content": "ok" },
                    "finish_reason": "stop"
                }]
            }),
            json!({
                "id": "chatcmpl-3",
                "model": "gpt-4o-mini",
                "error": "   ",
                "choices": [{
                    "message": { "role": "assistant", "content": "ok" },
                    "finish_reason": "stop"
                }]
            }),
            json!({
                "id": "chatcmpl-4",
                "model": "gpt-4o-mini",
                "error": {},
                "choices": [{
                    "message": { "role": "assistant", "content": "ok" },
                    "finish_reason": "stop"
                }]
            }),
        ] {
            assert_eq!(
                super::extract_gateway_error(
                    &payload,
                    reqwest::StatusCode::BAD_REQUEST,
                    "provider returned an error",
                ),
                None,
                "benign error placeholder must not fail valid completions: {payload}"
            );
            let parsed: super::ChatCompletionResponse =
                serde_json::from_value(payload).expect("completion payload should deserialize");
            assert_eq!(parsed.choices.len(), 1);
            assert!(parsed.choices[0].message.tool_calls.is_empty());
        }
    }

    #[test]
    fn extract_gateway_error_parses_string_and_relay_success_false_envelopes() {
        let string_err = json!({
            "error": "Invalid API key",
            "code": 401
        });
        let parsed =
            super::extract_gateway_error(&string_err, reqwest::StatusCode::BAD_REQUEST, "fallback")
                .expect("string error must be extracted");
        assert_eq!(parsed.status, reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(parsed.message, "Invalid API key");

        let string_code_err = json!({
            "error": {
                "message": "Rate limit exceeded",
                "code": "429",
                "type": "rate_limit_error"
            }
        });
        let parsed = super::extract_gateway_error(
            &string_code_err,
            reqwest::StatusCode::BAD_REQUEST,
            "fallback",
        )
        .expect("object error with numeric string code must be extracted");
        assert_eq!(parsed.status, reqwest::StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(parsed.error_type.as_deref(), Some("rate_limit_error"));
        assert_eq!(parsed.message, "Rate limit exceeded");

        // Business code outside 400..=599 (including values that would truncate
        // to 200 under `u64 as u16`, such as 65_736) must fall back safely.
        let relay_err = json!({
            "success": false,
            "code": 65_736,
            "message": "Token quota exhausted"
        });
        let parsed =
            super::extract_gateway_error(&relay_err, reqwest::StatusCode::BAD_REQUEST, "fallback")
                .expect("relay success:false envelope must be extracted");
        assert_eq!(parsed.status, reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(parsed.message, "Token quota exhausted");
    }

    #[test]
    fn parse_sse_frame_accepts_null_error_and_surfaces_stream_errors() {
        let ok_frame = r#"data: {"id":"chatcmpl-chunk","model":"gpt-4o-mini","error":null,"choices":[{"delta":{"content":"HELLO","tool_calls":null},"finish_reason":null}]}"#;
        let chunk = super::parse_sse_frame(ok_frame, "OpenAI", "gpt-4o-mini")
            .expect("null error field in SSE chunk must not fail")
            .expect("SSE data chunk should yield Some");
        assert_eq!(chunk.choices.len(), 1);
        assert_eq!(chunk.choices[0].delta.content.as_deref(), Some("HELLO"));

        let err_frame = r#"data: {"error":"stream quota exceeded","code":429}"#;
        let err = super::parse_sse_frame(err_frame, "OpenAI", "gpt-4o-mini")
            .expect_err("string error in SSE chunk must fail");
        match err {
            ApiError::Api {
                status, message, ..
            } => {
                assert_eq!(status, reqwest::StatusCode::TOO_MANY_REQUESTS);
                assert_eq!(message.as_deref(), Some("stream quota exceeded"));
            }
            other => panic!("expected ApiError::Api, got {other:?}"),
        }

        let raw_relay_err = r#"{"success":false,"message":"token disabled"}"#;
        let err = super::parse_sse_frame(raw_relay_err, "OpenAI", "gpt-4o-mini")
            .expect_err("raw JSON relay error must fail");
        match err {
            ApiError::Api {
                status, message, ..
            } => {
                assert_eq!(status, reqwest::StatusCode::INTERNAL_SERVER_ERROR);
                assert_eq!(message.as_deref(), Some("token disabled"));
            }
            other => panic!("expected ApiError::Api, got {other:?}"),
        }
    }

    #[test]
    fn read_base_url_ignores_empty_or_whitespace_env_override() {
        let _lock = env_lock();
        let original = std::env::var_os("XAI_BASE_URL");

        std::env::set_var("XAI_BASE_URL", "");
        assert_eq!(
            super::read_base_url(OpenAiCompatConfig::xai()),
            super::DEFAULT_XAI_BASE_URL
        );

        std::env::set_var("XAI_BASE_URL", "   ");
        assert_eq!(
            super::read_base_url(OpenAiCompatConfig::xai()),
            super::DEFAULT_XAI_BASE_URL
        );

        std::env::set_var("XAI_BASE_URL", "  https://gateway.example/v1  ");
        assert_eq!(
            super::read_base_url(OpenAiCompatConfig::xai()),
            "https://gateway.example/v1"
        );

        match original {
            Some(value) => std::env::set_var("XAI_BASE_URL", value),
            None => std::env::remove_var("XAI_BASE_URL"),
        }
    }

    #[tokio::test]
    async fn send_message_handles_null_error_and_null_tool_calls_over_http() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind listener");
        let address = listener.local_addr().expect("local addr");
        let server_task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept connection");
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer).await.expect("read request");
            let body = r#"{"id":"chatcmpl-nulls","object":"chat.completion","model":"gpt-4o-mini","error":null,"choices":[{"index":0,"message":{"role":"assistant","content":"HELLO_WORLD_123","tool_calls":null},"finish_reason":"stop"}],"usage":{"prompt_tokens":4,"completion_tokens":3}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write response");
        });

        let client = OpenAiCompatClient::new("test-key", OpenAiCompatConfig::openai())
            .with_base_url(format!("http://{address}/v1"))
            .with_retry_policy(
                0,
                std::time::Duration::from_millis(1),
                std::time::Duration::from_millis(1),
            );
        let request = MessageRequest {
            model: "gpt-4o-mini".to_string(),
            max_tokens: 16,
            messages: vec![InputMessage::user_text("hello")],
            ..Default::default()
        };

        let response = client
            .send_message(&request)
            .await
            .expect("null error and null tool_calls should succeed");
        server_task.await.expect("server task");
        assert_eq!(
            response.content,
            vec![OutputContentBlock::Text {
                text: "HELLO_WORLD_123".to_string()
            }]
        );
    }

    #[tokio::test]
    async fn send_message_refuses_http_redirects_without_forwarding_credentials() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind target");
        target_listener
            .set_nonblocking(true)
            .expect("set nonblocking");
        let target_addr = target_listener.local_addr().expect("target addr");

        let redirect_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind redirect");
        let redirect_addr = redirect_listener.local_addr().expect("redirect addr");
        let server_task = tokio::spawn(async move {
            let (mut stream, _) = redirect_listener.accept().await.expect("accept redirect");
            let mut buffer = [0_u8; 4096];
            let _ = stream.read(&mut buffer).await.expect("read request");
            let location = format!("http://{target_addr}/v1/chat/completions?token=secret-leak");
            let response = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n"
            );
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write redirect");
        });

        let client = OpenAiCompatClient::new("super-secret-key", OpenAiCompatConfig::openai())
            .with_base_url(format!("http://{redirect_addr}/v1"))
            .with_retry_policy(
                0,
                std::time::Duration::from_millis(1),
                std::time::Duration::from_millis(1),
            );
        let request = MessageRequest {
            model: "gpt-4o-mini".to_string(),
            max_tokens: 16,
            messages: vec![InputMessage::user_text("hello")],
            ..Default::default()
        };

        let err = client
            .send_message(&request)
            .await
            .expect_err("307 redirect must be refused");
        match err {
            ApiError::Api {
                status,
                error_type,
                message,
                retryable,
                ..
            } => {
                assert_eq!(status, reqwest::StatusCode::TEMPORARY_REDIRECT);
                assert_eq!(error_type.as_deref(), Some("unexpected_redirect"));
                assert!(!retryable);
                let msg = message.expect("redirect error message");
                assert!(msg.contains(&format!("http://{target_addr}/v1/chat/completions")));
                assert!(
                    !msg.contains("secret-leak"),
                    "redirect diagnostic must strip query parameters: {msg}"
                );
            }
            other => {
                server_task.abort();
                panic!("expected ApiError::Api for refused redirect, got {other:?}");
            }
        }
        server_task.await.expect("server task");

        assert!(
            target_listener.accept().is_err(),
            "redirect target must never receive a connection or Authorization header"
        );
    }
}
