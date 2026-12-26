//! Optional outbound JSON body transform for model requests.
//!
//! Some hosts must attach per-request metadata to the exact payload sent to a
//! provider. A client opts in with
//! [`crate::providers::anthropic::AnthropicClient::with_body_transform_provider`]
//! or [`crate::providers::openai_compat::OpenAiCompatClient::with_body_transform_provider`].
//! Clients without a provider serialize the original body unchanged.
//!
//! The provider receives the final rendered JSON body and returns a replacement
//! value, or `None` to keep the original body. A transform failure must not
//! prevent the model request from being sent, so callers should return `None`
//! when they cannot produce a valid replacement.

use std::fmt;
use std::sync::Arc;

use serde_json::Value;

/// Facts the host may use when transforming the outbound JSON body.
pub struct BodyTransformContext<'a> {
    /// Provider label reported by the client (`"Anthropic"`, `"OpenAI"`, ...).
    pub provider: &'a str,
    /// Model id as it appears in the request body.
    pub model: &'a str,
    /// The final JSON body that would otherwise be sent. Read-only.
    pub body: &'a Value,
}

/// Returns a replacement body, or `None` to keep the original.
pub type BodyTransformProvider = dyn Fn(&BodyTransformContext<'_>) -> Option<Value> + Send + Sync;

/// A body transform attached to one client.
///
/// Cloning a client shares the transform; the closure must be `Send + Sync`.
#[derive(Clone)]
pub struct BodyTransformHook {
    provider: Arc<BodyTransformProvider>,
}

impl BodyTransformHook {
    #[must_use]
    pub fn new(
        provider: impl Fn(&BodyTransformContext<'_>) -> Option<Value> + Send + Sync + 'static,
    ) -> Self {
        Self {
            provider: Arc::new(provider),
        }
    }

    /// Returns the transformed body, or `None` when the original should be used.
    #[must_use]
    pub fn apply(&self, context: &BodyTransformContext<'_>) -> Option<Value> {
        (self.provider)(context)
    }
}

impl fmt::Debug for BodyTransformHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyTransformHook").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context<'a>(body: &'a Value) -> BodyTransformContext<'a> {
        BodyTransformContext {
            provider: "Anthropic",
            model: "claude-sonnet-4",
            body,
        }
    }

    #[test]
    fn apply_returns_a_replacement_without_mutating_the_input() {
        let body = json!({"model": "claude-sonnet-4", "messages": []});
        let hook = BodyTransformHook::new(|ctx: &BodyTransformContext<'_>| {
            let mut transformed = ctx.body.clone();
            transformed["agent_hint"] = json!({
                "provider": ctx.provider,
                "model": ctx.model,
            });
            Some(transformed)
        });

        let transformed = hook.apply(&context(&body)).expect("transformed body");

        assert_eq!(transformed["agent_hint"]["provider"], "Anthropic");
        assert_eq!(transformed["agent_hint"]["model"], "claude-sonnet-4");
        assert!(body.get("agent_hint").is_none());
    }

    #[test]
    fn apply_can_keep_the_original_body() {
        let body = json!({"model": "claude-sonnet-4", "messages": []});
        let hook = BodyTransformHook::new(|_ctx: &BodyTransformContext<'_>| None);

        assert!(hook.apply(&context(&body)).is_none());
    }
}
