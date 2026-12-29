//! Optional metadata from Ollama-compatible /api/tags responses.

use crate::chat_context::positive_usize;
use serde::Deserialize;
use serde_json::Value;
use std::fmt;

#[derive(Default, Deserialize)]
pub(super) struct OllamaModelDetails {
    pub(super) family: Option<String>,
    pub(super) parameter_size: Option<String>,
    pub(super) quantization_level: Option<String>,
    // A malformed optional limit must not discard the entire model list.
    pub(super) context_length: Option<Value>,
    pub(super) context_window: Option<Value>,
}

impl OllamaModelDetails {
    pub(super) fn context_window(&self) -> Option<usize> {
        self.context_length
            .as_ref()
            .and_then(positive_usize)
            .or_else(|| self.context_window.as_ref().and_then(positive_usize))
    }
}

impl fmt::Debug for OllamaModelDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OllamaModelDetails")
            .field("family_len", &self.family.as_ref().map(String::len))
            .field(
                "parameter_size_len",
                &self.parameter_size.as_ref().map(String::len),
            )
            .field(
                "quantization_level_len",
                &self.quantization_level.as_ref().map(String::len),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tag_context_uses_the_first_positive_integer() {
        for (details, expected) in [
            (
                json!({"context_length": 512, "context_window": 1024}),
                Some(512),
            ),
            (
                json!({"context_length": -1, "context_window": 1024}),
                Some(1024),
            ),
            (json!({"context_length": 0, "context_window": "2048"}), None),
            (json!({"context_length": 1.5, "context_window": null}), None),
            (json!({"n_ctx_train": 131072}), None),
        ] {
            let parsed: OllamaModelDetails = serde_json::from_value(details).unwrap();
            assert_eq!(parsed.context_window(), expected);
        }
    }
}
