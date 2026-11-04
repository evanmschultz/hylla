//! An OpenAI-compatible client built from ONE `[providers.<key>]` declaration.
//!
//! The declared chat and concept routes build their client here, so a declared
//! field reaches the wire the same way on each. Ingest's content embedder is
//! built elsewhere and sends none of the chat-only fields.

use std::time::Duration;

use hylla_config::{Cascade, ConfigError, ProviderRef};
use hylla_llm::{LlmError, OpenAiCompat};

/// Why a declared client could not be built. Every arm fires BEFORE a request.
#[derive(Debug, thiserror::Error)]
pub enum DeclaredClientError {
    /// The declaration is missing, malformed, or names an unset key variable.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// The adapter refused a declared value (`response_format`, `request_extra`).
    #[error(transparent)]
    Llm(#[from] LlmError),
}

/// Builds the client from the DECLARED `[providers.<provider>]` table: endpoint,
/// auth, both timeouts, `response_format` and `request_extra`. An undeclared
/// timeout is a loud `MissingKey`, never an unbounded client.
///
/// The API key VALUE is read now, from the variable the table NAMES, so an unset
/// variable is refused here rather than as a 401 after a request left.
///
/// `reasoning_effort` comes from the CALLER's `models.<algo>` entry: this fn
/// reads the provider table alone, and a tier from the wrong entry would be
/// spent on the wrong model.
///
/// # Errors
/// [`DeclaredClientError::Config`] for an unusable declaration or an unset key
/// variable; [`DeclaredClientError::Llm`] for a declared value the adapter refuses.
pub fn declared_client(
    providers: &Cascade,
    provider: String,
    model: String,
    reasoning_effort: Option<&str>,
) -> Result<OpenAiCompat, DeclaredClientError> {
    let provider = ProviderRef::parse(provider)?;
    let declared = hylla_config::resolve_provider(providers, &provider)?;
    let api_key = declared
        .key_env_var
        .as_ref()
        .map(|name| hylla_config::resolve_secret_from_env(&name.value))
        .transpose()?;
    let client = OpenAiCompat::new(
        declared.base_url.value.as_str(),
        model,
        api_key,
        Duration::from_millis(declared.timeout_ms.value.get()),
        Duration::from_millis(declared.connect_timeout_ms.value.get()),
    )?;
    let client = match &declared.response_format {
        Some(raw) => client.with_response_format(&raw.value)?,
        None => client,
    };
    let client = match &declared.request_extra {
        Some(raw) => client.with_request_extra(&raw.value)?,
        None => client,
    };
    Ok(match reasoning_effort {
        Some(effort) => client.with_reasoning_effort(effort),
        None => client,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_llm::{ChatModel, ConversationMessage, ConversationRequest};
    use hylla_test_support::fixture_server::spawn_recording_fixture_server;

    const OK_REPLY: &[u8] = br#"{"choices":[{"message":{"content":"OK"}}]}"#;
    const OPENROUTER_PIN: &str =
        r#"{"provider":{"only":["together"],"allow_fallbacks":false,"require_parameters":true}}"#;

    fn cascade(toml: &str) -> Cascade {
        let mut providers = Cascade::new();
        providers.push(hylla_config::Layer::defaults(toml).expect("declaration parses"));
        providers
    }

    fn provider(name: &str, base_url: &str, extra: &str) -> String {
        format!(
            "[providers.{name}]\nbase_url = \"{base_url}\"\nauth_mode = \"none\"\n\
             timeout_ms = 30000\nconnect_timeout_ms = 5000\n{extra}"
        )
    }

    /// Asserted on POSTED BYTES with a control arm declaring none: a client built
    /// with a binding and one built without are indistinguishable until a request
    /// leaves.
    #[tokio::test]
    async fn a_declared_response_format_reaches_the_bytes_the_built_client_posts() {
        let (base_url, seen) = spawn_recording_fixture_server(200, OK_REPLY.to_vec());
        let providers = cascade(&format!(
            "{}{}",
            provider(
                "declares",
                &base_url,
                "response_format = '{\"type\":\"json_object\"}'\n"
            ),
            provider("silent", &base_url, "")
        ));

        for name in ["declares", "silent"] {
            declared_client(&providers, name.to_owned(), "m".to_owned(), None)
                .expect("the provider builds a client")
                .generate("Say OK")
                .await
                .expect("the client reaches the endpoint");
        }

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted.len(), 2, "both calls left the machine: {posted:?}");
        assert_eq!(
            posted[0].json()["response_format"],
            serde_json::json!({"type": "json_object"}),
            "the declaration must ride the wire: {}",
            posted[0].json()
        );
        assert!(
            posted[1].json().get("response_format").is_none(),
            "an undeclared schema must not appear: {}",
            posted[1].json()
        );
    }

    /// The declared `providers.<key>.request_extra` — OpenRouter's provider pin —
    /// rides the wire through the SAME builder the chat and concept routes use.
    #[tokio::test]
    async fn a_declared_request_extra_reaches_the_bytes_the_built_client_posts() {
        let (base_url, seen) = spawn_recording_fixture_server(200, OK_REPLY.to_vec());
        let providers = cascade(&format!(
            "{}{}",
            provider(
                "pinned",
                &base_url,
                &format!("request_extra = '{OPENROUTER_PIN}'\n")
            ),
            provider("silent", &base_url, "")
        ));

        for name in ["pinned", "silent"] {
            declared_client(&providers, name.to_owned(), "m".to_owned(), None)
                .expect("the provider builds a client")
                .generate("Say OK")
                .await
                .expect("the client reaches the endpoint");
        }

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted.len(), 2, "both calls left the machine: {posted:?}");
        let pin: serde_json::Value = serde_json::from_str(OPENROUTER_PIN).expect("pin is JSON");
        assert_eq!(
            posted[0].json()["provider"],
            pin["provider"],
            "the declared pin must ride the wire: {}",
            posted[0].json()
        );
        assert!(
            posted[1].json().get("provider").is_none(),
            "an undeclared pin must not appear: {}",
            posted[1].json()
        );
    }

    #[tokio::test]
    async fn a_declared_client_carries_its_settings_into_a_conversation() {
        let (base_url, seen) = spawn_recording_fixture_server(200, OK_REPLY.to_vec());
        let providers = cascade(&provider(
            "p",
            &base_url,
            "response_format = '{\"type\":\"json_object\"}'\nrequest_extra = '{\"provider\":{\"only\":[\"together\"]}}'\n",
        ));
        let history = vec![ConversationMessage::user("hello")];
        declared_client(&providers, "p".to_owned(), "m".to_owned(), Some("high"))
            .expect("client")
            .complete_conversation(ConversationRequest {
                messages: &history,
                tools: &[],
            })
            .await
            .expect("conversation");
        let posted = seen.lock().expect("request log");
        let body = posted[0].json();
        assert_eq!(body["response_format"]["type"], "json_object");
        assert_eq!(body["provider"]["only"][0], "together");
        assert_eq!(body["reasoning_effort"], "high");
    }

    /// The request bound must be `timeout_ms`, not `connect_timeout_ms`. A
    /// loopback connect succeeds at once, so only the request bound can end a
    /// silent peer: swapped, the 60 s connect value bounds the request and the
    /// hang guard fires first.
    #[tokio::test]
    async fn the_declared_request_timeout_ends_a_silent_peer_not_the_connect_timeout() {
        let silent = hylla_test_support::fixture_server::spawn_silent_server();
        let providers = cascade(&format!(
            "[providers.silent]\nbase_url = \"{silent}\"\nauth_mode = \"none\"\n\
             timeout_ms = 200\nconnect_timeout_ms = 60000\n"
        ));
        let client = declared_client(&providers, "silent".to_owned(), "m".to_owned(), None)
            .expect("the provider builds a client");

        let err = tokio::time::timeout(Duration::from_secs(10), client.generate("Say OK"))
            .await
            .expect("the declared 200 ms request bound must fire before the 10 s guard")
            .expect_err("a silent peer must time out");

        assert!(matches!(err, LlmError::Timeout { .. }), "got {err:?}");
    }

    /// Unusable declarations are refused as their distinct typed causes, and
    /// nothing reaches the endpoint.
    #[tokio::test]
    async fn an_unusable_declaration_is_refused_before_any_request() {
        let (base_url, seen) = spawn_recording_fixture_server(200, Vec::new());
        let refused = |extra: String| {
            declared_client(
                &cascade(&provider("p", &base_url, &extra)),
                "p".to_owned(),
                "m".to_owned(),
                None,
            )
            .err()
            .expect("an unusable declaration must be refused")
        };

        let format_not_json = refused("response_format = '{nope'\n".to_owned());
        assert!(
            matches!(
                &format_not_json,
                DeclaredClientError::Llm(LlmError::UnparseableResponseFormat { .. })
            ),
            "got {format_not_json:?}"
        );
        let format_not_object = refused("response_format = '\"text\"'\n".to_owned());
        assert!(
            matches!(
                &format_not_object,
                DeclaredClientError::Llm(LlmError::NonObjectResponseFormat { found })
                    if *found == "string"
            ),
            "got {format_not_object:?}"
        );
        let extra_not_object = refused("request_extra = '[1]'\n".to_owned());
        assert!(
            matches!(&extra_not_object, DeclaredClientError::Llm(_)),
            "got {extra_not_object:?}"
        );

        assert!(
            seen.lock().expect("recorder log").is_empty(),
            "a refused declaration must send nothing"
        );
    }

    /// A declared key variable that is unset is refused naming the VARIABLE,
    /// and the endpoint sees ZERO requests. Were the builder to tolerate the
    /// absence, the client it returns is driven here so the leaked request is
    /// what turns the test red.
    #[tokio::test]
    async fn a_missing_api_key_variable_is_refused_before_any_request() {
        const UNSET: &str = "CHAT_CLIENT_TEST_DECLARED_KEY_NEVER_SET";
        let (base_url, seen) = spawn_recording_fixture_server(200, OK_REPLY.to_vec());
        let providers = cascade(&format!(
            "[providers.keyed]\nbase_url = \"{base_url}\"\nauth_mode = \"api_key\"\n\
             key_env_var = \"{UNSET}\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n"
        ));

        let built = declared_client(&providers, "keyed".to_owned(), "m".to_owned(), None);
        if let Ok(client) = &built {
            // Outcome irrelevant: only whether a request left is asserted.
            let _ = client.generate("Say OK").await;
        }

        assert!(
            seen.lock().expect("recorder log").is_empty(),
            "a missing key variable must send nothing"
        );
        assert!(
            matches!(
                &built,
                Err(DeclaredClientError::Config(ConfigError::SecretEnvVarUnset { var }))
                    if var == UNSET
            ),
            "got {:?}",
            built.as_ref().err()
        );
    }
}
