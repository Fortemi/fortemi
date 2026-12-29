//! Chat model identifiers shared by catalog publication and request routing.

use super::{ParsedSlug, ProviderRegistry};

impl ProviderRegistry {
    /// Accept a registered provider followed by '/' as well as the usual ':'.
    /// Parse only the outer prefix, leaving provider-local namespaces intact.
    pub fn parse_chat_slug(&self, slug: &str) -> ParsedSlug {
        if let Some((provider, model)) = slug.split_once('/') {
            if !model.is_empty() && self.get_provider(provider).is_some() {
                return ParsedSlug {
                    provider_id: provider.to_owned(),
                    model: model.to_owned(),
                };
            }
        }
        self.parse_slug(slug)
    }

    /// Emit a bare default only when parsing it preserves the entire name.
    pub fn chat_slug(&self, provider: &str, model: &str) -> String {
        if provider == self.default_provider() && self.parse_chat_slug(model).model == model {
            model.to_owned()
        } else {
            format!("{provider}:{model}")
        }
    }
}

/// Ollama omits the default tag on input and usually reports it in discovery.
/// A registry port before the last slash is part of the name, not a model tag.
pub fn ollama_model_key(model: &str) -> &str {
    model
        .strip_suffix(":latest")
        .filter(|base| {
            let name = base.rsplit('/').next().unwrap_or_default();
            !name.is_empty() && !name.contains(':')
        })
        .unwrap_or(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::tests::test_registry;

    #[test]
    fn chat_slugs_escape_registered_prefixes_only_once() {
        let registry = test_registry();
        for (model, slug) in [
            ("qwen3:8b", "qwen3:8b"),
            ("team/local", "team/local"),
            ("openai:gpt", "ollama:openai:gpt"),
            ("openai/gpt", "ollama:openai/gpt"),
            ("ollama:local", "ollama:ollama:local"),
            ("ollama/local", "ollama:ollama/local"),
        ] {
            assert_eq!(registry.chat_slug("ollama", model), slug);
            let parsed = registry.parse_chat_slug(slug);
            assert_eq!(parsed.provider_id, "ollama");
            assert_eq!(parsed.model, model);
        }
        let parsed = registry.parse_chat_slug("openrouter/openai/gpt");
        assert_eq!(parsed.provider_id, "openrouter");
        assert_eq!(parsed.model, "openai/gpt");
    }

    #[test]
    fn ollama_default_tag_equivalence_preserves_other_tags() {
        let registry = test_registry();
        for slug in [
            "local",
            "local:latest",
            "ollama/local",
            "ollama/local:latest",
            "ollama:local",
            "ollama:local:latest",
        ] {
            let parsed = registry.parse_chat_slug(slug);
            assert_eq!(parsed.provider_id, "ollama");
            assert_eq!(ollama_model_key(&parsed.model), "local");
        }
        assert_eq!(
            ollama_model_key("host:5000/ns/local:latest"),
            "host:5000/ns/local"
        );
        for model in [
            "local:8b",
            "local:8b:latest",
            "local:latest:latest",
            "local:Latest",
        ] {
            assert_eq!(ollama_model_key(model), model);
        }
    }
}
