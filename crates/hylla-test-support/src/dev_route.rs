//! The OpenAI-compatible chat route Hylla's own live test tiers declare.
//!
//! One place, so every tier measures the same model on the same upstream and a
//! change of model is one edit. A test declaration, never a product default:
//! production reads the model from the user's declaration.

/// OpenRouter's OpenAI-compatible endpoint.
pub const DEV_CHAT_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// NAME of the variable holding the OpenRouter key; the value stays in the environment.
pub const DEV_CHAT_KEY_ENV_VAR: &str = "OPENROUTER_API_KEY";

/// Wire model id, as OpenRouter names it.
pub const DEV_CHAT_MODEL: &str = "z-ai/glm-5.3-flash";

/// `request_extra` pinning the route to Together AI: no other upstream, no fallback, and only
/// an upstream that honours every parameter sent.
pub const DEV_CHAT_REQUEST_EXTRA: &str =
    r#"{"provider":{"only":["together"],"allow_fallbacks":false,"require_parameters":true}}"#;
