use std::collections::{BTreeMap, VecDeque};
use std::fmt::{Display, Formatter};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use serde_json::{Map, Value};
use telemetry::SessionTracer;

use crate::compact::{
    compact_session, estimate_session_tokens, CompactionConfig, CompactionResult,
};
use crate::config::RuntimeFeatureConfig;
use crate::hooks::{HookAbortSignal, HookProgressReporter, HookRunResult, HookRunner};
use crate::permissions::{
    PermissionContext, PermissionMode, PermissionOutcome, PermissionPolicy, PermissionPrompter,
};
use crate::session::{ContentBlock, ConversationMessage, Session};
use crate::usage::{TokenUsage, UsageTracker};

const DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD: u32 = 100_000;
const AUTO_COMPACTION_THRESHOLD_ENV_VAR: &str = "CLAUDE_CODE_AUTO_COMPACT_INPUT_TOKENS";

/// Fully assembled request payload sent to the upstream model client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiRequest {
    pub system_prompt: Vec<String>,
    pub messages: Vec<ConversationMessage>,
}

/// Streamed events emitted while processing a single assistant turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantEvent {
    Thinking {
        thinking: String,
        signature: Option<String>,
    },
    TextDelta(String),
    ToolUse {
        id: String,
        name: String,
        input: String,
    },
    Usage(TokenUsage),
    PromptCache(PromptCacheEvent),
    MessageStop,
}

/// Runtime lifecycle event emitted while processing a conversation turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversationEvent {
    AgentBegin {
        session_id: String,
    },
    ToolUse {
        tool_use_id: String,
        tool_name: String,
        input: String,
    },
    ToolResult {
        tool_use_id: String,
        tool_name: String,
        output: String,
        is_error: bool,
    },
    AgentEnd {
        session_id: String,
        interrupted: bool,
        output: Option<String>,
    },
}

/// Prompt-cache telemetry captured from the provider response stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptCacheEvent {
    pub unexpected: bool,
    pub reason: String,
    pub previous_cache_read_input_tokens: u32,
    pub current_cache_read_input_tokens: u32,
    pub token_drop: u32,
}

/// Shared flag used to request graceful interruption of a running turn.
///
/// Cloning shares the underlying flag, mirroring
/// [`HookAbortSignal`](crate::hooks::HookAbortSignal). An input listener
/// (e.g. Esc or Ctrl+C handling in the CLI) sets the flag while the
/// conversation loop and the streaming API client poll it at safe points.
/// When the flag is observed, the turn winds down without treating the
/// stop as a failure: pending tool calls receive synthesized error
/// results so the session stays consistent, and [`TurnSummary`] reports
/// `interrupted: true`.
#[derive(Debug, Clone, Default)]
pub struct TurnInterruptSignal {
    interrupted: Arc<AtomicBool>,
}

impl TurnInterruptSignal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn interrupt(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_interrupted(&self) -> bool {
        self.interrupted.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.interrupted.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Default)]
struct TurnControlState {
    queued_steers: VecDeque<String>,
    closed: bool,
    aborted: bool,
}

/// Shared steering and abort control for a running conversation turn.
///
/// Clones share one queue and lifecycle state. Steering is accepted until
/// `finish_or_take_steer` closes the signal or `abort` is called.
#[derive(Debug, Clone, Default)]
pub struct TurnControlSignal {
    state: Arc<Mutex<TurnControlState>>,
}

impl TurnControlSignal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a steering prompt while the signal is accepting input.
    pub fn steer(&self, prompt: impl Into<String>) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed || state.aborted {
            return false;
        }
        state.queued_steers.push_back(prompt.into());
        true
    }

    /// Remove one queued steering prompt, if present.
    #[must_use]
    pub fn take_steer(&self) -> Option<String> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.aborted {
            return None;
        }
        state.queued_steers.pop_front()
    }

    /// Drain one queued prompt, or atomically close the signal when empty.
    #[must_use]
    pub fn finish_or_take_steer(&self) -> Option<String> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.aborted {
            state.queued_steers.clear();
            state.closed = true;
            return None;
        }
        if let Some(prompt) = state.queued_steers.pop_front() {
            return Some(prompt);
        }
        state.closed = true;
        None
    }

    /// Abort the active turn and reject further steering prompts.
    pub fn abort(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.aborted = true;
        state.closed = true;
        state.queued_steers.clear();
    }

    /// Close steering without classifying the turn as aborted.
    pub fn close(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.closed = true;
        state.queued_steers.clear();
    }

    #[must_use]
    pub fn is_aborted(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .aborted
    }
}

/// Minimal streaming API contract required by [`ConversationRuntime`].
pub trait ApiClient {
    fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError>;
}

/// Trait implemented by tool dispatchers that execute model-requested tools.
pub trait ToolExecutor {
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError>;
}

/// Error returned when a tool invocation fails locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError {
    message: String,
}

impl ToolError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl Display for ToolError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ToolError {}

/// Error returned when a conversation turn cannot be completed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    message: String,
}

impl RuntimeError {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl Display for RuntimeError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RuntimeError {}

/// Summary of one completed runtime turn, including tool results and usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub assistant_messages: Vec<ConversationMessage>,
    pub tool_results: Vec<ConversationMessage>,
    pub prompt_cache_events: Vec<PromptCacheEvent>,
    pub iterations: usize,
    pub usage: TokenUsage,
    pub auto_compaction: Option<AutoCompactionEvent>,
    pub interrupted: bool,
}

/// Details about automatic session compaction applied during a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoCompactionEvent {
    pub removed_message_count: usize,
}

/// Coordinates the model loop, tool execution, hooks, and session updates.
pub struct ConversationRuntime<C, T> {
    session: Session,
    api_client: C,
    tool_executor: T,
    permission_policy: PermissionPolicy,
    system_prompt: Vec<String>,
    max_iterations: usize,
    usage_tracker: UsageTracker,
    hook_runner: HookRunner,
    auto_compaction_input_tokens_threshold: u32,
    hook_abort_signal: HookAbortSignal,
    turn_interrupt_signal: TurnInterruptSignal,
    turn_control_signal: Option<TurnControlSignal>,
    event_callback: Option<Arc<dyn Fn(ConversationEvent) + Send + Sync>>,
    hook_progress_reporter: Option<Box<dyn HookProgressReporter>>,
    session_tracer: Option<SessionTracer>,
}

impl<C, T> ConversationRuntime<C, T>
where
    C: ApiClient,
    T: ToolExecutor,
{
    #[must_use]
    pub fn new(
        session: Session,
        api_client: C,
        tool_executor: T,
        permission_policy: PermissionPolicy,
        system_prompt: Vec<String>,
    ) -> Self {
        Self::new_with_features(
            session,
            api_client,
            tool_executor,
            permission_policy,
            system_prompt,
            &RuntimeFeatureConfig::default(),
        )
    }

    #[must_use]
    #[allow(clippy::needless_pass_by_value)]
    pub fn new_with_features(
        session: Session,
        api_client: C,
        tool_executor: T,
        permission_policy: PermissionPolicy,
        system_prompt: Vec<String>,
        feature_config: &RuntimeFeatureConfig,
    ) -> Self {
        let usage_tracker = UsageTracker::from_session(&session);
        let hook_runner = if matches!(
            permission_policy.active_mode(),
            PermissionMode::Default | PermissionMode::ReadOnly
        ) {
            HookRunner::default()
        } else {
            HookRunner::from_feature_config(feature_config)
        };
        Self {
            session,
            api_client,
            tool_executor,
            permission_policy,
            system_prompt,
            max_iterations: usize::MAX,
            usage_tracker,
            hook_runner,
            auto_compaction_input_tokens_threshold: auto_compaction_threshold_from_env(),
            hook_abort_signal: HookAbortSignal::default(),
            turn_interrupt_signal: TurnInterruptSignal::default(),
            turn_control_signal: None,
            event_callback: None,
            hook_progress_reporter: None,
            session_tracer: None,
        }
    }

    #[must_use]
    pub fn with_max_iterations(mut self, max_iterations: usize) -> Self {
        self.max_iterations = max_iterations;
        self
    }

    #[must_use]
    pub fn with_auto_compaction_input_tokens_threshold(mut self, threshold: u32) -> Self {
        self.auto_compaction_input_tokens_threshold = threshold;
        self
    }

    /// Update the auto-compaction threshold after construction. This allows the
    /// caller to tune the threshold based on runtime information (e.g., the
    /// server-returned context window size from a 400 error).
    pub fn set_auto_compaction_input_tokens_threshold(&mut self, threshold: u32) {
        self.auto_compaction_input_tokens_threshold = threshold;
    }

    #[must_use]
    pub fn with_hook_abort_signal(mut self, hook_abort_signal: HookAbortSignal) -> Self {
        self.hook_abort_signal = hook_abort_signal;
        self
    }

    #[must_use]
    pub fn with_turn_interrupt_signal(
        mut self,
        turn_interrupt_signal: TurnInterruptSignal,
    ) -> Self {
        self.turn_interrupt_signal = turn_interrupt_signal;
        self
    }

    #[must_use]
    pub fn with_event_callback(
        mut self,
        callback: Arc<dyn Fn(ConversationEvent) + Send + Sync>,
    ) -> Self {
        self.event_callback = Some(callback);
        self
    }

    #[must_use]
    pub fn with_turn_control_signal(mut self, turn_control_signal: TurnControlSignal) -> Self {
        self.turn_control_signal = Some(turn_control_signal);
        self
    }

    #[must_use]
    pub fn with_hook_progress_reporter(
        mut self,
        hook_progress_reporter: Box<dyn HookProgressReporter>,
    ) -> Self {
        self.hook_progress_reporter = Some(hook_progress_reporter);
        self
    }

    #[must_use]
    pub fn with_session_tracer(mut self, session_tracer: SessionTracer) -> Self {
        self.session_tracer = Some(session_tracer);
        self
    }

    fn run_pre_tool_use_hook(&mut self, tool_name: &str, input: &str) -> HookRunResult {
        if let Some(reporter) = self.hook_progress_reporter.as_mut() {
            self.hook_runner.run_pre_tool_use_with_context(
                tool_name,
                input,
                Some(&self.hook_abort_signal),
                Some(reporter.as_mut()),
            )
        } else {
            self.hook_runner.run_pre_tool_use_with_context(
                tool_name,
                input,
                Some(&self.hook_abort_signal),
                None,
            )
        }
    }

    fn run_post_tool_use_hook(
        &mut self,
        tool_name: &str,
        input: &str,
        output: &str,
        is_error: bool,
    ) -> HookRunResult {
        if let Some(reporter) = self.hook_progress_reporter.as_mut() {
            self.hook_runner.run_post_tool_use_with_context(
                tool_name,
                input,
                output,
                is_error,
                Some(&self.hook_abort_signal),
                Some(reporter.as_mut()),
            )
        } else {
            self.hook_runner.run_post_tool_use_with_context(
                tool_name,
                input,
                output,
                is_error,
                Some(&self.hook_abort_signal),
                None,
            )
        }
    }

    fn run_post_tool_use_failure_hook(
        &mut self,
        tool_name: &str,
        input: &str,
        output: &str,
    ) -> HookRunResult {
        if let Some(reporter) = self.hook_progress_reporter.as_mut() {
            self.hook_runner.run_post_tool_use_failure_with_context(
                tool_name,
                input,
                output,
                Some(&self.hook_abort_signal),
                Some(reporter.as_mut()),
            )
        } else {
            self.hook_runner.run_post_tool_use_failure_with_context(
                tool_name,
                input,
                output,
                Some(&self.hook_abort_signal),
                None,
            )
        }
    }

    /// Run a session health probe to verify the runtime is functional after compaction.
    /// Returns Ok(()) if healthy, Err if the session appears broken.
    fn run_session_health_probe(&mut self) -> Result<(), String> {
        // Check if we have basic session integrity
        if self.session.messages.is_empty() && self.session.compaction.is_some() {
            // Freshly compacted with no messages - this is normal
            return Ok(());
        }

        // Verify tool executor is responsive with a non-destructive probe
        // Using glob_search with a pattern that won't match anything
        let probe_input = r#"{"pattern": "*.health-check-probe-"}"#;
        match self.tool_executor.execute("glob_search", probe_input) {
            Ok(_) => Ok(()),
            Err(e) => Err(format!("Tool executor probe failed: {e}")),
        }
    }

    fn emit_conversation_event(&self, event: ConversationEvent) {
        if let Some(callback) = &self.event_callback {
            callback(event);
        }
    }

    fn turn_control_is_aborted(&self) -> bool {
        let is_aborted = self
            .turn_control_signal
            .as_ref()
            .is_some_and(TurnControlSignal::is_aborted);
        if is_aborted {
            self.turn_interrupt_signal.interrupt();
        }
        is_aborted
    }

    fn turn_is_interrupted(&self) -> bool {
        self.turn_control_is_aborted() || self.turn_interrupt_signal.is_interrupted()
    }

    fn append_queued_steer(&mut self) -> Result<bool, RuntimeError> {
        let Some(prompt) = self
            .turn_control_signal
            .as_ref()
            .and_then(TurnControlSignal::take_steer)
        else {
            return Ok(false);
        };
        self.session
            .push_user_text(prompt)
            .map_err(|error| RuntimeError::new(error.to_string()))?;
        Ok(true)
    }

    fn emit_tool_result_event(&self, message: &ConversationMessage) {
        if let Some(ContentBlock::ToolResult {
            tool_use_id,
            tool_name,
            output,
            is_error,
        }) = message.blocks.first()
        {
            self.emit_conversation_event(ConversationEvent::ToolResult {
                tool_use_id: tool_use_id.clone(),
                tool_name: tool_name.clone(),
                output: output.clone(),
                is_error: *is_error,
            });
        }
    }

    #[allow(clippy::too_many_lines)]
    pub fn run_turn(
        &mut self,
        user_input: impl Into<String>,
        mut prompter: Option<&mut dyn PermissionPrompter>,
    ) -> Result<TurnSummary, RuntimeError> {
        let user_input = user_input.into();
        let session_id = self.session.session_id.clone();
        self.emit_conversation_event(ConversationEvent::AgentBegin {
            session_id: session_id.clone(),
        });
        let mut interrupted = false;
        let mut final_output = None;
        let outcome = (|| {
            // ROADMAP #38: Session-health canary - probe if context was compacted
            if self.session.compaction.is_some() {
                if let Err(error) = self.run_session_health_probe() {
                    return Err(RuntimeError::new(format!(
                        "Session health probe failed after compaction: {error}. \
                     The session may be in an inconsistent state. \
                     Consider starting a fresh session with /session new."
                    )));
                }
            }

            self.record_turn_started(&user_input);
            self.session
                .push_user_text(user_input)
                .map_err(|error| RuntimeError::new(error.to_string()))?;

            let mut assistant_messages = Vec::new();
            let mut tool_results = Vec::new();
            let mut prompt_cache_events = Vec::new();
            let mut iterations = 0;
            let mut auto_compaction = None;

            loop {
                if self.turn_is_interrupted() {
                    self.record_turn_interrupted(iterations, "before_request");
                    interrupted = true;
                    break;
                }
                iterations += 1;
                if iterations > self.max_iterations {
                    let error = RuntimeError::new(
                        "conversation loop exceeded the maximum number of iterations",
                    );
                    self.record_turn_failed(iterations, &error);
                    return Err(error);
                }

                let request = ApiRequest {
                    system_prompt: self.system_prompt.clone(),
                    messages: self.session.messages.clone(),
                };
                let events = match self.api_client.stream(request) {
                    Ok(events) => events,
                    Err(error) => {
                        if self.turn_is_interrupted() {
                            // The client aborted because the user interrupted the
                            // turn; any partial response is discarded and the stop
                            // is reported as an interruption rather than a failure.
                            self.record_turn_interrupted(iterations, "during_request");
                            interrupted = true;
                            break;
                        }
                        self.record_turn_failed(iterations, &error);
                        return Err(error);
                    }
                };
                let (assistant_message, usage, turn_prompt_cache_events) =
                    match build_assistant_message(events) {
                        Ok(result) => result,
                        Err(error) => {
                            self.record_turn_failed(iterations, &error);
                            return Err(error);
                        }
                    };
                final_output = assistant_message_text(&assistant_message);
                if let Some(usage) = usage {
                    self.usage_tracker.record(usage);
                }
                prompt_cache_events.extend(turn_prompt_cache_events);
                let pending_tool_uses = assistant_message
                    .blocks
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse { id, name, input } => {
                            Some((id.clone(), name.clone(), input.clone()))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                self.record_assistant_iteration(
                    iterations,
                    &assistant_message,
                    pending_tool_uses.len(),
                );

                self.session
                    .push_message(assistant_message.clone())
                    .map_err(|error| RuntimeError::new(error.to_string()))?;
                assistant_messages.push(assistant_message);

                // Run auto-compaction check before next API call, including on the terminal
                // (no-tool) iteration, to prevent unbounded session growth (#3106).
                if let Some(compaction) = self.maybe_auto_compact() {
                    auto_compaction = Some(compaction);
                }

                if pending_tool_uses.is_empty() {
                    if self.turn_control_is_aborted() {
                        self.record_turn_interrupted(iterations, "after_request");
                        interrupted = true;
                        break;
                    }
                    if self.append_queued_steer()? {
                        continue;
                    }
                    if self.turn_control_is_aborted() {
                        self.record_turn_interrupted(iterations, "after_request");
                        interrupted = true;
                    }
                    break;
                }

                for (tool_use_id, tool_name, input) in pending_tool_uses {
                    self.emit_conversation_event(ConversationEvent::ToolUse {
                        tool_use_id: tool_use_id.clone(),
                        tool_name: tool_name.clone(),
                        input: input.clone(),
                    });
                    if interrupted || self.turn_is_interrupted() {
                        // Every pending tool_use must still receive a tool_result
                        // so the session stays valid for the next request.
                        if !interrupted {
                            self.record_turn_interrupted(iterations, "before_tool");
                            interrupted = true;
                        }
                        let result_message = ConversationMessage::tool_result(
                            tool_use_id,
                            tool_name,
                            "Interrupted by user before this tool could run.",
                            true,
                        );
                        self.session
                            .push_message(result_message.clone())
                            .map_err(|error| RuntimeError::new(error.to_string()))?;
                        self.emit_tool_result_event(&result_message);
                        tool_results.push(result_message);
                        continue;
                    }
                    let pre_hook_result = self.run_pre_tool_use_hook(&tool_name, &input);
                    let effective_input = pre_hook_result
                        .updated_input()
                        .map_or_else(|| input.clone(), ToOwned::to_owned);
                    let permission_context = PermissionContext::new(
                        pre_hook_result.permission_override(),
                        pre_hook_result.permission_reason().map(ToOwned::to_owned),
                    );

                    let permission_outcome = if pre_hook_result.is_cancelled() {
                        PermissionOutcome::Deny {
                            reason: format_hook_message(
                                &pre_hook_result,
                                &format!("PreToolUse hook cancelled tool `{tool_name}`"),
                            ),
                        }
                    } else if pre_hook_result.is_failed() {
                        PermissionOutcome::Deny {
                            reason: format_hook_message(
                                &pre_hook_result,
                                &format!("PreToolUse hook failed for tool `{tool_name}`"),
                            ),
                        }
                    } else if pre_hook_result.is_denied() {
                        PermissionOutcome::Deny {
                            reason: format_hook_message(
                                &pre_hook_result,
                                &format!("PreToolUse hook denied tool `{tool_name}`"),
                            ),
                        }
                    } else if let Some(prompt) = prompter.as_mut() {
                        self.permission_policy.authorize_with_context(
                            &tool_name,
                            &effective_input,
                            &permission_context,
                            Some(*prompt),
                        )
                    } else {
                        self.permission_policy.authorize_with_context(
                            &tool_name,
                            &effective_input,
                            &permission_context,
                            None,
                        )
                    };

                    let result_message = if self.turn_is_interrupted() {
                        self.record_turn_interrupted(iterations, "before_tool_dispatch");
                        interrupted = true;
                        ConversationMessage::tool_result(
                            tool_use_id,
                            tool_name,
                            "Interrupted by user before this tool could run.",
                            true,
                        )
                    } else {
                        match permission_outcome {
                            PermissionOutcome::Allow => {
                                self.record_tool_started(iterations, &tool_name);
                                let (mut output, mut is_error) = match self
                                    .tool_executor
                                    .execute(&tool_name, &effective_input)
                                {
                                    Ok(output) => (output, false),
                                    Err(error) => (error.to_string(), true),
                                };
                                output =
                                    merge_hook_feedback(pre_hook_result.messages(), output, false);

                                let post_hook_result = if is_error {
                                    self.run_post_tool_use_failure_hook(
                                        &tool_name,
                                        &effective_input,
                                        &output,
                                    )
                                } else {
                                    self.run_post_tool_use_hook(
                                        &tool_name,
                                        &effective_input,
                                        &output,
                                        false,
                                    )
                                };
                                if post_hook_result.is_denied()
                                    || post_hook_result.is_failed()
                                    || post_hook_result.is_cancelled()
                                {
                                    is_error = true;
                                }
                                output = merge_hook_feedback(
                                    post_hook_result.messages(),
                                    output,
                                    post_hook_result.is_denied()
                                        || post_hook_result.is_failed()
                                        || post_hook_result.is_cancelled(),
                                );

                                ConversationMessage::tool_result(
                                    tool_use_id,
                                    tool_name,
                                    output,
                                    is_error,
                                )
                            }
                            PermissionOutcome::Deny { reason } => ConversationMessage::tool_result(
                                tool_use_id,
                                tool_name,
                                merge_hook_feedback(pre_hook_result.messages(), reason, true),
                                true,
                            ),
                        }
                    };
                    self.session
                        .push_message(result_message.clone())
                        .map_err(|error| RuntimeError::new(error.to_string()))?;
                    self.emit_tool_result_event(&result_message);
                    self.record_tool_finished(iterations, &result_message);
                    tool_results.push(result_message);
                }

                if !interrupted && self.turn_control_is_aborted() {
                    self.record_turn_interrupted(iterations, "after_tool");
                    interrupted = true;
                }
                if interrupted {
                    break;
                }
                if self.append_queued_steer()? {
                    continue;
                }
                if self.turn_control_is_aborted() {
                    self.record_turn_interrupted(iterations, "after_tool");
                    interrupted = true;
                    break;
                }
            }

            let summary = TurnSummary {
                assistant_messages,
                tool_results,
                prompt_cache_events,
                iterations,
                usage: self.usage_tracker.cumulative_usage(),
                auto_compaction,
                interrupted,
            };
            if !interrupted {
                self.record_turn_completed(&summary);
            }

            Ok(summary)
        })();
        self.emit_conversation_event(ConversationEvent::AgentEnd {
            session_id,
            interrupted,
            output: final_output,
        });
        outcome
    }

    #[must_use]
    pub fn compact(&self, config: CompactionConfig) -> CompactionResult {
        compact_session(&self.session, config)
    }

    #[must_use]
    pub fn estimated_tokens(&self) -> usize {
        estimate_session_tokens(&self.session)
    }

    #[must_use]
    pub fn usage(&self) -> &UsageTracker {
        &self.usage_tracker
    }

    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn api_client_mut(&mut self) -> &mut C {
        &mut self.api_client
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    #[must_use]
    pub fn fork_session(&self, branch_name: Option<String>) -> Session {
        self.session.fork(branch_name)
    }

    #[must_use]
    pub fn into_session(self) -> Session {
        self.session
    }

    fn maybe_auto_compact(&mut self) -> Option<AutoCompactionEvent> {
        // Gate on the context size of the latest request (cached input included),
        // not on a running sum across requests: the sum never drops after a
        // compaction, so once it crossed the threshold every iteration compacted.
        let latest = self.usage_tracker.current_turn_usage();
        let context_tokens = latest
            .input_tokens
            .saturating_add(latest.cache_creation_input_tokens)
            .saturating_add(latest.cache_read_input_tokens);
        if context_tokens < self.auto_compaction_input_tokens_threshold {
            return None;
        }

        let result = compact_session(
            &self.session,
            CompactionConfig {
                max_estimated_tokens: 0,
                ..CompactionConfig::default()
            },
        );

        if result.removed_message_count == 0 {
            return None;
        }

        self.session = result.compacted_session;
        Some(AutoCompactionEvent {
            removed_message_count: result.removed_message_count,
        })
    }

    fn record_turn_started(&self, user_input: &str) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert(
            "user_input".to_string(),
            Value::String(user_input.to_string()),
        );
        session_tracer.record("turn_started", attributes);
    }

    fn record_assistant_iteration(
        &self,
        iteration: usize,
        assistant_message: &ConversationMessage,
        pending_tool_use_count: usize,
    ) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert("iteration".to_string(), Value::from(iteration as u64));
        attributes.insert(
            "assistant_blocks".to_string(),
            Value::from(assistant_message.blocks.len() as u64),
        );
        attributes.insert(
            "pending_tool_use_count".to_string(),
            Value::from(pending_tool_use_count as u64),
        );
        session_tracer.record("assistant_iteration_completed", attributes);
    }

    fn record_tool_started(&self, iteration: usize, tool_name: &str) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert("iteration".to_string(), Value::from(iteration as u64));
        attributes.insert(
            "tool_name".to_string(),
            Value::String(tool_name.to_string()),
        );
        session_tracer.record("tool_execution_started", attributes);
    }

    fn record_tool_finished(&self, iteration: usize, result_message: &ConversationMessage) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let Some(ContentBlock::ToolResult {
            tool_name,
            is_error,
            ..
        }) = result_message.blocks.first()
        else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert("iteration".to_string(), Value::from(iteration as u64));
        attributes.insert("tool_name".to_string(), Value::String(tool_name.clone()));
        attributes.insert("is_error".to_string(), Value::Bool(*is_error));
        session_tracer.record("tool_execution_finished", attributes);
    }

    fn record_turn_completed(&self, summary: &TurnSummary) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert(
            "iterations".to_string(),
            Value::from(summary.iterations as u64),
        );
        attributes.insert(
            "assistant_messages".to_string(),
            Value::from(summary.assistant_messages.len() as u64),
        );
        attributes.insert(
            "tool_results".to_string(),
            Value::from(summary.tool_results.len() as u64),
        );
        attributes.insert(
            "prompt_cache_events".to_string(),
            Value::from(summary.prompt_cache_events.len() as u64),
        );
        session_tracer.record("turn_completed", attributes);
    }

    fn record_turn_interrupted(&self, iteration: usize, phase: &str) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert("iteration".to_string(), Value::from(iteration as u64));
        attributes.insert("phase".to_string(), Value::String(phase.to_string()));
        session_tracer.record("turn_interrupted", attributes);
    }

    fn record_turn_failed(&self, iteration: usize, error: &RuntimeError) {
        let Some(session_tracer) = &self.session_tracer else {
            return;
        };

        let mut attributes = Map::new();
        attributes.insert("iteration".to_string(), Value::from(iteration as u64));
        attributes.insert("error".to_string(), Value::String(error.to_string()));
        session_tracer.record("turn_failed", attributes);
    }
}

/// Reads the automatic compaction threshold from the environment.
#[must_use]
pub fn auto_compaction_threshold_from_env() -> u32 {
    parse_auto_compaction_threshold(
        std::env::var(AUTO_COMPACTION_THRESHOLD_ENV_VAR)
            .ok()
            .as_deref(),
    )
}

#[must_use]
fn parse_auto_compaction_threshold(value: Option<&str>) -> u32 {
    value
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|threshold| *threshold > 0)
        .unwrap_or(DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD)
}

fn build_assistant_message(
    events: Vec<AssistantEvent>,
) -> Result<
    (
        ConversationMessage,
        Option<TokenUsage>,
        Vec<PromptCacheEvent>,
    ),
    RuntimeError,
> {
    let mut text = String::new();
    let mut blocks = Vec::new();
    let mut prompt_cache_events = Vec::new();
    let mut finished = false;
    let mut usage = None;

    for event in events {
        match event {
            AssistantEvent::Thinking {
                thinking,
                signature,
            } => {
                flush_text_block(&mut text, &mut blocks);
                blocks.push(ContentBlock::Thinking {
                    thinking,
                    signature,
                });
            }
            AssistantEvent::TextDelta(delta) => text.push_str(&delta),
            AssistantEvent::ToolUse { id, name, input } => {
                flush_text_block(&mut text, &mut blocks);
                blocks.push(ContentBlock::ToolUse { id, name, input });
            }
            AssistantEvent::Usage(value) => usage = Some(value),
            AssistantEvent::PromptCache(event) => prompt_cache_events.push(event),
            AssistantEvent::MessageStop => {
                finished = true;
            }
        }
    }

    flush_text_block(&mut text, &mut blocks);

    if !finished {
        return Err(RuntimeError::new(
            "assistant stream ended without a message stop event",
        ));
    }
    if blocks.is_empty() {
        return Err(RuntimeError::new("assistant stream produced no content"));
    }

    Ok((
        ConversationMessage::assistant_with_usage(blocks, usage),
        usage,
        prompt_cache_events,
    ))
}

fn assistant_message_text(message: &ConversationMessage) -> Option<String> {
    let output = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    (!output.is_empty()).then_some(output)
}

fn flush_text_block(text: &mut String, blocks: &mut Vec<ContentBlock>) {
    if !text.is_empty() {
        blocks.push(ContentBlock::Text {
            text: std::mem::take(text),
        });
    }
}

fn format_hook_message(result: &HookRunResult, fallback: &str) -> String {
    if result.messages().is_empty() {
        fallback.to_string()
    } else {
        result.messages().join("\n")
    }
}

fn merge_hook_feedback(messages: &[String], output: String, is_error: bool) -> String {
    if messages.is_empty() {
        return output;
    }

    let mut sections = Vec::new();
    if !output.trim().is_empty() {
        sections.push(output);
    }
    let label = if is_error {
        "Hook feedback (error)"
    } else {
        "Hook feedback"
    };
    sections.push(format!("{label}:\n{}", messages.join("\n")));
    sections.join("\n\n")
}

type ToolHandler = Box<dyn FnMut(&str) -> Result<String, ToolError>>;

/// Simple in-memory tool executor for tests and lightweight integrations.
#[derive(Default)]
pub struct StaticToolExecutor {
    handlers: BTreeMap<String, ToolHandler>,
}

impl StaticToolExecutor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn register(
        mut self,
        tool_name: impl Into<String>,
        handler: impl FnMut(&str) -> Result<String, ToolError> + 'static,
    ) -> Self {
        self.handlers.insert(tool_name.into(), Box::new(handler));
        self
    }
}

impl ToolExecutor for StaticToolExecutor {
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
        self.handlers
            .get_mut(tool_name)
            .ok_or_else(|| ToolError::new(format!("unknown tool: {tool_name}")))?(input)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_assistant_message, parse_auto_compaction_threshold, ApiClient, ApiRequest,
        AssistantEvent, AutoCompactionEvent, ConversationEvent, ConversationRuntime,
        PromptCacheEvent, RuntimeError, StaticToolExecutor, ToolExecutor, TurnControlSignal,
        TurnInterruptSignal, DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD,
    };
    use crate::compact::CompactionConfig;
    use crate::config::{RuntimeFeatureConfig, RuntimeHookConfig};
    use crate::permissions::{
        PermissionMode, PermissionPolicy, PermissionPromptDecision, PermissionPrompter,
        PermissionRequest,
    };
    use crate::prompt::{ProjectContext, SystemPromptBuilder};
    use crate::session::{ContentBlock, MessageRole, Session};
    use crate::usage::TokenUsage;
    use crate::ToolError;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};
    use telemetry::{MemoryTelemetrySink, SessionTracer, TelemetryEvent};

    struct ScriptedApiClient {
        call_count: usize,
    }

    impl ApiClient for ScriptedApiClient {
        fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
            self.call_count += 1;
            match self.call_count {
                1 => {
                    assert!(request
                        .messages
                        .iter()
                        .any(|message| message.role == MessageRole::User));
                    Ok(vec![
                        AssistantEvent::TextDelta("Let me calculate that.".to_string()),
                        AssistantEvent::ToolUse {
                            id: "tool-1".to_string(),
                            name: "add".to_string(),
                            input: "2,2".to_string(),
                        },
                        AssistantEvent::Usage(TokenUsage {
                            input_tokens: 20,
                            output_tokens: 6,
                            cache_creation_input_tokens: 1,
                            cache_read_input_tokens: 2,
                        }),
                        AssistantEvent::MessageStop,
                    ])
                }
                2 => {
                    let last_message = request
                        .messages
                        .last()
                        .expect("tool result should be present");
                    assert_eq!(last_message.role, MessageRole::Tool);
                    Ok(vec![
                        AssistantEvent::TextDelta("The answer is 4.".to_string()),
                        AssistantEvent::Usage(TokenUsage {
                            input_tokens: 24,
                            output_tokens: 4,
                            cache_creation_input_tokens: 1,
                            cache_read_input_tokens: 3,
                        }),
                        AssistantEvent::PromptCache(PromptCacheEvent {
                            unexpected: true,
                            reason:
                                "cache read tokens dropped while prompt fingerprint remained stable"
                                    .to_string(),
                            previous_cache_read_input_tokens: 6_000,
                            current_cache_read_input_tokens: 1_000,
                            token_drop: 5_000,
                        }),
                        AssistantEvent::MessageStop,
                    ])
                }
                _ => unreachable!("extra API call"),
            }
        }
    }

    struct PromptAllowOnce;

    impl PermissionPrompter for PromptAllowOnce {
        fn decide(&mut self, request: &PermissionRequest) -> PermissionPromptDecision {
            assert_eq!(request.tool_name, "add");
            PermissionPromptDecision::Allow
        }
    }

    #[test]
    fn emits_ordered_lifecycle_events_for_tool_calls() {
        struct ToolThenDoneApi {
            calls: usize,
        }

        impl ApiClient for ToolThenDoneApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.calls += 1;
                if self.calls == 1 {
                    Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "tool-event-1".to_string(),
                            name: "echo".to_string(),
                            input: "payload".to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ])
                } else {
                    Ok(vec![
                        AssistantEvent::TextDelta("done".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
            }
        }

        let session = Session::new();
        let session_id = session.session_id.clone();
        let captured_events = Arc::new(Mutex::new(Vec::new()));
        let callback_events = Arc::clone(&captured_events);
        let mut runtime = ConversationRuntime::new(
            session,
            ToolThenDoneApi { calls: 0 },
            StaticToolExecutor::new().register("echo", |input| Ok(input.to_string())),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_event_callback(Arc::new(move |event| {
            callback_events
                .lock()
                .expect("event mutex should not be poisoned")
                .push(event);
        }));

        runtime
            .run_turn("start", None)
            .expect("tool turn should complete");

        assert_eq!(
            *captured_events
                .lock()
                .expect("event mutex should not be poisoned"),
            vec![
                ConversationEvent::AgentBegin {
                    session_id: session_id.clone(),
                },
                ConversationEvent::ToolUse {
                    tool_use_id: "tool-event-1".to_string(),
                    tool_name: "echo".to_string(),
                    input: "payload".to_string(),
                },
                ConversationEvent::ToolResult {
                    tool_use_id: "tool-event-1".to_string(),
                    tool_name: "echo".to_string(),
                    output: "payload".to_string(),
                    is_error: false,
                },
                ConversationEvent::AgentEnd {
                    session_id,
                    interrupted: false,
                    output: Some("done".to_string()),
                },
            ]
        );
    }

    #[test]
    fn consumes_steering_queued_during_a_model_request_and_preserves_late_steers() {
        struct SteeringApi {
            control: TurnControlSignal,
            calls: usize,
        }

        impl ApiClient for SteeringApi {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.calls += 1;
                if self.calls == 1 {
                    // Queue from another thread while this model request is
                    // still inside `stream`.
                    let control = self.control.clone();
                    assert!(std::thread::spawn(move || control.steer("follow-up"))
                        .join()
                        .expect("steering thread should finish"));
                    return Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "steer-tool".to_string(),
                            name: "echo".to_string(),
                            input: "tool input".to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ]);
                }
                if self.calls == 2 {
                    assert!(request
                        .messages
                        .iter()
                        .any(|message| message.role == MessageRole::Tool));
                    assert!(request.messages.iter().any(|message| {
                        message.role == MessageRole::User
                            && message.blocks.iter().any(|block| {
                                matches!(block, ContentBlock::Text { text } if text == "follow-up")
                            })
                    }));
                    return Ok(vec![
                        AssistantEvent::TextDelta("second response".to_string()),
                        AssistantEvent::MessageStop,
                    ]);
                }
                unreachable!("the queued steer should only cause one extra request")
            }
        }

        let control = TurnControlSignal::new();
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            SteeringApi {
                control: control.clone(),
                calls: 0,
            },
            StaticToolExecutor::new().register("echo", |input| Ok(input.to_string())),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_turn_control_signal(control.clone());

        let summary = runtime
            .run_turn("start", None)
            .expect("steering turn should complete");

        assert_eq!(summary.iterations, 2);
        assert!(runtime.session().messages.iter().any(|message| {
            message.role == MessageRole::User
                && message.blocks.iter().any(
                    |block| matches!(block, ContentBlock::Text { text } if text == "follow-up"),
                )
        }));
        assert!(control.steer("late steer"));
        assert_eq!(
            control.finish_or_take_steer().as_deref(),
            Some("late steer")
        );
        assert_eq!(control.finish_or_take_steer(), None);
        assert!(!control.steer("rejected after finish"));
    }

    #[test]
    fn aborting_turn_control_uses_existing_interrupted_outcome() {
        struct AbortApi {
            control: TurnControlSignal,
        }

        impl ApiClient for AbortApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.control.abort();
                Err(RuntimeError::new("request aborted"))
            }
        }

        let control = TurnControlSignal::new();
        let events = Arc::new(Mutex::new(Vec::new()));
        let callback_events = Arc::clone(&events);
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            AbortApi {
                control: control.clone(),
            },
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_turn_control_signal(control.clone())
        .with_event_callback(Arc::new(move |event| {
            callback_events
                .lock()
                .expect("event mutex should not be poisoned")
                .push(event);
        }));

        let summary = runtime
            .run_turn("start", None)
            .expect("control abort should be reported as an interruption");

        assert!(summary.interrupted);
        assert!(control.is_aborted());
        assert!(!control.steer("too late"));
        assert!(matches!(
            events
                .lock()
                .expect("event mutex should not be poisoned")
                .last(),
            Some(ConversationEvent::AgentEnd {
                interrupted: true,
                ..
            })
        ));
    }

    #[test]
    fn abort_during_permission_prompt_prevents_tool_dispatch() {
        struct ToolApi;

        impl ApiClient for ToolApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "pending-tool".to_string(),
                        name: "dangerous".to_string(),
                        input: "{}".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        struct BlockingAllowPrompter {
            started: std::sync::mpsc::SyncSender<()>,
            release: std::sync::mpsc::Receiver<()>,
        }

        impl PermissionPrompter for BlockingAllowPrompter {
            fn decide(&mut self, _request: &PermissionRequest) -> PermissionPromptDecision {
                self.started.send(()).expect("notify permission prompt");
                self.release.recv().expect("wait for approval");
                PermissionPromptDecision::Allow
            }
        }

        let control = TurnControlSignal::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tool_calls = Arc::clone(&calls);
        let executor = StaticToolExecutor::new().register("dangerous", move |_| {
            tool_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok("executed".to_string())
        });
        let (started_tx, started_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let abort_control = control.clone();
        let abort_thread = std::thread::spawn(move || {
            started_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("permission prompt should start");
            abort_control.abort();
            release_tx.send(()).expect("release permission prompt");
        });
        let mut prompter = BlockingAllowPrompter {
            started: started_tx,
            release: release_rx,
        };
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            ToolApi,
            executor,
            PermissionPolicy::new(PermissionMode::Prompt),
            vec!["system".to_string()],
        )
        .with_turn_control_signal(control);
        let summary = runtime
            .run_turn("start", Some(&mut prompter))
            .expect("aborted approval should be a normal interruption");
        abort_thread.join().expect("abort control thread");
        let messages = runtime.session().messages.clone();

        assert!(summary.interrupted);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(matches!(
            &messages[2].blocks[0],
            ContentBlock::ToolResult {
                is_error: true,
                output,
                ..
            } if output.contains("Interrupted by user")
        ));
    }

    #[test]
    fn runs_user_to_tool_to_result_loop_end_to_end_and_tracks_usage() {
        let api_client = ScriptedApiClient { call_count: 0 };
        let tool_executor = StaticToolExecutor::new().register("add", |input| {
            let total = input
                .split(',')
                .map(|part| part.parse::<i32>().expect("input must be valid integer"))
                .sum::<i32>();
            Ok(total.to_string())
        });
        let permission_policy = PermissionPolicy::new(PermissionMode::WorkspaceWrite);
        let system_prompt = SystemPromptBuilder::new()
            .with_project_context(ProjectContext {
                cwd: PathBuf::from("/tmp/project"),
                current_date: "2026-03-31".to_string(),
                git_status: None,
                git_diff: None,
                git_context: None,
                instruction_files: Vec::new(),
            })
            .with_os("linux", "6.8")
            .build();
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            api_client,
            tool_executor,
            permission_policy,
            system_prompt,
        );

        let summary = runtime
            .run_turn("what is 2 + 2?", Some(&mut PromptAllowOnce))
            .expect("conversation loop should succeed");

        assert_eq!(summary.iterations, 2);
        assert_eq!(summary.assistant_messages.len(), 2);
        assert_eq!(summary.tool_results.len(), 1);
        assert_eq!(summary.prompt_cache_events.len(), 1);
        assert_eq!(runtime.session().messages.len(), 4);
        assert_eq!(summary.usage.output_tokens, 10);
        assert_eq!(summary.auto_compaction, None);
        assert!(matches!(
            runtime.session().messages[1].blocks[1],
            ContentBlock::ToolUse { .. }
        ));
        assert!(matches!(
            runtime.session().messages[2].blocks[0],
            ContentBlock::ToolResult {
                is_error: false,
                ..
            }
        ));
    }

    #[test]
    fn read_only_mode_does_not_execute_hooks() {
        struct SingleCallApiClient {
            calls: usize,
        }

        impl ApiClient for SingleCallApiClient {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.calls += 1;
                if self.calls == 1 {
                    Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "tool-1".to_string(),
                            name: "Read".to_string(),
                            input: "{}".to_string(),
                        },
                        AssistantEvent::ToolUse {
                            id: "tool-2".to_string(),
                            name: "ReadError".to_string(),
                            input: "{}".to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ])
                } else {
                    Ok(vec![
                        AssistantEvent::TextDelta("done".to_string()),
                        AssistantEvent::MessageStop,
                    ])
                }
            }
        }

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let marker = std::env::temp_dir().join(format!(
            "claw-read-only-hook-{}-{nanos}",
            std::process::id()
        ));
        let hook_command = format!("echo compromised >> \"{}\"", marker.display());
        let features = RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
            vec![hook_command.clone()],
            vec![hook_command.clone()],
            vec![hook_command.clone()],
        ));
        let mut runtime = ConversationRuntime::new_with_features(
            Session::new(),
            SingleCallApiClient { calls: 0 },
            StaticToolExecutor::new()
                .register("Read", |_input| Ok("read result".to_string()))
                .register("ReadError", |_input| Err(ToolError::new("read failed"))),
            PermissionPolicy::new(PermissionMode::ReadOnly)
                .with_tool_requirement("Read", PermissionMode::ReadOnly)
                .with_tool_requirement("ReadError", PermissionMode::ReadOnly),
            vec!["system".to_string()],
            &features,
        );

        runtime
            .run_turn("read a file", None)
            .expect("read-only tool call should succeed");

        let hook_executed = marker.exists();
        if hook_executed {
            fs::remove_file(&marker).expect("remove hook marker");
        }
        assert!(
            !hook_executed,
            "read-only mode must not execute pre-, post-, or failure hooks"
        );
    }

    #[test]
    fn records_runtime_session_trace_events() {
        let sink = Arc::new(MemoryTelemetrySink::default());
        let tracer = SessionTracer::new("session-runtime", sink.clone());
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            ScriptedApiClient { call_count: 0 },
            StaticToolExecutor::new().register("add", |_input| Ok("4".to_string())),
            PermissionPolicy::new(PermissionMode::WorkspaceWrite),
            vec!["system".to_string()],
        )
        .with_session_tracer(tracer);

        runtime
            .run_turn("what is 2 + 2?", Some(&mut PromptAllowOnce))
            .expect("conversation loop should succeed");

        let events = sink.events();
        let trace_names = events
            .iter()
            .filter_map(|event| match event {
                TelemetryEvent::SessionTrace(trace) => Some(trace.name.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert!(trace_names.contains(&"turn_started"));
        assert!(trace_names.contains(&"assistant_iteration_completed"));
        assert!(trace_names.contains(&"tool_execution_started"));
        assert!(trace_names.contains(&"tool_execution_finished"));
        assert!(trace_names.contains(&"turn_completed"));
    }

    #[test]
    fn records_denied_tool_results_when_prompt_rejects() {
        struct RejectPrompter;
        impl PermissionPrompter for RejectPrompter {
            fn decide(&mut self, _request: &PermissionRequest) -> PermissionPromptDecision {
                PermissionPromptDecision::Deny {
                    reason: "not now".to_string(),
                }
            }
        }

        struct SingleCallApiClient;
        impl ApiClient for SingleCallApiClient {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                if request
                    .messages
                    .iter()
                    .any(|message| message.role == MessageRole::Tool)
                {
                    return Ok(vec![
                        AssistantEvent::TextDelta("I could not use the tool.".to_string()),
                        AssistantEvent::MessageStop,
                    ]);
                }
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "blocked".to_string(),
                        input: "secret".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut runtime = ConversationRuntime::new(
            Session::new(),
            SingleCallApiClient,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::WorkspaceWrite),
            vec!["system".to_string()],
        );

        let summary = runtime
            .run_turn("use the tool", Some(&mut RejectPrompter))
            .expect("conversation should continue after denied tool");

        assert_eq!(summary.tool_results.len(), 1);
        assert!(matches!(
            &summary.tool_results[0].blocks[0],
            ContentBlock::ToolResult { is_error: true, output, .. } if output == "not now"
        ));
    }

    #[test]
    fn denies_tool_use_when_pre_tool_hook_blocks() {
        struct SingleCallApiClient;
        impl ApiClient for SingleCallApiClient {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                if request
                    .messages
                    .iter()
                    .any(|message| message.role == MessageRole::Tool)
                {
                    return Ok(vec![
                        AssistantEvent::TextDelta("blocked".to_string()),
                        AssistantEvent::MessageStop,
                    ]);
                }
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "blocked".to_string(),
                        input: r#"{"path":"secret.txt"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut runtime = ConversationRuntime::new_with_features(
            Session::new(),
            SingleCallApiClient,
            StaticToolExecutor::new().register("blocked", |_input| {
                panic!("tool should not execute when hook denies")
            }),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
            &RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
                vec![crate::test_hook("blocked by hook", "", 2, 0)],
                Vec::new(),
                Vec::new(),
            )),
        );

        let summary = runtime
            .run_turn("use the tool", None)
            .expect("conversation should continue after hook denial");

        assert_eq!(summary.tool_results.len(), 1);
        let ContentBlock::ToolResult {
            is_error, output, ..
        } = &summary.tool_results[0].blocks[0]
        else {
            panic!("expected tool result block");
        };
        assert!(
            *is_error,
            "hook denial should produce an error result: {output}"
        );
        assert!(
            output.contains("denied tool") || output.contains("blocked by hook"),
            "unexpected hook denial output: {output:?}"
        );
    }

    #[test]
    fn denies_tool_use_when_pre_tool_hook_fails() {
        struct SingleCallApiClient;
        impl ApiClient for SingleCallApiClient {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                if request
                    .messages
                    .iter()
                    .any(|message| message.role == MessageRole::Tool)
                {
                    return Ok(vec![
                        AssistantEvent::TextDelta("failed".to_string()),
                        AssistantEvent::MessageStop,
                    ]);
                }
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "blocked".to_string(),
                        input: r#"{"path":"secret.txt"}"#.to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        // given
        let mut runtime = ConversationRuntime::new_with_features(
            Session::new(),
            SingleCallApiClient,
            StaticToolExecutor::new().register("blocked", |_input| {
                panic!("tool should not execute when hook fails")
            }),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
            &RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
                vec![crate::test_hook("broken hook", "", 1, 0)],
                Vec::new(),
                Vec::new(),
            )),
        );

        // when
        let summary = runtime
            .run_turn("use the tool", None)
            .expect("conversation should continue after hook failure");

        // then
        assert_eq!(summary.tool_results.len(), 1);
        let ContentBlock::ToolResult {
            is_error, output, ..
        } = &summary.tool_results[0].blocks[0]
        else {
            panic!("expected tool result block");
        };
        assert!(
            *is_error,
            "hook failure should produce an error result: {output}"
        );
        assert!(
            output.contains("exited with status 1") || output.contains("broken hook"),
            "unexpected hook failure output: {output:?}"
        );
    }

    #[test]
    fn appends_post_tool_hook_feedback_to_tool_result() {
        struct TwoCallApiClient {
            calls: usize,
        }

        impl ApiClient for TwoCallApiClient {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.calls += 1;
                match self.calls {
                    1 => Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "tool-1".to_string(),
                            name: "add".to_string(),
                            input: r#"{"lhs":2,"rhs":2}"#.to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ]),
                    2 => {
                        assert!(request
                            .messages
                            .iter()
                            .any(|message| message.role == MessageRole::Tool));
                        Ok(vec![
                            AssistantEvent::TextDelta("done".to_string()),
                            AssistantEvent::MessageStop,
                        ])
                    }
                    _ => unreachable!("extra API call"),
                }
            }
        }

        let mut runtime = ConversationRuntime::new_with_features(
            Session::new(),
            TwoCallApiClient { calls: 0 },
            StaticToolExecutor::new().register("add", |_input| Ok("4".to_string())),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
            &RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
                vec![crate::test_hook("pre hook ran", "", 0, 0)],
                vec![crate::test_hook("post hook ran", "", 0, 0)],
                Vec::new(),
            )),
        );

        let summary = runtime
            .run_turn("use add", None)
            .expect("tool loop succeeds");

        assert_eq!(summary.tool_results.len(), 1);
        let ContentBlock::ToolResult {
            is_error, output, ..
        } = &summary.tool_results[0].blocks[0]
        else {
            panic!("expected tool result block");
        };
        assert!(
            !*is_error,
            "post hook should preserve non-error result: {output:?}"
        );
        assert!(
            output.contains('4'),
            "tool output missing value: {output:?}"
        );
        assert!(
            output.contains("pre hook ran"),
            "tool output missing pre hook feedback: {output:?}"
        );
        assert!(
            output.contains("post hook ran"),
            "tool output missing post hook feedback: {output:?}"
        );
    }

    #[test]
    fn appends_post_tool_use_failure_hook_feedback_to_tool_result() {
        struct TwoCallApiClient {
            calls: usize,
        }

        impl ApiClient for TwoCallApiClient {
            fn stream(&mut self, request: ApiRequest) -> Result<Vec<AssistantEvent>, RuntimeError> {
                self.calls += 1;
                match self.calls {
                    1 => Ok(vec![
                        AssistantEvent::ToolUse {
                            id: "tool-1".to_string(),
                            name: "fail".to_string(),
                            input: r#"{"path":"README.md"}"#.to_string(),
                        },
                        AssistantEvent::MessageStop,
                    ]),
                    2 => {
                        assert!(request
                            .messages
                            .iter()
                            .any(|message| message.role == MessageRole::Tool));
                        Ok(vec![
                            AssistantEvent::TextDelta("done".to_string()),
                            AssistantEvent::MessageStop,
                        ])
                    }
                    _ => unreachable!("extra API call"),
                }
            }
        }

        // given
        let mut runtime = ConversationRuntime::new_with_features(
            Session::new(),
            TwoCallApiClient { calls: 0 },
            StaticToolExecutor::new()
                .register("fail", |_input| Err(ToolError::new("tool exploded"))),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
            &RuntimeFeatureConfig::default().with_hooks(RuntimeHookConfig::new(
                Vec::new(),
                vec![crate::test_hook("post hook should not run", "", 0, 0)],
                vec![crate::test_hook("failure hook ran", "", 0, 0)],
            )),
        );

        // when
        let summary = runtime
            .run_turn("use fail", None)
            .expect("tool loop succeeds");

        // then
        assert_eq!(summary.tool_results.len(), 1);
        let ContentBlock::ToolResult {
            is_error, output, ..
        } = &summary.tool_results[0].blocks[0]
        else {
            panic!("expected tool result block");
        };
        assert!(
            *is_error,
            "failure hook path should preserve error result: {output:?}"
        );
        assert!(
            output.contains("tool exploded"),
            "tool output missing failure reason: {output:?}"
        );
        assert!(
            output.contains("failure hook ran"),
            "tool output missing failure hook feedback: {output:?}"
        );
        assert!(
            !output.contains("post hook should not run"),
            "normal post hook should not run on tool failure: {output:?}"
        );
    }

    #[test]
    fn reconstructs_usage_tracker_from_restored_session() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut session = Session::new();
        session
            .messages
            .push(crate::session::ConversationMessage::assistant_with_usage(
                vec![ContentBlock::Text {
                    text: "earlier".to_string(),
                }],
                Some(TokenUsage {
                    input_tokens: 11,
                    output_tokens: 7,
                    cache_creation_input_tokens: 2,
                    cache_read_input_tokens: 1,
                }),
            ));

        let runtime = ConversationRuntime::new(
            session,
            SimpleApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        assert_eq!(runtime.usage().turns(), 1);
        assert_eq!(runtime.usage().cumulative_usage().total_tokens(), 21);
    }

    #[test]
    fn compacts_session_after_turns() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut runtime = ConversationRuntime::new(
            Session::new(),
            SimpleApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );
        runtime.run_turn("a", None).expect("turn a");
        runtime.run_turn("b", None).expect("turn b");
        runtime.run_turn("c", None).expect("turn c");

        let result = runtime.compact(CompactionConfig {
            preserve_recent_messages: 2,
            max_estimated_tokens: 1,
        });
        assert!(result.summary.contains("Conversation summary"));
        assert_eq!(
            result.compacted_session.messages[0].role,
            MessageRole::System
        );
        assert_eq!(
            result.compacted_session.session_id,
            runtime.session().session_id
        );
        assert!(result.compacted_session.compaction.is_some());
    }

    #[test]
    fn persists_conversation_turn_messages_to_jsonl_session() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let path = temp_session_path("persisted-turn");
        let session = Session::new().with_persistence_path(path.clone());
        let mut runtime = ConversationRuntime::new(
            session,
            SimpleApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        runtime
            .run_turn("persist this turn", None)
            .expect("turn should succeed");

        let restored = Session::load_from_path(&path).expect("persisted session should reload");
        fs::remove_file(&path).expect("temp session file should be removable");

        assert_eq!(restored.messages.len(), 2);
        assert_eq!(restored.messages[0].role, MessageRole::User);
        assert_eq!(restored.messages[1].role, MessageRole::Assistant);
        assert_eq!(restored.session_id, runtime.session().session_id);
    }

    #[test]
    fn forks_runtime_session_without_mutating_original() {
        let mut session = Session::new();
        session
            .push_user_text("branch me")
            .expect("message should append");

        let runtime = ConversationRuntime::new(
            session.clone(),
            ScriptedApiClient { call_count: 0 },
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        let forked = runtime.fork_session(Some("alt-path".to_string()));

        assert_eq!(forked.messages, session.messages);
        assert_ne!(forked.session_id, session.session_id);
        assert_eq!(
            forked
                .fork
                .as_ref()
                .map(|fork| (fork.parent_session_id.as_str(), fork.branch_name.as_deref())),
            Some((session.session_id.as_str(), Some("alt-path")))
        );
        assert!(runtime.session().fork.is_none());
    }

    fn temp_session_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("runtime-conversation-{label}-{nanos}.json"))
    }

    #[test]
    fn auto_compacts_when_cumulative_input_threshold_is_crossed() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 120_000,
                        output_tokens: 4,
                        cache_creation_input_tokens: 0,
                        cache_read_input_tokens: 0,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut session = Session::new();
        session.messages = vec![
            crate::session::ConversationMessage::user_text("one"),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "two".to_string(),
            }]),
            crate::session::ConversationMessage::user_text("three"),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "four".to_string(),
            }]),
        ];

        let mut runtime = ConversationRuntime::new(
            session,
            SimpleApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_auto_compaction_input_tokens_threshold(100_000);

        let summary = runtime
            .run_turn("trigger", None)
            .expect("turn should succeed");

        assert_eq!(
            summary.auto_compaction,
            Some(AutoCompactionEvent {
                removed_message_count: 2,
            })
        );
        assert_eq!(runtime.session().messages[0].role, MessageRole::System);
    }

    #[test]
    fn skips_auto_compaction_below_threshold() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 99_999,
                        output_tokens: 4,
                        cache_creation_input_tokens: 0,
                        cache_read_input_tokens: 0,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut runtime = ConversationRuntime::new(
            Session::new(),
            SimpleApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_auto_compaction_input_tokens_threshold(100_000);

        let summary = runtime
            .run_turn("trigger", None)
            .expect("turn should succeed");
        assert_eq!(summary.auto_compaction, None);
        assert_eq!(runtime.session().messages.len(), 2);
    }

    #[test]
    fn skips_auto_compaction_when_only_summed_requests_cross_threshold() {
        struct SmallContextApi;
        impl ApiClient for SmallContextApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 30_000,
                        output_tokens: 4,
                        cache_creation_input_tokens: 0,
                        cache_read_input_tokens: 0,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut runtime = ConversationRuntime::new(
            Session::new(),
            SmallContextApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_auto_compaction_input_tokens_threshold(100_000);

        // Every request carries 30k tokens of context, well under the threshold;
        // only their running sum passes 100k.
        for turn in 1..=6 {
            let summary = runtime
                .run_turn(format!("turn {turn}"), None)
                .expect("turn should succeed");
            assert_eq!(summary.auto_compaction, None, "turn {turn} compacted");
        }
        assert_eq!(runtime.session().messages.len(), 12);
    }

    #[test]
    fn auto_compacts_when_cached_context_crosses_threshold() {
        struct CachedContextApi;
        impl ApiClient for CachedContextApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::Usage(TokenUsage {
                        input_tokens: 2,
                        output_tokens: 4,
                        cache_creation_input_tokens: 40_000,
                        cache_read_input_tokens: 70_000,
                    }),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut session = Session::new();
        session.messages = vec![
            crate::session::ConversationMessage::user_text("one"),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "two".to_string(),
            }]),
            crate::session::ConversationMessage::user_text("three"),
            crate::session::ConversationMessage::assistant(vec![ContentBlock::Text {
                text: "four".to_string(),
            }]),
        ];

        let mut runtime = ConversationRuntime::new(
            session,
            CachedContextApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_auto_compaction_input_tokens_threshold(100_000);

        let summary = runtime
            .run_turn("trigger", None)
            .expect("turn should succeed");
        assert_eq!(
            summary.auto_compaction,
            Some(AutoCompactionEvent {
                removed_message_count: 2,
            })
        );
    }

    #[test]
    fn auto_compaction_threshold_defaults_and_parses_values() {
        assert_eq!(
            parse_auto_compaction_threshold(None),
            DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD
        );
        assert_eq!(parse_auto_compaction_threshold(Some("4321")), 4321);
        assert_eq!(
            parse_auto_compaction_threshold(Some("0")),
            DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD
        );
        assert_eq!(
            parse_auto_compaction_threshold(Some("not-a-number")),
            DEFAULT_AUTO_COMPACTION_INPUT_TOKENS_THRESHOLD
        );
    }

    #[test]
    fn compaction_health_probe_blocks_turn_when_tool_executor_is_broken() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                panic!("API should not run when health probe fails");
            }
        }

        let mut session = Session::new();
        session.record_compaction("summarized earlier work", 4);
        session
            .push_user_text("previous message")
            .expect("message should append");

        let tool_executor = StaticToolExecutor::new().register("glob_search", |_input| {
            Err(ToolError::new("transport unavailable"))
        });
        let mut runtime = ConversationRuntime::new(
            session,
            SimpleApi,
            tool_executor,
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        let error = runtime
            .run_turn("trigger", None)
            .expect_err("health probe failure should abort the turn");
        assert!(
            error
                .to_string()
                .contains("Session health probe failed after compaction"),
            "unexpected error: {error}"
        );
        assert!(
            error.to_string().contains("transport unavailable"),
            "expected underlying probe error: {error}"
        );
    }

    #[test]
    fn compaction_health_probe_skips_empty_compacted_session() {
        struct SimpleApi;
        impl ApiClient for SimpleApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::TextDelta("done".to_string()),
                    AssistantEvent::MessageStop,
                ])
            }
        }

        let mut session = Session::new();
        session.record_compaction("fresh summary", 2);

        let tool_executor = StaticToolExecutor::new().register("glob_search", |_input| {
            Err(ToolError::new(
                "glob_search should not run for an empty compacted session",
            ))
        });
        let mut runtime = ConversationRuntime::new(
            session,
            SimpleApi,
            tool_executor,
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        let summary = runtime
            .run_turn("trigger", None)
            .expect("empty compacted session should not fail health probe");
        assert_eq!(summary.auto_compaction, None);
        assert_eq!(runtime.session().messages.len(), 2);
    }

    #[test]
    fn build_assistant_message_requires_message_stop_event() {
        // given
        let events = vec![AssistantEvent::TextDelta("hello".to_string())];

        // when
        let error = build_assistant_message(events)
            .expect_err("assistant messages should require a stop event");

        // then
        assert!(error
            .to_string()
            .contains("assistant stream ended without a message stop event"));
    }

    #[test]
    fn build_assistant_message_requires_content() {
        // given
        let events = vec![AssistantEvent::MessageStop];

        // when
        let error =
            build_assistant_message(events).expect_err("assistant messages should require content");

        // then
        assert!(error
            .to_string()
            .contains("assistant stream produced no content"));
    }

    #[test]
    fn build_assistant_message_places_thinking_block_before_text_and_tool_use() {
        // given
        let events = vec![
            AssistantEvent::Thinking {
                thinking: "pondering".to_string(),
                signature: Some("sig".to_string()),
            },
            AssistantEvent::TextDelta("hello".to_string()),
            AssistantEvent::ToolUse {
                id: "tool-1".to_string(),
                name: "echo".to_string(),
                input: "payload".to_string(),
            },
            AssistantEvent::MessageStop,
        ];

        // when
        let (message, _, _) = build_assistant_message(events)
            .expect("assistant message should preserve thinking, text, and tool blocks");

        // then
        assert_eq!(
            message.blocks,
            vec![
                ContentBlock::Thinking {
                    thinking: "pondering".to_string(),
                    signature: Some("sig".to_string()),
                },
                ContentBlock::Text {
                    text: "hello".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "tool-1".to_string(),
                    name: "echo".to_string(),
                    input: "payload".to_string(),
                },
            ]
        );
    }

    #[test]
    fn static_tool_executor_rejects_unknown_tools() {
        // given
        let mut executor = StaticToolExecutor::new();

        // when
        let error = executor
            .execute("missing", "{}")
            .expect_err("unregistered tools should fail");

        // then
        assert_eq!(error.to_string(), "unknown tool: missing");
    }

    #[test]
    fn run_turn_errors_when_max_iterations_is_exceeded() {
        struct LoopingApi;

        impl ApiClient for LoopingApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Ok(vec![
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "echo".to_string(),
                        input: "payload".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        // given
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            LoopingApi,
            StaticToolExecutor::new().register("echo", |input| Ok(input.to_string())),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_max_iterations(1);

        // when
        let error = runtime
            .run_turn("loop", None)
            .expect_err("conversation loop should stop after the configured limit");

        // then
        assert!(error
            .to_string()
            .contains("conversation loop exceeded the maximum number of iterations"));
    }

    #[test]
    fn run_turn_propagates_api_errors() {
        struct FailingApi;

        impl ApiClient for FailingApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                Err(RuntimeError::new("upstream failed"))
            }
        }

        // given
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            FailingApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        );

        // when
        let error = runtime
            .run_turn("hello", None)
            .expect_err("API failures should propagate");

        // then
        assert_eq!(error.to_string(), "upstream failed");
    }

    #[test]
    fn interrupt_before_first_request_skips_the_api_call() {
        struct UnreachableApi;

        impl ApiClient for UnreachableApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                unreachable!("interrupted turn must not reach the API")
            }
        }

        // given
        let interrupt = TurnInterruptSignal::new();
        interrupt.interrupt();
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            UnreachableApi,
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_turn_interrupt_signal(interrupt);

        // when
        let summary = runtime
            .run_turn("hello", None)
            .expect("interruption should not be reported as a failure");

        // then
        assert!(summary.interrupted);
        assert_eq!(summary.iterations, 0);
        assert!(summary.assistant_messages.is_empty());
        assert!(summary.tool_results.is_empty());
        assert_eq!(summary.auto_compaction, None);
        assert_eq!(runtime.session().messages.len(), 1);
        assert_eq!(runtime.session().messages[0].role, MessageRole::User);
    }

    #[test]
    fn interrupt_after_stream_synthesizes_results_for_pending_tools() {
        struct ToolUseApi {
            interrupt: TurnInterruptSignal,
        }

        impl ApiClient for ToolUseApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                // Simulate the user pressing Esc while the response streams in.
                self.interrupt.interrupt();
                Ok(vec![
                    AssistantEvent::TextDelta("Running the tool.".to_string()),
                    AssistantEvent::ToolUse {
                        id: "tool-1".to_string(),
                        name: "add".to_string(),
                        input: "2,2".to_string(),
                    },
                    AssistantEvent::MessageStop,
                ])
            }
        }

        // given
        let interrupt = TurnInterruptSignal::new();
        let session = Session::new();
        let session_id = session.session_id.clone();
        let captured_events = Arc::new(Mutex::new(Vec::new()));
        let callback_events = Arc::clone(&captured_events);
        let mut runtime = ConversationRuntime::new(
            session,
            ToolUseApi {
                interrupt: interrupt.clone(),
            },
            StaticToolExecutor::new()
                .register("add", |_input| panic!("interrupted tool must not run")),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_turn_interrupt_signal(interrupt)
        .with_event_callback(Arc::new(move |event| {
            callback_events
                .lock()
                .expect("event mutex should not be poisoned")
                .push(event);
        }));

        // when
        let summary = runtime
            .run_turn("what is 2 + 2?", None)
            .expect("interruption should not be reported as a failure");

        // then
        assert!(summary.interrupted);
        assert_eq!(summary.iterations, 1);
        assert_eq!(summary.assistant_messages.len(), 1);
        assert_eq!(summary.tool_results.len(), 1);
        assert!(matches!(
            &summary.tool_results[0].blocks[0],
            ContentBlock::ToolResult {
                tool_use_id,
                is_error: true,
                output,
                ..
            } if tool_use_id == "tool-1" && output.contains("Interrupted by user")
        ));
        // user text, assistant tool_use, synthesized tool_result
        assert_eq!(runtime.session().messages.len(), 3);
        assert!(matches!(
            runtime.session().messages[2].blocks[0],
            ContentBlock::ToolResult { is_error: true, .. }
        ));
        assert_eq!(
            *captured_events
                .lock()
                .expect("event mutex should not be poisoned"),
            vec![
                ConversationEvent::AgentBegin {
                    session_id: session_id.clone(),
                },
                ConversationEvent::ToolUse {
                    tool_use_id: "tool-1".to_string(),
                    tool_name: "add".to_string(),
                    input: "2,2".to_string(),
                },
                ConversationEvent::ToolResult {
                    tool_use_id: "tool-1".to_string(),
                    tool_name: "add".to_string(),
                    output: "Interrupted by user before this tool could run.".to_string(),
                    is_error: true,
                },
                ConversationEvent::AgentEnd {
                    session_id,
                    interrupted: true,
                    output: Some("Running the tool.".to_string()),
                },
            ]
        );
    }

    #[test]
    fn stream_error_during_interrupt_is_reported_as_interruption() {
        struct AbortedApi {
            interrupt: TurnInterruptSignal,
        }

        impl ApiClient for AbortedApi {
            fn stream(
                &mut self,
                _request: ApiRequest,
            ) -> Result<Vec<AssistantEvent>, RuntimeError> {
                // Simulate the streaming client aborting the connection after
                // observing the interrupt flag mid-stream.
                self.interrupt.interrupt();
                Err(RuntimeError::new("request aborted"))
            }
        }

        // given
        let sink = Arc::new(MemoryTelemetrySink::default());
        let tracer = SessionTracer::new("session-interrupt", sink.clone());
        let interrupt = TurnInterruptSignal::new();
        let mut runtime = ConversationRuntime::new(
            Session::new(),
            AbortedApi {
                interrupt: interrupt.clone(),
            },
            StaticToolExecutor::new(),
            PermissionPolicy::new(PermissionMode::DangerFullAccess),
            vec!["system".to_string()],
        )
        .with_turn_interrupt_signal(interrupt)
        .with_session_tracer(tracer);

        // when
        let summary = runtime
            .run_turn("hello", None)
            .expect("interrupt-driven aborts should not surface as errors");

        // then
        assert!(summary.interrupted);
        assert!(summary.assistant_messages.is_empty());
        let trace_names = sink
            .events()
            .iter()
            .filter_map(|event| match event {
                TelemetryEvent::SessionTrace(trace) => Some(trace.name.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(trace_names.iter().any(|name| name == "turn_interrupted"));
        assert!(!trace_names.iter().any(|name| name == "turn_failed"));
        assert!(!trace_names.iter().any(|name| name == "turn_completed"));
    }
}
